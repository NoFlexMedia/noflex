// SPDX-License-Identifier: AGPL-3.0-only

use std::collections::{HashMap, HashSet};

use noflex_core::tensor::{Tensor, TensorData, TensorScalar};
use ort::{
    memory::Allocator,
    session::{RunOptions, Session},
    value::{
        DynTensor, DynTensorValueType, DynValue, Outlet, Tensor as OrtTensor, TensorElementType,
        ValueType,
    },
};

use crate::{InferenceError, ModelSignature, TensorInfo};

/// Maximum number of inputs or selected outputs in a bounded named run.
pub const MAX_NAMED_TENSORS: usize = 16;
/// Maximum rank of a tensor in a bounded named run.
pub const MAX_NAMED_RANK: usize = 8;
const MAX_NAME_BYTES: usize = 128;
const MAX_ELEMENTS: usize = 4 * 1024 * 1024;
const MAX_BYTES: usize = 16 * 1024 * 1024;

#[derive(Default)]
struct Budget {
    elements: usize,
    bytes: usize,
}

impl Budget {
    fn take(&mut self, shape: &[usize], element_bytes: usize) -> Option<usize> {
        if shape.len() > MAX_NAMED_RANK || shape.iter().any(|&d| d == 0 || d > u32::MAX as usize) {
            return None;
        }
        let elements = elements(shape)?;
        self.elements = self.elements.checked_add(elements)?;
        self.bytes = self
            .bytes
            .checked_add(elements.checked_mul(element_bytes)?)?;
        (self.elements <= MAX_ELEMENTS && self.bytes <= MAX_BYTES).then_some(elements)
    }
}

fn elements(shape: &[usize]) -> Option<usize> {
    shape.iter().try_fold(1usize, |n, &d| n.checked_mul(d))
}

pub(crate) fn ort_error(e: ort::Error) -> InferenceError {
    InferenceError::Run(e.to_string())
}

fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= MAX_NAME_BYTES && !name.chars().any(char::is_control)
}

fn names_valid<'a>(names: impl Iterator<Item = &'a str>) -> bool {
    let mut seen = HashSet::new();
    names
        .into_iter()
        .all(|name| valid_name(name) && seen.insert(name))
}

macro_rules! native_scalars {
    ($($variant:ident => $native:ident : $rust:ty),+ $(,)?) => {
        fn data_info(data: &TensorData) -> (TensorElementType, usize, usize) {
            use TensorElementType::*;
            match data {
                $(TensorData::$variant(values) => ($native, values.len(), size_of::<$rust>()),)+
                TensorData::F16(values) => (Float16, values.len(), size_of::<u16>()),
                TensorData::Bool(values) => (Bool, values.len(), size_of::<bool>()),
            }
        }

        fn scalar_info(ty: TensorElementType) -> Option<(TensorScalar, usize)> {
            use TensorElementType::*;
            Some(match ty {
                $($native => (TensorScalar::$variant, size_of::<$rust>()),)+
                Float16 => (TensorScalar::F16, size_of::<u16>()),
                Bool => (TensorScalar::Bool, size_of::<bool>()),
                _ => return None,
            })
        }

        fn input_value(tensor: Tensor) -> Result<DynValue, InferenceError> {
            let Tensor { shape, data } = tensor;
            match data {
                $(TensorData::$variant(values) => Ok(OrtTensor::from_array((shape, values)).map_err(ort_error)?.into_dyn()),)+
                TensorData::Bool(values) => Ok(OrtTensor::from_array((shape, values)).map_err(ort_error)?.into_dyn()),
                TensorData::F16(bits) => {
                    let mut tensor = DynTensor::new(&Allocator::default(), TensorElementType::Float16, shape)
                        .map_err(ort_error)?;
                    let data = tensor.data_ptr_mut().cast::<u16>();
                    if data.is_null() || !data.is_aligned() {
                        return Err(InferenceError::Run("missing binary16 input buffer".into()));
                    }
                    // The host allocator provides aligned storage for exactly these binary16 words.
                    unsafe { std::ptr::copy_nonoverlapping(bits.as_ptr(), data, bits.len()) };
                    Ok(tensor.into_dyn())
                }
            }
        }

        fn extract(value: DynValue, ty: TensorElementType, len: usize) -> Result<TensorData, InferenceError> {
            use TensorElementType::*;
            Ok(match ty {
                $($native => TensorData::$variant(value.try_extract_tensor::<$rust>().map_err(ort_error)?.1.to_vec()),)+
                Float16 => TensorData::F16(raw_words(value, len, Float16, u16::from_ne_bytes)?),
                Bool => TensorData::Bool(raw_words(value, len, Bool, u8::from_ne_bytes)?.into_iter().map(|byte| match byte {
                    0 => Ok(false),
                    1 => Ok(true),
                    _ => Err(InferenceError::Run("invalid native boolean".into())),
                }).collect::<Result<_, _>>()?),
                _ => return Err(InferenceError::InvalidTensors("unsupported output type")),
            })
        }
    };
}

native_scalars! {
    F32 => Float32: f32,
    F64 => Float64: f64,
    I8 => Int8: i8,
    I16 => Int16: i16,
    I32 => Int32: i32,
    I64 => Int64: i64,
    U8 => Uint8: u8,
    U16 => Uint16: u16,
    U32 => Uint32: u32,
    U64 => Uint64: u64,
}

// Only binary16 and native boolean need raw reads: ort has no enabled half
// type, and making a Rust bool slice would assume all bytes are already valid.
fn raw_words<const N: usize, T>(
    value: DynValue,
    len: usize,
    ty: TensorElementType,
    decode: fn([u8; N]) -> T,
) -> Result<Vec<T>, InferenceError> {
    let tensor = value.downcast::<DynTensorValueType>().map_err(ort_error)?;
    if !tensor.memory_info().is_cpu_accessible()
        || tensor.dtype().tensor_type() != Some(ty)
        || !matches!(
            (ty, N),
            (TensorElementType::Float16, 2) | (TensorElementType::Bool, 1)
        )
    {
        return Err(InferenceError::Run("invalid native tensor buffer".into()));
    }
    let data = tensor.data_ptr().cast::<[u8; N]>();
    if data.is_null() {
        return Err(InferenceError::Run("missing native tensor buffer".into()));
    }
    // The returned shape and byte budget have already been checked against len.
    Ok(unsafe { std::slice::from_raw_parts(data, len) }
        .iter()
        .copied()
        .map(decode)
        .collect())
}

pub(crate) fn validate(
    inputs: &[(String, Tensor)],
    outputs: &[String],
) -> Result<(), InferenceError> {
    use InferenceError::InvalidTensors;
    if inputs.len() > MAX_NAMED_TENSORS || outputs.is_empty() || outputs.len() > MAX_NAMED_TENSORS {
        return Err(InvalidTensors("invalid input or output count"));
    }
    if !names_valid(inputs.iter().map(|(name, _)| name.as_str()))
        || !names_valid(outputs.iter().map(String::as_str))
    {
        return Err(InvalidTensors("invalid or duplicate tensor names"));
    }
    let mut budget = Budget::default();
    for (_, tensor) in inputs {
        let (_, len, width) = data_info(&tensor.data);
        let expected = budget
            .take(&tensor.shape, width)
            .ok_or(InvalidTensors("input shape or budget exceeded"))?;
        if len != expected {
            return Err(InvalidTensors("input data length does not match shape"));
        }
    }
    Ok(())
}

pub(crate) fn run(
    session: &mut Session,
    inputs: Vec<(String, Tensor)>,
) -> Result<HashMap<String, Tensor>, InferenceError> {
    let inputs = inputs
        .into_iter()
        .map(|(name, tensor)| {
            if elements(&tensor.shape) != Some(data_info(&tensor.data).1) {
                return Err(InferenceError::InvalidTensors(
                    "input data length does not match shape",
                ));
            }
            Ok((name, input_value(tensor)?))
        })
        .collect::<Result<Vec<_>, InferenceError>>()?;
    let outputs = session.run(inputs).map_err(ort_error)?;
    outputs
        .iter()
        .map(|(name, value)| {
            let (shape, data) = value.try_extract_tensor::<f32>().map_err(ort_error)?;
            let shape: Vec<usize> = shape.iter().map(|&d| d.max(0) as usize).collect();
            Ok((name.to_string(), Tensor::f32(shape, data.to_vec())))
        })
        .collect()
}

pub(crate) fn signature(session: &Session) -> Result<ModelSignature, InferenceError> {
    fn describe(outlet: &Outlet) -> Option<TensorInfo> {
        let name = outlet.name();
        let ValueType::Tensor { ty, shape, .. } = outlet.dtype() else {
            return None;
        };
        let (scalar, _) = scalar_info(*ty)?;
        if !valid_name(name) || shape.len() > MAX_NAMED_RANK {
            return None;
        }
        let shape = shape
            .iter()
            .map(|&dim| {
                if dim == -1 {
                    Some(None)
                } else {
                    u32::try_from(dim).ok().filter(|&d| d > 0).map(Some)
                }
            })
            .collect::<Option<_>>()?;
        Some(TensorInfo {
            name: name.into(),
            scalar,
            shape,
        })
    }

    let invalid = InferenceError::InvalidTensors("unsupported model signature");
    if session.inputs().len() > MAX_NAMED_TENSORS || session.outputs().len() > 256 {
        return Err(invalid);
    }
    Ok(ModelSignature {
        inputs: session
            .inputs()
            .iter()
            .map(describe)
            .collect::<Option<_>>()
            .ok_or(invalid)?,
        outputs: session.outputs().iter().filter_map(describe).collect(),
    })
}

pub(crate) fn run_selected(
    session: &mut Session,
    inputs: Vec<(String, Tensor)>,
    selected: Vec<String>,
    options: &RunOptions,
) -> Result<Vec<(String, Tensor)>, InferenceError> {
    use InferenceError::{InvalidTensors, OutputLimit};
    if inputs.len() != session.inputs().len() {
        return Err(InvalidTensors("inputs do not match the model signature"));
    }
    let mut symbols = HashMap::new();
    for (name, tensor) in &inputs {
        let input = session
            .inputs()
            .iter()
            .find(|input| input.name() == name)
            .ok_or(InvalidTensors("unknown input name"))?;
        let ValueType::Tensor {
            ty,
            shape,
            dimension_symbols,
        } = input.dtype()
        else {
            return Err(InvalidTensors("unsupported input type"));
        };
        let mismatch = InvalidTensors("input type or shape does not match the model signature");
        if *ty != data_info(&tensor.data).0 || shape.len() != tensor.shape.len() {
            return Err(mismatch);
        }
        for ((&dim, symbol), &actual) in shape
            .iter()
            .zip(dimension_symbols.iter())
            .zip(&tensor.shape)
        {
            if dim != -1 && dim != actual as i64 {
                return Err(mismatch);
            }
            if dim == -1
                && !symbol.is_empty()
                && symbols
                    .insert(symbol.as_str(), actual)
                    .is_some_and(|prior| prior != actual)
            {
                return Err(mismatch);
            }
        }
    }
    let mut budget = Budget::default();
    let mut planned = Vec::with_capacity(selected.len());
    for name in selected {
        let output = session
            .outputs()
            .iter()
            .find(|output| output.name() == name)
            .ok_or(InvalidTensors("unknown output name"))?;
        let ValueType::Tensor {
            ty,
            shape,
            dimension_symbols,
        } = output.dtype()
        else {
            return Err(InvalidTensors("unsupported output type"));
        };
        let (_, width) = scalar_info(*ty).ok_or(InvalidTensors("unsupported output type"))?;
        if shape.len() > MAX_NAMED_RANK {
            return Err(OutputLimit);
        }
        let shape = shape
            .iter()
            .zip(dimension_symbols.iter())
            .map(|(&dim, symbol)| {
                if dim == -1 {
                    symbols.get(symbol.as_str()).copied().ok_or(InvalidTensors(
                        "selected output shape cannot be determined from the inputs",
                    ))
                } else {
                    usize::try_from(dim).map_err(|_| OutputLimit)
                }
            })
            .collect::<Result<Vec<_>, _>>()?;
        let len = budget.take(&shape, width).ok_or(OutputLimit)?;
        planned.push((name, *ty, shape, len));
    }

    // A null output binding would let ORT allocate it before a cap could be checked.
    let mut binding = session.create_binding().map_err(ort_error)?;
    for (name, ty, shape, _) in &planned {
        let value = DynTensor::new(&Allocator::default(), *ty, shape.clone()).map_err(ort_error)?;
        binding.bind_output(name, value).map_err(ort_error)?;
    }
    for (name, tensor) in inputs {
        binding
            .bind_input(name, &input_value(tensor)?)
            .map_err(ort_error)?;
    }
    binding.synchronize_inputs().map_err(ort_error)?;
    let mut outputs = session
        .run_binding_with_options(&binding, options)
        .map_err(ort_error)?;
    binding.synchronize_outputs().map_err(ort_error)?;
    planned
        .into_iter()
        .map(|(name, ty, shape, len)| {
            let value = outputs
                .remove(&name)
                .ok_or(InvalidTensors("missing selected output"))?;
            if value.dtype().tensor_type() != Some(ty)
                || !value.dtype().tensor_shape().is_some_and(|actual| {
                    actual.len() == shape.len()
                        && actual.iter().copied().eq(shape.iter().map(|&d| d as i64))
                })
            {
                return Err(InvalidTensors(
                    "native output does not match the bound type or shape",
                ));
            }
            let data = extract(value, ty, len)?;
            Ok((name, Tensor { shape, data }))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_inputs_are_rejected() {
        let input = |shape| vec![("x".into(), Tensor::f32(shape, vec![0.0]))];
        let output = vec!["y".into()];
        assert!(validate(&input(vec![]), &output).is_ok());
        for shape in [
            vec![2, 3],
            vec![0],
            vec![1; MAX_NAMED_RANK + 1],
            vec![u32::MAX as usize; 3],
        ] {
            assert!(validate(&input(shape), &output).is_err());
        }
        assert!(validate(&input(vec![1]), &["y".into(), "y".into()]).is_err());
        assert!(validate(&input(vec![1]), &["y\0".into()]).is_err());
        assert!(validate(&input(vec![1]), &[]).is_err());
    }

    #[test]
    fn native_bound_tensors_validate_types_shapes_limits_and_termination() {
        let Some(library) = std::env::var_os("ORT_DYLIB_PATH") else {
            eprintln!("skipping: set ORT_DYLIB_PATH to an ONNX Runtime shared library");
            return;
        };
        fn msg(field: u8, body: &[u8]) -> Vec<u8> {
            assert!(field < 16 && body.len() < 128);
            [[(field << 3) | 2, body.len() as u8].as_slice(), body].concat()
        }
        fn node(input: &str, output: &str, op: &str, attr: &[u8]) -> Vec<u8> {
            msg(
                1,
                &[
                    msg(1, input.as_bytes()),
                    msg(2, output.as_bytes()),
                    msg(4, op.as_bytes()),
                    attr.to_vec(),
                ]
                .concat(),
            )
        }
        fn info(field: u8, name: &str, kind: u8, dims: &[&[u8]]) -> Vec<u8> {
            let shape = dims.iter().flat_map(|dim| msg(1, dim)).collect::<Vec<_>>();
            msg(
                field,
                &[
                    msg(1, name.as_bytes()),
                    msg(2, &msg(1, &[vec![8, kind], msg(2, &shape)].concat())),
                ]
                .concat(),
            )
        }
        let mut graph = Vec::new();
        for (input, output, op, attr, kind, dims) in [
            (
                "pixels",
                "image",
                "Identity",
                vec![],
                2,
                vec![&[8, 2][..], &[8, 3]],
            ),
            (
                "samples",
                "audio",
                "Identity",
                vec![],
                10,
                vec![&[8, 2][..], &[8, 3]],
            ),
            ("masked", "mask", "Identity", vec![], 9, vec![&[8, 2][..]]),
        ] {
            graph.extend(node(input, output, op, &attr));
            graph.extend(info(11, input, kind, &dims));
            graph.extend(info(12, output, kind, &dims));
        }
        let cast_to_string = msg(5, &[msg(1, b"to"), vec![24, 8, 160, 1, 2]].concat());
        graph.extend(node("pixels", "text", "Cast", &cast_to_string));
        graph.extend(info(12, "text", 8, &[&[8, 2], &[8, 3]]));
        graph.extend(node("size", "oversize", "ConstantOfShape", &[]));
        graph.extend(info(11, "size", 7, &[&[8, 1]]));
        graph.extend(info(12, "oversize", 1, &[&[8, 129, 128, 128, 2]]));
        let mut bytes = vec![
            8,
            8,
            0x3a,
            (graph.len() & 127) as u8 | 128,
            (graph.len() >> 7) as u8,
        ];
        bytes.extend(graph);
        bytes.extend(msg(8, &[16, 13]));
        let inference = crate::Inference::new(crate::InferenceConfig {
            library: Some(library.into()),
            ..Default::default()
        });
        let runtime = inference.runtime().unwrap();
        let mut session = Session::builder(&runtime.env)
            .unwrap()
            .commit_from_memory(&bytes)
            .unwrap();
        let make = |shape, data| Tensor { shape, data };
        let pixels = make(vec![2, 3], TensorData::U8(vec![0, 16, 64, 127, 128, 255]));
        let audio = make(
            vec![2, 3],
            TensorData::F16(vec![0, 0x8000, 0x3c00, 0x3555, 0x7c00, 0x7e00]),
        );
        let mask = make(vec![2], TensorData::Bool(vec![true, false]));
        let inputs = || {
            vec![
                ("pixels".into(), pixels.clone()),
                ("samples".into(), audio.clone()),
                ("masked".into(), mask.clone()),
                ("size".into(), make(vec![1], TensorData::I64(vec![1]))),
            ]
        };
        let options = RunOptions::new().unwrap();
        let selected = || vec!["audio".into(), "image".into(), "mask".into()];
        assert_eq!(
            run_selected(&mut session, inputs(), selected(), &options).unwrap(),
            vec![
                ("audio".into(), audio.clone()),
                ("image".into(), pixels.clone()),
                ("mask".into(), mask.clone())
            ]
        );
        let mut malformed = inputs();
        malformed[0].1.shape = vec![3, 2];
        assert!(matches!(
            run_selected(&mut session, malformed, selected(), &options),
            Err(InferenceError::InvalidTensors(_))
        ));
        assert!(matches!(
            run_selected(&mut session, inputs(), vec!["text".into()], &options),
            Err(InferenceError::InvalidTensors("unsupported output type"))
        ));
        assert!(matches!(
            run_selected(&mut session, inputs(), vec!["oversize".into()], &options),
            Err(InferenceError::OutputLimit)
        ));
        options.terminate().unwrap();
        assert!(matches!(
            run_selected(&mut session, inputs(), selected(), &options),
            Err(InferenceError::Run(_))
        ));
    }

    #[test]
    fn budget_counts_all_tensors_and_element_width() {
        let mut budget = Budget::default();
        let near_cap = MAX_BYTES / size_of::<i64>() - 1;
        assert!(budget.take(&[near_cap], size_of::<i64>()).is_some());
        assert!(budget.take(&[3], size_of::<f32>()).is_none());
        assert!(Budget::default().take(&[u32::MAX as usize; 3], 1).is_none());
    }
}
