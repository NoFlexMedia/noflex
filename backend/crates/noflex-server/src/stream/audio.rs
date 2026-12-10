// SPDX-License-Identifier: AGPL-3.0-only
//
// Audio remuxed or encoded for playback, one whole file a track, kept in a
// cache of its own. A session's start makes the file at once, so a player
// preparing its next tracks finds them made; the route serves a file whole
// with ranges, or follows one ffmpeg is still writing.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};

use axum::{
    body::{Body, Bytes},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use noflex_core::MediaFileId;
use noflex_storage::domain::MediaFile;
use noflex_transcoder::{AudioContainer, AudioDeliveryPlan, TranscodeInput, probe::ProbeReport};
use sha2::Digest as _;
use tokio::{
    io::AsyncReadExt as _,
    sync::{Semaphore, watch},
};

use super::lock;
use crate::file_serve::{RootCapability, ServeOpts, serve_file};

/// Remuxes and encodes running at once, server-wide: half the processor's
/// threads, at least 8 and at most 32. Each is one ffmpeg thread
/// (`-threads 1`) for about a second a track, as audio encodes at 50 to 200
/// times realtime, and every player prepares the two tracks after the one
/// playing, so a few listeners starting at once want 8 or more. Half the
/// threads leaves the rest to video; below 16 threads the floor of 8 can
/// take more than half, but only for the second or so a burst lasts, which
/// video's buffered segments ride over. Past 32, more waiting is cheaper
/// than more at once.
fn concurrent_encodes() -> usize {
    let threads = std::thread::available_parallelism().map_or(8, std::num::NonZero::get);
    (threads / 2).clamp(8, 32)
}
/// How often a file being written is looked at for what's new. A reader
/// sees new bytes this much after ffmpeg writes them, at most.
const GROWTH_POLL: Duration = Duration::from_millis(25);
/// What a reader following a file reads at a time.
const CHUNK: usize = 64 * 1024;
/// How much of a failed ffmpeg's stderr is logged.
const STDERR_TAIL: usize = 2048;
/// How much past a range's start a file being written must hold before that
/// range is answered, unless the range asks for less: about a second and a
/// half of FLAC, many of a lossy encode, so a seek isn't answered a few
/// bytes at a time.
const PARTIAL_RUN: u64 = 256 * 1024;

/// How much of a file ffmpeg has written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Written {
    /// Still writing, this many bytes so far.
    Growing(u64),
    /// Whole, at this length, and moved to its final name.
    Done(u64),
    Failed,
}

/// A file the cache knows how to make.
struct Variant {
    /// ffmpeg's arguments, writing to the variant's `.part` file.
    args: Vec<String>,
    /// The write under way, until it's whole or fails.
    writing: Option<watch::Receiver<Written>>,
    /// Its last write failed, so a request won't start another.
    failed: bool,
}

/// Where [`AudioCache::find`] found a file.
enum Found {
    Whole(PathBuf),
    Growing {
        part: PathBuf,
        written: watch::Receiver<Written>,
    },
    Missing,
}

/// Files made for audio sessions, named by what made them, trimmed to a
/// byte budget least recently played first. A file's name holds its media
/// file's id, so the route can check the caller may play that.
pub struct AudioCache {
    dir: PathBuf,
    max_bytes: u64,
    ffmpeg: PathBuf,
    encodes: Arc<Semaphore>,
    /// Never held across an `.await`.
    variants: Mutex<HashMap<String, Variant>>,
}

impl AudioCache {
    /// A cache in `dir`, kept to `max_bytes`, making files with `ffmpeg`.
    /// Creates `dir`, and in the background removes files left half
    /// written by a server that stopped and trims what's over the budget.
    pub fn new(dir: PathBuf, max_bytes: u64, ffmpeg: PathBuf) -> Arc<Self> {
        if let Err(error) = std::fs::create_dir_all(&dir) {
            tracing::warn!(%error, dir = %dir.display(), "audio cache: folder not made");
        }
        let cache = Arc::new(Self {
            dir,
            max_bytes,
            ffmpeg,
            encodes: Arc::new(Semaphore::new(concurrent_encodes())),
            variants: Mutex::new(HashMap::new()),
        });
        let (dir, max_bytes) = (cache.dir.clone(), cache.max_bytes);
        tokio::task::spawn_blocking(move || {
            for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                if entry.path().extension().is_some_and(|ext| ext == "part") {
                    let _ = std::fs::remove_file(entry.path());
                }
            }
            trim(&dir, max_bytes);
        });
        cache
    }

    /// The name `plan`'s file for `media` has: its media file's id, then a
    /// hash of everything that shapes its bytes (the file's size and mtime,
    /// so a replaced file is made afresh), then its container's extension.
    pub fn name_for(media: &MediaFile, plan: &AudioDeliveryPlan) -> String {
        let recipe = format!(
            "{}|{}|{}|{:?}|{}|{:?}|{:?}|{}|{}|{:?}|{:?}",
            media.id,
            media.size_bytes,
            media.mtime.unix_timestamp_nanos(),
            plan.route,
            plan.stream,
            plan.container,
            plan.codec,
            plan.sample_rate,
            plan.channels,
            plan.bit_depth,
            plan.bitrate_bps,
        );
        let hash = sha2::Sha256::digest(recipe.as_bytes());
        let hex: String = hash[..8].iter().map(|b| format!("{b:02x}")).collect();
        format!("{}-{hex}.{}", media.id, plan.container.extension())
    }

    /// Make `plan`'s file of `media` unless it's made or being made, and
    /// name it. Returns at once: the remux or encode runs on its own task,
    /// whoever asked, so a prefetched track keeps being made after the
    /// request that asked for it ends.
    pub fn prepare(
        self: &Arc<Self>,
        media: &MediaFile,
        probe: &ProbeReport,
        plan: &AudioDeliveryPlan,
    ) -> String {
        self.prepare_from(media, probe, plan, 0)
    }

    /// [`prepare`](Self::prepare), the file starting `start_ms` into the
    /// track: an encode a player asked for from a time (OpenSubsonic's
    /// `timeOffset`), its own file beside the whole track's.
    pub fn prepare_from(
        self: &Arc<Self>,
        media: &MediaFile,
        probe: &ProbeReport,
        plan: &AudioDeliveryPlan,
        start_ms: u64,
    ) -> String {
        let mut name = Self::name_for(media, plan);
        if start_ms > 0 {
            let hash = sha2::Sha256::digest(format!("{name}|{start_ms}").as_bytes());
            let hex: String = hash[..8].iter().map(|b| format!("{b:02x}")).collect();
            name = format!("{}-{hex}.{}", media.id, plan.container.extension());
        }
        let input = TranscodeInput::File(PathBuf::from(&media.path));
        let mut args = plan.ffmpeg_args(&input, probe, &self.part_path(&name));
        if start_ms > 0
            && let Some(at) = args.iter().position(|arg| arg == "-i")
        {
            // Before the input, so ffmpeg seeks it rather than decoding up to it.
            args.splice(
                at..at,
                [
                    "-ss".to_string(),
                    format!("{:.3}", start_ms as f64 / 1000.0),
                ],
            );
        }
        let started = {
            let mut variants = lock(&self.variants);
            let variant = variants.entry(name.clone()).or_insert_with(|| Variant {
                args: Vec::new(),
                writing: None,
                failed: false,
            });
            variant.args = args;
            variant.failed = false;
            variant.writing.is_some() || self.start_unless_whole(&name, variant)
        };
        if !started {
            touch(&self.dir.join(&name));
        }
        name
    }

    /// Start writing `variant` unless its file is whole already, which
    /// returns `false` without starting anything. Called under the lock, so
    /// one name is never written twice at once.
    fn start_unless_whole(self: &Arc<Self>, name: &str, variant: &mut Variant) -> bool {
        if self.dir.join(name).is_file() {
            return false;
        }
        let (sender, receiver) = watch::channel(Written::Growing(0));
        variant.writing = Some(receiver);
        let cache = self.clone();
        let (name, args) = (name.to_string(), variant.args.clone());
        tokio::spawn(async move { cache.write(name, args, sender).await });
        true
    }

    fn part_path(&self, name: &str) -> PathBuf {
        self.dir.join(format!("{name}.part"))
    }

    /// Run ffmpeg for `name`, telling `progress` how far it's got, then move
    /// the file to its name and trim the cache.
    async fn write(
        self: Arc<Self>,
        name: String,
        args: Vec<String>,
        progress: watch::Sender<Written>,
    ) {
        let part = self.part_path(&name);
        let whole = self.dir.join(&name);
        let outcome = match self.encodes.clone().acquire_owned().await {
            Ok(_permit) => run_ffmpeg(&self.ffmpeg, &args, &part, &progress).await,
            Err(_) => Err("encode queue closed".to_string()),
        };
        let written = match outcome {
            Ok(()) => match tokio::fs::rename(&part, &whole).await {
                Ok(()) => tokio::fs::metadata(&whole)
                    .await
                    .map_or(Written::Failed, |meta| Written::Done(meta.len())),
                Err(error) => {
                    tracing::warn!(%error, file = %name, "audio cache: finished file not moved");
                    Written::Failed
                }
            },
            Err(error) => {
                tracing::warn!(%error, file = %name, "audio cache: ffmpeg failed");
                let _ = tokio::fs::remove_file(&part).await;
                Written::Failed
            }
        };
        progress.send_replace(written);
        if let Some(variant) = lock(&self.variants).get_mut(&name) {
            variant.writing = None;
            variant.failed = written == Written::Failed;
        }
        if matches!(written, Written::Done(_)) {
            let (dir, max_bytes) = (self.dir.clone(), self.max_bytes);
            let _ = tokio::task::spawn_blocking(move || trim(&dir, max_bytes)).await;
        }
    }

    /// Where `name` is: whole, being written, or nowhere. A known file that
    /// was evicted is made again.
    fn find(self: &Arc<Self>, name: &str) -> Found {
        let whole = self.dir.join(name);
        let mut variants = lock(&self.variants);
        if let Some(variant) = variants.get_mut(name) {
            if let Some(written) = &variant.writing {
                return match *written.borrow() {
                    Written::Done(_) => Found::Whole(whole),
                    Written::Failed => Found::Missing,
                    Written::Growing(_) => Found::Growing {
                        part: self.part_path(name),
                        written: written.clone(),
                    },
                };
            }
            if !variant.failed && self.start_unless_whole(name, variant) {
                return match &variant.writing {
                    Some(written) => Found::Growing {
                        part: self.part_path(name),
                        written: written.clone(),
                    },
                    None => Found::Missing,
                };
            }
        }
        if whole.is_file() {
            Found::Whole(whole)
        } else {
            Found::Missing
        }
    }

    /// Serve cached file `name` with `range`. A whole file is served as any
    /// other, with ranges. One still being written is followed as it grows
    /// for a request of all of it from the start (no range, or `bytes=0-`),
    /// so playback starts on its first bytes. A range starting further in
    /// (a seek, a resume) is answered as soon as the file holds it: what's
    /// written from its start, as `206` with `Content-Range: bytes a-b/*`,
    /// the length still unknown, and a player asks again from where that
    /// ends ([`partial`]). A suffix or multi-part range waits until it's
    /// whole, as does any range of an M4A, whose index moves to its front
    /// at the end.
    pub async fn serve(self: &Arc<Self>, name: &str, range: Option<&str>) -> Response {
        let Some(container) = container_of(name) else {
            return StatusCode::NOT_FOUND.into_response();
        };
        let opts = ServeOpts {
            content_type: Some(container.mime_type()),
            ..ServeOpts::default()
        };
        // A file can finish between the lookup and opening its `.part`.
        for _ in 0..2 {
            match self.find(name) {
                Found::Whole(path) => return self.serve_whole(&path, range, opts).await,
                Found::Missing => return StatusCode::NOT_FOUND.into_response(),
                Found::Growing { part, mut written } => {
                    let from_start = range.is_none_or(|range| range.trim() == "bytes=0-");
                    if !from_start
                        && container.streams_while_written()
                        && let Some((first, last)) = range.and_then(single_range)
                    {
                        // Enough of it to answer, or the end.
                        let want = last.map_or(first + PARTIAL_RUN, |last| {
                            (last + 1).min(first + PARTIAL_RUN)
                        });
                        let state = written
                            .wait_for(|w| !matches!(w, Written::Growing(at) if *at < want))
                            .await
                            .map(|w| *w);
                        let Ok(Written::Growing(at)) = state else {
                            // Whole (served as such next time round) or failed.
                            continue;
                        };
                        let end = last.map_or(at, |last| at.min(last + 1));
                        match tokio::fs::File::open(&part).await {
                            Ok(file) => return partial(file, first, end, container).await,
                            Err(_) => {
                                let _ = written
                                    .wait_for(|w| !matches!(w, Written::Growing(_)))
                                    .await;
                                continue;
                            }
                        }
                    }
                    if !(from_start && container.streams_while_written()) {
                        match written
                            .wait_for(|w| !matches!(w, Written::Growing(_)))
                            .await
                        {
                            Ok(_) => continue,
                            Err(_) => return StatusCode::NOT_FOUND.into_response(),
                        }
                    }
                    // The `.part` exists once ffmpeg, which may be queued
                    // behind other encodes, writes its first bytes.
                    let started = written
                        .wait_for(|w| *w != Written::Growing(0))
                        .await
                        .is_ok_and(|w| matches!(*w, Written::Growing(_)));
                    if !started {
                        continue;
                    }
                    match tokio::fs::File::open(&part).await {
                        Ok(file) => return follow(file, written, container),
                        // Moved to its name, which `written` says only
                        // once the move is done.
                        Err(_) => {
                            let _ = written
                                .wait_for(|w| !matches!(w, Written::Growing(_)))
                                .await;
                            continue;
                        }
                    }
                }
            }
        }
        StatusCode::NOT_FOUND.into_response()
    }

    async fn serve_whole(&self, path: &Path, range: Option<&str>, opts: ServeOpts) -> Response {
        let root = match RootCapability::new(&self.dir).await {
            Ok(root) => root,
            Err(error) => {
                tracing::error!(%error, "audio cache folder unavailable");
                return StatusCode::INTERNAL_SERVER_ERROR.into_response();
            }
        };
        match root.open(path).await {
            Ok(opened) => {
                touch(path);
                serve_file(opened, range, opts).await
            }
            Err(error) => {
                tracing::debug!(%error, "audio cache: file gone");
                StatusCode::NOT_FOUND.into_response()
            }
        }
    }
}

/// The container a cached file's name says it's in.
fn container_of(name: &str) -> Option<AudioContainer> {
    let extension = name.rsplit_once('.')?.1;
    [
        AudioContainer::Flac,
        AudioContainer::Ogg,
        AudioContainer::Mp3,
        AudioContainer::M4a,
        AudioContainer::Fmp4,
    ]
    .into_iter()
    .find(|container| container.extension() == extension)
}

/// Whether `name` could be a cached file of media file `media`: its id, a
/// dash, hex and an extension, nothing that could leave the folder.
pub fn names_media(name: &str, media: MediaFileId) -> bool {
    name.strip_prefix(&media.to_string())
        .and_then(|rest| rest.strip_prefix('-'))
        .and_then(|rest| rest.split_once('.'))
        .is_some_and(|(hash, extension)| {
            !hash.is_empty()
                && hash.bytes().all(|b| b.is_ascii_hexdigit())
                && extension.bytes().all(|b| b.is_ascii_alphanumeric())
        })
}

/// Run ffmpeg with `args`, telling `progress` how much of `part` it has
/// written until it exits. Its error is the tail of its stderr.
async fn run_ffmpeg(
    ffmpeg: &Path,
    args: &[String],
    part: &Path,
    progress: &watch::Sender<Written>,
) -> Result<(), String> {
    let mut child = tokio::process::Command::new(ffmpeg)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        // Dies with the task, which dies with the server.
        .kill_on_drop(true)
        .spawn()
        .map_err(|error| format!("spawn: {error}"))?;
    let mut stderr = child.stderr.take();
    let read_stderr = tokio::spawn(async move {
        let mut out = Vec::new();
        if let Some(stderr) = stderr.as_mut() {
            let _ = stderr.read_to_end(&mut out).await;
        }
        out
    });
    let mut tick = tokio::time::interval(GROWTH_POLL);
    let status = loop {
        tokio::select! {
            status = child.wait() => break status.map_err(|error| format!("wait: {error}"))?,
            _ = tick.tick() => {
                if let Ok(meta) = tokio::fs::metadata(part).await {
                    progress.send_if_modified(|written| {
                        let grown = matches!(written, Written::Growing(at) if *at < meta.len());
                        if grown {
                            *written = Written::Growing(meta.len());
                        }
                        grown
                    });
                }
            }
        }
    };
    if status.success() {
        return Ok(());
    }
    let stderr = read_stderr.await.unwrap_or_default();
    let tail = &stderr[stderr.len().saturating_sub(STDERR_TAIL)..];
    Err(format!(
        "{status}: {}",
        String::from_utf8_lossy(tail).trim()
    ))
}

/// A response following `file` as ffmpeg writes it, to its end. Its length
/// isn't known yet, so it has none.
fn follow(
    file: tokio::fs::File,
    written: watch::Receiver<Written>,
    container: AudioContainer,
) -> Response {
    let body = futures::stream::unfold(
        (file, written, 0_u64),
        |(mut file, mut written, sent)| async move {
            loop {
                let state = *written.borrow_and_update();
                let end = match state {
                    Written::Growing(at) | Written::Done(at) => at,
                    Written::Failed => {
                        let error = std::io::Error::other("audio encode failed");
                        return Some((Err(error), (file, written, sent)));
                    }
                };
                if sent < end {
                    let want = usize::try_from(end - sent).unwrap_or(CHUNK).min(CHUNK);
                    let mut chunk = vec![0; want];
                    return match file.read(&mut chunk).await {
                        Ok(0) => None,
                        Ok(read) => {
                            chunk.truncate(read);
                            let sent = sent + read as u64;
                            Some((Ok(Bytes::from(chunk)), (file, written, sent)))
                        }
                        Err(error) => Some((Err(error), (file, written, sent))),
                    };
                }
                if matches!(state, Written::Done(_)) {
                    return None;
                }
                if written.changed().await.is_err() {
                    return None;
                }
            }
        },
    );
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(container.mime_type()),
    );
    headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    (StatusCode::OK, headers, Body::from_stream(body)).into_response()
}

/// A single `bytes=first-` or `bytes=first-last` range, as
/// `(first, Some(last))` with `last` inclusive. `None` for a suffix range,
/// several ranges, or anything else, which only a whole file can answer.
fn single_range(range: &str) -> Option<(u64, Option<u64>)> {
    let spec = range.trim().strip_prefix("bytes=")?;
    if spec.contains(',') {
        return None;
    }
    let (first, last) = spec.split_once('-')?;
    let first: u64 = first.trim().parse().ok()?;
    let last = match last.trim() {
        "" => None,
        last => Some(last.parse::<u64>().ok().filter(|l| *l >= first)?),
    };
    Some((first, last))
}

/// Bytes `first..end` of a file still being written, which it already
/// holds: `206` with an unknown complete length (`bytes first-last/*`),
/// as RFC 9110 allows for a representation that's still growing. Browsers'
/// media loaders and ffmpeg's http reader ask again from `end` for more.
async fn partial(
    mut file: tokio::fs::File,
    first: u64,
    end: u64,
    container: AudioContainer,
) -> Response {
    use tokio::io::AsyncSeekExt as _;

    if end <= first || file.seek(std::io::SeekFrom::Start(first)).await.is_err() {
        return StatusCode::RANGE_NOT_SATISFIABLE.into_response();
    }
    let length = end - first;
    let body = tokio_util::io::ReaderStream::with_capacity(
        tokio::io::AsyncReadExt::take(file, length),
        CHUNK,
    );
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(container.mime_type()),
    );
    headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    headers.insert(header::CONTENT_LENGTH, HeaderValue::from(length));
    if let Ok(value) = HeaderValue::from_str(&format!("bytes {first}-{}/*", end - 1)) {
        headers.insert(header::CONTENT_RANGE, value);
    }
    (
        StatusCode::PARTIAL_CONTENT,
        headers,
        Body::from_stream(body),
    )
        .into_response()
}

/// Mark `path` just used, which is what eviction goes by.
fn touch(path: &Path) {
    let touched = std::fs::OpenOptions::new()
        .append(true)
        .open(path)
        .and_then(|file| file.set_modified(SystemTime::now()));
    if let Err(error) = touched {
        tracing::debug!(%error, path = %path.display(), "audio cache: not touched");
    }
}

/// Remove the least recently used whole files in `dir` until what's left
/// fits `max_bytes`. A file being read stays readable to whoever has it
/// open; files being written aren't counted.
fn trim(dir: &Path, max_bytes: u64) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(SystemTime, u64, PathBuf)> = entries
        .flatten()
        .filter(|entry| entry.path().extension().is_none_or(|ext| ext != "part"))
        .filter_map(|entry| {
            let meta = entry.metadata().ok().filter(std::fs::Metadata::is_file)?;
            Some((meta.modified().ok()?, meta.len(), entry.path()))
        })
        .collect();
    let mut total: u64 = files.iter().map(|(_, size, _)| size).sum();
    files.sort();
    for (_, size, path) in files {
        if total <= max_bytes {
            break;
        }
        match std::fs::remove_file(&path) {
            Ok(()) => total -= size,
            Err(error) => {
                tracing::debug!(%error, path = %path.display(), "audio cache: not evicted")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_belongs_to_its_media_file_alone() {
        let media = MediaFileId::new();
        assert!(names_media(&format!("{media}-0a1b2c3d4e5f6071.ogg"), media));
        assert!(!names_media(&format!("{media}-../../etc.ogg"), media));
        assert!(!names_media(&format!("{media}-.ogg"), media));
        assert!(!names_media(
            &format!("{}-0a1b.ogg", MediaFileId::new()),
            media
        ));
        assert!(!names_media(&format!("{media}-0a1b.og/g"), media));
    }

    #[tokio::test]
    async fn a_reader_follows_a_file_to_its_end_as_it_grows() {
        let dir =
            std::env::temp_dir().join(format!("noflex-audio-follow-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&dir).unwrap();
        let part = dir.join("a.ogg.part");
        std::fs::write(&part, b"first ").unwrap();
        let (progress, written) = watch::channel(Written::Growing(6));
        let response = follow(
            tokio::fs::File::open(&part).await.unwrap(),
            written,
            AudioContainer::Ogg,
        );
        assert!(response.headers().get(header::CONTENT_LENGTH).is_none());
        let writer = tokio::spawn({
            let part = part.clone();
            async move {
                for chunk in [&b"second "[..], b"third"] {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                    let mut file = std::fs::OpenOptions::new()
                        .append(true)
                        .open(&part)
                        .unwrap();
                    std::io::Write::write_all(&mut file, chunk).unwrap();
                    let len = file.metadata().unwrap().len();
                    progress.send_replace(Written::Growing(len));
                }
                let len = std::fs::metadata(&part).unwrap().len();
                progress.send_replace(Written::Done(len));
            }
        });
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        writer.await.unwrap();
        assert_eq!(&body[..], b"first second third");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn only_a_single_range_from_a_known_start_is_answered_while_written() {
        assert_eq!(single_range("bytes=100-"), Some((100, None)));
        assert_eq!(single_range("bytes=100-199"), Some((100, Some(199))));
        assert_eq!(single_range("bytes=-500"), None);
        assert_eq!(single_range("bytes=0-1,5-9"), None);
        assert_eq!(single_range("bytes=9-1"), None);
        assert_eq!(single_range("items=1-2"), None);
    }

    #[tokio::test]
    async fn a_seek_into_a_file_being_written_is_answered_once_it_s_there() {
        let dir = std::env::temp_dir().join(format!("noflex-audio-seek-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&dir).unwrap();
        // Not `new`, whose sweep of half-written files would take this one.
        let cache = Arc::new(AudioCache {
            dir: dir.clone(),
            max_bytes: u64::MAX,
            ffmpeg: PathBuf::from("ffmpeg"),
            encodes: Arc::new(Semaphore::new(1)),
            variants: Mutex::new(HashMap::new()),
        });
        let name = format!("{}-0a1b2c3d.ogg", MediaFileId::new());
        let part = cache.part_path(&name);
        std::fs::write(&part, vec![b'a'; 100]).unwrap();
        let (progress, written) = watch::channel(Written::Growing(100));
        lock(&cache.variants).insert(
            name.clone(),
            Variant {
                args: Vec::new(),
                writing: Some(written),
                failed: false,
            },
        );
        // Asked for from byte 150, which ffmpeg hasn't written yet.
        let seek = tokio::spawn({
            let (cache, name) = (cache.clone(), name.clone());
            async move { cache.serve(&name, Some("bytes=150-")).await }
        });
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&part)
            .unwrap();
        let mut grow = |by: usize| {
            std::io::Write::write_all(&mut file, &vec![b'b'; by]).unwrap();
            progress.send_replace(Written::Growing(file.metadata().unwrap().len()));
        };
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(!seek.is_finished(), "nothing to answer with yet");
        grow(200);
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(
            !seek.is_finished(),
            "a few bytes past it aren't worth a response"
        );
        let run = PARTIAL_RUN as usize;
        grow(run - 150);
        let response = tokio::time::timeout(Duration::from_secs(5), seek)
            .await
            .expect("answered before the file is whole")
            .unwrap();
        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(
            response.headers()[header::CONTENT_RANGE],
            format!("bytes 150-{}/*", 150 + run - 1).as_str(),
            "what's written, the length unknown"
        );
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        assert!(body.len() == run && body.iter().all(|b| *b == b'b'));

        // A bounded range already written is answered exactly.
        let response = cache.serve(&name, Some("bytes=90-109")).await;
        assert_eq!(response.headers()[header::CONTENT_RANGE], "bytes 90-109/*");
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(&body[..], [&[b'a'; 10][..], &[b'b'; 10]].concat());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn trimming_goes_least_recently_used_first() {
        let dir = std::env::temp_dir().join(format!("noflex-audio-trim-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&dir).unwrap();
        let old = dir.join("old.ogg");
        let new = dir.join("new.ogg");
        let part = dir.join("writing.ogg.part");
        for path in [&old, &new, &part] {
            std::fs::write(path, vec![0; 100]).unwrap();
        }
        let file = std::fs::OpenOptions::new().append(true).open(&old).unwrap();
        file.set_modified(SystemTime::now() - Duration::from_secs(60))
            .unwrap();
        trim(&dir, 150);
        assert!(!old.exists(), "the least recently used goes");
        assert!(new.exists());
        assert!(part.exists(), "a file being written isn't counted");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
