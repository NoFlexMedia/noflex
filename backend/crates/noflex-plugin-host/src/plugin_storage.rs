// SPDX-License-Identifier: AGPL-3.0-only

use std::sync::Arc;

use noflex_storage::{
    Storage,
    domain::{PluginKvApply, PluginKvEntry, PluginKvOp, PluginKvScope},
};
use time::{Duration, OffsetDateTime};
use wasmtime::component::{Access, Accessor, HasSelf, Linker};

use crate::{
    PluginCtx, PluginId,
    dispatch::{current_principal, has_capability},
};

mod bindings {
    wasmtime::component::bindgen!({
        path: "../noflex-plugin-wit/wit",
        world: "storage-host",
        imports: { default: trappable },
    });
}

use bindings::noflex::plugin::{
    host_storage::{self, Entry, Operation, Outcome, Page, Scope},
    types::PluginError,
};

const MAX_KEY_BYTES: usize = 256;
const MAX_VALUE_BYTES: usize = 64 * 1024;
const MAX_BATCH_BYTES: usize = 256 * 1024;
const MAX_BATCH_OPERATIONS: usize = 32;
const MAX_PAGE_LEN: u32 = 32;
const MAX_TTL_SECS: u32 = 365 * 24 * 60 * 60;

/// Link storage imports independently of a guest's exported hooks.
pub(crate) fn add_to_linker(linker: &mut Linker<PluginCtx>) -> wasmtime::Result<()> {
    host_storage::add_to_linker::<_, HasSelf<PluginCtx>>(linker, |ctx| ctx)
}

struct Namespace {
    store: Arc<dyn Storage>,
    plugin: PluginId,
    scope: PluginKvScope,
    activation: crate::activation::Activation,
}

fn live(activation: &crate::activation::Activation) -> Result<(), PluginError> {
    if activation.is_live() {
        Ok(())
    } else {
        Err(PluginError::CapabilityDenied("plugin load retired".into()))
    }
}

fn namespace(
    access: &mut Access<'_, PluginCtx, HasSelf<PluginCtx>>,
    scope: Scope,
) -> Result<Namespace, PluginError> {
    live(&access.get().activation)?;
    let capability = match scope {
        Scope::Plugin => "storage.plugin",
        Scope::CurrentUser => "storage.user",
    };
    if !has_capability(&access.get().declared_capabilities, capability) {
        return Err(PluginError::CapabilityDenied(format!(
            "host-storage requires `{capability}`"
        )));
    }
    let scope = match scope {
        Scope::Plugin => PluginKvScope::Plugin,
        Scope::CurrentUser => PluginKvScope::User(current_principal(access).ok_or_else(|| {
            PluginError::CapabilityDenied("user storage requires a user-bound call".into())
        })?),
    };
    let ctx = access.get();
    Ok(Namespace {
        store: ctx
            .storage
            .clone()
            .ok_or_else(|| PluginError::Unavailable("plugin storage not configured".into()))?,
        plugin: ctx.plugin_id.clone(),
        scope,
        activation: ctx.activation.clone(),
    })
}

fn valid_key(value: &str, allow_empty: bool) -> Result<(), PluginError> {
    if (!allow_empty && value.is_empty())
        || value.len() > MAX_KEY_BYTES
        || value.chars().any(char::is_control)
    {
        Err(PluginError::BadInput("invalid storage key".into()))
    } else {
        Ok(())
    }
}

fn operations(batch: Vec<Operation>) -> Result<Vec<PluginKvOp>, PluginError> {
    if batch.is_empty() || batch.len() > MAX_BATCH_OPERATIONS {
        return Err(PluginError::BadInput("invalid storage batch length".into()));
    }
    let mut total = 0;
    let now = OffsetDateTime::now_utc();
    batch
        .into_iter()
        .map(|op| {
            Ok(match op {
                Operation::Check(check) => {
                    valid_key(&check.key, false)?;
                    if check
                        .revision
                        .as_ref()
                        .is_some_and(|r| r.is_empty() || r.len() > 128)
                    {
                        return Err(PluginError::BadInput("invalid storage revision".into()));
                    }
                    PluginKvOp::Check {
                        key: check.key,
                        revision: check.revision,
                    }
                }
                Operation::Put(put) => {
                    valid_key(&put.key, false)?;
                    if put.value.len() > MAX_VALUE_BYTES {
                        return Err(PluginError::BadInput("storage value too large".into()));
                    }
                    total += put.value.len();
                    if total > MAX_BATCH_BYTES {
                        return Err(PluginError::BadInput("storage batch too large".into()));
                    }
                    let expires_at = match put.ttl_secs {
                        Some(1..=MAX_TTL_SECS) => put
                            .ttl_secs
                            .map(|secs| now + Duration::seconds(i64::from(secs))),
                        Some(_) => return Err(PluginError::BadInput("invalid storage TTL".into())),
                        None => None,
                    };
                    PluginKvOp::Put {
                        key: put.key,
                        value: put.value,
                        expires_at,
                    }
                }
                Operation::Delete(key) => {
                    valid_key(&key, false)?;
                    PluginKvOp::Delete { key }
                }
            })
        })
        .collect()
}

fn entry(value: PluginKvEntry) -> Entry {
    Entry {
        key: value.key,
        value: value.value,
        revision: value.revision,
        expires_unix_secs: value.expires_at.map(|time| time.unix_timestamp()),
    }
}

fn failure(plugin: &PluginId, error: noflex_storage::StorageError) -> PluginError {
    tracing::warn!(%plugin, %error, "plugin storage failed");
    PluginError::Unavailable("plugin storage failed".into())
}

impl host_storage::Host for PluginCtx {}

impl host_storage::HostWithStore<PluginCtx> for HasSelf<PluginCtx> {
    async fn get(
        accessor: &Accessor<PluginCtx, Self>,
        owner: Scope,
        key: String,
    ) -> wasmtime::Result<Result<Option<Entry>, PluginError>> {
        Ok(async {
            let ns = accessor.with(|mut access| namespace(&mut access, owner))?;
            valid_key(&key, false)?;
            let value = ns
                .store
                .plugin_kv_get(&ns.plugin.0, ns.scope, &key)
                .await
                .map_err(|e| failure(&ns.plugin, e))?;
            live(&ns.activation)?;
            tracing::info!(target: crate::audit::TARGET, plugin = %ns.plugin, event = "plugin_storage_get",
                found = value.is_some());
            Ok(value.map(entry))
        }
        .await)
    }

    async fn list_entries(
        accessor: &Accessor<PluginCtx, Self>,
        owner: Scope,
        prefix: String,
        cursor: Option<String>,
        limit: u32,
    ) -> wasmtime::Result<Result<Page, PluginError>> {
        Ok(async {
            let ns = accessor.with(|mut access| namespace(&mut access, owner))?;
            valid_key(&prefix, true)?;
            if let Some(after) = &cursor {
                valid_key(after, false)?;
                if !after.starts_with(&prefix) {
                    return Err(PluginError::BadInput(
                        "cursor does not belong to prefix".into(),
                    ));
                }
            }
            if !(1..=MAX_PAGE_LEN).contains(&limit) {
                return Err(PluginError::BadInput("invalid storage page size".into()));
            }
            let mut rows = ns
                .store
                .plugin_kv_list(
                    &ns.plugin.0,
                    ns.scope,
                    &prefix,
                    cursor.as_deref(),
                    limit + 1,
                )
                .await
                .map_err(|e| failure(&ns.plugin, e))?;
            live(&ns.activation)?;
            tracing::info!(target: crate::audit::TARGET, plugin = %ns.plugin, event = "plugin_storage_list",
                entries = rows.len());
            let next = if rows.len() > limit as usize {
                rows.pop();
                rows.last().map(|row| row.key.clone())
            } else {
                None
            };
            Ok(Page {
                entries: rows.into_iter().map(entry).collect(),
                next,
            })
        }
        .await)
    }

    async fn apply(
        accessor: &Accessor<PluginCtx, Self>,
        owner: Scope,
        batch: Vec<Operation>,
    ) -> wasmtime::Result<Result<Outcome, PluginError>> {
        Ok(async {
            let ns = accessor.with(|mut access| namespace(&mut access, owner))?;
            let ops = operations(batch)?;
            live(&ns.activation)?;
            let outcome = ns.store.plugin_kv_apply(&ns.plugin.0, ns.scope, &ops).await
                .map_err(|e| failure(&ns.plugin, e))?;
            tracing::info!(target: crate::audit::TARGET, plugin = %ns.plugin, event = "plugin_storage_apply",
                operations = ops.len(), ?outcome);
            Ok(match outcome {
                PluginKvApply::Applied => Outcome::Applied,
                PluginKvApply::Conflict => Outcome::Conflict,
                PluginKvApply::Quota => Outcome::QuotaExceeded,
            })
        }.await)
    }
}
