// SPDX-License-Identifier: AGPL-3.0-only

use crate::InferenceError;

/// Scan the ONNX fields that can enclose TensorProto before letting ORT load
/// the graph. Skipping length-delimited weight data keeps this pass zero-copy.
pub(crate) fn check_embedded(bytes: &[u8]) -> Result<(), InferenceError> {
    scan(bytes, Message::Model, 0)
}

#[derive(Clone, Copy)]
enum Message {
    Model,
    Graph,
    Node,
    Attribute,
    SparseTensor,
    Tensor,
}

fn scan(mut bytes: &[u8], message: Message, depth: u8) -> Result<(), InferenceError> {
    use Message::*;
    let malformed = || InferenceError::Load("invalid approved ONNX graph".into());
    if depth > 64 {
        return Err(malformed());
    }
    let mut model_graph = false;
    let mut ir = None;
    while !bytes.is_empty() {
        let tag = varint(&mut bytes).ok_or_else(malformed)?;
        let field = tag >> 3;
        if !(1..=0x1fff_ffff).contains(&field) {
            return Err(malformed());
        }
        let wire = tag & 7;
        let mut number = None;
        let mut payload = None;
        match wire {
            0 => number = Some(varint(&mut bytes).ok_or_else(malformed)?),
            1 => {
                take(&mut bytes, 8).ok_or_else(malformed)?;
            }
            2 => {
                let len = varint(&mut bytes)
                    .and_then(|n| usize::try_from(n).ok())
                    .ok_or_else(malformed)?;
                payload = Some(take(&mut bytes, len).ok_or_else(malformed)?);
            }
            5 => {
                take(&mut bytes, 4).ok_or_else(malformed)?;
            }
            _ => return Err(malformed()),
        }
        let child = match (message, field) {
            (Model, 1) => {
                if ir.is_some() || !number.is_some_and(|n| (3..=12).contains(&n)) {
                    return Err(InferenceError::Load("unsupported ONNX IR version".into()));
                }
                ir = number;
                None
            }
            (Model, 7) => {
                if model_graph {
                    return Err(malformed());
                }
                model_graph = true;
                Some(Graph)
            }
            // Training graphs and local functions aren't part of the approved inference format.
            (Model, 20 | 25) => {
                return Err(InferenceError::Load(
                    "ONNX training graphs and local functions are not supported".into(),
                ));
            }
            (Graph, 1) => Some(Node),
            (Graph, 5) => Some(Tensor),
            (Graph, 15) => Some(SparseTensor),
            (Node, 5) => Some(Attribute),
            (Attribute, 5 | 10) => Some(Tensor),
            (Attribute, 6 | 11) => Some(Graph),
            (Attribute, 22 | 23) => Some(SparseTensor),
            (SparseTensor, 1 | 2) => Some(Tensor),
            (Tensor, 13) => return Err(external()),
            (Tensor, 14) if number != Some(0) => return Err(external()),
            _ => None,
        };
        if let Some(child) = child {
            scan(payload.ok_or_else(malformed)?, child, depth + 1)?;
        }
    }
    if matches!(message, Model) && (!model_graph || ir.is_none()) {
        return Err(malformed());
    }
    Ok(())
}

fn external() -> InferenceError {
    InferenceError::Load("approved ONNX graphs must not use external tensor data".into())
}

fn take<'a>(bytes: &mut &'a [u8], len: usize) -> Option<&'a [u8]> {
    let (prefix, rest) = bytes.split_at_checked(len)?;
    *bytes = rest;
    Some(prefix)
}

fn varint(bytes: &mut &[u8]) -> Option<u64> {
    let mut value = 0;
    for shift in (0..=63).step_by(7) {
        let (&byte, rest) = bytes.split_first()?;
        *bytes = rest;
        if shift == 63 && byte > 1 {
            return None;
        }
        value |= u64::from(byte & 0x7f) << shift;
        if byte < 0x80 {
            return Some(value);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(field: u8, body: &[u8]) -> Vec<u8> {
        assert!(field < 16 && body.len() < 128);
        [[(field << 3) | 2, body.len() as u8].as_slice(), body].concat()
    }

    #[test]
    fn external_data_is_denied_in_initializers_and_nested_attributes() {
        let test = |graph: &[u8]| check_embedded(&[&[8, 8], message(7, graph).as_slice()].concat());
        assert!(test(&message(5, &message(9, &[0x70, 0x01]))).is_ok());
        for tensor in [
            vec![0x70, 1],
            message(13, &message(2, b"/tmp/other.weights")),
        ] {
            let initializer = message(5, &tensor);
            let nested = message(1, &message(5, &message(6, &initializer)));
            let sparse = message(15, &message(1, &tensor));
            for graph in [initializer, nested, sparse] {
                assert!(
                    test(&graph)
                        .unwrap_err()
                        .to_string()
                        .contains("external tensor data")
                );
            }
        }
        assert!(check_embedded(&[8, 8, 0x3a, 0xff]).is_err());
    }
}
