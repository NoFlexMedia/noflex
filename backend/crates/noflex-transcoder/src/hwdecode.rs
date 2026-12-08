// SPDX-License-Identifier: AGPL-3.0-only

//! Decoding on the GPU. A GPU decodes some codecs and depths and not others,
//! and ffmpeg won't say which: asked to decode one it can't, it quietly
//! decodes on the CPU instead for most codecs, and fails outright for AV1,
//! whose only software decoder is a different one. So [`probe`] decodes a
//! short clip of each kind at startup, and only what it proved is decoded on
//! the GPU.

use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use noflex_core::{PixelFormat, VideoCodec};
use tokio::{io::AsyncWriteExt, task::JoinSet};

use crate::{encoder::HwBackend, probe::VideoStreamProbe};

const PROBE_TIMEOUT: Duration = Duration::from_secs(10);

/// A video stream as GPU decoders tell them apart: its codec and bit depth.
/// Only 4:2:0 streams have one, as GPUs rarely decode anything else.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DecodeTarget {
    pub codec: VideoCodec,
    /// 8 or 10.
    pub bit_depth: u8,
}

impl DecodeTarget {
    /// What `video` decodes as; `None` for a stream no GPU decoder is tried
    /// on: not 4:2:0, deeper than 10 bits, or of a format the probe didn't
    /// recognise.
    pub fn of(video: &VideoStreamProbe) -> Option<Self> {
        let bit_depth = match video.pixel_format? {
            PixelFormat::Yuv420p => 8,
            PixelFormat::Yuv420p10le => 10,
            _ => return None,
        };
        Some(Self {
            codec: video.codec,
            bit_depth,
        })
    }
}

/// How ffmpeg decodes on one backend's GPU.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HwAccel {
    /// The `-hwaccel` method.
    pub method: &'static str,
    /// The `-hwaccel_output_format` that keeps decoded frames on the GPU.
    pub frames: &'static str,
}

impl HwBackend {
    /// The decoder on the same GPU as this backend's encoders; `None` where
    /// there's none to use, as for software.
    pub fn hwaccel(self) -> Option<HwAccel> {
        let (method, frames) = match self {
            HwBackend::Software => return None,
            HwBackend::Vaapi => ("vaapi", "vaapi"),
            HwBackend::Nvenc => ("cuda", "cuda"),
            HwBackend::VideoToolbox => ("videotoolbox", "videotoolbox_vld"),
            HwBackend::Mf => ("d3d11va", "d3d11"),
            // Quick Sync and AMF sit on GPUs Linux reaches through VAAPI.
            HwBackend::Qsv | HwBackend::Amf if cfg!(windows) => ("d3d11va", "d3d11"),
            HwBackend::Qsv | HwBackend::Amf => ("vaapi", "vaapi"),
        };
        Some(HwAccel { method, frames })
    }
}

/// What the GPU proved it decodes at startup ([`probe`]). The default
/// decodes nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HwDecoder {
    accel: Option<HwAccel>,
    /// The render node, for VAAPI.
    device: Option<PathBuf>,
    targets: Vec<DecodeTarget>,
}

impl HwDecoder {
    /// A decoder for `targets` through `accel`, as [`probe`] would find it.
    pub fn new(accel: HwAccel, device: Option<PathBuf>, targets: Vec<DecodeTarget>) -> Self {
        Self {
            accel: Some(accel),
            device,
            targets,
        }
    }

    /// What it decodes, in probe order.
    pub fn targets(&self) -> &[DecodeTarget] {
        &self.targets
    }

    /// The decoder `video` gets: `None` when the GPU didn't prove it decodes
    /// it, and it's left to the CPU.
    pub fn accel_for(&self, video: &VideoStreamProbe) -> Option<HwAccel> {
        let target = DecodeTarget::of(video)?;
        self.accel.filter(|_| self.targets.contains(&target))
    }

    /// Input options decoding `video` on the GPU, its frames copied back to
    /// memory for filters on the CPU; empty when [`Self::accel_for`] is
    /// `None`. They go before the `-i` they apply to.
    pub fn input_args(&self, video: &VideoStreamProbe) -> Vec<String> {
        self.accel_for(video)
            .map(|accel| self.args(accel))
            .unwrap_or_default()
    }

    fn args(&self, accel: HwAccel) -> Vec<String> {
        accel.args(self.device.as_deref())
    }
}

impl HwAccel {
    /// `-hwaccel` with its device: `vaapi_device` for VAAPI, the
    /// backend's default otherwise. Frames are copied back to memory unless
    /// `-hwaccel_output_format` follows.
    pub fn args(self, vaapi_device: Option<&Path>) -> Vec<String> {
        let mut args = vec!["-hwaccel".to_string(), self.method.to_string()];
        if self.method == "vaapi" {
            args.extend([
                "-hwaccel_device".to_string(),
                self::vaapi_device(vaapi_device),
            ]);
        }
        args
    }
}

/// The render node to open: the detected one, else the usual first.
pub(crate) fn vaapi_device(device: Option<&Path>) -> String {
    device
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "/dev/dri/renderD128".to_string())
}

/// The kinds [`probe`] tries, with the software encoders that can make a
/// clip of each, best first. H.264 is only tried at 8 bits: hardly a GPU
/// decodes its 10-bit profile.
const CANDIDATES: [(VideoCodec, u8, &[&str]); 8] = [
    (VideoCodec::H264, 8, &["libx264"]),
    (VideoCodec::H265, 8, &["libx265"]),
    (VideoCodec::H265, 10, &["libx265"]),
    (VideoCodec::Av1, 8, &["libsvtav1", "libaom-av1", "librav1e"]),
    (
        VideoCodec::Av1,
        10,
        &["libsvtav1", "libaom-av1", "librav1e"],
    ),
    (VideoCodec::Vp9, 8, &["libvpx-vp9"]),
    (VideoCodec::Vp9, 10, &["libvpx-vp9"]),
    (VideoCodec::Mpeg2, 8, &["mpeg2video"]),
];

/// What `backend`'s GPU decodes, by decoding a clip of each kind in
/// [`CANDIDATES`] that one of `encoders` (`ffmpeg -encoders`) can make. A
/// kind none can make is left to the CPU. The decode keeps its frames on the
/// GPU and passes them through a hardware-only filter (`scale_vaapi` on VAAPI,
/// `hwdownload` elsewhere), which only succeeds for frames the GPU decoded:
/// ffmpeg's fallback to the CPU hands back frames already in memory, which
/// the filter refuses. Never fails; a broken ffmpeg decodes nothing.
pub async fn probe(
    ffmpeg: &Path,
    encoders: &[String],
    backend: HwBackend,
    vaapi_device: Option<&Path>,
) -> HwDecoder {
    let Some(accel) = backend.hwaccel() else {
        return HwDecoder::default();
    };
    let decoder = HwDecoder {
        accel: Some(accel),
        device: vaapi_device.map(Path::to_path_buf),
        targets: Vec::new(),
    };
    let mut probes = JoinSet::new();
    for (order, (codec, bit_depth, makers)) in CANDIDATES.into_iter().enumerate() {
        let Some(maker) = makers
            .iter()
            .find(|maker| encoders.iter().any(|name| name == *maker))
        else {
            continue;
        };
        let ffmpeg = ffmpeg.to_path_buf();
        let hwaccel = decoder.args(accel);
        probes.spawn(async move {
            let target = DecodeTarget { codec, bit_depth };
            let decodes = match make_clip(&ffmpeg, maker, bit_depth, &[]).await {
                Some(clip) => decodes_on_gpu(&ffmpeg, &hwaccel, accel, bit_depth, clip).await,
                None => false,
            };
            (order, decodes.then_some(target))
        });
    }
    let mut proven: Vec<(usize, DecodeTarget)> = probes
        .join_all()
        .await
        .into_iter()
        .filter_map(|(order, target)| Some((order, target?)))
        .collect();
    proven.sort_by_key(|(order, _)| *order);
    HwDecoder {
        targets: proven.into_iter().map(|(_, target)| target).collect(),
        ..decoder
    }
}

/// A quarter second of test picture from `encoder` at `bit_depth`, as
/// Matroska bytes. `extra` goes after the encoder's own options.
pub(crate) async fn make_clip(
    ffmpeg: &Path,
    encoder: &str,
    bit_depth: u8,
    extra: &[&str],
) -> Option<Vec<u8>> {
    let pix_fmt = if bit_depth == 10 {
        "yuv420p10le"
    } else {
        "yuv420p"
    };
    let speed: &[&str] = match encoder {
        "libx264" => &["-preset", "ultrafast"],
        "libx265" => &["-preset", "ultrafast", "-x265-params", "log-level=none"],
        "libsvtav1" => &["-preset", "12"],
        "libaom-av1" => &["-cpu-used", "8"],
        "librav1e" => &["-speed", "10"],
        "libvpx-vp9" => &["-deadline", "realtime", "-cpu-used", "8"],
        _ => &[],
    };
    let output = tokio::process::Command::new(ffmpeg)
        .args(["-hide_banner", "-loglevel", "error", "-nostdin"])
        // Intel's driver crashes decoding 10-bit AV1 this small, and handles
        // 640x360 as it does films.
        .args(["-f", "lavfi", "-i", "testsrc2=s=640x360:r=24:d=0.25"])
        .args(["-pix_fmt", pix_fmt, "-c:v", encoder])
        .args(speed)
        .args(extra)
        .args(["-f", "matroska", "pipe:1"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .output();
    match tokio::time::timeout(PROBE_TIMEOUT, output).await {
        Ok(Ok(output)) if output.status.success() && !output.stdout.is_empty() => {
            Some(output.stdout)
        }
        _ => None,
    }
}

/// Hardware-only filter proving frames stayed on the GPU. Intel's iHD driver
/// segfaults when `hwdownload` (`vaSyncSurface`) in the filter thread races
/// `vaDestroyContext` as the decoder thread hits EOF on HEVC
/// (intel/media-driver#2091); `scale_vaapi` keeps frames on VAAPI surfaces
/// and still rejects CPU-fallback frames without calling `vaSyncSurface` from
/// the filter thread.
fn probe_filter(accel: HwAccel, bit_depth: u8) -> &'static str {
    match (accel.method, bit_depth) {
        ("vaapi", 10) => "scale_vaapi=format=p010",
        ("vaapi", _) => "scale_vaapi=format=nv12",
        (_, 10) => "hwdownload,format=p010",
        _ => "hwdownload,format=nv12",
    }
}

/// Whether decoding `clip` with `hwaccel` leaves its frames on the GPU.
async fn decodes_on_gpu(
    ffmpeg: &Path,
    hwaccel: &[String],
    accel: HwAccel,
    bit_depth: u8,
    clip: Vec<u8>,
) -> bool {
    let filter = probe_filter(accel, bit_depth);
    let child = tokio::process::Command::new(ffmpeg)
        .args(["-hide_banner", "-loglevel", "error", "-nostdin"])
        .args(hwaccel)
        .args(["-hwaccel_output_format", accel.frames])
        .args(["-f", "matroska", "-i", "pipe:0", "-vf", filter])
        .args(["-f", "null", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn();
    let Ok(mut child) = child else {
        return false;
    };
    let run = async {
        if let Some(mut stdin) = child.stdin.take() {
            // A decoder that gives up early closes the pipe; its exit says so.
            let _ = stdin.write_all(&clip).await;
        }
        child.wait().await
    };
    matches!(
        tokio::time::timeout(PROBE_TIMEOUT, run).await,
        Ok(Ok(status)) if status.success()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video(codec: VideoCodec, pixel_format: Option<PixelFormat>) -> VideoStreamProbe {
        VideoStreamProbe {
            codec,
            codec_name: String::new(),
            profile: None,
            level: None,
            width: 3840,
            height: 2160,
            bit_depth: None,
            pixel_format,
            frame_rate: None,
            color_space: None,
            transfer: None,
            matrix: None,
            dovi_profile: None,
            side_data: Default::default(),
        }
    }

    #[test]
    fn only_proven_kinds_decode_on_the_gpu() {
        let decoder = HwDecoder::new(
            HwBackend::Vaapi.hwaccel().expect("vaapi decodes"),
            Some(PathBuf::from("/dev/dri/renderD129")),
            vec![DecodeTarget {
                codec: VideoCodec::Av1,
                bit_depth: 10,
            }],
        );
        let av1_10 = video(VideoCodec::Av1, Some(PixelFormat::Yuv420p10le));
        assert_eq!(
            decoder.input_args(&av1_10),
            [
                "-hwaccel",
                "vaapi",
                "-hwaccel_device",
                "/dev/dri/renderD129"
            ]
        );
        // The same codec at another depth, 4:4:4, or an unknown format would
        // fail on the GPU, or for AV1 fail outright.
        for other in [
            video(VideoCodec::Av1, Some(PixelFormat::Yuv420p)),
            video(VideoCodec::Av1, Some(PixelFormat::Yuv444p10le)),
            video(VideoCodec::Av1, None),
            video(VideoCodec::H265, Some(PixelFormat::Yuv420p10le)),
        ] {
            assert!(decoder.input_args(&other).is_empty(), "{other:?}");
        }
        assert!(HwDecoder::default().input_args(&av1_10).is_empty());
    }

    #[tokio::test]
    async fn a_missing_ffmpeg_decodes_nothing() {
        let encoders = ["libx264".to_string(), "libx265".to_string()];
        let decoder = probe(
            Path::new("/nonexistent/noflex-ffmpeg-probe"),
            &encoders,
            HwBackend::Vaapi,
            None,
        )
        .await;
        assert!(decoder.targets().is_empty());
        assert!(
            probe(Path::new("ffmpeg"), &encoders, HwBackend::Software, None)
                .await
                .targets()
                .is_empty()
        );
    }

    #[test]
    fn probe_filter_keeps_vaapi_on_surfaces_and_downloads_elsewhere() {
        let vaapi = HwBackend::Vaapi.hwaccel().expect("vaapi decodes");
        assert_eq!(probe_filter(vaapi, 8), "scale_vaapi=format=nv12");
        assert_eq!(probe_filter(vaapi, 10), "scale_vaapi=format=p010");

        let cuda = HwBackend::Nvenc.hwaccel().expect("cuda decodes");
        assert_eq!(probe_filter(cuda, 8), "hwdownload,format=nv12");
        assert_eq!(probe_filter(cuda, 10), "hwdownload,format=p010");
    }
}
