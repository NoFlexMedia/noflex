// SPDX-License-Identifier: AGPL-3.0-only

//! A library's videos: what ffprobe says of one, the frame that stands for
//! it, and its storage-saver copy in AV1.
//!
//! A video is read as the transcoder reads a library's files
//! ([`ProbeReport`]), and the report is kept in its file's `probe_json` with
//! the RFC 6381 codecs a browser is asked about ([`VideoProbe::stored`]).
//!
//! A copy is made only where it may save space ([`VideoProbe::copy`],
//! `docs/IMAGE_ENCODING.md#optimized-videos`): never of AV1, and of anything
//! else only from [`COPY_FROM_BPP`] bits a pixel. It's kept only when it's
//! much smaller, which a phone's HEVC, at about 0.1 bits a pixel, seldom
//! allows. Browsers that can't play a video are sent it transcoded live by
//! the stream stack, never a copy made for them.

use std::{path::Path, process::Stdio, time::Duration};

use image::RgbImage;
use noflex_core::VideoCodec;
use noflex_transcoder::{ProbeReport, hls, probe::map_audio_codec};
use tokio::io::AsyncReadExt as _;

use super::{
    encode::{EncodeError, Input, run, video_input},
    loopback::Lease,
};

/// The copy: SVT-AV1's visual-quality tune at the CRF that keeps phones'
/// video at about SSIMULACRA2 80 against itself (`docs/IMAGE_ENCODING.md`).
pub const VIDEO_CRF: u8 = 20;
pub const VIDEO_PRESET: u8 = 6;
/// SVT-AV1's tune: 0 is visual quality, which holds a clip's worst frames
/// up where PSNR's lets them sag.
const VIDEO_TUNE: u8 = 0;
/// Seconds between the copy's keyframes, so a seek decodes at most this much.
const KEYFRAME_SECONDS: u8 = 2;
/// Bits a pixel a source needs before its copy is worth making: below it,
/// no H.264 measured, and no phone's HEVC, came out at two thirds of its
/// size.
pub const COPY_FROM_BPP: f64 = 0.3;
/// The most a copy's video spends, against its source's bits a second, so
/// a hard clip isn't encoded far past its original only to be thrown away.
pub const CAP_OF_SOURCE: f64 = 0.8;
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
    /// An AV1 copy, kept if it comes out small enough to stand in.
    Copy,
    /// None, for this reason: the original is kept as it is.
    Keep(&'static str),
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

    /// Whether to make a copy. AV1 has none: a copy would be the same codec
    /// at a lower quality. Anything else has one only from [`COPY_FROM_BPP`]
    /// bits a pixel up, as below it a copy at [`VIDEO_CRF`] saves too little
    /// to stand in for it. Whether a browser plays it doesn't count: the
    /// stream stack transcodes for one that can't.
    pub fn copy(&self) -> CopyPlan {
        match self.report.video.as_ref().map(|v| v.codec) {
            Some(VideoCodec::Av1) => CopyPlan::Keep("already AV1"),
            _ if self.bits_per_pixel().is_some_and(|bpp| bpp < COPY_FROM_BPP) => {
                CopyPlan::Keep("already few bits a pixel")
            }
            _ => CopyPlan::Copy,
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

/// The options making the copy of `probe`'s video, after its input.
///
/// The picture is turned upright and keeps its colour (an HDR video stays
/// 10-bit HLG or PQ, with its mastering metadata), its frame times and its
/// size; Dolby Vision's dynamic metadata goes, leaving the HLG or HDR10 it
/// was built on. AAC is kept as it is; other audio becomes Opus. When and
/// where it was taken carries over, Apple's keys included.
pub fn copy_args(probe: &VideoProbe) -> Vec<String> {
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
            "-c:v",
            "libsvtav1",
            "-pix_fmt",
            "yuv420p10le",
            "-preset",
        ]
        .map(String::from),
    );
    args.push(VIDEO_PRESET.to_string());
    args.extend(["-crf".into(), VIDEO_CRF.to_string()]);
    let mut params = format!("tune={VIDEO_TUNE}:keyint={KEYFRAME_SECONDS}s");
    // Capped CRF: a source too sparse for the CRF's quality isn't copied
    // larger than it, only a little less sharp.
    if let Some(rate) = probe.bit_rate {
        let kbps = (rate as f64 * CAP_OF_SOURCE / 1000.0).round() as u64;
        params.push_str(&format!(":mbr={}", kbps.max(1)));
    }
    args.extend(["-svtav1-params".into(), params]);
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
pub async fn video_av1(
    ffmpeg: &Path,
    lease: &Lease,
    probe: &VideoProbe,
    mut sink: impl FnMut(&[u8]) -> std::io::Result<()>,
) -> Result<(), EncodeError> {
    let mut command = crate::subprocess::background_command(ffmpeg);
    lease.hand_to(&mut command);
    command
        // SVT-AV1 prints its settings to stderr unless told not to.
        .env("SVT_LOG", "1")
        .args(["-nostdin", "-hide_banner", "-loglevel", "error"])
        .args(video_input(lease))
        .args(copy_args(probe))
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
        let args = copy_args(&probe).join(" ");
        assert!(args.contains("-map 0:v:0 -map 0:2 "), "{args}");
        assert!(args.contains("-c:a copy"), "{args}");
        assert!(
            args.contains("-c:v libsvtav1 -pix_fmt yuv420p10le"),
            "{args}"
        );
        assert!(
            args.contains(":mbr=6302"),
            "capped below the source: {args}"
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
        let args = copy_args(&probe).join(" ");
        assert!(args.contains("-c:a libopus -b:a 160000"), "{args}");
    }

    /// An Android clip's time and place are MP4's own boxes, kept as they
    /// are, not doubled as QuickTime keys.
    #[test]
    fn only_apple_keys_go_in_as_quicktime_keys() {
        let mut json = iphone_dv();
        json["format"]["tags"] = serde_json::json!({"creation_time": "2026-07-04T16:30:12Z"});
        let args = copy_args(&VideoProbe::from_json(json).expect("probe")).join(" ");
        assert!(!args.contains("use_metadata_tags"), "{args}");
    }

    /// Only what a copy may stand in for is copied, whichever browsers play
    /// it, and AV1 never.
    #[test]
    fn copies_by_codec_and_bits_a_pixel() {
        let with = |codec: &str, profile: &str, bit_rate: u64| {
            let mut json = iphone_dv();
            json["streams"][0]["codec_name"] = codec.into();
            json["streams"][0]["profile"] = profile.into();
            json["streams"][0]["bit_rate"] = bit_rate.to_string().into();
            VideoProbe::from_json(json).expect("probe").copy()
        };
        // 1080p30 at 12 Mb/s is 0.19 bits a pixel; at 40, 0.64.
        assert_eq!(
            with("hevc", "Main 10", 12_000_000),
            CopyPlan::Keep("already few bits a pixel")
        );
        assert_eq!(with("hevc", "Main 10", 40_000_000), CopyPlan::Copy);
        assert_eq!(
            with("h264", "High", 12_000_000),
            CopyPlan::Keep("already few bits a pixel")
        );
        assert_eq!(with("h264", "High", 40_000_000), CopyPlan::Copy);
        assert_eq!(
            with("av1", "Main", 40_000_000),
            CopyPlan::Keep("already AV1")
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
