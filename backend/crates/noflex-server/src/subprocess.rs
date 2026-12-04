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
