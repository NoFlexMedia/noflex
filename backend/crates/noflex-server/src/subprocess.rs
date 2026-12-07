// SPDX-License-Identifier: AGPL-3.0-only
//
// Bounded external-tool runs (ffmpeg / ffprobe) for the background
// workers.

use std::{path::Path, process::Stdio};

use noflex_core::{HdrTransfer, TonemapCurve};
use noflex_storage::domain::MediaFile;
use noflex_transcoder::{ProbeReport, ffmpeg_argv::cpu_tonemap_filter, hwdecode::HwDecoder};
use serde::Deserialize;
use tokio::{io::AsyncReadExt as _, process::Command, time::Duration};
use tokio_util::sync::CancellationToken;

#[derive(Debug, thiserror::Error)]
pub enum CommandError {
    #[error("spawning {program}: {source}")]
    Spawn {
        program: String,
        source: std::io::Error,
    },
    #[error("{program} timed out after {timeout:?}")]
    Timeout { program: String, timeout: Duration },
    #[error("{program} failed with status {status}: {stderr}")]
    Process {
        program: String,
        status: std::process::ExitStatus,
        stderr: String,
    },
}

/// The niceness background tools run at. A live transcode at the default
/// priority outweighs one of them about ten to one, so trickplay or a
/// detection pass on a busy host can't starve playback, yet they still
/// finish when it's idle.
#[cfg(unix)]
const BACKGROUND_NICENESS: libc::c_int = 10;

/// A command for `program` that yields the CPU to playback: it runs at
/// [`BACKGROUND_NICENESS`] (below-normal priority on Windows), which on
/// Linux also lowers its disk priority. Its children inherit that.
pub fn background_command(program: &Path) -> Command {
    let mut command = Command::new(program);
    #[cfg(unix)]
    // SAFETY: `setpriority` is a plain syscall, async-signal-safe, and
    // touches no memory of the parent.
    unsafe {
        command.pre_exec(|| {
            // Best effort: a refused change still runs the tool.
            libc::setpriority(libc::PRIO_PROCESS, 0, BACKGROUND_NICENESS);
            Ok(())
        });
    }
    #[cfg(windows)]
    {
        const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;
        command.creation_flags(BELOW_NORMAL_PRIORITY_CLASS);
    }
    command
}

/// Input options decoding `media`'s video on the GPU where `decoder` proved
/// it can ([`HwDecoder::input_args`]); empty otherwise.
pub fn decode_args(decoder: &HwDecoder, media: &MediaFile) -> Vec<String> {
    ProbeReport::deserialize(&media.probe.0)
        .ok()
        .and_then(|probe| probe.video)
        .map(|video| decoder.input_args(&video))
        .unwrap_or_default()
}

/// [`command_output`] of `args` with `decode` ([`decode_args`]) in front,
/// and of `args` alone if that fails, so a file the GPU chokes on still
/// decodes on the CPU. `args` has one input, which `decode` applies to.
pub async fn decode_output(
    program: &Path,
    decode: &[String],
    args: &[String],
    timeout: Duration,
) -> Result<std::process::Output, CommandError> {
    if !decode.is_empty() {
        let on_gpu = [decode, args].concat();
        match command_output(program, &on_gpu, timeout).await {
            Err(CommandError::Process { stderr, .. }) => {
                tracing::debug!(%stderr, "decoding on the GPU failed; retrying on the CPU");
            }
            done => return done,
        }
    }
    command_output(program, args, timeout).await
}

/// Input options decoding keyframes alone, a fraction of the work for a
/// frame that only has to land near its time. `-discard nokey` still decodes
/// every frame: a 4K AV1 trickplay sheet took 1,650 s of CPU with it, 7 s
/// with this and VAAPI decode.
const KEYFRAMES_ONLY: [&str; 2] = ["-skip_frame", "nokey"];

/// What ffmpeg logs, at `error`, for an output no frame reached.
const NOTHING_DECODED: &str = "received no packets";

/// Which frames a [`keyframe_output`] run decoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decoded {
    Keyframes,
    /// The source had no keyframe to decode where it was read, which
    /// later runs over the same file can expect too.
    Every,
}

/// [`decode_output`] of `args` decoding keyframes alone, then decoding
/// every frame if that wrote nothing to stdout, before falling back to the
/// CPU. Some encodes flag no keyframe at all (an AV1 film had none in two
/// hours), and with no frame decoded ffmpeg opens its encoder on the
/// stream's defaults, which can fail outright.
///
/// The output is the last run's. `Ok` doesn't promise its stdout holds a
/// frame: a seek past the last frame writes nothing either way.
pub async fn keyframe_output(
    program: &Path,
    decode: &[String],
    args: &[String],
    timeout: Duration,
) -> Result<(Decoded, std::process::Output), CommandError> {
    let keyframes = |decode: &[String]| [decode, &KEYFRAMES_ONLY.map(String::from), args].concat();
    if !decode.is_empty() {
        let every = [decode, args].concat();
        match frames_output(program, &keyframes(decode), &every, timeout).await {
            Err(CommandError::Process { stderr, .. }) => {
                tracing::debug!(%stderr, "decoding on the GPU failed; retrying on the CPU");
            }
            done => return done,
        }
    }
    frames_output(program, &keyframes(&[]), args, timeout).await
}

/// One decoder's half of [`keyframe_output`].
async fn frames_output(
    program: &Path,
    keyframes: &[String],
    every: &[String],
    timeout: Duration,
) -> Result<(Decoded, std::process::Output), CommandError> {
    match command_output(program, keyframes, timeout).await {
        Ok(output) if !output.stdout.is_empty() => return Ok((Decoded::Keyframes, output)),
        Ok(_) => {}
        Err(CommandError::Process { stderr, .. }) if stderr.contains(NOTHING_DECODED) => {}
        Err(error) => return Err(error),
    }
    tracing::debug!("no keyframe decoded; decoding every frame");
    Ok((
        Decoded::Every,
        command_output(program, every, timeout).await?,
    ))
}

/// Whether the video a stored probe ([`ProbeReport`]) describes is HDR: PQ
/// (HDR10, and Dolby Vision on an HDR10 base) or HLG. The transfer is stored
/// as [`HdrTransfer`]'s name, not ffprobe's (`smpte2084`, `arib-std-b67`).
pub fn is_hdr(probe: &serde_json::Value) -> bool {
    let transfer = probe.pointer("/video/transfer").and_then(|v| v.as_str());
    [HdrTransfer::Pq, HdrTransfer::Hlg]
        .iter()
        .any(|hdr| transfer == Some(hdr.as_str()))
}

/// The width and height of the video a stored probe describes, if known.
pub fn video_size(probe: &serde_json::Value) -> Option<(u32, u32)> {
    let size = |field: &str| {
        probe
            .pointer(&format!("/video/{field}"))
            .and_then(|v| v.as_u64())
            .and_then(|v| u32::try_from(v).ok())
            .filter(|v| *v > 0)
    };
    size("width").zip(size("height"))
}

/// `source_height` scaled as `source_width` is to `width`, rounded up to even.
pub fn even_height(source_width: u32, source_height: u32, width: u32) -> u32 {
    let scaled = (u64::from(source_height) * u64::from(width)).div_ceil(u64::from(source_width));
    u32::try_from(scaled.div_ceil(2).max(1) * 2).unwrap_or(u32::MAX)
}

/// A filter scaling a frame to `width`×`height`, tone-mapping it to SDR on the
/// CPU if `hdr` ([`is_hdr`]): left alone, an HDR frame comes out grey and
/// washed out. Only the frames kept are mapped, so it goes after any `fps`.
pub fn sdr_scale(hdr: bool, width: u32, height: u32) -> String {
    if hdr {
        cpu_tonemap_filter(width, height, TonemapCurve::default())
    } else {
        format!("scale={width}:{height}")
    }
}

/// The end of a grab's filter chain: whatever the source, RGB, converted from
/// the matrix the frame is tagged with. Interpolating chroma at full
/// resolution matters: without it the conversion alone cost 7–10 points of
/// SSIMULACRA2 on episode stills (docs/IMAGE_ENCODING.md).
pub const TO_RGB: &str = "scale=flags=accurate_rnd+full_chroma_int,format=rgb24";

/// Output options writing a grab's one frame to stdout as a PPM, for
/// [`frame`] to read. ffmpeg's own JPEG encoder would put the source's
/// BT.709 YUV in a file every decoder reads as BT.601, shifting its colours,
/// and is beaten by zenjpeg on size anyway.
pub const FRAME_TO_STDOUT: [&str; 5] = ["-c:v", "ppm", "-f", "image2pipe", "pipe:1"];

#[derive(Debug, thiserror::Error)]
pub enum FrameError {
    #[error("reading the frame: {0}")]
    Image(#[from] image::ImageError),
    #[error(transparent)]
    Jpeg(#[from] noflex_core::jpeg::JpegError),
    #[error("frame task: {0}")]
    Task(#[from] tokio::task::JoinError),
}

/// The frame a grab ([`FRAME_TO_STDOUT`]) wrote, or `None` if it wrote none.
pub fn frame(stdout: &[u8]) -> Result<Option<image::RgbImage>, image::ImageError> {
    if stdout.is_empty() {
        return Ok(None);
    }
    image::load_from_memory_with_format(stdout, image::ImageFormat::Pnm)
        .map(|image| Some(image.into_rgb8()))
}

/// The frame a grab wrote, as a JPEG at `quality`, off the async runtime;
/// `None` if it wrote none.
pub async fn frame_jpeg(stdout: Vec<u8>, quality: u8) -> Result<Option<Vec<u8>>, FrameError> {
    tokio::task::spawn_blocking(move || {
        let Some(rgb) = frame(&stdout)? else {
            return Ok(None);
        };
        let (width, height) = rgb.dimensions();
        Ok(Some(noflex_core::jpeg::encode_rgb(
            rgb.as_raw(),
            width,
            height,
            quality,
        )?))
    })
    .await?
}

/// Capture at most `limit` bytes from a command. Overflow, cancellation and
/// timeout kill and reap the child without draining unbounded output.
pub(crate) async fn bounded_stdout(
    command: &mut Command,
    limit: usize,
    timeout: Duration,
    cancel: &CancellationToken,
) -> std::io::Result<Vec<u8>> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let result = tokio::select! {
        biased;
        () = cancel.cancelled() => Err(std::io::ErrorKind::Interrupted.into()),
        result = tokio::time::timeout(timeout, async {
            let pipe = child.stdout.take().ok_or(std::io::ErrorKind::BrokenPipe)?;
            let mut bytes = Vec::new();
            pipe.take(limit as u64 + 1).read_to_end(&mut bytes).await?;
            if bytes.len() > limit {
                return Err(std::io::ErrorKind::InvalidData.into());
            }
            if !child.wait().await?.success() {
                return Err(std::io::Error::other("process failed"));
            }
            Ok(bytes)
        }) => result.unwrap_or(Err(std::io::ErrorKind::TimedOut.into())),
    };
    if result.is_err() {
        let _ = child.kill().await;
    }
    result
}

/// Run `program` to completion with stdin closed, at background priority
/// ([`background_command`]), killing it if it outlives `timeout`. A
/// non-zero exit is [`CommandError::Process`] carrying the trimmed stderr.
pub async fn command_output(
    program: &Path,
    args: &[String],
    timeout: Duration,
) -> Result<std::process::Output, CommandError> {
    let child = background_command(program)
        .args(args)
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output();
    let output = tokio::time::timeout(timeout, child)
        .await
        .map_err(|_| CommandError::Timeout {
            program: program.display().to_string(),
            timeout,
        })?
        .map_err(|source| CommandError::Spawn {
            program: program.display().to_string(),
            source,
        })?;
    if output.status.success() {
        Ok(output)
    } else {
        Err(CommandError::Process {
            program: program.display().to_string(),
            status: output.status,
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_string(),
        })
    }
}
