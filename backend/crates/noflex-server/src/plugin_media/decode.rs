// SPDX-License-Identifier: AGPL-3.0-only

use std::{path::PathBuf, sync::Arc, time::Duration};

use noflex_plugin_host::{
    PressureHandle, PressureLevel,
    media::{
        AudioFormat, ChannelLayout, Container, ImageRequest, MediaError, PixelFormat, SampleFormat,
        Transform,
    },
};
use noflex_storage::domain::MediaFile;
use tokio::{
    process::Command,
    sync::{OnceCell, Semaphore},
};
use tokio_util::sync::CancellationToken;

use super::{Descriptor, image_container, scanner_info};
use crate::{
    photos::Loopback,
    subprocess::{background_command, bounded_stdout},
};

const DECODE_JOBS: usize = 2;
const DECODE_TIMEOUT: Duration = Duration::from_secs(8);
const MAX_STILL_BYTES: u64 = 32 * 1024 * 1024;

/// Shares the isolated listener and decode budget across all media callers.
pub(super) struct Decoder {
    ffmpeg: PathBuf,
    loopback: OnceCell<Loopback>,
    slots: Arc<Semaphore>,
}

impl Decoder {
    /// Use the server's configured FFmpeg; the listener starts on first decode.
    pub(super) fn new(ffmpeg: PathBuf) -> Self {
        Self {
            ffmpeg,
            loopback: OnceCell::new(),
            slots: Arc::new(Semaphore::new(DECODE_JOBS)),
        }
    }

    /// Decode from the authorized descriptor, without opening any source path.
    pub(super) async fn run(
        &self,
        media: &MediaFile,
        opened: &Descriptor,
        request: Transform,
        limit: usize,
        pressure: &PressureHandle,
        cancel: &CancellationToken,
    ) -> Result<Vec<u8>, MediaError> {
        let mut pressure = pressure.subscribe();
        if cancel.is_cancelled() || pressure.borrow_and_update().overall != PressureLevel::Normal {
            return Err(MediaError::Unavailable);
        }
        let slot = self
            .slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| MediaError::Unavailable)?;
        let info = scanner_info(media, opened.revision);
        let head = opened
            .read(0, noflex_photos::formats::SNIFF_LEN as u32)
            .await?;
        let still = image_container(&head);
        let container = still.or(info.container).ok_or(MediaError::Unavailable)?;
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
        match request {
            Transform::Video { timestamp_ms, .. }
            | Transform::Audio {
                start_ms: timestamp_ms,
                ..
            } => {
                if still.is_some() {
                    return Err(MediaError::Unavailable);
                }
                if info.duration_ms.is_some_and(|end| timestamp_ms >= end) {
                    return match request {
                        Transform::Audio { .. } => Ok(Vec::new()),
                        _ => Err(MediaError::Unavailable),
                    };
                }
                if timestamp_ms != 0 {
                    command.args(["-ss", &seconds(timestamp_ms)]);
                }
            }
            Transform::Image(_) => {
                if still.is_some() && opened.size > MAX_STILL_BYTES {
                    return Err(MediaError::BadInput);
                }
                command.arg("-noautorotate");
            }
        }
        let loopback = self
            .loopback
            .get_or_try_init(Loopback::start_confined)
            .await
            .map_err(|_| MediaError::Unavailable)?;
        let lease = loopback
            .lend_opened(opened.file.clone(), opened.size, slot)
            .map_err(|_| MediaError::Unavailable)?;
        lease.hand_to(&mut command);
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
        let alignment = match request {
            Transform::Video { track, image, .. } => {
                frame_args(&mut command, &format!("0:V:{track}"), image);
                None
            }
            Transform::Image(image) => {
                let map = if still.is_some() {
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
                let (layout, encoding, muxer) = pcm_args(format);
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
                    "-t",
                    &seconds(u64::from(duration_ms)),
                    "-f",
                    muxer,
                    "pipe:1",
                ]);
                Some(format.frame_bytes())
            }
        };
        let cancel = cancel.child_token();
        let capture = bounded_stdout(&mut command, limit, DECODE_TIMEOUT, &cancel);
        tokio::pin!(capture);
        let bytes = tokio::select! {
            biased;
            true = async { pressure.wait_for(|p| p.overall != PressureLevel::Normal).await.is_ok() } => {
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

/// ffmpeg's channel layout, encoder and raw muxer for `format`.
fn pcm_args(format: AudioFormat) -> (&'static str, &'static str, &'static str) {
    let layout = match format.layout {
        ChannelLayout::Mono => "mono",
        ChannelLayout::Stereo => "stereo",
    };
    let (encoding, muxer) = match format.sample {
        SampleFormat::S16Le => ("pcm_s16le", "s16le"),
        SampleFormat::F32Le => ("pcm_f32le", "f32le"),
    };
    (layout, encoding, muxer)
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
