// SPDX-License-Identifier: AGPL-3.0-only

//! ffmpeg for Photos: AVIF and AV1 encodes, frames of videos, and checking
//! that a copy decodes.
//!
//! The pinned ffmpeg's SVT-AV1 does the encoding (`docs/IMAGE_ENCODING.md`
//! says why it isn't linked in process). Plaintext never touches disk: a
//! still goes in and its AVIF comes out through memory-only files, as
//! ffmpeg's AVIF muxer has to seek in what it writes, and a video is read
//! from the [`Loopback`](super::loopback::Loopback) and its fragmented MP4
//! written to a pipe. Memory-only files are Linux's; elsewhere nothing is
//! encoded as AVIF, and stills keep their originals and JPEG pictures.
//!
//! What a user uploads decides nothing about how ffmpeg reads it: every
//! input names its demuxer and protocols ([`still_input`],
//! [`video_input`]), so no file can be a playlist or a concat script
//! sending ffmpeg to read something else. A still is ffmpeg's stdin,
//! read through the `fd` protocol, so ffmpeg can't open anything by name.

#[cfg(target_os = "linux")]
use std::io::{Read as _, Seek as _, Write as _};
use std::{path::Path, process::Stdio, time::Duration};

use image::RgbImage;
use noflex_photos::formats::Container;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

use super::loopback::Lease;

/// The optimized copy of a still: SVT-AV1's IQ tune, 10-bit, at the CRF that
/// scores about SSIMULACRA2 85 on 12 MP photos (`docs/IMAGE_ENCODING.md`).
pub const STILL_CRF: u8 = 14;
pub const STILL_PRESET: u8 = 6;
/// The most pixels an optimized still keeps: about 16 MP.
pub const STILL_MAX_PIXELS: u32 = 16_000_000;
/// Thumbnails and previews, at SSIMULACRA2 75 to 80.
pub const THUMB_CRF: u8 = 30;
pub const PREVIEW_CRF: u8 = 24;
pub const PICTURE_PRESET: u8 = 8;
/// The optimized copy of a video.
pub const VIDEO_CRF: u8 = 30;
pub const VIDEO_PRESET: u8 = 8;

const STILL_TIMEOUT: Duration = Duration::from_secs(300);
const VIDEO_TIMEOUT: Duration = Duration::from_secs(6 * 60 * 60);

#[derive(Debug, thiserror::Error)]
pub enum EncodeError {
    #[error("ffmpeg failed: {0}")]
    Failed(String),
    #[error("ffmpeg took too long")]
    Timeout,
    #[cfg(not(target_os = "linux"))]
    #[error("AVIF needs a memory-only file, which this system lacks")]
    Unsupported,
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// The colour a 10-bit AVIF is tagged with: RGB converted with BT.709's
/// matrix at full range, read back as sRGB unless a profile says otherwise.
const TO_AVIF_YUV: &str = "format=rgb48le,scale=out_color_matrix=bt709:out_range=pc:\
     flags=accurate_rnd+full_chroma_int,format=yuv420p10le,\
     setparams=color_primaries=bt709:color_trc=iec61966-2-1:colorspace=bt709:range=pc";

/// Options running `filter` on the picture: on its one video stream, or on
/// a HEIF tile grid (an iPhone's HEIC), which ffmpeg joins in a filtergraph
/// of its own that only a complex filtergraph can follow.
pub(crate) fn filter_args(filter: &str, grid: bool) -> Vec<String> {
    if grid {
        vec![
            "-filter_complex".into(),
            format!("[0:g:0]{filter}[picture]"),
            "-map".into(),
            "[picture]".into(),
        ]
    } else {
        vec!["-vf".into(), filter.into()]
    }
}

/// Whether ffmpeg refused a simple filter because the picture is a tile grid.
pub(crate) fn wants_grid(stderr: &str) -> bool {
    stderr.contains("fed from a complex filtergraph")
}

fn av1_still_args(crf: u8, preset: u8) -> Vec<String> {
    [
        "-c:v",
        "libsvtav1",
        "-preset",
        &preset.to_string(),
        "-crf",
        &crf.to_string(),
        // IQ only codes all-intra, which `avif=1` asks for.
        "-svtav1-params",
        "avif=1:tune=3",
        "-frames:v",
        "1",
        "-f",
        "avif",
    ]
    .iter()
    .map(|s| (*s).to_string())
    .collect()
}

/// The demuxers a video is read with, as ffmpeg's `-format_whitelist`.
const VIDEO_DEMUXERS: &str = "mov,matroska,avi,mpegts";

/// The demuxer ffmpeg reads a still in `container` with, if it reads one.
fn still_demuxer(container: Container) -> Option<&'static str> {
    Some(match container {
        Container::Jpeg => "jpeg_pipe",
        Container::Png => "png_pipe",
        Container::Webp => "webp_pipe",
        Container::Gif => "gif",
        Container::Jxl => "jpegxl_pipe",
        Container::Tiff => "tiff_pipe",
        Container::Isobmff => "mov",
        Container::Raf | Container::Matroska | Container::Avi | Container::MpegTs => return None,
    })
}

/// What ffmpeg's stdin is.
pub(crate) enum Input {
    Nothing,
    Bytes(Vec<u8>),
    /// A memory-only file, rewound.
    #[cfg(target_os = "linux")]
    File(std::fs::File),
}

/// The options reading the still in `bytes` as ffmpeg's first input, and
/// the stdin they read it from. The demuxer is the one its first bytes
/// call for, and nothing else may open.
///
/// # Errors
/// [`EncodeError::Failed`] when the bytes aren't a container of stills
/// ffmpeg reads.
pub(crate) fn still_input(bytes: &[u8]) -> Result<(Vec<String>, Input), EncodeError> {
    let demuxer = Container::of(bytes)
        .and_then(still_demuxer)
        .ok_or_else(|| EncodeError::Failed("not a still ffmpeg is handed".into()))?;
    let mut args: Vec<String> = ["-f", demuxer, "-format_whitelist", demuxer]
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    #[cfg(target_os = "linux")]
    {
        let (memory, _) = memory_file("noflex-photo", bytes)?;
        let mut file = memory.into_file();
        file.rewind()?;
        args.extend(
            ["-protocol_whitelist", "fd", "-fd", "0", "-i", "fd:"]
                .iter()
                .map(|s| (*s).to_string()),
        );
        Ok((args, Input::File(file)))
    }
    #[cfg(not(target_os = "linux"))]
    {
        args.extend(
            ["-protocol_whitelist", "pipe", "-i", "pipe:0"]
                .iter()
                .map(|s| (*s).to_string()),
        );
        Ok((args, Input::Bytes(bytes.to_vec())))
    }
}

/// The options reading the video `lease` lends on the loopback listener,
/// as ffmpeg's or ffprobe's input. The command must be
/// [handed](Lease::hand_to) the lease too.
pub(crate) fn video_input(lease: &Lease) -> Vec<String> {
    [
        "-protocol_whitelist",
        "http,tcp",
        "-format_whitelist",
        VIDEO_DEMUXERS,
        "-i",
        lease.url(),
    ]
    .iter()
    .map(|s| (*s).to_string())
    .collect()
}

/// A memory-only file holding `bytes`, and the path another process opens
/// it by.
#[cfg(target_os = "linux")]
fn memory_file(name: &str, bytes: &[u8]) -> Result<(memfd::Memfd, String), EncodeError> {
    use std::os::fd::AsRawFd as _;
    let memory = memfd::MemfdOptions::default()
        .create(name)
        .map_err(|e| EncodeError::Io(std::io::Error::other(e)))?;
    memory.as_file().write_all(bytes)?;
    let path = format!(
        "/proc/{}/fd/{}",
        std::process::id(),
        memory.as_file().as_raw_fd()
    );
    Ok((memory, path))
}

#[cfg(target_os = "linux")]
fn read_back(memory: &memfd::Memfd) -> Result<Vec<u8>, EncodeError> {
    let mut file = memory.as_file();
    file.rewind()?;
    let mut out = Vec::new();
    file.read_to_end(&mut out)?;
    Ok(out)
}

/// Run ffmpeg with `args` and `stdin`, and the video `lease` lends if it
/// reads one, returning what it wrote to stdout.
///
/// # Errors
/// [`EncodeError::Failed`] with ffmpeg's stderr when it fails.
pub(crate) async fn run(
    ffmpeg: &Path,
    args: &[String],
    stdin: Input,
    lease: Option<&Lease>,
    timeout: Duration,
) -> Result<Vec<u8>, EncodeError> {
    let mut command = crate::subprocess::background_command(ffmpeg);
    if let Some(lease) = lease {
        lease.hand_to(&mut command);
    }
    command
        .args(["-nostdin", "-hide_banner", "-loglevel", "error"])
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let feed = match stdin {
        Input::Nothing => {
            command.stdin(Stdio::null());
            None
        }
        Input::Bytes(bytes) => {
            command.stdin(Stdio::piped());
            Some(bytes)
        }
        #[cfg(target_os = "linux")]
        Input::File(file) => {
            command.stdin(Stdio::from(file));
            None
        }
    };
    let mut child = command
        .spawn()
        .map_err(|e| EncodeError::Failed(format!("didn't start: {e}")))?;
    // Dropped now, or a file handed as stdin would stay open in this
    // process until ffmpeg was done.
    drop(command);
    if let (Some(bytes), Some(mut pipe)) = (feed, child.stdin.take()) {
        tokio::spawn(async move {
            let _ = pipe.write_all(&bytes).await;
        });
    }
    let output = tokio::time::timeout(timeout, child.wait_with_output())
        .await
        .map_err(|_| EncodeError::Timeout)??;
    if !output.status.success() {
        return Err(EncodeError::Failed(
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ));
    }
    Ok(output.stdout)
}

/// The optimized copy of the still in `bytes`: upright, at most
/// [`STILL_MAX_PIXELS`], 10-bit AVIF. Its metadata isn't carried; see
/// [`noflex_photos::Embedded`].
pub async fn still_avif(ffmpeg: &Path, bytes: &[u8]) -> Result<Vec<u8>, EncodeError> {
    #[cfg(target_os = "linux")]
    {
        let (output, output_path) = memory_file("noflex-avif", &[])?;
        // Only shrinks, to even sides, keeping the shape.
        let cap = format!(
            "scale=w='trunc(iw*min(1\\,sqrt({STILL_MAX_PIXELS}/(iw*ih)))/2)*2':\
             h='trunc(ih*min(1\\,sqrt({STILL_MAX_PIXELS}/(iw*ih)))/2)*2':\
             flags=lanczos+accurate_rnd+full_chroma_int"
        );
        for grid in [false, true] {
            let (mut args, input) = still_input(bytes)?;
            args.extend(filter_args(&format!("{cap},{TO_AVIF_YUV}"), grid));
            args.extend(av1_still_args(STILL_CRF, STILL_PRESET));
            args.extend(["-y".into(), output_path.clone()]);
            match run(ffmpeg, &args, input, None, STILL_TIMEOUT).await {
                Err(EncodeError::Failed(why)) if !grid && wants_grid(&why) => continue,
                result => {
                    result?;
                    break;
                }
            }
        }
        read_back(&output)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (ffmpeg, bytes);
        Err(EncodeError::Unsupported)
    }
}

/// `picture` as a 10-bit AVIF at `crf`.
pub async fn picture_avif(
    ffmpeg: &Path,
    picture: &RgbImage,
    crf: u8,
) -> Result<Vec<u8>, EncodeError> {
    #[cfg(target_os = "linux")]
    {
        let (output, output_path) = memory_file("noflex-avif", &[])?;
        let (width, height) = picture.dimensions();
        let mut args: Vec<String> = [
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgb24",
            "-s",
            &format!("{width}x{height}"),
            "-i",
            "pipe:0",
            "-vf",
            TO_AVIF_YUV,
        ]
        .iter()
        .map(|s| (*s).to_string())
        .collect();
        args.extend(av1_still_args(crf, PICTURE_PRESET));
        args.extend(["-y".into(), output_path]);
        run(
            ffmpeg,
            &args,
            Input::Bytes(picture.as_raw().clone()),
            None,
            STILL_TIMEOUT,
        )
        .await?;
        read_back(&output)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (ffmpeg, picture, crf);
        Err(EncodeError::Unsupported)
    }
}

/// Decode the whole AVIF in `bytes`, returning its size: a copy that
/// doesn't decode all the way is an error.
pub async fn decoded_size(ffmpeg: &Path, bytes: &[u8]) -> Result<(u32, u32), EncodeError> {
    let (width, height) = noflex_photos::Embedded::primary_size(bytes)
        .ok_or_else(|| EncodeError::Failed("no size in the AVIF".into()))?;
    let (mut args, input) = still_input(bytes)?;
    args.extend(
        [
            "-frames:v",
            "1",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "gray",
            "pipe:1",
        ]
        .iter()
        .map(|s| (*s).to_string()),
    );
    let pixels = run(ffmpeg, &args, input, None, STILL_TIMEOUT).await?;
    if pixels.len() as u64 != u64::from(width) * u64::from(height) {
        return Err(EncodeError::Failed(format!(
            "decoded {} pixels of {width}x{height}",
            pixels.len()
        )));
    }
    Ok((width, height))
}

/// What ffprobe says of a video's picture.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VideoShape {
    /// As shown, rotation applied.
    pub width: u32,
    pub height: u32,
    pub hdr: bool,
    pub seconds: f64,
}

/// Probe the video `lease` lends.
pub async fn probe_video(ffprobe: &Path, lease: &Lease) -> Result<VideoShape, EncodeError> {
    let mut args: Vec<String> = [
        "-v",
        "error",
        "-select_streams",
        "v:0",
        "-show_entries",
        "stream=width,height,color_transfer:stream_side_data=rotation:format=duration",
        "-of",
        "json",
    ]
    .iter()
    .map(|s| (*s).to_string())
    .collect();
    args.extend(video_input(lease));
    let mut command = crate::subprocess::background_command(ffprobe);
    lease.hand_to(&mut command);
    command.args(&args).stdin(Stdio::null()).kill_on_drop(true);
    let output = tokio::time::timeout(STILL_TIMEOUT, command.output())
        .await
        .map_err(|_| EncodeError::Timeout)??;
    if !output.status.success() {
        return Err(EncodeError::Failed(
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ));
    }
    let json: serde_json::Value =
        serde_json::from_slice(&output.stdout).map_err(|e| EncodeError::Failed(e.to_string()))?;
    let stream = &json["streams"][0];
    let side = |n: &str| stream[n].as_u64().and_then(|v| u32::try_from(v).ok());
    let (Some(width), Some(height)) = (side("width"), side("height")) else {
        return Err(EncodeError::Failed("no video stream".into()));
    };
    let rotation = stream["side_data_list"]
        .as_array()
        .into_iter()
        .flatten()
        .find_map(|d| d["rotation"].as_i64())
        .unwrap_or(0);
    let turned = rotation.rem_euclid(180) == 90;
    let transfer = stream["color_transfer"].as_str().unwrap_or_default();
    Ok(VideoShape {
        width: if turned { height } else { width },
        height: if turned { width } else { height },
        hdr: matches!(transfer, "smpte2084" | "arib-std-b67"),
        seconds: json["format"]["duration"]
            .as_str()
            .and_then(|d| d.parse().ok())
            .unwrap_or(0.0),
    })
}

/// A frame of the video `lease` lends to stand for it, upright, SDR, no
/// larger than `edge` on its long side.
pub async fn poster_frame(
    ffmpeg: &Path,
    lease: &Lease,
    shape: VideoShape,
    edge: u32,
) -> Result<RgbImage, EncodeError> {
    let scale = (f64::from(edge) / f64::from(shape.width.max(shape.height))).min(1.0);
    let width = ((f64::from(shape.width) * scale / 2.0).round() as u32).max(1) * 2;
    let height = ((f64::from(shape.height) * scale / 2.0).round() as u32).max(1) * 2;
    let at = if shape.seconds > 2.0 { "1" } else { "0" };
    let mut args: Vec<String> = vec!["-ss".into(), at.into()];
    args.extend(video_input(lease));
    args.extend(["-frames:v".into(), "1".into(), "-vf".into()]);
    args.push(format!(
        "{},{}",
        crate::subprocess::sdr_scale(shape.hdr, width, height),
        crate::subprocess::TO_RGB
    ));
    args.extend(
        crate::subprocess::FRAME_TO_STDOUT
            .iter()
            .map(|s| (*s).to_string()),
    );
    let stdout = run(ffmpeg, &args, Input::Nothing, Some(lease), STILL_TIMEOUT).await?;
    crate::subprocess::frame(&stdout)
        .map_err(|e| EncodeError::Failed(e.to_string()))?
        .ok_or_else(|| EncodeError::Failed("no frame".into()))
}

/// Encode the video `lease` lends as AV1 and Opus in fragmented MP4, handing
/// each piece of it to `sink` as it comes. Its colour tags, rotation and
/// metadata (when and where) carry over.
pub async fn video_av1(
    ffmpeg: &Path,
    lease: &Lease,
    mut sink: impl FnMut(&[u8]) -> std::io::Result<()>,
) -> Result<(), EncodeError> {
    let mut command = crate::subprocess::background_command(ffmpeg);
    lease.hand_to(&mut command);
    command
        .args(["-nostdin", "-hide_banner", "-loglevel", "error"])
        .args(video_input(lease))
        .args(["-map", "0:v:0", "-map", "0:a:0?", "-map_metadata", "0"])
        .args(["-c:v", "libsvtav1", "-pix_fmt", "yuv420p10le"])
        .args(["-preset", &VIDEO_PRESET.to_string()])
        .args(["-crf", &VIDEO_CRF.to_string()])
        .args(["-g", "120", "-c:a", "libopus", "-b:a", "128k"])
        .args(["-movflags", "+frag_keyframe+empty_moov+default_base_moof"])
        .args(["-f", "mp4", "pipe:1"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = command
        .spawn()
        .map_err(|e| EncodeError::Failed(format!("didn't start: {e}")))?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| EncodeError::Failed("no stdout".into()))?;
    let mut stderr = child
        .stderr
        .take()
        .ok_or_else(|| EncodeError::Failed("no stderr".into()))?;
    let errors = tokio::spawn(async move {
        let mut text = String::new();
        let _ = stderr.read_to_string(&mut text).await;
        text
    });
    let copy = async {
        let mut buffer = vec![0u8; 1 << 20];
        loop {
            let n = stdout.read(&mut buffer).await?;
            if n == 0 {
                break;
            }
            sink(&buffer[..n])?;
        }
        child.wait().await
    };
    let status = tokio::time::timeout(VIDEO_TIMEOUT, copy)
        .await
        .map_err(|_| EncodeError::Timeout)??;
    if !status.success() {
        return Err(EncodeError::Failed(
            errors.await.unwrap_or_default().trim().to_string(),
        ));
    }
    Ok(())
}

/// Decode all of the video `lease` lends, so a copy that breaks part way
/// is caught before its original goes.
pub async fn decodes(ffmpeg: &Path, lease: &Lease) -> Result<(), EncodeError> {
    let mut args = video_input(lease);
    args.extend(["-f".into(), "null".into(), "-".into()]);
    run(ffmpeg, &args, Input::Nothing, Some(lease), VIDEO_TIMEOUT)
        .await
        .map(|_| ())
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    /// Whatever memory files this process holds, another user's decrypted
    /// photo among them, a picture's bytes can't send ffmpeg to them.
    #[tokio::test]
    async fn a_picture_cant_send_ffmpeg_to_other_files() {
        let ffmpeg = Path::new("ffmpeg");
        if std::process::Command::new(ffmpeg)
            .arg("-version")
            .output()
            .is_err()
        {
            eprintln!("skipped: no ffmpeg");
            return;
        }
        let mut png = std::io::Cursor::new(Vec::new());
        RgbImage::from_pixel(64, 48, image::Rgb([200, 30, 30]))
            .write_to(&mut png, image::ImageFormat::Png)
            .expect("png");
        let victim = memfd::MemfdOptions::default()
            .create("someone-elses-photo")
            .expect("memfd");
        victim.as_file().write_all(png.get_ref()).expect("write");
        let fd = std::os::fd::AsRawFd::as_raw_fd(victim.as_file());
        for script in [
            format!("ffconcat version 1.0\nfile {fd}\n"),
            format!(
                "ffconcat version 1.0\nfile /proc/{}/fd/{fd}\n",
                std::process::id()
            ),
            // Dressed as a QuickTime file's first atom.
            format!("\0\0\0\x08freeffconcat version 1.0\nfile {fd}\n"),
        ] {
            let read = super::super::derive::decode(ffmpeg, script.into_bytes(), 640).await;
            assert!(read.is_err(), "ffmpeg read another file: {read:?}");
        }
        // The same picture handed over itself is read.
        let read = super::super::derive::decode(ffmpeg, png.into_inner(), 640)
            .await
            .expect("read");
        assert_eq!((read.width(), read.height()), (64, 48));
    }
}
