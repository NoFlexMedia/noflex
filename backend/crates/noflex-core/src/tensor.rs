// SPDX-License-Identifier: AGPL-3.0-only
//
// The dense tensors models take and give, so what prepares a model's input
// and what runs the model need agree on nothing else.

/// A dense tensor, row-major.
#[derive(Debug, Clone, PartialEq)]
pub struct Tensor {
    pub shape: Vec<usize>,
    pub data: TensorData,
}

/// The element types vision graphs take and give.
#[derive(Debug, Clone, PartialEq)]
pub enum TensorData {
    F32(Vec<f32>),
    I64(Vec<i64>),
}

impl Tensor {
    /// A float tensor; `data` should hold the product of `shape`'s elements,
    /// which whatever runs it checks.
    pub fn f32(shape: impl Into<Vec<usize>>, data: Vec<f32>) -> Self {
        Self {
            shape: shape.into(),
            data: TensorData::F32(data),
        }
    }

    /// The values of a float tensor, or `None` for any other kind.
    pub fn as_f32(&self) -> Option<&[f32]> {
        match &self.data {
            TensorData::F32(values) => Some(values),
            TensorData::I64(_) => None,
        }
    }
}
