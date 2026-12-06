// SPDX-License-Identifier: AGPL-3.0-only

//! ffmpeg for Photos: AV1 encodes of stills and videos, frames of videos,
//! and checking that a copy decodes.
//!
//! The pinned ffmpeg's SVT-AV1 does the encoding (`docs/IMAGE_ENCODING.md`
//! says why it isn't linked in process). Plaintext never touches disk, and
//! an original is never held whole: a still is fed to ffmpeg's stdin as
//! it's decrypted, or, when its container needs seeking (a HEIF), read
//! from the [`Loopback`](super::loopback::Loopback) as a video is. A still
//! comes out as bare AV1 on a pipe, and [`noflex_photos::avif`] writes the
//! AVIF around it, as ffmpeg's own AVIF muxer can only write to a file it
//! can seek in. So every server makes AVIF, whatever its system.
//! A TIFF is lent too: piped, ffmpeg can't find its directory.
//!
//! What a user uploads decides nothing about how ffmpeg reads it: every
//! input names its demuxer and protocols ([`still_input`],
//! [`video_input`]), so no file can be a playlist or a concat script
//! sending ffmpeg to read something else.

use std::{io::Read, path::Path, process::Stdio, time::Duration};

use image::RgbImage;
use noflex_photos::{
    avif::{Av1Image, Nclx},
    formats::Container,
};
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
/// How much of a still is read ahead of ffmpeg at a time.
const FEED_CHUNK: usize = 1 << 20;

#[derive(Debug, thiserror::Error)]
pub enum EncodeError {
    #[error("ffmpeg failed: {0}")]
    Failed(String),
    #[error("ffmpeg took too long")]
    Timeout,
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// The colour a 10-bit AVIF is tagged with: RGB converted with BT.709's
/// matrix at full range, read back as sRGB unless a profile says otherwise
/// ([`Nclx::SRGB`]).
const TO_AVIF_YUV: &str = "format=rgb48le,scale=out_color_matrix=bt709:out_range=pc:\
     flags=accurate_rnd+full_chroma_int,format=yuv420p10le,\
     setparams=color_primaries=bt709:color_trc=iec61966-2-1:colorspace=bt709:range=pc";

/// A gain map's colour: 8-bit, BT.601's matrix at full range, so a map of
/// one channel comes out with neutral chroma and reads back unchanged.
/// ISO 21496-1 leaves its primaries and transfer unspecified.
const TO_GAIN_MAP_YUV: &str = "scale=out_color_matrix=bt601:out_range=pc:\
     flags=accurate_rnd+full_chroma_int,format=yuv420p,\
     setparams=color_primaries=unknown:color_trc=unknown:colorspace=bt470bg:range=pc";

/// How a gain map is tagged ([`TO_GAIN_MAP_YUV`]).
pub const GAIN_MAP_NCLX: Nclx = Nclx {
    primaries: 2,
    transfer: 2,
    matrix: 6,
    full_range: true,
};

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

fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|s| (*s).to_string()).collect()
}

/// One AV1 frame, as bare OBUs on stdout: nothing a pipe can't take.
fn av1_still_args(crf: u8, preset: u8) -> Vec<String> {
    strings(&[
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
        "obu",
        "pipe:1",
    ])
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

/// Whether ffmpeg has to seek in a still in `container`, so it's lent on
/// the loopback listener rather than piped: a HEIF's items lie where its
/// index says, and a TIFF's directory can be anywhere.
pub(crate) fn needs_seeking(container: Container) -> bool {
    matches!(container, Container::Isobmff | Container::Tiff)
}

/// What ffmpeg's stdin is.
pub(crate) enum Input {
    Nothing,
    Bytes(Vec<u8>),
    /// Read a chunk at a time as ffmpeg takes it, never held whole.
    Reader(Box<dyn Read + Send>),
}

/// Where a still's bytes come from.
pub(crate) enum Feed {
    #[cfg(test)]
    Bytes(Vec<u8>),
    Reader(Box<dyn Read + Send>),
    /// Lent on the loopback listener, for a container ffmpeg seeks in.
    Lease(Lease),
}

/// A still as ffmpeg's first input: the options reading it, its stdin, and
/// the lease it's read from instead, which must outlive the command.
pub(crate) struct StillInput {
    pub args: Vec<String>,
    pub stdin: Input,
    pub lease: Option<Lease>,
}

/// The options reading the still `feed` holds, in `container`, with
/// `decoder`'s options (`-lowres`, `-max_pixels`). The demuxer is the one
/// its first bytes call for, and nothing else may open.
///
/// # Errors
/// [`EncodeError::Failed`] when the bytes aren't a container of stills
/// ffmpeg reads, or are a HEIF or TIFF that isn't lent.
pub(crate) fn still_input(
    container: Option<Container>,
    feed: Feed,
    decoder: &[String],
) -> Result<StillInput, EncodeError> {
    let demuxer = container
        .and_then(still_demuxer)
        .ok_or_else(|| EncodeError::Failed("not a still ffmpeg is handed".into()))?;
    let mut args = strings(&["-f", demuxer, "-format_whitelist", demuxer]);
    args.extend_from_slice(decoder);
    let piped = |mut args: Vec<String>, stdin| {
        args.extend(strings(&["-protocol_whitelist", "pipe", "-i", "pipe:0"]));
        Ok(StillInput {
            args,
            stdin,
            lease: None,
        })
    };
    match feed {
        Feed::Lease(lease) => {
            args.extend(strings(&[
                "-protocol_whitelist",
                "http,tcp",
                "-i",
                lease.url(),
            ]));
            Ok(StillInput {
                args,
                stdin: Input::Nothing,
                lease: Some(lease),
            })
        }
        _ if container.is_some_and(needs_seeking) => Err(EncodeError::Failed(
            "a HEIF or TIFF has to be lent, as ffmpeg seeks in it".into(),
        )),
        #[cfg(test)]
        Feed::Bytes(bytes) => piped(args, Input::Bytes(bytes)),
        Feed::Reader(reader) => piped(args, Input::Reader(reader)),
    }
}

/// The options reading the video `lease` lends on the loopback listener,
/// as ffmpeg's or ffprobe's input. The command must be
/// [handed](Lease::hand_to) the lease too.
pub(crate) fn video_input(lease: &Lease) -> Vec<String> {
    strings(&[
        "-protocol_whitelist",
        "http,tcp",
        "-format_whitelist",
        VIDEO_DEMUXERS,
        "-i",
        lease.url(),
    ])
}

/// Run ffmpeg with `args` and `stdin`, and the file `lease` lends if it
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
        .stdin(match stdin {
            Input::Nothing => Stdio::null(),
            _ => Stdio::piped(),
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = command
        .spawn()
        .map_err(|e| EncodeError::Failed(format!("didn't start: {e}")))?;
    if let Some(mut pipe) = child.stdin.take() {
        match stdin {
            Input::Nothing => {}
            Input::Bytes(bytes) => {
                tokio::spawn(async move {
                    let _ = pipe.write_all(&bytes).await;
                });
            }
            Input::Reader(mut reader) => {
                // A couple of chunks in flight, however large the still.
                let (tx, mut rx) = tokio::sync::mpsc::channel::<Vec<u8>>(2);
                tokio::task::spawn_blocking(move || {
                    loop {
                        let mut chunk = vec![0u8; FEED_CHUNK];
                        match reader.read(&mut chunk) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => {
                                chunk.truncate(n);
                                if tx.blocking_send(chunk).is_err() {
                                    break;
                                }
                            }
                        }
                    }
                });
                tokio::spawn(async move {
                    while let Some(chunk) = rx.recv().await {
                        if pipe.write_all(&chunk).await.is_err() {
                            break;
                        }
                    }
                });
            }
        }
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

/// Run ffmpeg on the still `input` with `filter` and then `output`'s
/// options, as a tile grid if it turns out to be one, which only a lent
/// still can be read again for.
pub(crate) async fn run_on_still(
    ffmpeg: &Path,
    input: StillInput,
    filter: &str,
    output: &[String],
    timeout: Duration,
) -> Result<Vec<u8>, EncodeError> {
    let StillInput { args, stdin, lease } = input;
    let mut stdin = Some(stdin);
    let mut result = Err(EncodeError::Failed("not run".into()));
    for grid in [false, true] {
        let mut all = args.clone();
        all.extend(filter_args(filter, grid));
        all.extend_from_slice(output);
        let feed = stdin.take().unwrap_or(Input::Nothing);
        result = run(ffmpeg, &all, feed, lease.as_ref(), timeout).await;
        match &result {
            Err(EncodeError::Failed(why)) if !grid && lease.is_some() && wants_grid(why) => {}
            _ => break,
        }
    }
    result
}

/// The optimized copy's picture of the still `input` reads: upright, at
/// most [`STILL_MAX_PIXELS`], 10-bit AV1.
pub async fn still_av1(ffmpeg: &Path, input: StillInput) -> Result<Av1Image, EncodeError> {
    // Only shrinks, to even sides, keeping the shape.
    let cap = format!(
        "scale=w='trunc(iw*min(1\\,sqrt({STILL_MAX_PIXELS}/(iw*ih)))/2)*2':\
         h='trunc(ih*min(1\\,sqrt({STILL_MAX_PIXELS}/(iw*ih)))/2)*2':\
         flags=lanczos+accurate_rnd+full_chroma_int"
    );
    let obus = run_on_still(
        ffmpeg,
        input,
        &format!("{cap},{TO_AVIF_YUV}"),
        &av1_still_args(STILL_CRF, STILL_PRESET),
        STILL_TIMEOUT,
    )
    .await?;
    Av1Image::from_obus(&obus).map_err(|e| EncodeError::Failed(e.to_string()))
}

/// Encode `width`x`height` raw pixels of `pix_fmt` through `filter` as one
/// AV1 frame.
async fn raw_av1(
    ffmpeg: &Path,
    pixels: Vec<u8>,
    pix_fmt: &str,
    (width, height): (u32, u32),
    filter: &str,
    crf: u8,
    preset: u8,
) -> Result<Av1Image, EncodeError> {
    let mut args = strings(&[
        "-f",
        "rawvideo",
        "-pix_fmt",
        pix_fmt,
        "-color_range",
        "pc",
        "-s",
        &format!("{width}x{height}"),
        "-protocol_whitelist",
        "pipe",
        "-i",
        "pipe:0",
        "-vf",
        filter,
    ]);
    args.extend(av1_still_args(crf, preset));
    let obus = run(ffmpeg, &args, Input::Bytes(pixels), None, STILL_TIMEOUT).await?;
    Av1Image::from_obus(&obus).map_err(|e| EncodeError::Failed(e.to_string()))
}

/// `picture` as a 10-bit AVIF at `crf`, carrying nothing but its pixels.
pub async fn picture_avif(
    ffmpeg: &Path,
    picture: &RgbImage,
    crf: u8,
) -> Result<Vec<u8>, EncodeError> {
    let image = raw_av1(
        ffmpeg,
        picture.as_raw().clone(),
        "rgb24",
        picture.dimensions(),
        TO_AVIF_YUV,
        crf,
        PICTURE_PRESET,
    )
    .await?;
    noflex_photos::avif::write(&image, Nclx::SRGB, &Default::default(), None)
        .map_err(|e| EncodeError::Failed(e.to_string()))
}

/// A gain map's pixels, one channel (`gray`) or three (`rgb24`), as AV1
/// tagged [`GAIN_MAP_NCLX`].
pub async fn gain_map_av1(
    ffmpeg: &Path,
    pixels: Vec<u8>,
    pix_fmt: &str,
    size: (u32, u32),
) -> Result<Av1Image, EncodeError> {
    raw_av1(
        ffmpeg,
        pixels,
        pix_fmt,
        size,
        TO_GAIN_MAP_YUV,
        STILL_CRF,
        STILL_PRESET,
    )
    .await
}

/// Decode the whole of the still `input` reads, which must be `width` by
/// `height`: a copy that doesn't decode all the way is an error.
pub async fn decodes_whole(
    ffmpeg: &Path,
    input: StillInput,
    (width, height): (u32, u32),
) -> Result<(), EncodeError> {
    let StillInput {
        mut args,
        stdin,
        lease,
    } = input;
    args.extend(strings(&[
        "-frames:v",
        "1",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "gray",
        "pipe:1",
    ]));
    let pixels = run(ffmpeg, &args, stdin, lease.as_ref(), STILL_TIMEOUT).await?;
    if pixels.len() as u64 != u64::from(width) * u64::from(height) {
        return Err(EncodeError::Failed(format!(
            "decoded {} pixels of {width}x{height}",
            pixels.len()
        )));
    }
    Ok(())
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Whatever files this process holds open, another user's decrypted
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
        let mut victim = tempfile::NamedTempFile::new().expect("temp");
        std::io::Write::write_all(&mut victim, png.get_ref()).expect("write");
        let path = victim.path().display().to_string();
        let mut scripts = vec![
            format!("ffconcat version 1.0\nfile {path}\n"),
            // Dressed as a QuickTime file's first atom.
            format!("\0\0\0\x08freeffconcat version 1.0\nfile {path}\n"),
        ];
        #[cfg(unix)]
        {
            let fd = std::os::fd::AsRawFd::as_raw_fd(victim.as_file());
            scripts.push(format!("ffconcat version 1.0\nfile {fd}\n"));
            scripts.push(format!(
                "ffconcat version 1.0\nfile /proc/{}/fd/{fd}\n",
                std::process::id()
            ));
        }
        let read = |bytes: Vec<u8>| async move {
            let input = still_input(Container::of(&bytes), Feed::Bytes(bytes), &[])?;
            super::super::derive::decode_input(ffmpeg, input, 640)
                .await
                .map_err(|e| EncodeError::Failed(e.to_string()))
        };
        for script in scripts {
            let decoded = read(script.into_bytes()).await;
            assert!(decoded.is_err(), "ffmpeg read another file: {decoded:?}");
        }
        // The same picture handed over itself is read, streamed.
        let input = still_input(
            Some(Container::Png),
            Feed::Reader(Box::new(std::io::Cursor::new(png.into_inner()))),
            &[],
        )
        .expect("input");
        let decoded = super::super::derive::decode_input(ffmpeg, input, 640)
            .await
            .expect("read");
        assert_eq!((decoded.width(), decoded.height()), (64, 48));
    }
}
