// SPDX-License-Identifier: AGPL-3.0-only

//! A library's videos: what ffprobe says of one, the frame that stands for
//! it, and its storage-saver copy.
//!
//! A video is read as the transcoder reads a library's files
//! ([`ProbeReport`]), and the report is kept in its file's `probe_json` with
//! the RFC 6381 codecs a browser is asked about ([`VideoProbe::stored`]).
//!
//! A copy is made in AV1 or H.264, on the processor or the graphics
//! hardware, as its library chose within what the administrator allows
//! ([`CopyEncoder`], [`VideoEncoders`]). Which videos get one
//! ([`VideoProbe::copy`], `docs/IMAGE_ENCODING.md#optimized-videos`):
//!
//! - Never one already in the copy's codec or a more efficient one, nor an
//!   HDR video as H.264, which would lose its HDR.
//! - H.264 and VP9, which everything plays, only from [`COPY_FROM_BPP`]
//!   bits a pixel ([`COPY_FROM_BPP_H264`] for an H.264 copy), and the copy
//!   is kept only at two thirds of the original's size or less: a phone's
//!   video, at about 0.1 bits a pixel, seldom allows it.
//! - Anything else (HEVC, which Firefox and many browsers can't play, and
//!   older codecs: MJPEG, MPEG-2, ProRes, DV) is converted, and the copy
//!   kept whenever it's smaller than the original.
//!
//! A browser that can't play what's kept is sent it transcoded live by the
//! stream stack.

use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use image::RgbImage;
use noflex_core::VideoCodec;
use noflex_storage::{PhotoVideoEffort, PhotoVideoEncoders, PhotoVideoEncoding};
use noflex_transcoder::{
    Encoder, HwDetect, ProbeReport, encoder::HwBackend, hls, hwdetect::encoder_works,
    probe::map_audio_codec,
};
use tokio::io::AsyncReadExt as _;

use super::{
    encode::{EncodeError, Input, run, video_input},
    loopback::Lease,
};

/// SVT-AV1's CRF: with its visual-quality tune, it keeps phones' video at
/// about SSIMULACRA2 80 against itself (`docs/IMAGE_ENCODING.md`).
pub const VIDEO_CRF: u8 = 20;
/// SVT-AV1's tune: 0 is visual quality, which holds a clip's worst frames
/// up where PSNR's lets them sag.
const VIDEO_TUNE: u8 = 0;
/// x264's CRF: H.264's usual "looks like the source", which an H.264 copy
/// needs as its codec spends about twice AV1's bits for the same picture.
pub const H264_CRF: u8 = 18;
/// Seconds between the copy's keyframes, so a seek decodes at most this much.
const KEYFRAME_SECONDS: u8 = 2;
/// Bits a pixel an H.264 or VP9 source needs before an AV1 copy is worth
/// making: below it, no H.264 measured, and no phone's HEVC, came out at
/// two thirds of its size.
pub const COPY_FROM_BPP: f64 = 0.3;
/// The same for an H.264 copy of H.264: twice [`COPY_FROM_BPP`], as H.264
/// needs about twice AV1's bits for the same picture.
pub const COPY_FROM_BPP_H264: f64 = 0.6;
/// The most a copy's video spends, against its source's bits a second, so
/// a hard clip isn't encoded far past its original only to be thrown away.
pub const CAP_OF_SOURCE: f64 = 0.8;
/// The same for a conversion, which is kept up to its original's size.
pub const CAP_OF_CONVERTED: f64 = 1.0;
/// The copy's Opus, per channel, when its audio isn't AAC.
const OPUS_BPS_PER_CHANNEL: u32 = 80_000;

const PROBE_TIMEOUT: Duration = Duration::from_secs(300);
const POSTER_TIMEOUT: Duration = Duration::from_secs(300);
const VIDEO_TIMEOUT: Duration = Duration::from_secs(6 * 60 * 60);

/// A video's picture as shown.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VideoShape {
    /// Rotation applied.
    pub width: u32,
    pub height: u32,
    pub hdr: bool,
    pub seconds: f64,
}

/// What ffprobe says of a video.
#[derive(Debug, Clone)]
pub struct VideoProbe {
    pub shape: VideoShape,
    /// Its streams, as a library file's are read, the picture's size as
    /// shown.
    pub report: ProbeReport,
    /// The video stream's bits a second, or the whole file's where the
    /// container doesn't say.
    pub bit_rate: Option<u64>,
    /// Frames a second on average.
    pub frame_rate: Option<f64>,
    /// Whether it keeps Apple's QuickTime keys (`com.apple.quicktime.*`):
    /// when and where an iPhone took it, which only they say.
    pub apple_keys: bool,
}

/// Whether a video gets a copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyPlan {
    /// A copy, kept if it comes out small enough to stand in
    /// ([`CopyPlan::keeps`]).
    Copy {
        /// It converts a codec few browsers play, or an old one: kept
        /// whenever it's smaller, rather than at two thirds.
        converts: bool,
    },
    /// None, for this reason: the original is kept as it is.
    Keep(&'static str),
}

impl CopyPlan {
    /// Whether a copy of `copy` bytes stands in for an `original` of its
    /// bytes, as this plan says.
    pub fn keeps(self, copy: u64, original: u64) -> bool {
        match self {
            Self::Copy { converts: true } => copy < original,
            Self::Copy { converts: false } => copy.saturating_mul(3) <= original.saturating_mul(2),
            Self::Keep(_) => false,
        }
    }

    /// What its copy spends at most, against its source's bits a second.
    fn cap(self) -> f64 {
        match self {
            Self::Copy { converts: true } => CAP_OF_CONVERTED,
            _ => CAP_OF_SOURCE,
        }
    }
}

impl VideoProbe {
    /// Read ffprobe's `-show_streams -show_format -of json`.
    ///
    /// # Errors
    /// [`EncodeError::Failed`] when it has no video stream.
    pub fn from_json(json: serde_json::Value) -> Result<Self, EncodeError> {
        let stream = json["streams"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|s| s["codec_type"] == "video" && s["disposition"]["attached_pic"] != 1)
            .cloned()
            .ok_or_else(|| EncodeError::Failed("no video stream".into()))?;
        let rotation = stream["side_data_list"]
            .as_array()
            .into_iter()
            .flatten()
            .find_map(|d| d["rotation"].as_f64())
            .unwrap_or(0.0)
            .round() as i64;
        let frame_rate = ["avg_frame_rate", "r_frame_rate"]
            .iter()
            .find_map(|key| ratio(stream[*key].as_str()?));
        let bit_rate = number(&stream["bit_rate"]).or_else(|| number(&json["format"]["bit_rate"]));
        let mut report = ProbeReport::from_ffprobe_json(json.clone())
            .map_err(|e| EncodeError::Failed(e.to_string()))?;
        let video = report
            .video
            .as_mut()
            .ok_or_else(|| EncodeError::Failed("no video stream".into()))?;
        // As shown: ffmpeg turns a picture upright before any filter, so a
        // transcode sizes it by these.
        if rotation.rem_euclid(180) == 90 {
            std::mem::swap(&mut video.width, &mut video.height);
        }
        let transfer = stream["color_transfer"].as_str().unwrap_or_default();
        let shape = VideoShape {
            width: video.width,
            height: video.height,
            hdr: matches!(transfer, "smpte2084" | "arib-std-b67"),
            seconds: report.duration_ms.unwrap_or(0) as f64 / 1000.0,
        };
        let apple_keys = json["format"]["tags"]
            .as_object()
            .is_some_and(|tags| tags.keys().any(|k| k.starts_with("com.apple.quicktime.")));
        Ok(Self {
            shape,
            report,
            bit_rate,
            frame_rate,
            apple_keys,
        })
    }

    /// Bits a pixel a frame: what a codec spends, whatever the size.
    pub fn bits_per_pixel(&self) -> Option<f64> {
        let video = self.report.video.as_ref()?;
        let pixels = f64::from(video.width) * f64::from(video.height);
        let rate = self.bit_rate? as f64 / self.frame_rate.filter(|f| *f > 0.0)?;
        (pixels > 0.0).then(|| rate / pixels)
    }

    /// Whether to make a copy in `codec` (AV1 or H.264).
    ///
    /// None of a video already in `codec` or a more efficient one: a copy
    /// would be the same picture at a lower quality, or larger. None as
    /// H.264 of HDR, which it would lose. H.264 and VP9, which everything
    /// plays, only from [`COPY_FROM_BPP`] (or [`COPY_FROM_BPP_H264`]) bits a
    /// pixel up, as below it a copy saves too little to stand in for it.
    /// Anything else is converted.
    pub fn copy(&self, codec: VideoCodec) -> CopyPlan {
        let source = self.report.video.as_ref().map(|v| v.codec);
        let sparse = |from: f64| self.bits_per_pixel().is_some_and(|bpp| bpp < from);
        if codec == VideoCodec::Av1 {
            return match source {
                Some(VideoCodec::Av1) => CopyPlan::Keep("already AV1"),
                Some(VideoCodec::H264 | VideoCodec::Vp9) if sparse(COPY_FROM_BPP) => {
                    CopyPlan::Keep("already few bits a pixel")
                }
                Some(VideoCodec::H264 | VideoCodec::Vp9) => CopyPlan::Copy { converts: false },
                _ => CopyPlan::Copy { converts: true },
            };
        }
        if self.shape.hdr {
            return CopyPlan::Keep("HDR, which an H.264 copy loses");
        }
        match source {
            Some(VideoCodec::H265 | VideoCodec::Vp9 | VideoCodec::Av1 | VideoCodec::Vvc) => {
                CopyPlan::Keep("already in a more efficient codec than H.264")
            }
            Some(VideoCodec::H264) if sparse(COPY_FROM_BPP_H264) => {
                CopyPlan::Keep("already few bits a pixel")
            }
            Some(VideoCodec::H264) => CopyPlan::Copy { converts: false },
            _ => CopyPlan::Copy { converts: true },
        }
    }

    /// The audio stream a copy keeps: the first ffmpeg can name, so one it
    /// can't decode (an iPhone's spatial APAC track) is passed over.
    fn audio(&self) -> Option<&noflex_transcoder::AudioStreamProbe> {
        self.report
            .audio
            .iter()
            .find(|a| !matches!(a.codec.as_str(), "" | "none" | "unknown"))
    }

    /// RFC 6381 names for the video and the audio a copy keeps, as a
    /// browser's `canPlayType` takes them (`hvc1.2.4.L153.B0,mp4a.40.2`);
    /// `None` when either can't be named.
    pub fn codecs(&self) -> Option<String> {
        let video = self.report.video.as_ref()?;
        let mut codecs = vec![hls::video_codec_string(
            video.codec,
            video.profile,
            video.level,
            video.bit_depth,
        )?];
        if let Some(audio) = self.audio() {
            codecs.push(match audio.codec.as_str() {
                "alac" => "alac".to_string(),
                name => hls::audio_codec_string(map_audio_codec(name)?, audio.profile.as_deref())?
                    .to_string(),
            });
        }
        Some(codecs.join(","))
    }

    /// What's kept in the file's `probe_json`: the transcoder's report, with
    /// [`codecs`](Self::codecs) beside it as `codecs`.
    pub fn stored(&self) -> serde_json::Value {
        let mut value = serde_json::to_value(&self.report).unwrap_or_default();
        if let (Some(object), Some(codecs)) = (value.as_object_mut(), self.codecs()) {
            object.insert("codecs".into(), codecs.into());
        }
        value
    }
}

/// `"30000/1001"` as a number; `None` for `0/0`.
fn ratio(text: &str) -> Option<f64> {
    let (n, d) = text.split_once('/')?;
    let (n, d): (f64, f64) = (n.parse().ok()?, d.parse().ok()?);
    (d > 0.0 && n > 0.0).then_some(n / d)
}

/// ffprobe's numbers come as strings.
fn number(value: &serde_json::Value) -> Option<u64> {
    value
        .as_u64()
        .or_else(|| value.as_str()?.parse().ok())
        .filter(|n| *n > 0)
}

/// Probe the video `lease` lends.
pub async fn probe_video(ffprobe: &Path, lease: &Lease) -> Result<VideoProbe, EncodeError> {
    let mut command = crate::subprocess::background_command(ffprobe);
    lease.hand_to(&mut command);
    command
        .args([
            "-v",
            "error",
            "-show_streams",
            "-show_format",
            "-of",
            "json",
        ])
        .args(video_input(lease))
        .stdin(Stdio::null())
        .kill_on_drop(true);
    let output = tokio::time::timeout(PROBE_TIMEOUT, command.output())
        .await
        .map_err(|_| EncodeError::Timeout)??;
    if !output.status.success() {
        return Err(EncodeError::Failed(
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ));
    }
    let json =
        serde_json::from_slice(&output.stdout).map_err(|e| EncodeError::Failed(e.to_string()))?;
    VideoProbe::from_json(json)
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
    let stdout = run(ffmpeg, &args, Input::Nothing, Some(lease), POSTER_TIMEOUT).await?;
    crate::subprocess::frame(&stdout)
        .map_err(|e| EncodeError::Failed(e.to_string()))?
        .ok_or_else(|| EncodeError::Failed("no frame".into()))
}

/// The encoders this server makes video copies with: hardware once it has
/// encoded a frame, on the backend the transcoder resolved.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VideoEncoders {
    pub av1_hardware: Option<Encoder>,
    pub h264_hardware: Option<Encoder>,
    pub av1_software: bool,
    pub h264_software: bool,
    /// The render node a VAAPI encoder opens.
    pub vaapi_device: Option<PathBuf>,
}

impl VideoEncoders {
    /// SVT-AV1 and x264 alone.
    pub fn software() -> Self {
        Self {
            av1_software: true,
            h264_software: true,
            ..Self::default()
        }
    }

    /// What `det` found ffmpeg has, with hardware on `backend` proven by
    /// encoding a frame. VideoToolbox and Media Foundation aren't used: the
    /// one has no AV1 encoder, and neither has a constant-quality mode
    /// that holds across their hardware.
    pub async fn detect(ffmpeg: &Path, backend: HwBackend, det: &HwDetect) -> Self {
        let built = |encoder: Encoder| det.encoders.iter().any(|n| n == encoder.video_flag());
        let vaapi_device = det.vaapi_device.clone();
        let hardware = |codec| {
            let encoder = crate::hwaccel::pick_encoder(backend, codec);
            let usable = encoder.is_hardware()
                && !matches!(backend, HwBackend::VideoToolbox | HwBackend::Mf)
                && built(encoder);
            let device = vaapi_device.clone();
            async move {
                (usable && encoder_works(ffmpeg, encoder, device.as_deref()).await)
                    .then_some(encoder)
            }
        };
        let av1_hardware = hardware(VideoCodec::Av1).await;
        let h264_hardware = hardware(VideoCodec::H264).await;
        Self {
            av1_hardware,
            h264_hardware,
            av1_software: built(Encoder::SoftwareAv1),
            h264_software: built(Encoder::Software264),
            vaapi_device,
        }
    }

    /// What libraries are offered, for the API.
    pub fn summary(&self) -> PhotoVideoEncoders {
        PhotoVideoEncoders {
            av1_hardware: self
                .av1_hardware
                .map(|e| hardware_name(e.backend()).to_string()),
            h264_hardware: self
                .h264_hardware
                .map(|e| hardware_name(e.backend()).to_string()),
            av1_software: self.av1_software,
            h264_software: self.h264_software,
        }
    }

    /// What makes copies as `encoding` at `effort`; `None` when it keeps
    /// originals or doesn't run here.
    pub fn encoder(
        &self,
        encoding: PhotoVideoEncoding,
        effort: PhotoVideoEffort,
    ) -> Option<CopyEncoder> {
        let encoder = match encoding {
            PhotoVideoEncoding::Av1Hardware => self.av1_hardware?,
            PhotoVideoEncoding::H264Hardware => self.h264_hardware?,
            PhotoVideoEncoding::Av1Software if self.av1_software => Encoder::SoftwareAv1,
            PhotoVideoEncoding::H264Software if self.h264_software => Encoder::Software264,
            _ => return None,
        };
        Some(CopyEncoder {
            encoder,
            effort,
            vaapi_device: self.vaapi_device.clone(),
        })
    }
}

/// The hardware a backend names, as an administrator knows it.
fn hardware_name(backend: HwBackend) -> &'static str {
    match backend {
        HwBackend::Nvenc => "NVIDIA NVENC",
        HwBackend::Qsv => "Intel Quick Sync",
        HwBackend::Vaapi => "VA-API",
        HwBackend::Amf => "AMD AMF",
        HwBackend::VideoToolbox => "VideoToolbox",
        HwBackend::Mf => "Media Foundation",
        HwBackend::Software => "processor",
    }
}

/// The encoder making a copy, and how hard it works.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyEncoder {
    /// SVT-AV1, x264, or an AV1 or H.264 hardware encoder.
    pub encoder: Encoder,
    /// Applies to SVT-AV1 and x264; hardware runs at its best quality.
    pub effort: PhotoVideoEffort,
    pub vaapi_device: Option<PathBuf>,
}

impl CopyEncoder {
    /// The codec it makes.
    pub fn codec(&self) -> VideoCodec {
        match self.encoder {
            Encoder::SoftwareAv1
            | Encoder::VaapiAv1
            | Encoder::NvencAv1
            | Encoder::QsvAv1
            | Encoder::AmfAv1 => VideoCodec::Av1,
            _ => VideoCodec::H264,
        }
    }

    /// SVT-AV1's preset: preset 4 is about 7% smaller than 6 for half again
    /// its time, and 8 about 10% larger in 60% of it
    /// (`docs/IMAGE_ENCODING.md#effort`). 10 and up are meant for tooling
    /// and may show artifacts.
    fn svt_preset(&self) -> u8 {
        match self.effort {
            PhotoVideoEffort::Quick => 8,
            PhotoVideoEffort::Balanced => 6,
            PhotoVideoEffort::Thorough => 4,
        }
    }

    /// x264's preset.
    fn x264_preset(&self) -> &'static str {
        match self.effort {
            PhotoVideoEffort::Quick => "veryfast",
            PhotoVideoEffort::Balanced => "medium",
            PhotoVideoEffort::Thorough => "slower",
        }
    }

    /// What goes before the input: the device a VAAPI or Quick Sync encoder
    /// opens.
    pub fn global_args(&self) -> Vec<String> {
        self.encoder.extra_args(self.vaapi_device.as_deref())
    }

    /// The video's encoding options for a copy of a `hdr` picture, spending
    /// at most `cap_kbps`.
    fn video_args(&self, hdr: bool, cap_kbps: Option<u64>) -> Vec<String> {
        let mut args: Vec<String> = vec!["-c:v".into(), self.encoder.video_flag().into()];
        let push = |args: &mut Vec<String>, items: &[&str]| {
            args.extend(items.iter().map(|s| (*s).to_string()));
        };
        let av1 = self.codec() == VideoCodec::Av1;
        // Hardware keeps 10 bits only for HDR, which needs them: an 8-bit
        // frame is what every encoder here proved it takes.
        let ten_bit = av1 && hdr;
        match self.encoder {
            Encoder::SoftwareAv1 => {
                push(&mut args, &["-pix_fmt", "yuv420p10le", "-preset"]);
                args.push(self.svt_preset().to_string());
                args.extend(["-crf".into(), VIDEO_CRF.to_string()]);
                let mut params = format!("tune={VIDEO_TUNE}:keyint={KEYFRAME_SECONDS}s");
                // Capped CRF: a source too sparse for the CRF's quality
                // isn't copied larger than it, only a little less sharp.
                if let Some(kbps) = cap_kbps {
                    params.push_str(&format!(":mbr={kbps}"));
                }
                args.extend(["-svtav1-params".into(), params]);
                return args;
            }
            Encoder::Software264 => {
                push(&mut args, &["-pix_fmt", "yuv420p", "-preset"]);
                args.push(self.x264_preset().into());
                args.extend(["-crf".into(), H264_CRF.to_string()]);
                push_cap(&mut args, cap_kbps);
            }
            _ => match self.encoder.backend() {
                HwBackend::Nvenc => {
                    let format = if ten_bit { "p010le" } else { "yuv420p" };
                    push(&mut args, &["-pix_fmt", format]);
                    // Its best preset, with the look-ahead and adaptive
                    // quantization a constant-quality encode leans on.
                    push(
                        &mut args,
                        &[
                            "-preset",
                            "p7",
                            "-tune",
                            "hq",
                            "-rc",
                            "vbr",
                            "-b:v",
                            "0",
                            "-rc-lookahead",
                            "32",
                            "-spatial-aq",
                            "1",
                            "-temporal-aq",
                            "1",
                            "-cq",
                        ],
                    );
                    args.push(hardware_quality(self.encoder).to_string());
                    push_cap(&mut args, cap_kbps);
                }
                // Intel's ICQ takes its own 1-51 scale whatever the codec on
                // some drivers and refuses AV1's on others; a constant
                // quantizer means the same everywhere. `-q:v` makes Quick
                // Sync's constant.
                HwBackend::Qsv => {
                    let format = if ten_bit { "p010le" } else { "nv12" };
                    push(
                        &mut args,
                        &["-pix_fmt", format, "-preset", "veryslow", "-q:v"],
                    );
                    args.push(hardware_quality(self.encoder).to_string());
                }
                HwBackend::Vaapi => {
                    let format = if ten_bit { "p010" } else { "nv12" };
                    args.extend(["-vf".into(), format!("format={format},hwupload")]);
                    push(&mut args, &["-rc_mode", "CQP", "-global_quality"]);
                    args.push(hardware_quality(self.encoder).to_string());
                }
                _ => {
                    let format = if ten_bit { "p010le" } else { "nv12" };
                    push(
                        &mut args,
                        &[
                            "-pix_fmt",
                            format,
                            "-quality",
                            "quality",
                            "-rc",
                            "qvbr",
                            "-qvbr_quality_level",
                        ],
                    );
                    args.push(hardware_quality(self.encoder).to_string());
                    push_cap(&mut args, cap_kbps);
                }
            },
        }
        if !av1 {
            push(&mut args, &["-profile:v", "high"]);
        }
        args.extend([
            "-force_key_frames".into(),
            format!("expr:gte(t,n_forced*{KEYFRAME_SECONDS})"),
        ]);
        push(&mut args, self.encoder.forced_keyframe_args());
        args
    }
}

/// A hardware encoder's quality, on its own scale, at SVT-AV1's
/// [`VIDEO_CRF`] for AV1 and x264's [`H264_CRF`] for H.264 by SSIMULACRA2
/// (`docs/IMAGE_ENCODING.md#hardware`).
fn hardware_quality(encoder: Encoder) -> u8 {
    match encoder {
        // Measured on an Arc A380. A constant quantizer has no adaptive
        // quantization, so matching SVT-AV1's CRF 20 takes AV1's index 40,
        // not the 80 its CRF maps to, and Quick Sync's `-q:v` (raised on
        // B-frames) 20.
        Encoder::VaapiAv1 => 40,
        Encoder::QsvAv1 => 20,
        Encoder::Qsv264 | Encoder::Vaapi264 => 18,
        // Unmeasured: NVENC's `-cq` (0-63 for AV1) and AMF's QVBR level
        // (1-51), which adapt their quantizers, from their documented
        // ranges.
        Encoder::NvencAv1 => 24,
        Encoder::Nvenc264 => 21,
        Encoder::AmfAv1 => 24,
        _ => 21,
    }
}

/// A rate cap on a constant-quality encode, with the buffer it's kept over.
fn push_cap(args: &mut Vec<String>, cap_kbps: Option<u64>) {
    if let Some(kbps) = cap_kbps {
        args.extend([
            "-maxrate".into(),
            format!("{kbps}k"),
            "-bufsize".into(),
            format!("{}k", kbps * 2),
        ]);
    }
}

/// The options making `encoder`'s copy of `probe`'s video as `plan` says,
/// after its input.
///
/// The picture is turned upright and keeps its colour (an HDR video stays
/// 10-bit HLG or PQ in AV1, with its mastering metadata), its frame times and
/// its size; Dolby Vision's dynamic metadata goes, leaving the HLG or HDR10
/// it was built on. AAC is kept as it is; other audio becomes Opus. When
/// and where it was taken carries over, Apple's keys included.
pub fn copy_args(probe: &VideoProbe, encoder: &CopyEncoder, plan: CopyPlan) -> Vec<String> {
    let mut args: Vec<String> = ["-map", "0:v:0"].map(String::from).to_vec();
    let audio = probe.audio();
    if let Some(audio) = audio {
        args.extend(["-map".into(), format!("0:{}", audio.index)]);
    }
    args.extend(
        [
            "-map_metadata",
            "0",
            // What the original's container said of itself isn't the copy's.
            "-metadata",
            "major_brand=",
            "-metadata",
            "minor_version=",
            "-metadata",
            "compatible_brands=",
            "-metadata",
            "encoder=",
            "-fps_mode",
            "passthrough",
            // The encoder otherwise counts time in the frame rate's ticks,
            // which moves a phone's uneven frames (90 kHz on Android) onto
            // an even grid and drifts them from their sound.
            "-enc_time_base:v",
            "demux",
        ]
        .map(String::from),
    );
    let cap = probe
        .bit_rate
        .map(|rate| ((rate as f64 * plan.cap() / 1000.0).round() as u64).max(1));
    args.extend(encoder.video_args(probe.shape.hdr, cap));
    match audio {
        Some(audio) if audio.codec == "aac" => args.extend(["-c:a".into(), "copy".into()]),
        Some(audio) => {
            let channels = u32::from(audio.channels.clamp(1, 8));
            args.extend([
                "-c:a".into(),
                "libopus".into(),
                "-b:a".into(),
                (OPUS_BPS_PER_CHANNEL * channels).to_string(),
            ]);
            if channels > 2 {
                args.extend(["-mapping_family".into(), "1".into()]);
            }
        }
        None => {}
    }
    // Apple's keys go in as QuickTime's `mdta` keys, which carry every
    // other tag too; anything else keeps MP4's own boxes alone.
    let mut flags = "+frag_keyframe+empty_moov+default_base_moof".to_string();
    if probe.apple_keys {
        flags.push_str("+use_metadata_tags");
    }
    args.extend(["-movflags".into(), flags]);
    args.extend(["-f", "mp4", "pipe:1"].map(String::from));
    args
}

/// Encode the video `lease` lends as [`copy_args`] says, in fragmented MP4,
/// handing each piece of it to `sink` as it comes.
pub async fn video_copy(
    ffmpeg: &Path,
    lease: &Lease,
    probe: &VideoProbe,
    encoder: &CopyEncoder,
    plan: CopyPlan,
    mut sink: impl FnMut(&[u8]) -> std::io::Result<()>,
) -> Result<(), EncodeError> {
    let mut command = crate::subprocess::background_command(ffmpeg);
    lease.hand_to(&mut command);
    command
        // SVT-AV1 prints its settings to stderr unless told not to.
        .env("SVT_LOG", "1")
        .args(["-nostdin", "-hide_banner", "-loglevel", "error"])
        .args(encoder.global_args())
        .args(video_input(lease))
        .args(copy_args(probe, encoder, plan))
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

    /// What the pinned ffprobe says of an iPhone's portrait Dolby Vision 8.4
    /// clip (HLG underneath, turned by its matrix), trimmed to what's read,
    /// with a spatial audio track ffmpeg can't name after its AAC.
    fn iphone_dv() -> serde_json::Value {
        serde_json::json!({
            "streams": [
                {"index": 0, "codec_name": "hevc", "profile": "Main 10", "codec_type": "video",
                 "width": 1920, "height": 1080, "pix_fmt": "yuv420p10le", "level": 120,
                 "color_space": "bt2020nc", "color_transfer": "arib-std-b67",
                 "color_primaries": "bt2020", "r_frame_rate": "30/1",
                 "avg_frame_rate": "30/1", "bit_rate": "7877232",
                 "disposition": {"default": 1, "attached_pic": 0},
                 "side_data_list": [
                     {"side_data_type": "DOVI configuration record", "dv_version_major": 1,
                      "dv_version_minor": 0, "dv_profile": 8, "dv_level": 4,
                      "rpu_present_flag": 1, "el_present_flag": 0, "bl_present_flag": 1,
                      "dv_bl_signal_compatibility_id": 4},
                     {"side_data_type": "Display Matrix", "rotation": -90}]},
                {"index": 1, "codec_name": "none", "codec_type": "audio",
                 "sample_rate": "48000", "channels": 4},
                {"index": 2, "codec_name": "aac", "profile": "LC", "codec_type": "audio",
                 "sample_rate": "48000", "channels": 2, "bit_rate": "69704"}
            ],
            "format": {"format_name": "mov,mp4,m4a,3gp,3g2,mj2", "duration": "3.000000",
                       "bit_rate": "7961050",
                       "tags": {"com.apple.quicktime.creationdate": "2026-07-04T18:30:12+0200"}}
        })
    }

    fn svt(effort: PhotoVideoEffort) -> CopyEncoder {
        VideoEncoders::software()
            .encoder(PhotoVideoEncoding::Av1Software, effort)
            .expect("SVT-AV1")
    }

    fn args(probe: &VideoProbe, encoder: &CopyEncoder) -> String {
        copy_args(probe, encoder, probe.copy(encoder.codec())).join(" ")
    }

    #[test]
    fn reads_an_iphone_clip_upright_with_its_codecs() {
        let probe = VideoProbe::from_json(iphone_dv()).expect("probe");
        assert_eq!(
            probe.shape,
            VideoShape {
                width: 1080,
                height: 1920,
                hdr: true,
                seconds: 3.0
            }
        );
        assert_eq!(probe.frame_rate, Some(30.0));
        assert_eq!(probe.bit_rate, Some(7_877_232));
        let video = probe.report.video.as_ref().expect("video");
        assert_eq!((video.width, video.height), (1080, 1920), "as shown");
        assert_eq!(
            video.dovi_profile,
            Some(noflex_core::DolbyVisionProfile::Profile8)
        );
        assert_eq!(
            probe.codecs().as_deref(),
            Some("hvc1.2.4.L120.B0,mp4a.40.2")
        );
        let stored = probe.stored();
        assert_eq!(stored["codecs"], "hvc1.2.4.L120.B0,mp4a.40.2");
        // The rest is the transcoder's report, which it reads back.
        let back: ProbeReport = serde_json::from_value(stored).expect("a report");
        assert_eq!(back.audio.len(), 2);
    }

    #[test]
    fn a_copy_keeps_the_audio_ffmpeg_can_decode_and_turns_aac_over_as_is() {
        let probe = VideoProbe::from_json(iphone_dv()).expect("probe");
        let args = args(&probe, &svt(PhotoVideoEffort::Balanced));
        assert!(args.contains("-map 0:v:0 -map 0:2 "), "{args}");
        assert!(args.contains("-c:a copy"), "{args}");
        assert!(
            args.contains("-c:v libsvtav1 -pix_fmt yuv420p10le"),
            "{args}"
        );
        assert!(args.contains("-preset 6 -crf 20"), "{args}");
        assert!(
            args.contains(":mbr=7877"),
            "an HEVC conversion is capped at its source: {args}"
        );
        assert!(args.contains("+use_metadata_tags"), "Apple's keys: {args}");
    }

    #[test]
    fn alac_becomes_opus_and_is_named() {
        let mut json = iphone_dv();
        json["streams"][2] = serde_json::json!({"index": 2, "codec_name": "alac",
            "codec_type": "audio", "sample_rate": "48000", "channels": 2});
        let probe = VideoProbe::from_json(json).expect("probe");
        assert_eq!(probe.codecs().as_deref(), Some("hvc1.2.4.L120.B0,alac"));
        let args = args(&probe, &svt(PhotoVideoEffort::Balanced));
        assert!(args.contains("-c:a libopus -b:a 160000"), "{args}");
    }

    /// An Android clip's time and place are MP4's own boxes, kept as they
    /// are, not doubled as QuickTime keys.
    #[test]
    fn only_apple_keys_go_in_as_quicktime_keys() {
        let mut json = iphone_dv();
        json["format"]["tags"] = serde_json::json!({"creation_time": "2026-07-04T16:30:12Z"});
        let args = args(
            &VideoProbe::from_json(json).expect("probe"),
            &svt(PhotoVideoEffort::Balanced),
        );
        assert!(!args.contains("use_metadata_tags"), "{args}");
    }

    /// What's copied depends on the source's codec against the copy's: H.264
    /// and VP9 only when generous, HEVC and older codecs always, nothing
    /// into a codec no more efficient than its own, and no HDR as H.264.
    #[test]
    fn copies_by_codec_and_bits_a_pixel() {
        let with = |codec: &str, profile: &str, bit_rate: u64, hdr: bool, to: VideoCodec| {
            let mut json = iphone_dv();
            json["streams"][0]["codec_name"] = codec.into();
            json["streams"][0]["profile"] = profile.into();
            json["streams"][0]["bit_rate"] = bit_rate.to_string().into();
            if !hdr {
                json["streams"][0]["color_transfer"] = "bt709".into();
            }
            VideoProbe::from_json(json).expect("probe").copy(to)
        };
        let saving = CopyPlan::Copy { converts: false };
        let converting = CopyPlan::Copy { converts: true };
        // 1080p30 at 12 Mb/s is 0.19 bits a pixel; at 30, 0.48; at 40, 0.64.
        let av1 = VideoCodec::Av1;
        assert_eq!(with("hevc", "Main 10", 12_000_000, true, av1), converting);
        assert_eq!(
            with("h264", "High", 12_000_000, false, av1),
            CopyPlan::Keep("already few bits a pixel")
        );
        assert_eq!(with("h264", "High", 40_000_000, false, av1), saving);
        assert_eq!(with("mjpeg", "", 12_000_000, false, av1), converting);
        assert_eq!(
            with("av1", "Main", 40_000_000, false, av1),
            CopyPlan::Keep("already AV1")
        );
        let h264 = VideoCodec::H264;
        assert_eq!(
            with("hevc", "Main", 40_000_000, false, h264),
            CopyPlan::Keep("already in a more efficient codec than H.264")
        );
        assert_eq!(
            with("mjpeg", "", 40_000_000, true, h264),
            CopyPlan::Keep("HDR, which an H.264 copy loses")
        );
        assert_eq!(
            with("h264", "High", 30_000_000, false, h264),
            CopyPlan::Keep("already few bits a pixel")
        );
        assert_eq!(with("h264", "High", 40_000_000, false, h264), saving);
        assert_eq!(
            with("mpeg2video", "Main", 12_000_000, false, h264),
            converting
        );
    }

    /// A conversion is kept whenever it's smaller; anything else only at
    /// two thirds of its original.
    #[test]
    fn a_conversion_is_kept_on_less_than_a_saving() {
        assert!(CopyPlan::Copy { converts: true }.keeps(90, 100));
        assert!(!CopyPlan::Copy { converts: true }.keeps(100, 100));
        assert!(!CopyPlan::Copy { converts: false }.keeps(90, 100));
        assert!(CopyPlan::Copy { converts: false }.keeps(66, 100));
    }

    /// Effort picks SVT-AV1's and x264's presets; hardware has none.
    #[test]
    fn effort_sets_the_software_preset() {
        let mut json = iphone_dv();
        json["streams"][0]["codec_name"] = "mjpeg".into();
        json["streams"][0]["color_transfer"] = "bt709".into();
        let probe = VideoProbe::from_json(json).expect("probe");
        assert!(args(&probe, &svt(PhotoVideoEffort::Quick)).contains("-preset 8 "));
        assert!(args(&probe, &svt(PhotoVideoEffort::Thorough)).contains("-preset 4 "));
        let x264 = VideoEncoders::software()
            .encoder(PhotoVideoEncoding::H264Software, PhotoVideoEffort::Thorough)
            .expect("x264");
        let x264 = args(&probe, &x264);
        assert!(
            x264.contains("-c:v libx264 -pix_fmt yuv420p -preset slower -crf 18 -maxrate 7877k"),
            "{x264}"
        );
        assert!(x264.contains("-profile:v high -force_key_frames"), "{x264}");
    }

    /// A hardware copy keeps HDR in 10 bits, and VAAPI's frames are moved
    /// onto its device first.
    #[test]
    fn hardware_copies_upload_and_keep_ten_bits_for_hdr() {
        let encoders = VideoEncoders {
            av1_hardware: Some(Encoder::VaapiAv1),
            vaapi_device: Some(PathBuf::from("/dev/dri/renderD129")),
            ..VideoEncoders::software()
        };
        let vaapi = encoders
            .encoder(PhotoVideoEncoding::Av1Hardware, PhotoVideoEffort::Thorough)
            .expect("VAAPI");
        assert_eq!(
            vaapi.global_args(),
            ["-vaapi_device", "/dev/dri/renderD129"]
        );
        let probe = VideoProbe::from_json(iphone_dv()).expect("probe");
        let args = args(&probe, &vaapi);
        assert!(
            args.contains("-c:v av1_vaapi -vf format=p010,hwupload"),
            "{args}"
        );
        assert!(!args.contains("-preset"), "no effort on hardware: {args}");
        assert_eq!(
            encoders.summary().av1_hardware.as_deref(),
            Some("VA-API"),
            "named for the administrator"
        );
        assert!(
            encoders
                .encoder(PhotoVideoEncoding::H264Hardware, PhotoVideoEffort::Balanced)
                .is_none()
        );
    }

    #[test]
    fn a_file_with_no_picture_is_refused() {
        let json = serde_json::json!({
            "streams": [{"index": 0, "codec_name": "aac", "codec_type": "audio", "channels": 2}],
            "format": {"duration": "1.0"}
        });
        assert!(VideoProbe::from_json(json).is_err());
    }
}
