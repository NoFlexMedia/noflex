// SPDX-License-Identifier: AGPL-3.0-only

//! Sealed files lent to ffmpeg over HTTP on the loopback interface.
//!
//! A video is too large to hand over in memory, and ffmpeg has to seek in
//! it (phones write the index at the end). So a file is lent for as long as
//! a job needs it, at `http://127.0.0.1:{port}/{token}`: decrypted as read,
//! honouring byte ranges, and gone when the [`Lease`] drops. The listener
//! is the server's own, apart from the public one, and answers nothing
//! but a token that's lent now.

use std::{
    collections::HashMap,
    net::SocketAddr,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use axum::{
    Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use noflex_crypto::SecretKey;

use super::{ingest::Ingest, routes::serve_sealed};

#[derive(Clone)]
struct Lent {
    key: SecretKey,
    path: PathBuf,
    file_id: Vec<u8>,
    mime: &'static str,
}

type Lending = Arc<Mutex<HashMap<String, Lent>>>;

/// The loopback listener and what's lent on it.
pub struct Loopback {
    address: SocketAddr,
    lent: Lending,
}

impl std::fmt::Debug for Loopback {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Loopback")
            .field("address", &self.address)
            .finish_non_exhaustive()
    }
}

/// A file lent at [`url`](Self::url) until this drops.
pub struct Lease {
    url: String,
    token: String,
    lent: Lending,
}

impl std::fmt::Debug for Lease {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Lease").finish_non_exhaustive()
    }
}

impl Lease {
    pub fn url(&self) -> &str {
        &self.url
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.lent
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&self.token);
    }
}

impl Loopback {
    /// Listen on a port of the loopback interface the system picks.
    pub async fn start(ingest: Arc<Ingest>) -> std::io::Result<Self> {
        let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await?;
        let address = listener.local_addr()?;
        let lent = Lending::default();
        let app = Router::new()
            .route("/{token}", get(serve))
            .with_state((ingest, lent.clone()));
        tokio::spawn(async move {
            if let Err(error) = axum::serve(listener, app).await {
                tracing::error!(%error, "photos: the loopback listener stopped");
            }
        });
        Ok(Self { address, lent })
    }

    /// Lend the sealed file at `path`, named `file_id`, sealed under `key`.
    pub fn lend(
        &self,
        key: SecretKey,
        path: PathBuf,
        file_id: Vec<u8>,
        mime: &'static str,
    ) -> std::io::Result<Lease> {
        let mut secret = [0u8; 24];
        getrandom::fill(&mut secret).map_err(std::io::Error::other)?;
        let token = hex::encode(secret);
        self.lent.lock().unwrap_or_else(|p| p.into_inner()).insert(
            token.clone(),
            Lent {
                key,
                path,
                file_id,
                mime,
            },
        );
        Ok(Lease {
            url: format!("http://{}/{token}", self.address),
            token,
            lent: self.lent.clone(),
        })
    }
}

async fn serve(
    State((ingest, lent)): State<(Arc<Ingest>, Lending)>,
    Path(token): Path<String>,
    headers: HeaderMap,
) -> Response {
    let found = lent
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(&token)
        .cloned();
    let Some(file) = found else {
        return StatusCode::NOT_FOUND.into_response();
    };
    match ingest.open_sealed(&file.key, file.path, file.file_id).await {
        Ok(reader) => serve_sealed(reader, file.mime, "no-store", headers.get(header::RANGE)),
        Err(error) => {
            tracing::warn!(%error, "photos: opening a lent file failed");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}
