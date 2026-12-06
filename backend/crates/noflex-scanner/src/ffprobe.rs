// SPDX-License-Identifier: AGPL-3.0-only

use std::{collections::HashMap, path::Path, process::Stdio, time::Duration};

use noflex_transcoder::probe::{ProbeError, ProbeReport};
use serde_json::Value;
use tokio::process::Command;

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);
const ENV_BINARY: &str = "FFPROBE_BIN";
const ENV_TIMEOUT: &str = "PROBE_TIMEOUT_SECS";
/// What ffprobe says as it gives up on a whole file for one stream whose
/// decoder won't open, such as a VobSub track whose header says its
/// pictures are 0x0. It's a warning, so [`ffprobe_command`] logs at
/// `warning`: at `error` the only trace is the decoder's own complaint.
const DECODER_REFUSED: &str = "Could not open codec for input stream";

/// Run `ffprobe -v warning -show_streams -show_format -show_chapters -of json <path>`
/// and return a typed [`ProbeReport`].
///
/// `binary` overrides the default `ffprobe` lookup:
/// - `Some(path)` → use that path verbatim
/// - `None` → honour `FFPROBE_BIN` env var if set, else `ffprobe`
///   from `PATH`.
///
/// The 30s default timeout is also overridable via
/// `PROBE_TIMEOUT_SECS` (so the test suite can use a shorter
/// ceiling). On timeout we return [`ProbeError::Timeout`].
///
/// On a real ffprobe process failure (non-zero exit, malformed
/// JSON) we map back into [`ProbeError::Parse`]. A file ffprobe refuses
/// only for a decoder it can't open is probed again without its subtitle
/// streams ([`probe_without_subtitles`]), so one broken track doesn't
/// cost the file its codecs.
pub async fn probe_media_file(
    path: &Path,
    binary: Option<&str>,
) -> Result<ProbeReport, ProbeError> {
    let binary = resolve_binary(binary);
    let mut cmd = ffprobe_command(&binary);
    cmd.arg(path).stdin(Stdio::null());
    let output = output_within(&mut cmd).await?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stderr = stderr.trim();
        if stderr.contains(DECODER_REFUSED) {
            match probe_without_subtitles(path, &binary).await {
                Ok(report) => {
                    tracing::warn!(
                        path = %path.display(),
                        reason = stderr.lines().next().unwrap_or_default(),
                        "ffprobe: a stream's decoder won't open; probed without subtitles"
                    );
                    return Ok(report);
                }
                Err(err) => tracing::debug!(%err, "ffprobe: probing without subtitles failed"),
            }
        }
        return Err(ProbeError::Parse(format!(
            "ffprobe exited with status {}: {stderr}",
            output.status
        )));
    }

    let json: Value = serde_json::from_slice(&output.stdout)
        .map_err(|e| ProbeError::Parse(format!("invalid ffprobe JSON: {e}")))?;
    ProbeReport::from_ffprobe_json(json)
}

/// ffprobe asked for everything [`ProbeReport`] reads, as JSON, short of
/// its input.
fn ffprobe_command(binary: &str) -> Command {
    let mut cmd = Command::new(binary);
    cmd.args([
        "-v",
        "warning",
        "-show_streams",
        "-show_format",
        "-show_chapters",
    ])
    .args(["-of", "json"])
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .kill_on_drop(true);
    cmd
}

/// `cmd`'s output, given up on after [`resolve_timeout`].
async fn output_within(cmd: &mut Command) -> Result<std::process::Output, ProbeError> {
    let timeout = resolve_timeout();
    match tokio::time::timeout(timeout, cmd.output()).await {
        Ok(Ok(out)) => Ok(out),
        Ok(Err(err)) => Err(ProbeError::Io(err)),
        Err(_) => Err(ProbeError::Timeout {
            secs: timeout.as_secs(),
        }),
    }
}

/// `path` probed through a stream copy of its headers and first
/// millisecond that leaves out its subtitle and data streams, so ffprobe
/// opens no decoder for them. ffprobe can't be told to skip one, and
/// ffmpeg's copy opens none. The streams keep their indices in `path` and
/// the container, duration and overall bitrate are `path`'s
/// ([`restore_source`]); its chapters are lost to the cut.
///
/// The copy carries a packet because Matroska written to a pipe holds
/// back its tracks until one arrives: with `-t 0`, a file of AV1 video
/// alone copies as a header ffprobe can't read.
async fn probe_without_subtitles(path: &Path, ffprobe: &str) -> Result<ProbeReport, ProbeError> {
    let size = tokio::fs::metadata(path).await?.len();
    let mut remux = Command::new(noflex_core::bundle::ffmpeg_tool("ffmpeg", "FFMPEG_BIN"));
    remux
        .args(["-nostdin", "-hide_banner", "-loglevel", "info"])
        .args(["-protocol_whitelist", "file", "-i"])
        .arg(format!("file:{}", path.display()))
        .args(["-map", "0", "-map", "-0:s", "-map", "-0:d", "-c", "copy"])
        .args(["-t", "0.001", "-f", "matroska", "pipe:1"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut remux = remux.spawn()?;
    let headers: Stdio = remux
        .stdout
        .take()
        .ok_or_else(|| ProbeError::Io(std::io::ErrorKind::BrokenPipe.into()))?
        .try_into()?;
    let mut probe = ffprobe_command(ffprobe);
    probe.arg("pipe:0").stdin(headers);
    let timeout = resolve_timeout();
    let (remuxed, probed) = tokio::time::timeout(timeout, async {
        tokio::join!(remux.wait_with_output(), output_within(&mut probe))
    })
    .await
    .map_err(|_| ProbeError::Timeout {
        secs: timeout.as_secs(),
    })?;
    let (remuxed, probed) = (remuxed?, probed?);
    let log = String::from_utf8_lossy(&remuxed.stderr);
    if !remuxed.status.success() || !probed.status.success() {
        return Err(ProbeError::Parse(format!(
            "copying the headers failed: {}{}",
            log.trim(),
            String::from_utf8_lossy(&probed.stderr).trim()
        )));
    }
    let mut json: Value = serde_json::from_slice(&probed.stdout)
        .map_err(|e| ProbeError::Parse(format!("invalid ffprobe JSON: {e}")))?;
    restore_source(&mut json, &log, size);
    ProbeReport::from_ffprobe_json(json)
}

/// Make ffprobe's `json` of a copy say what it would of the source, from
/// the copying ffmpeg's `log` (`Input #0, <format>, from`, its
/// `Duration:` and its `Stream #0:<source> -> #0:<copy>` mapping) and the
/// source's `size`: each stream's index in the source, the source's
/// container and duration, and the bitrate libavformat derives for one
/// without its own.
fn restore_source(json: &mut Value, log: &str, size: u64) {
    let mapping: HashMap<u64, u64> = log
        .lines()
        .filter_map(|line| {
            let (from, to) = line
                .trim()
                .strip_prefix("Stream #0:")?
                .split_once(" -> #0:")?;
            let to = to.split(|c: char| !c.is_ascii_digit()).next()?;
            Some((to.parse().ok()?, from.parse().ok()?))
        })
        .collect();
    if let Some(streams) = json.get_mut("streams").and_then(Value::as_array_mut) {
        for stream in streams {
            if let Some(source) = stream
                .get("index")
                .and_then(Value::as_u64)
                .and_then(|index| mapping.get(&index))
            {
                stream["index"] = Value::from(*source);
            }
        }
    }
    let Some(format) = json.get_mut("format").and_then(Value::as_object_mut) else {
        return;
    };
    let container = log.lines().find_map(|line| {
        let (name, _) = line.strip_prefix("Input #0, ")?.split_once(", from '")?;
        Some(name.to_string())
    });
    if let Some(container) = container {
        format.insert("format_name".into(), container.into());
    }
    let seconds = log.lines().find_map(|line| {
        let (clock, _) = line.trim().strip_prefix("Duration: ")?.split_once(',')?;
        let mut parts = clock.splitn(3, ':').map(str::parse::<f64>);
        let (h, m, s) = (
            parts.next()?.ok()?,
            parts.next()?.ok()?,
            parts.next()?.ok()?,
        );
        Some(h * 3600.0 + m * 60.0 + s).filter(|d| d.is_finite() && *d > 0.0)
    });
    format.remove("duration");
    if let Some(seconds) = seconds {
        format.insert("duration".into(), format!("{seconds:.6}").into());
        let bit_rate = (size as f64 * 8.0 / seconds).round() as u64;
        format.insert("bit_rate".into(), bit_rate.to_string().into());
    }
}

fn resolve_binary(override_path: Option<&str>) -> String {
    if let Some(p) = override_path {
        return p.to_string();
    }
    noflex_core::bundle::ffmpeg_tool("ffprobe", ENV_BINARY)
        .to_string_lossy()
        .into_owned()
}

fn resolve_timeout() -> Duration {
    if let Ok(s) = std::env::var(ENV_TIMEOUT)
        && let Ok(secs) = s.parse::<u64>()
    {
        return Duration::from_secs(secs);
    }
    DEFAULT_TIMEOUT
}

/// How far back from the target to look for a keyframe. Real-world GOPs
/// are a few seconds; a stream with none in this window just isn't snapped.
const KEYFRAME_LOOKBACK_SECS: f64 = 30.0;
/// A playback start waits on the lookup, and a file without an index can
/// make ffprobe's seek read it from the beginning. Past this the start goes
/// unsnapped, which only holds its first picture back to the next keyframe.
const KEYFRAME_TIMEOUT: Duration = Duration::from_secs(5);

/// Time of the last video keyframe at or before `secs`, or `None` when
/// the window before it has none. Both count from the container's start,
/// as ffmpeg's `-ss` does. A stream-copy seek can only start on a keyframe,
/// so this is where such a transcode really begins. Reads only the window
/// before `secs`, not the whole file, and gives up after
/// [`KEYFRAME_TIMEOUT`].
pub async fn keyframe_at_or_before(
    path: &Path,
    secs: f64,
    binary: Option<&str>,
) -> Result<Option<f64>, ProbeError> {
    let binary = resolve_binary(binary);
    let lookup = async {
        // Frame timestamps are the container's own, and an MPEG-TS starts
        // wherever its clock stood, often well past zero.
        let start = ffprobe_csv(&binary, path, &["-show_entries", "format=start_time"])
            .await?
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|start| start.is_finite())
            .unwrap_or(0.0);
        let target = start + secs;
        let window = format!(
            "{}%{}",
            (target - KEYFRAME_LOOKBACK_SECS).max(0.0),
            target + 0.001
        );
        let frames = ffprobe_csv(
            &binary,
            path,
            &[
                "-select_streams",
                "v:0",
                "-skip_frame",
                "nokey",
                "-show_entries",
                "frame=pts_time",
                "-read_intervals",
                &window,
            ],
        )
        .await?;
        Ok(last_at_or_before(&frames, target).map(|keyframe| (keyframe - start).max(0.0)))
    };
    tokio::time::timeout(KEYFRAME_TIMEOUT, lookup)
        .await
        .unwrap_or(Err(ProbeError::Timeout {
            secs: KEYFRAME_TIMEOUT.as_secs(),
        }))
}

/// ffprobe's `csv=p=0` output for `args` on `path`.
async fn ffprobe_csv(binary: &str, path: &Path, args: &[&str]) -> Result<String, ProbeError> {
    let output = Command::new(binary)
        .args(["-v", "error", "-protocol_whitelist", "file"])
        .args(args)
        .args(["-of", "csv=p=0"])
        .arg(format!("file:{}", path.display()))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .output()
        .await?;
    if !output.status.success() {
        return Err(ProbeError::Parse(format!(
            "ffprobe exited with status {}",
            output.status
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// The largest timestamp in ffprobe's one-per-line output that is
/// `<= secs`; unparsable lines (`N/A`, trailing commas) are skipped.
fn last_at_or_before(output: &str, secs: f64) -> Option<f64> {
    output
        .lines()
        .filter_map(|line| line.trim().trim_end_matches(',').parse::<f64>().ok())
        .filter(|t| *t <= secs + 1e-6)
        .reduce(f64::max)
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_copy_probe_reads_as_its_source() {
        // ffmpeg's log copying an MP4 whose subtitles sit between its
        // audio and an attached cover, trimmed to what's read.
        let log = "Input #0, mov,mp4,m4a,3gp,3g2,mj2, from 'file:/media/The Game (1997).mp4':\n  \
                   Duration: 02:08:48.30, start: 0.000000, bitrate: 3512 kb/s\n  \
                   Stream #0:0: Video: av1 (libdav1d) (Main), yuv420p10le(tv)\n  \
                   Stream #0:1(eng): Audio: opus, 48000 Hz, stereo, fltp (default)\n  \
                   Stream #0:2(eng): Subtitle: dvd_subtitle (default)\n  \
                   Stream #0:3: Video: mjpeg (Baseline) (attached pic)\n\
                   Stream mapping:\n  \
                   Stream #0:0 -> #0:0 (copy)\n  \
                   Stream #0:1 -> #0:1 (copy)\n  \
                   Stream #0:3 -> #0:2 (copy)\n";
        let mut json = serde_json::json!({
            "streams": [
                {"index": 0, "codec_type": "video"},
                {"index": 1, "codec_type": "audio"},
                {"index": 2, "codec_type": "video"},
            ],
            "format": {"format_name": "matroska,webm", "duration": "0.001000"},
        });

        super::restore_source(&mut json, log, 3_392_000_000);

        let indices: Vec<_> = json["streams"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["index"].as_u64().unwrap())
            .collect();
        assert_eq!(indices, [0, 1, 3]);
        assert_eq!(json["format"]["format_name"], "mov,mp4,m4a,3gp,3g2,mj2");
        assert_eq!(json["format"]["duration"], "7728.300000");
        assert_eq!(json["format"]["bit_rate"], "3511251");
    }

    #[test]
    fn last_keyframe_at_or_before_target() {
        let out = "0.000000\n4.004000\n8.008000,\nN/A\n12.012000\n";
        assert_eq!(super::last_at_or_before(out, 10.0), Some(8.008));
        assert_eq!(super::last_at_or_before(out, 8.008), Some(8.008));
        assert_eq!(super::last_at_or_before(out, 3.0), Some(0.0));
        assert_eq!(super::last_at_or_before("", 3.0), None);
    }

    use std::path::PathBuf;

    use super::*;

    // Env-var tests share a single env var (`FFPROBE_BIN`); serialize
    // them so the parallel test runner doesn't see a partially-mutated
    // env. The guard is held across the probe await — dropping it after
    // set_var lets a sibling test clear FFPROBE_BIN mid-probe, which
    // flakes to a bare-`ffprobe` PATH lookup. Async mutex because the
    // guard crosses an await point.
    static ENV_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    fn write_mock_ffprobe(script_body: &str) -> (PathBuf, PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("noflex-mock-ffprobe-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&dir).unwrap();
        let bin = dir.join("ffprobe");
        let argv_log = dir.join("argv.log");
        let argv_str = argv_log.to_string_lossy();
        let script = format!("#!/bin/sh\nprintf '%s\\n' \"$@\" > {argv_str}\n{script_body}\n");
        std::fs::write(&bin, script).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = std::fs::metadata(&bin).unwrap().permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(&bin, perms).unwrap();
            // A sibling test forking while `fs::write` held the script open
            // leaves a child holding that write fd until it execs, and exec
            // of the script fails with ETXTBSY in the meantime. Our fd is
            // closed, so once one exec gets through, no writer can come back.
            for attempt in 0.. {
                match std::process::Command::new(&bin).output() {
                    Err(e)
                        if e.kind() == std::io::ErrorKind::ExecutableFileBusy && attempt < 100 =>
                    {
                        std::thread::sleep(std::time::Duration::from_millis(5));
                    }
                    result => {
                        result.unwrap();
                        break;
                    }
                }
            }
        }
        (bin, argv_log)
    }

    #[tokio::test]
    async fn mock_binary_receives_expected_argv() {
        let (bin, argv_log) = write_mock_ffprobe(r#"printf '{"streams":[]}\n'"#);
        let lock = ENV_LOCK.lock().await;
        // SAFETY: serialized by `ENV_LOCK` against other env-mutating
        // tests running in parallel.
        unsafe {
            std::env::set_var(ENV_BINARY, &bin);
        }
        let res = probe_media_file(Path::new("/data/sample.mkv"), None).await;
        unsafe {
            std::env::remove_var(ENV_BINARY);
        }
        drop(lock);
        let r = res.expect("probe");
        assert!(r.video.is_none());
        let args: Vec<String> = std::fs::read_to_string(&argv_log)
            .unwrap()
            .lines()
            .map(String::from)
            .collect();
        assert_eq!(args[0], "-v");
        assert_eq!(args[1], "warning");
        assert_eq!(args[2], "-show_streams");
        assert_eq!(args[3], "-show_format");
        assert_eq!(args[4], "-show_chapters");
        assert_eq!(args[5], "-of");
        assert_eq!(args[6], "json");
        assert_eq!(args[7], "/data/sample.mkv");
    }

    #[tokio::test]
    async fn binary_arg_overrides_env() {
        let (bin, _argv_log) = write_mock_ffprobe(r#"printf '{"streams":[]}\n'"#);
        // See mock_binary_receives_expected_argv: hold the guard across
        // the await so the env mutation stays serialized.
        let lock = ENV_LOCK.lock().await;
        // SAFETY: serialized by `ENV_LOCK` against other env-mutating
        // tests running in parallel.
        unsafe {
            std::env::set_var(ENV_BINARY, "/should/be/ignored");
        }
        let r = probe_media_file(Path::new("/data/x.mp4"), Some(&bin.to_string_lossy()))
            .await
            .expect("probe");
        unsafe {
            std::env::remove_var(ENV_BINARY);
        }
        drop(lock);
        assert!(r.video.is_none());
    }

    #[tokio::test]
    async fn keyframe_counts_from_the_container_start() {
        // An MPEG-TS starting at 1.462 s with a keyframe every 10 s.
        let (bin, argv_log) = write_mock_ffprobe(
            "case \"$*\" in *format=start_time*) echo 1.462000 ;; \
             *) printf '1.483000,\\n11.483000\\n21.483000\\n' ;; esac",
        );
        let keyframe =
            keyframe_at_or_before(Path::new("/data/x.ts"), 25.0, Some(&bin.to_string_lossy()))
                .await
                .expect("lookup")
                .expect("a keyframe");
        assert!((keyframe - 20.021).abs() < 1e-9, "{keyframe}");
        // The window ends at 25 s past the start, not at 25 s.
        let args = std::fs::read_to_string(&argv_log).unwrap();
        let window = args
            .lines()
            .skip_while(|arg| *arg != "-read_intervals")
            .nth(1)
            .unwrap();
        let end: f64 = window.split_once('%').unwrap().1.parse().unwrap();
        assert!((end - 26.463).abs() < 1e-9, "{window}");
    }

    #[tokio::test]
    async fn non_zero_exit_maps_to_parse_error() {
        let (bin, _argv_log) = write_mock_ffprobe("echo 'fake stderr' >&2; exit 1");
        let err = probe_media_file(Path::new("/data/x.mp4"), Some(&bin.to_string_lossy()))
            .await
            .expect_err("should fail");
        assert!(matches!(err, ProbeError::Parse(_)), "got {err:?}");
    }

    #[tokio::test]
    async fn missing_binary_maps_to_io_error() {
        let err = probe_media_file(
            Path::new("/data/x.mp4"),
            Some("/this/does/not/exist/anywhere"),
        )
        .await
        .expect_err("should fail");
        assert!(matches!(err, ProbeError::Io(_)), "got {err:?}");
    }
}
