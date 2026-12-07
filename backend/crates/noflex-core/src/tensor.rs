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

/// Scalar types supported by native dense tensors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TensorScalar {
    F32,
    I64,
    U8,
    I8,
    U16,
    I16,
    U32,
    I32,
    U64,
    F16,
    F64,
    Bool,
}

/// Native typed values; no decoding or normalization is implied.
#[derive(Debug, Clone, PartialEq)]
pub enum TensorData {
    F32(Vec<f32>),
    I64(Vec<i64>),
    U8(Vec<u8>),
    I8(Vec<i8>),
    U16(Vec<u16>),
    I16(Vec<i16>),
    U32(Vec<u32>),
    I32(Vec<i32>),
    U64(Vec<u64>),
    /// IEEE 754 binary16 bit patterns, not unsigned integer values.
    F16(Vec<u16>),
    F64(Vec<f64>),
    Bool(Vec<bool>),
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
            _ => None,
        }
    }
}
