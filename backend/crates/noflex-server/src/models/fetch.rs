// SPDX-License-Identifier: AGPL-3.0-only

//! Downloading one pinned file: into a `.part` beside it, resumed with a
//! range where the last attempt stopped, hashed as it streams, and renamed
//! into place only when the hash matches its pin.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use futures::StreamExt;
use reqwest::{StatusCode, header};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// Hosts models are pinned on, and the CDNs they redirect to.
const PINNED_HOSTS: &[&str] = &[
    "huggingface.co",
    "hf.co",
    "github.com",
    "githubusercontent.com",
];

/// Whether `host` is one of [`PINNED_HOSTS`] or under one.
pub fn pinned_host(host: &str) -> bool {
    PINNED_HOSTS
        .iter()
        .any(|pinned| host == *pinned || host.ends_with(&format!(".{pinned}")))
}

/// Why an attempt failed. Every kind is worth another attempt: a network
/// error resumes, a bad hash starts over.
#[derive(Debug, thiserror::Error)]
pub enum FetchError {
    #[error("{0}")]
    Http(#[from] reqwest::Error),
    #[error("the server answered {0}")]
    Status(StatusCode),
    #[error("the download's SHA-256 was {got}, not the pinned {want}")]
    Mismatch { got: String, want: String },
    #[error("{0}")]
    Io(#[from] std::io::Error),
}

/// The HTTP client for model downloads. It follows redirects only to
/// [`PINNED_HOSTS`] and, with a mirror, the mirror's host, and asks for
/// bytes as stored, so a range resumes the same bytes.
pub fn client(mirror_host: Option<String>) -> reqwest::Result<reqwest::Client> {
    reqwest::Client::builder()
        .user_agent("NoFlex")
        .no_gzip()
        .connect_timeout(Duration::from_secs(10))
        // A stalled transfer gives up; one that's moving takes as long as it needs.
        .read_timeout(Duration::from_secs(60))
        .redirect(reqwest::redirect::Policy::custom(move |attempt| {
            let allowed = attempt.previous().len() < 8
                && attempt.url().host_str().is_some_and(|host| {
                    (attempt.url().scheme() == "https" && pinned_host(host))
                        || mirror_host.as_deref() == Some(host)
                });
            if allowed {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .build()
}

/// The file beside `dest` an unfinished download of it waits in.
fn part_of(dest: &Path) -> PathBuf {
    let name = dest.file_name().unwrap_or_default().to_string_lossy();
    dest.with_file_name(format!(".{name}.part"))
}

/// The file beside `dest` recording the hash it was downloaded against.
pub fn stamp_of(dest: &Path) -> PathBuf {
    let name = dest.file_name().unwrap_or_default().to_string_lossy();
    dest.with_file_name(format!(".{name}.sha256"))
}

/// The SHA-256 of what `file` holds so far, read from the start.
async fn hash_so_far(file: &mut tokio::fs::File, hasher: &mut Sha256) -> std::io::Result<u64> {
    let mut buf = vec![0; 1 << 20];
    let mut read = 0;
    loop {
        let n = file.read(&mut buf).await?;
        if n == 0 {
            return Ok(read);
        }
        hasher.update(&buf[..n]);
        read += n as u64;
    }
}

/// One attempt at `url` into `dest`, carrying on from a `.part` an earlier
/// attempt left. `progress` hears the bytes in hand as they arrive. A
/// mismatched download is removed, so the next attempt starts over.
pub async fn fetch(
    client: &reqwest::Client,
    url: &str,
    sha256: &str,
    dest: &Path,
    progress: &(dyn Fn(u64) + Send + Sync),
) -> Result<(), FetchError> {
    let part = part_of(dest);
    if let Some(dir) = dest.parent() {
        tokio::fs::create_dir_all(dir).await?;
    }
    let mut file = tokio::fs::OpenOptions::new()
        .read(true)
        .append(true)
        .create(true)
        .open(&part)
        .await?;
    let mut hasher = Sha256::new();
    let mut have = hash_so_far(&mut file, &mut hasher).await?;
    progress(have);

    let mut request = client.get(url);
    if have > 0 {
        request = request.header(header::RANGE, format!("bytes={have}-"));
    }
    let response = request.send().await?;
    let resumed = match response.status() {
        StatusCode::PARTIAL_CONTENT if have > 0 => response
            .headers()
            .get(header::CONTENT_RANGE)
            .and_then(|range| range.to_str().ok())
            .is_some_and(|range| range.starts_with(&format!("bytes {have}-"))),
        StatusCode::OK => false,
        // The part is whole already, or longer than the file: its hash says which.
        StatusCode::RANGE_NOT_SATISFIABLE if have > 0 => {
            drop(file);
            return finish(hasher, sha256, &part, dest).await;
        }
        status => return Err(FetchError::Status(status)),
    };
    if !resumed {
        file.set_len(0).await?;
        hasher = Sha256::new();
        have = 0;
        progress(0);
    }
    let mut body = response.bytes_stream();
    while let Some(chunk) = body.next().await {
        let chunk = chunk?;
        file.write_all(&chunk).await?;
        hasher.update(&chunk);
        have += chunk.len() as u64;
        progress(have);
    }
    file.sync_all().await?;
    drop(file);
    finish(hasher, sha256, &part, dest).await
}

/// Put `part` in place as `dest` if it hashed to `want`; otherwise remove it.
async fn finish(hasher: Sha256, want: &str, part: &Path, dest: &Path) -> Result<(), FetchError> {
    let got = hex::encode(hasher.finalize());
    if got != want {
        tokio::fs::remove_file(part).await?;
        return Err(FetchError::Mismatch {
            got,
            want: want.to_string(),
        });
    }
    tokio::fs::rename(part, dest).await?;
    tokio::fs::write(stamp_of(dest), want).await?;
    Ok(())
}

/// The SHA-256 of `path`, in lowercase hex. Blocking: run it off the
/// runtime.
pub fn hash_file(path: &Path) -> std::io::Result<String> {
    use std::io::Read as _;
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0; 1 << 20];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            return Ok(hex::encode(hasher.finalize()));
        }
        hasher.update(&buf[..n]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redirects_stay_on_pinned_hosts() {
        assert!(pinned_host("huggingface.co"));
        assert!(pinned_host("cas-bridge.xethub.hf.co"));
        assert!(pinned_host("release-assets.githubusercontent.com"));
        assert!(!pinned_host("evilhf.co"));
        assert!(!pinned_host("huggingface.co.example.com"));
    }
}
