// SPDX-License-Identifier: AGPL-3.0-only

use std::{path::PathBuf, sync::Arc, time::Duration};

use noflex_plugin_host::{
    PressureHandle, PressureLevel,
    analysis::AudioSpan,
    media::{
        AudioFormat, ChannelLayout, Container, ImageRequest, MediaError, PixelFormat, SampleFormat,
        Transform,
    },
};
use noflex_storage::{domain::MediaFile, plugin_analysis::AnalysisJobId};
use serde::Deserialize as _;
use tokio::{
    process::Command,
    sync::{OnceCell, OwnedSemaphorePermit, Semaphore},
};
use tokio_util::sync::CancellationToken;

use super::{Descriptor, image_container, scanner_info, sessions::AudioSessions};
use crate::{
    photos::{Lease, Loopback},
    subprocess::{background_command, bounded_stdout},
};

const DECODE_JOBS: usize = 2;
const DECODE_TIMEOUT: Duration = Duration::from_secs(8);
const MAX_STILL_BYTES: u64 = 32 * 1024 * 1024;

/// Shares the isolated listener and decode budget across all media callers.
pub(super) struct Decoder {
    ffmpeg: PathBuf,
    loopback: OnceCell<Loopback>,
    /// Held by every running decode, a one-shot run's for its life and a
    /// job's audio session's only while a read pulls from it.
    slots: Arc<Semaphore>,
    pub(super) sessions: AudioSessions,
}

/// What a source's bytes and its scan say it is.
pub(super) struct Sniffed {
    /// The picture format, for a standalone still.
    pub(super) still: Option<Container>,
    pub(super) container: Container,
    pub(super) duration_ms: Option<u64>,
}

impl Decoder {
    /// Use the server's configured FFmpeg; the listener starts on first decode.
    pub(super) fn new(ffmpeg: PathBuf) -> Self {
        Self {
            ffmpeg,
            loopback: OnceCell::new(),
            slots: Arc::new(Semaphore::new(DECODE_JOBS)),
            sessions: AudioSessions::new(),
        }
    }

    /// Decode from the authorized descriptor, without opening any source path.
    ///
    /// With `pressure`, the decode is refused while the host is under
    /// pressure and stopped if it comes under it. Analysis passes `None`:
    /// its worker admits each step through its background gate, which runs
    /// the step anyway once it has waited the configured defer, and a decode
    /// refused here would undo that and starve analysis on a busy host.
    pub(super) async fn run(
        &self,
        media: &MediaFile,
        opened: &Descriptor,
        request: Transform,
        limit: usize,
        pressure: Option<&PressureHandle>,
        cancel: &CancellationToken,
    ) -> Result<Vec<u8>, MediaError> {
        let mut pressure = pressure.map(PressureHandle::subscribe);
        if cancel.is_cancelled()
            || pressure
                .as_mut()
                .is_some_and(|p| p.borrow_and_update().overall != PressureLevel::Normal)
        {
            return Err(MediaError::Unavailable);
        }
        let slot = self.slot()?;
        let sniffed = Self::sniff(media, opened).await?;
        let mut command = self.command(sniffed.container);
        match request {
            Transform::Video { timestamp_ms, .. }
            | Transform::Audio {
                start_ms: timestamp_ms,
                ..
            } => {
                if sniffed.still.is_some() {
                    return Err(MediaError::Unavailable);
                }
                if sniffed.duration_ms.is_some_and(|end| timestamp_ms >= end) {
                    return match request {
                        Transform::Audio { .. } => Ok(Vec::new()),
                        _ => Err(MediaError::Unavailable),
                    };
                }
                seek(&mut command, timestamp_ms);
            }
            Transform::Image(_) => {
                if sniffed.still.is_some() && opened.size > MAX_STILL_BYTES {
                    return Err(MediaError::BadInput);
                }
                command.arg("-noautorotate");
            }
        }
        let _lease = self.lend(&mut command, opened, slot).await?;
        let alignment = match request {
            Transform::Video { track, image, .. } => {
                frame_args(&mut command, &format!("0:V:{track}"), image);
                None
            }
            Transform::Image(image) => {
                let map = if sniffed.still.is_some() {
                    "0:v:0"
                } else {
                    "0:v:disp:attached_pic:0"
                };
                frame_args(&mut command, map, image);
                None
            }
            Transform::Audio {
                duration_ms,
                track,
                format,
                ..
            } => {
                pcm_args(&mut command, track, format, mono_track(media, track));
                command.args(["-t", &seconds(u64::from(duration_ms))]);
                command.args(["-f", muxer(format), "pipe:1"]);
                Some(format.frame_bytes())
            }
        };
        let cancel = cancel.child_token();
        let capture = bounded_stdout(&mut command, limit, DECODE_TIMEOUT, &cancel);
        tokio::pin!(capture);
        let bytes = tokio::select! {
            biased;
            true = async {
                match pressure.as_mut() {
                    Some(p) => p.wait_for(|p| p.overall != PressureLevel::Normal).await.is_ok(),
                    None => false,
                }
            } => {
                cancel.cancel();
                let _ = capture.await;
                return Err(MediaError::Unavailable);
            }
            result = &mut capture => result.map_err(|_| MediaError::Unavailable)?,
        };
        if alignment.map_or(bytes.len() != limit, |frame_bytes| {
            !bytes.len().is_multiple_of(frame_bytes)
        }) {
            return Err(MediaError::Unavailable);
        }
        Ok(bytes)
    }

    /// Read `span` of an analysis job's audio, carrying on the job's running
    /// decode when it ended where `span` starts ([`AudioSessions`]).
    pub(super) async fn audio(
        &self,
        job: AnalysisJobId,
        media: &MediaFile,
        opened: &Descriptor,
        span: AudioSpan,
        pressure: &PressureHandle,
        cancel: &CancellationToken,
    ) -> Result<Vec<u8>, MediaError> {
        self.sessions
            .read(self, job, media, opened, span, pressure, cancel)
            .await
    }

    /// Stop `job`'s audio decode, if it has one.
    pub(super) fn release(&self, job: AnalysisJobId) {
        self.sessions.release(job);
    }

    /// A decode slot, or `Unavailable` while every one is busy.
    pub(super) fn slot(&self) -> Result<OwnedSemaphorePermit, MediaError> {
        self.slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| MediaError::Unavailable)
    }

    pub(super) async fn sniff(
        media: &MediaFile,
        opened: &Descriptor,
    ) -> Result<Sniffed, MediaError> {
        let info = scanner_info(media, opened.revision);
        let head = opened
            .read(0, noflex_photos::formats::SNIFF_LEN as u32)
            .await?;
        let still = image_container(&head);
        Ok(Sniffed {
            still,
            container: still.or(info.container).ok_or(MediaError::Unavailable)?,
            duration_ms: info.duration_ms,
        })
    }

    /// ffmpeg with the bounds and demuxer every decode of `container` reads under.
    pub(super) fn command(&self, container: Container) -> Command {
        let demuxer = demuxer(container);
        let mut command = background_command(&self.ffmpeg);
        command.args([
            "-hide_banner",
            "-nostdin",
            "-loglevel",
            "error",
            "-max_alloc",
            "67108864",
            "-filter_threads",
            "1",
            "-threads",
            "1",
            "-max_pixels",
            "16777216",
            "-max_streams",
            "64",
            "-probesize",
            "2097152",
            "-analyzeduration",
            "2000000",
            "-rw_timeout",
            "3000000",
            "-protocol_whitelist",
            "http,tcp",
            "-f",
            demuxer,
            "-format_whitelist",
            demuxer,
        ]);
        if container == Container::IsoBmff {
            command.args(["-enable_drefs", "0", "-use_absolute_path", "0"]);
        }
        command
    }

    /// Lend `opened` on the loopback listener for as long as the returned
    /// lease lives, holding `permit`, and make it `command`'s only input.
    pub(super) async fn lend(
        &self,
        command: &mut Command,
        opened: &Descriptor,
        permit: OwnedSemaphorePermit,
    ) -> Result<Lease, MediaError> {
        let loopback = self
            .loopback
            .get_or_try_init(Loopback::start_confined)
            .await
            .map_err(|_| MediaError::Unavailable)?;
        let lease = loopback
            .lend_opened(opened.file.clone(), opened.size, permit)
            .map_err(|_| MediaError::Unavailable)?;
        lease.hand_to(command);
        command.args([
            "-i",
            lease.url(),
            "-map_metadata",
            "-1",
            "-map_chapters",
            "-1",
            "-sn",
            "-dn",
        ]);
        Ok(lease)
    }
}

/// Start the input at `ms`.
pub(super) fn seek(command: &mut Command, ms: u64) {
    if ms != 0 {
        command.args(["-ss", &seconds(ms)]);
    }
}

fn frame_args(command: &mut Command, map: &str, request: ImageRequest) {
    let format = match request.format {
        PixelFormat::Rgb24 => "rgb24",
        PixelFormat::Rgba => "rgba",
        PixelFormat::Gray8 => "gray",
    };
    command.args([
        "-map",
        map,
        "-an",
        "-frames:v",
        "1",
        "-fps_mode",
        "passthrough",
        "-vf",
        &format!(
            "scale={}:{}:flags=accurate_rnd+full_chroma_int",
            request.width, request.height
        ),
        "-pix_fmt",
        format,
        "-threads:v",
        "1",
        "-c:v",
        "rawvideo",
        "-f",
        "rawvideo",
        "pipe:1",
    ]);
}

/// Whether audio track `track` of `media` is mono, as its scan probed it.
pub(super) fn mono_track(media: &MediaFile, track: u32) -> bool {
    noflex_transcoder::ProbeReport::deserialize(&media.probe.0)
        .ok()
        .and_then(|probe| probe.audio.get(track as usize).map(|a| a.channels == 1))
        .unwrap_or(false)
}

/// Decode audio track `track` to raw PCM in `format`; the muxer and output
/// follow. A `mono` track asked for in stereo is both channels at full
/// level, as a player sends it to two speakers: ffmpeg's own upmix puts it
/// 3 dB down in each, which read its peaks 3 dB low.
pub(super) fn pcm_args(command: &mut Command, track: u32, format: AudioFormat, mono: bool) {
    let layout = match format.layout {
        ChannelLayout::Mono => "mono",
        ChannelLayout::Stereo => "stereo",
    };
    if mono && format.layout == ChannelLayout::Stereo {
        command.args(["-af", "pan=stereo|c0=c0|c1=c0"]);
    }
    let encoding = match format.sample {
        SampleFormat::S16Le => "pcm_s16le",
        SampleFormat::F32Le => "pcm_f32le",
    };
    command.args([
        "-map",
        &format!("0:a:{track}"),
        "-vn",
        "-c:a",
        encoding,
        "-ar",
        &format.sample_rate.to_string(),
        "-ch_layout",
        layout,
    ]);
}

/// The raw muxer writing `format`'s samples.
pub(super) fn muxer(format: AudioFormat) -> &'static str {
    match format.sample {
        SampleFormat::S16Le => "s16le",
        SampleFormat::F32Le => "f32le",
    }
}

fn demuxer(container: Container) -> &'static str {
    match container {
        Container::Matroska => "matroska",
        Container::IsoBmff => "mov",
        Container::MpegTs => "mpegts",
        Container::MpegPs => "mpeg",
        Container::Avi => "avi",
        Container::Ogg => "ogg",
        Container::Flac => "flac",
        Container::Mp3 => "mp3",
        Container::Wav => "wav",
        Container::Aac => "aac",
        Container::Asf => "asf",
        Container::Jpeg => "jpeg_pipe",
        Container::Png => "png_pipe",
        Container::Webp => "webp_pipe",
        Container::Gif => "gif",
    }
}

fn seconds(ms: u64) -> String {
    format!("{}.{:03}", ms / 1000, ms % 1000)
}
