// SPDX-License-Identifier: AGPL-3.0-only

//! Sealed files lent to ffmpeg over HTTP on the loopback interface.
//!
//! A video is too large to hand over in memory, and ffmpeg has to seek in
//! it (phones write the index at the end), as it does in a HEIF still, which
//! a pipe can't give it. So a file is lent for as long as
//! a job needs it, at `http://127.0.0.1:{port}/{lease}`: decrypted as read,
//! honouring byte ranges, and gone when the [`Lease`] drops. The listener
//! is the server's own, apart from the public one, and answers nothing
//! but a lease that's lent now, with its secret.
//!
//! The secret never goes in ffmpeg's arguments, which any local user can
//! read. ffmpeg is told to reach the listener as an HTTP proxy, in its
//! environment, which only the server's own user can read
//! ([`Lease::hand_to`]), and sends the secret as the proxy's credentials.

use std::{
    collections::HashMap,
    net::SocketAddr,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use axum::{
    Router,
    extract::{Path, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use base64::Engine as _;

use super::{
    files::FileKey,
    ingest::Ingest,
    routes::{Keep, serve_plaintext, serve_sealed},
};

#[derive(Clone)]
struct Lent {
    /// What ffmpeg must send as `Proxy-Authorization` to read it.
    credentials: String,
    file: Lendable,
    mime: &'static str,
    /// Whether it may still be read, asked before every read: a Locked
    /// Folder's file stops the moment its folder locks.
    still: Option<Still>,
}

/// Whether a lent file may still be read.
pub type Still = Arc<dyn Fn() -> bool + Send + Sync>;

#[derive(Clone)]
enum Lendable {
    /// A file of a library, sealed or not.
    File {
        key: FileKey,
        path: PathBuf,
        file_id: Vec<u8>,
    },
    /// Plaintext made in memory, such as a gain map cut out of a photo.
    Memory(Arc<[u8]>),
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

/// A file lent at [`url`](Self::url) until this drops, to a process it's
/// [handed to](Self::hand_to).
pub struct Lease {
    url: String,
    /// `http_proxy` for ffmpeg, the secret in its credentials.
    proxy: String,
    id: String,
    lent: Lending,
}

impl std::fmt::Debug for Lease {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Lease").finish_non_exhaustive()
    }
}

impl Lease {
    /// Where the file is; nothing secret, as it goes in ffmpeg's arguments.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Let `command`, an ffmpeg or ffprobe reading [`url`](Self::url),
    /// read it: the listener is its HTTP proxy, with the lease's secret as
    /// the proxy's credentials, in an environment only this user can read.
    pub fn hand_to(&self, command: &mut tokio::process::Command) {
        self.transcode_input().apply_env(command);
    }

    /// The lent video as the transcoder's input, read as [`hand_to`]
    /// (Self::hand_to) and [`video_input`](super::encode::video_input) say.
    pub fn transcode_input(&self) -> noflex_transcoder::TranscodeInput {
        noflex_transcoder::TranscodeInput::Lent {
            url: self.url.clone(),
            proxy: noflex_transcoder::LendingProxy(self.proxy.clone()),
            formats: super::encode::VIDEO_DEMUXERS,
        }
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.lent
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&self.id);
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

    /// Lend the file at `path`, named `file_id`, opened with `key`.
    pub fn lend(
        &self,
        key: FileKey,
        path: PathBuf,
        file_id: Vec<u8>,
        mime: &'static str,
    ) -> std::io::Result<Lease> {
        self.lend_file(Lendable::File { key, path, file_id }, mime, None)
    }

    /// [`lend`](Self::lend) for only as long as `still` says it may be
    /// read.
    pub fn lend_while(
        &self,
        key: FileKey,
        path: PathBuf,
        file_id: Vec<u8>,
        mime: &'static str,
        still: Still,
    ) -> std::io::Result<Lease> {
        self.lend_file(Lendable::File { key, path, file_id }, mime, Some(still))
    }

    /// Lend `bytes`, which are in memory already, for as long as the lease
    /// lives.
    pub fn lend_bytes(&self, bytes: Arc<[u8]>, mime: &'static str) -> std::io::Result<Lease> {
        self.lend_file(Lendable::Memory(bytes), mime, None)
    }

    fn lend_file(
        &self,
        file: Lendable,
        mime: &'static str,
        still: Option<Still>,
    ) -> std::io::Result<Lease> {
        let mut random = [0u8; 40];
        getrandom::fill(&mut random).map_err(std::io::Error::other)?;
        let (id, secret) = (hex::encode(&random[..16]), hex::encode(&random[16..]));
        self.lent.lock().unwrap_or_else(|p| p.into_inner()).insert(
            id.clone(),
            Lent {
                credentials: basic_credentials(&secret),
                file,
                mime,
                still,
            },
        );
        Ok(Lease {
            url: format!("http://{}/{id}", self.address),
            proxy: format!("http://{LEASE_USER}:{secret}@{}", self.address),
            id,
            lent: self.lent.clone(),
        })
    }
}

/// The user name in a lease's proxy credentials; the password is its
/// secret.
const LEASE_USER: &str = "lease";

/// `Proxy-Authorization`'s value for a lease whose secret is `secret`.
fn basic_credentials(secret: &str) -> String {
    format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!("{LEASE_USER}:{secret}"))
    )
}

/// Whether `headers` carry `credentials` as the proxy's, compared in time
/// that doesn't say how much of them matched.
fn authorized(headers: &HeaderMap, credentials: &str) -> bool {
    let Some(sent) = headers.get(header::PROXY_AUTHORIZATION) else {
        return false;
    };
    let (sent, expected) = (sent.as_bytes(), credentials.as_bytes());
    sent.len() == expected.len()
        && sent
            .iter()
            .zip(expected)
            .fold(0u8, |differ, (a, b)| differ | (a ^ b))
            == 0
}

async fn serve(
    State((ingest, lent)): State<(Arc<Ingest>, Lending)>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let found = lent
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(&id)
        .cloned();
    // A lease that isn't lent asks for credentials too, so the answer says
    // nothing of which are.
    let Some(file) = found.filter(|file| {
        authorized(&headers, &file.credentials) && file.still.as_ref().is_none_or(|still| still())
    }) else {
        return (
            StatusCode::PROXY_AUTHENTICATION_REQUIRED,
            [(
                header::PROXY_AUTHENTICATE,
                HeaderValue::from_static("Basic realm=\"noflex\""),
            )],
        )
            .into_response();
    };
    match file.file {
        Lendable::File { key, path, file_id } => match ingest.open_at(&key, path, file_id).await {
            Ok(reader) => serve_sealed(reader, file.mime, Keep::Never, &headers),
            Err(error) => {
                tracing::warn!(%error, "photos: opening a lent file failed");
                StatusCode::INTERNAL_SERVER_ERROR.into_response()
            }
        },
        Lendable::Memory(bytes) => {
            let size = bytes.len() as u64;
            serve_plaintext(
                std::io::Cursor::new(bytes),
                size,
                file.mime,
                Keep::Never,
                &headers,
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_lease_s_own_credentials_read_it() {
        let credentials = basic_credentials("0123abcd");
        let sent = |value: &str| {
            let mut headers = HeaderMap::new();
            headers.insert(
                header::PROXY_AUTHORIZATION,
                HeaderValue::from_str(value).expect("header"),
            );
            headers
        };
        assert!(authorized(&sent(&credentials), &credentials));
        assert!(!authorized(
            &sent(&basic_credentials("0123abce")),
            &credentials
        ));
        assert!(!authorized(&sent("Basic"), &credentials));
        assert!(!authorized(&HeaderMap::new(), &credentials));
    }
}
