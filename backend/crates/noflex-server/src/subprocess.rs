// SPDX-License-Identifier: AGPL-3.0-only
//
// Bounded external-tool runs (ffmpeg / ffprobe) for the background
// workers.

use std::{path::Path, process::Stdio};

use noflex_storage::domain::MediaFile;
use noflex_transcoder::{ProbeReport, hwdecode::HwDecoder};
use tokio::{process::Command, time::Duration};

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
    serde_json::from_value::<ProbeReport>(media.probe.0.clone())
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
/// frame that only has to land near its time.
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
/// every frame if that wrote nothing to `out`, before falling back to the
/// CPU. Some encodes flag no keyframe at all (an AV1 film had none in two
/// hours), and with no frame decoded ffmpeg opens its encoder on the
/// stream's defaults: a JPEG fails as `Non full-range YUV is non-standard`.
///
/// `out` is removed first, so what's there after is this run's. `Ok`
/// doesn't promise it exists: a seek past the last frame writes nothing
/// either way.
pub async fn keyframe_output(
    program: &Path,
    decode: &[String],
    args: &[String],
    out: &Path,
    timeout: Duration,
) -> Result<Decoded, CommandError> {
    let keyframes = |decode: &[String]| [decode, &KEYFRAMES_ONLY.map(String::from), args].concat();
    if !decode.is_empty() {
        let every = [decode, args].concat();
        match frames_output(program, &keyframes(decode), &every, out, timeout).await {
            Err(CommandError::Process { stderr, .. }) => {
                tracing::debug!(%stderr, "decoding on the GPU failed; retrying on the CPU");
            }
            done => return done,
        }
    }
    frames_output(program, &keyframes(&[]), args, out, timeout).await
}

/// One decoder's half of [`keyframe_output`].
async fn frames_output(
    program: &Path,
    keyframes: &[String],
    every: &[String],
    out: &Path,
    timeout: Duration,
) -> Result<Decoded, CommandError> {
    let _ = tokio::fs::remove_file(out).await;
    match command_output(program, keyframes, timeout).await {
        Ok(_) if tokio::fs::try_exists(out).await.unwrap_or(false) => {
            return Ok(Decoded::Keyframes);
        }
        Ok(_) => {}
        Err(CommandError::Process { stderr, .. }) if stderr.contains(NOTHING_DECODED) => {}
        Err(error) => return Err(error),
    }
    tracing::debug!(out = %out.display(), "no keyframe decoded; decoding every frame");
    command_output(program, every, timeout).await?;
    Ok(Decoded::Every)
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
