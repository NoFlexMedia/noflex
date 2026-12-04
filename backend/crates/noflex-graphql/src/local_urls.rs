// SPDX-License-Identifier: AGPL-3.0-only

//! Where clients on the server's own network reach it (`serverInfo.localUrls`):
//! what an administrator listed, else the configuration's `local_urls`, else
//! what the server derives from where it listens.

use std::sync::Arc;

use async_graphql::{Context, Object, SimpleObject};
use noflex_storage::Storage;

use crate::{ServerIdentity, access};

/// Why `url` can't be a local URL, which is a scheme, host and port alone;
/// `None` when it can.
pub fn local_url_error(url: &str) -> Option<String> {
    let parsed = match url::Url::parse(url) {
        Ok(parsed) => parsed,
        Err(error) => return Some(error.to_string()),
    };
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host().is_none() {
        return Some("expected an absolute HTTP(S) URL".into());
    }
    if !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.path() != "/"
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return Some("expected a scheme, host and port alone".into());
    }
    None
}

/// What clients are given, and where it comes from.
#[derive(SimpleObject, Debug, Clone)]
pub struct LocalUrlSettings {
    /// What signed-in clients are given now, best first.
    pub urls: Vec<String>,
    /// Whether an administrator listed them, rather than the configuration.
    pub overridden: bool,
    /// What clearing the list falls back to: the configuration's `local_urls`,
    /// else what the server makes of the address it listens on.
    pub default_urls: Vec<String>,
}

fn storage<'a>(ctx: &'a Context<'a>) -> async_graphql::Result<&'a Arc<dyn Storage>> {
    ctx.data::<Arc<dyn Storage>>()
        .map_err(|_| async_graphql::Error::new("storage not configured"))
}

fn gql_err(e: impl std::fmt::Display) -> async_graphql::Error {
    async_graphql::Error::new(e.to_string())
}

fn default_urls(ctx: &Context<'_>) -> Vec<String> {
    ctx.data_opt::<ServerIdentity>()
        .map(|identity| identity.local.local_urls())
        .unwrap_or_default()
}

/// The URLs clients are given: an administrator's list, else the defaults.
pub(crate) async fn effective(
    storage: &dyn Storage,
    ctx: &Context<'_>,
) -> async_graphql::Result<Vec<String>> {
    match storage.local_urls().await.map_err(gql_err)? {
        Some(urls) => Ok(urls),
        None => Ok(default_urls(ctx)),
    }
}

async fn settings(ctx: &Context<'_>) -> async_graphql::Result<LocalUrlSettings> {
    let chosen = storage(ctx)?.local_urls().await.map_err(gql_err)?;
    let default_urls = default_urls(ctx);
    Ok(LocalUrlSettings {
        overridden: chosen.is_some(),
        urls: chosen.unwrap_or_else(|| default_urls.clone()),
        default_urls,
    })
}

#[derive(Default)]
pub struct LocalUrlsQuery;

#[Object]
impl LocalUrlsQuery {
    /// Where clients on the server's own network are sent for media.
    /// Administrator only.
    async fn local_url_settings(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<LocalUrlSettings> {
        access::require_admin(ctx)?;
        settings(ctx).await
    }
}

#[derive(Default)]
pub struct LocalUrlsMutation;

#[Object]
impl LocalUrlsMutation {
    /// List where clients on the server's own network reach it, best first,
    /// each a scheme, host and port alone; a trailing slash is dropped. Null
    /// or an empty list leaves it to the server's configuration. Clients pick
    /// it up on their next connection check. Administrator only.
    async fn set_local_urls(
        &self,
        ctx: &Context<'_>,
        urls: Option<Vec<String>>,
    ) -> async_graphql::Result<LocalUrlSettings> {
        access::require_admin(ctx)?;
        let mut cleaned: Vec<String> = Vec::new();
        for url in urls.unwrap_or_default() {
            let url = url.trim();
            if url.is_empty() {
                continue;
            }
            if let Some(reason) = local_url_error(url) {
                return Err(async_graphql::Error::new(format!("{url}: {reason}")));
            }
            let url = url.trim_end_matches('/').to_string();
            if !cleaned.contains(&url) {
                cleaned.push(url);
            }
        }
        storage(ctx)?
            .set_local_urls((!cleaned.is_empty()).then_some(cleaned))
            .await
            .map_err(gql_err)?;
        settings(ctx).await
    }
}

#[cfg(test)]
mod tests {
    use super::local_url_error;

    #[test]
    fn local_urls_are_bare_origins() {
        assert_eq!(local_url_error("http://192.168.1.5:28793"), None);
        assert_eq!(local_url_error("https://nas.lan/"), None);
        for bad in [
            "nas.lan",
            "ftp://nas.lan",
            "http://nas.lan/noflex",
            "http://user@nas.lan",
            "http://nas.lan/?x=1",
            "http://nas.lan/#x",
        ] {
            assert!(local_url_error(bad).is_some(), "{bad}");
        }
    }
}
