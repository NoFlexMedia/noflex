// SPDX-License-Identifier: AGPL-3.0-only

use noflex_storage::{error::StorageResult, requests::TitleMatch};
use turso::Value;

use crate::{convert::work_kind_to_text, error::backend_msg};

/// A bounded `wanted` CTE for indexed lookups. Slots and id ranks refer to the
/// original input even when one title spans multiple statements.
pub(super) fn batches<'a>(
    titles: &'a [TitleMatch],
    lead: &'a [Value],
) -> impl Iterator<Item = (String, Vec<Value>)> + 'a {
    let mut ids = titles.iter().enumerate().flat_map(|(slot, title)| {
        title
            .ids
            .iter()
            .enumerate()
            .map(move |(rank, id)| (slot, rank, title.kind, id))
    });
    std::iter::from_fn(move || {
        let mut params = lead.to_vec();
        let mut values = Vec::new();
        // Five bindings per id, with room for the viewer's parameters.
        for (slot, rank, kind, id) in ids.by_ref().take(192) {
            let n = params.len() + 1;
            values.push(format!(
                "(?{n},?{},?{},?{},?{})",
                n + 1,
                n + 2,
                n + 3,
                n + 4
            ));
            params.extend([
                Value::Integer(slot as i64),
                Value::Integer(rank as i64),
                Value::Text(work_kind_to_text(kind).into()),
                Value::Text(id.namespace.clone()),
                Value::Text(id.value.clone()),
            ]);
        }
        (!values.is_empty()).then(|| {
            (
                format!(
                    "WITH wanted(slot, id_rank, kind, namespace, value) AS (VALUES {})",
                    values.join(",")
                ),
                params,
            )
        })
    })
}

/// Decode a slot supplied by the input CTE.
pub(super) fn position(value: i64) -> StorageResult<usize> {
    usize::try_from(value).map_err(|e| backend_msg(e.to_string()))
}
