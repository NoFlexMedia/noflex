// SPDX-License-Identifier: AGPL-3.0-only

//! An analysis job's audio, decoded by one ffmpeg run from read to read.
//!
//! Analysis reads a job's track a few seconds at a time. A fresh ffmpeg for
//! each read starts, probes and seeks again: about 1,440 runs for a two-hour
//! film read in 5-second pieces. Instead a job keeps the run it last read
//! from, and a read starting exactly where the last one ended takes the next
//! bytes off that run's stdout. Any other read (another revision, track or
//! format, a seek, or a read after one that failed partway) kills the run and
//! starts one at the span.
//!
//! A run reads only the descriptor its first read opened and authorized, lent
//! on the loopback listener for as long as the run lives, like any decode
//! here; each later read is authorized again and must find the same revision.
//! A run holds one of [`MAX_SESSIONS`] permits for its life, and a decode slot
//! only while a read pulls from it: waiting on a full pipe, it costs memory
//! but no CPU, and blocks no other decode. It's killed once idle for [`IDLE`],
//! while memory is short, when its job finishes or is cancelled
//! ([`AudioSessions::release`]), or, least recently used first, to make room
//! for another job's.
//!
//! Reads don't answer to host pressure themselves: the analysis worker
//! admits each step through its background gate, which waits out pressure
//! up to the configured defer and then runs the step, as every sweep runs
//! the item it was admitted for. Refusing here too would starve analysis on
//! a host that's never quiet.

use std::{
    collections::HashMap,
    process::Stdio,
    sync::{Arc, Mutex, Weak},
    time::Duration,
};

use noflex_core::MediaFileId;
use noflex_plugin_host::{
    PressureHandle, PressureLevel,
    analysis::AudioSpan,
    media::{AudioFormat, MediaError, MediaRevision},
};
use noflex_storage::{domain::MediaFile, plugin_analysis::AnalysisJobId};
use tokio::{
    io::AsyncReadExt as _,
    process::{Child, ChildStdout},
    sync::{OwnedSemaphorePermit, Semaphore},
    time::Instant,
};
use tokio_util::sync::CancellationToken;

use super::{
    Descriptor,
    decode::{Decoder, mono_track, muxer, pcm_args, seek},
};
use crate::photos::Lease;

/// The analysis worker steps one job at a time, but round-robins between
/// the jobs queued, so a few live runs let each carry on its own.
const MAX_SESSIONS: usize = 4;
const IDLE: Duration = Duration::from_secs(30);
/// Ten seconds of a remux's audio can mean reading 100 MB of interleaved
/// video through the listener.
const READ_TIMEOUT: Duration = Duration::from_secs(20);
/// How long a new run waits for an evicted one's permit, which its listener
/// connection holds until it notices the run is gone.
const PERMIT_WAIT: Duration = Duration::from_secs(2);
/// ffmpeg exits as soon as its output ends.
const EXIT_WAIT: Duration = Duration::from_secs(2);

/// What a run decodes. A read carries a run on only if all of it matches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stream {
    file: MediaFileId,
    revision: MediaRevision,
    track: u32,
    format: AudioFormat,
    /// The track is mono, as its scan says.
    mono: bool,
}

struct Session {
    stream: Stream,
    /// Where the next bytes on stdout start, or `None` once a read stopped
    /// partway and left the position unknown.
    next_ms: Option<u64>,
    /// stdout ended: the track has nothing past `next_ms`.
    ended: bool,
    last_used: Instant,
    stdout: ChildStdout,
    /// Killed on drop.
    child: Child,
    _lease: Lease,
}

type Shared = Arc<tokio::sync::Mutex<Session>>;
type Live = Mutex<HashMap<AnalysisJobId, Shared>>;

/// Each analysis job's running audio decode.
pub(super) struct AudioSessions {
    live: Arc<Live>,
    permits: Arc<Semaphore>,
    /// Runs started, so tests can tell a carried-on read from a new run.
    #[cfg(test)]
    pub(super) started: std::sync::atomic::AtomicUsize,
}

impl AudioSessions {
    pub(super) fn new() -> Self {
        Self {
            live: Arc::default(),
            permits: Arc::new(Semaphore::new(MAX_SESSIONS)),
            #[cfg(test)]
            started: Default::default(),
        }
    }

    /// Read `span` of `job`'s audio from `opened`, which the caller has just
    /// authorized, carrying on the job's run where it can. Fewer bytes than
    /// the span holds mean the track ended. `pressure` only says when to
    /// let an idle run go.
    // Each is a distinct part of one authorized read.
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn read(
        &self,
        decoder: &Decoder,
        job: AnalysisJobId,
        media: &MediaFile,
        opened: &Descriptor,
        span: AudioSpan,
        pressure: &PressureHandle,
        cancel: &CancellationToken,
    ) -> Result<Vec<u8>, MediaError> {
        let format = span.format.check()?;
        if span.end_ms <= span.start_ms {
            return Err(MediaError::BadInput);
        }
        if cancel.is_cancelled() {
            self.release(job);
            return Err(MediaError::Unavailable);
        }
        let _slot = decoder.slot()?;
        let stream = Stream {
            file: opened.id,
            revision: opened.revision,
            track: span.track,
            format,
            mono: mono_track(media, span.track),
        };
        let current = self.lock().get(&job).cloned();
        let mut session = match current {
            // A job reads one span at a time; a second read at once is refused.
            Some(shared) => Some(
                shared
                    .try_lock_owned()
                    .map_err(|_| MediaError::Unavailable)?,
            ),
            None => None,
        };
        let carries_on = session
            .as_ref()
            .is_some_and(|run| run.stream == stream && run.next_ms == Some(span.start_ms));
        if !carries_on {
            drop(session.take());
            self.release(job);
            let sniffed = Decoder::sniff(media, opened).await?;
            if sniffed.still.is_some() {
                return Err(MediaError::Unavailable);
            }
            if sniffed.duration_ms.is_some_and(|end| span.start_ms >= end) {
                return Ok(Vec::new());
            }
            let permit = self.permit().await?;
            let run = self
                .start(
                    decoder,
                    sniffed.container,
                    opened,
                    stream,
                    span.start_ms,
                    permit,
                )
                .await?;
            let shared = Arc::new(tokio::sync::Mutex::new(run));
            session = Some(shared.clone().lock_owned().await);
            self.lock().insert(job, shared.clone());
            self.watch(job, &shared, pressure.clone());
        }
        let Some(mut run) = session else {
            return Err(MediaError::Unavailable);
        };
        let want = span.byte_len();
        run.next_ms = None;
        run.last_used = Instant::now();
        let bytes = if run.ended {
            Vec::new()
        } else {
            let read = tokio::select! {
                biased;
                () = cancel.cancelled() => None,
                read = tokio::time::timeout(READ_TIMEOUT, fill(&mut run, want)) => read.ok(),
            };
            match read {
                Some(Ok(bytes)) => bytes,
                _ => {
                    drop(run);
                    self.release(job);
                    return Err(MediaError::Unavailable);
                }
            }
        };
        run.next_ms = Some(span.end_ms);
        run.last_used = Instant::now();
        Ok(bytes)
    }

    /// Kill `job`'s run, if it has one. A read still holding it finishes first.
    pub(super) fn release(&self, job: AnalysisJobId) {
        let removed = self.lock().remove(&job);
        drop(removed);
    }

    /// Whether `job` has a run.
    #[cfg(test)]
    pub(super) fn holds(&self, job: AnalysisJobId) -> bool {
        self.lock().contains_key(&job)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<AnalysisJobId, Shared>> {
        self.live.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// A permit for a new run, killing the least recently used idle run when
    /// every permit is taken.
    async fn permit(&self) -> Result<OwnedSemaphorePermit, MediaError> {
        if let Ok(permit) = self.permits.clone().try_acquire_owned() {
            return Ok(permit);
        }
        let evicted = {
            let mut live = self.lock();
            let idlest = live
                .iter()
                .filter_map(|(job, run)| Some((*job, run.try_lock().ok()?.last_used)))
                .min_by_key(|(_, used)| *used)
                .map(|(job, _)| job);
            idlest.and_then(|job| live.remove(&job))
        };
        drop(evicted);
        tokio::time::timeout(PERMIT_WAIT, self.permits.clone().acquire_owned())
            .await
            .ok()
            .and_then(Result::ok)
            .ok_or(MediaError::Unavailable)
    }

    /// Start ffmpeg decoding `stream` from `start_ms` to the track's end. It
    /// blocks on its pipe between reads.
    async fn start(
        &self,
        decoder: &Decoder,
        container: noflex_plugin_host::media::Container,
        opened: &Descriptor,
        stream: Stream,
        start_ms: u64,
        permit: OwnedSemaphorePermit,
    ) -> Result<Session, MediaError> {
        let mut command = decoder.command(container);
        seek(&mut command, start_ms);
        let lease = decoder.lend(&mut command, opened, permit).await?;
        pcm_args(&mut command, stream.track, stream.format, stream.mono);
        command.args(["-f", muxer(stream.format), "pipe:1"]);
        let mut child = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|_| MediaError::Unavailable)?;
        let stdout = child.stdout.take().ok_or(MediaError::Unavailable)?;
        #[cfg(test)]
        self.started
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(Session {
            stream,
            next_ms: Some(start_ms),
            ended: false,
            last_used: Instant::now(),
            stdout,
            child,
            _lease: lease,
        })
    }

    /// Kill `shared` once it sits idle for [`IDLE`], or as soon as memory is
    /// short, unless it was released or replaced first. A read under way
    /// finishes first.
    fn watch(&self, job: AnalysisJobId, shared: &Shared, pressure: PressureHandle) {
        let live = Arc::downgrade(&self.live);
        let session = Arc::downgrade(shared);
        tokio::spawn(async move {
            let mut pressure = pressure.subscribe();
            loop {
                // Hold the run only to look at it, so dropping it elsewhere kills it.
                let idle_at = match session.upgrade() {
                    Some(run) => run
                        .try_lock()
                        .map_or_else(|_| Instant::now() + IDLE, |run| run.last_used + IDLE),
                    None => return,
                };
                let pressured = tokio::select! {
                    () = tokio::time::sleep_until(idle_at) => false,
                    true = async {
                        pressure.wait_for(|p| p.memory != PressureLevel::Normal).await.is_ok()
                    } => true,
                };
                let Some(run) = session.upgrade() else {
                    return;
                };
                let idle = run
                    .try_lock()
                    .is_ok_and(|run| run.last_used + IDLE <= Instant::now());
                if pressured || idle {
                    forget(&live, job, &run);
                    return;
                }
            }
        });
    }
}

/// Drop `run` from the live set if it's still `job`'s.
fn forget(live: &Weak<Live>, job: AnalysisJobId, run: &Shared) {
    let Some(live) = live.upgrade() else {
        return;
    };
    let mut live = live.lock().unwrap_or_else(|p| p.into_inner());
    if live
        .get(&job)
        .is_some_and(|current| Arc::ptr_eq(current, run))
    {
        live.remove(&job);
    }
}

/// Read `want` bytes off the run, or what's left of the track. A short read
/// is the track's end only if ffmpeg then exits cleanly.
async fn fill(run: &mut Session, want: usize) -> std::io::Result<Vec<u8>> {
    let mut bytes = vec![0; want];
    let mut got = 0;
    while got < want {
        match run.stdout.read(&mut bytes[got..]).await? {
            0 => break,
            n => got += n,
        }
    }
    if got < want {
        let status = tokio::time::timeout(EXIT_WAIT, run.child.wait())
            .await
            .map_err(|_| std::io::Error::from(std::io::ErrorKind::TimedOut))??;
        if !status.success() {
            return Err(std::io::Error::other("ffmpeg failed"));
        }
        run.ended = true;
        // ffmpeg writes whole frames; anything else is a torn write.
        got -= got % run.stream.format.frame_bytes();
    }
    bytes.truncate(got);
    Ok(bytes)
}
