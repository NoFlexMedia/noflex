// SPDX-License-Identifier: AGPL-3.0-only
//
// Any graph on named tensors, for models whose pre- and post-processing the
// caller owns.

use std::collections::HashMap;

use noflex_core::tensor::{Tensor, TensorData};
use ort::{session::Session, value::TensorRef};

use crate::InferenceError;

pub(crate) fn run(
    session: &mut Session,
    inputs: &[(String, Tensor)],
) -> Result<HashMap<String, Tensor>, InferenceError> {
    let failed = |e: ort::Error| InferenceError::Run(e.to_string());
    let mut values = Vec::with_capacity(inputs.len());
    for (name, tensor) in inputs {
        let expected: usize = tensor.shape.iter().product();
        let value: ort::session::SessionInputValue<'_> = match &tensor.data {
            TensorData::F32(data) if data.len() == expected => {
                TensorRef::from_array_view((tensor.shape.clone(), data.as_slice()))
                    .map_err(failed)?
                    .into()
            }
            TensorData::I64(data) if data.len() == expected => {
                TensorRef::from_array_view((tensor.shape.clone(), data.as_slice()))
                    .map_err(failed)?
                    .into()
            }
            _ => {
                return Err(InferenceError::Run(format!(
                    "input `{name}` doesn't hold {expected} values"
                )));
            }
        };
        values.push((name.as_str(), value));
    }
    let outputs = session.run(values).map_err(failed)?;
    outputs
        .iter()
        .map(|(name, value)| {
            let (shape, data) = value.try_extract_tensor::<f32>().map_err(failed)?;
            let shape: Vec<usize> = shape.iter().map(|&d| d.max(0) as usize).collect();
            Ok((name.to_string(), Tensor::f32(shape, data.to_vec())))
        })
        .collect()
}
