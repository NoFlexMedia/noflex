// SPDX-License-Identifier: AGPL-3.0-only

use std::{collections::BTreeMap, str::FromStr};

use noflex_core::{
    AudioCodec, ChannelLayout, ColorPrimaries, DolbyVisionProfile, HdrTransfer, MatrixCoefficients,
    PixelFormat, SubtitleCodec, VideoCodec, VideoProfile,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Output of one ffprobe run. `video` is `None` for audio-only
/// or subtitle-only files; `audio` / `subtitle` collect every
/// track in source order with the original `index` for
/// caller-side track-list matching.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ProbeReport {
    pub container: Option<String>,
    pub video: Option<VideoStreamProbe>,
    pub audio: Vec<AudioStreamProbe>,
    pub subtitle: Vec<SubtitleStreamProbe>,
    pub format_bit_rate: Option<u64>,
    /// Container duration (`format.duration`); absent for live inputs
    /// and some broken files.
    #[serde(default)]
    pub duration_ms: Option<u64>,
    /// The container's chapters in start order (`-show_chapters`); empty
    /// when it has none.
    #[serde(default)]
    pub chapters: Vec<ChapterProbe>,
    /// The container's tags (`format.tags`), keys lower-cased, with those of
    /// the first audio stream filling keys the container lacks, as Ogg keeps
    /// its comments there. Values are trimmed and capped at
    /// [`MAX_TAG_BYTES`]; empty ones are left out.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tags: BTreeMap<String, String>,
}

/// A tag value's cap: an audiobook's description runs to a few kilobytes,
/// and a probe is kept on every file's row.
pub const MAX_TAG_BYTES: usize = 16 * 1024;

/// One chapter as the container lists it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChapterProbe {
    pub start_ms: i64,
    pub title: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VideoStreamProbe {
    pub codec: VideoCodec,
    /// ffprobe's own name for the codec, which says what an
    /// [`VideoCodec::Other`] is.
    #[serde(default)]
    pub codec_name: String,
    pub profile: Option<VideoProfile>,
    pub level: Option<f32>,
    pub width: u32,
    pub height: u32,
    pub bit_depth: Option<u8>,
    pub pixel_format: Option<PixelFormat>,
    pub frame_rate: Option<f32>,
    pub color_space: Option<ColorPrimaries>,
    pub transfer: Option<HdrTransfer>,
    pub matrix: Option<MatrixCoefficients>,
    pub dovi_profile: Option<DolbyVisionProfile>,
    pub side_data: ProbeSideData,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProbeSideData {
    pub max_cll: Option<u32>,
    pub max_fall: Option<u32>,
    pub mastering: Option<MasteringDisplay>,
}

/// SMPTE ST 2086 mastering-display metadata. CIE 1931 chroma
/// coordinates: 0.00002-unit resolution × 50000. Min luminance:
/// 0.0001 cd/m² × 10000. Max luminance: 1 cd/m².
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MasteringDisplay {
    pub primary_r: (u16, u16),
    pub primary_g: (u16, u16),
    pub primary_b: (u16, u16),
    pub white_point: (u16, u16),
    pub min_luminance: u32,
    pub max_luminance: u32,
}

/// `codec` is intentionally `String` — ffprobe returns many
/// variants (`aac`, `ac-3`, `eac3`, `truehd`, `flac`, `opus`,
/// `pcm_s*le`, `dts`, …), so the scanner records the raw tag; the typed enum
/// path is handled by audio decisions.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioStreamProbe {
    pub index: u32,
    pub codec: String,
    pub profile: Option<String>,
    pub bit_depth: Option<u8>,
    pub sample_rate: Option<u32>,
    pub channels: u8,
    pub channel_layout: Option<ChannelLayout>,
    pub language: Option<String>,
    pub default: bool,
    pub forced: bool,
    pub title: Option<String>,
    pub audio_object_type: Option<String>,
    /// The stream's own bitrate; Matroska and Ogg rarely say.
    #[serde(default)]
    pub bit_rate: Option<u64>,
    /// Where the real audio sits among the samples the stream decodes to.
    #[serde(default)]
    pub timing: AudioTiming,
}

/// What the container and codec say about an audio stream's priming and
/// length, in samples at its own rate, for gapless playback. ffmpeg's
/// demuxers apply some of it themselves, which shows here: an MP3's LAME
/// delay moves `start_samples`, an MP4 edit list or an MP3's LAME padding
/// shortens `duration_samples`, an Ogg's last granule cuts its end.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioTiming {
    /// `start_time`: where the first sample the demuxer hands out is
    /// presented. An MP3 with a LAME header starts at its encoder delay plus
    /// the decoder's 529, which ffmpeg skips.
    pub start_samples: Option<i64>,
    /// `duration` as the demuxer reports it: trimmed by an MP4 edit list, an
    /// MP3's LAME header or an Ogg's end granule, but counting Opus pre-skip.
    pub duration_samples: Option<u64>,
    /// `initial_padding`: AAC priming an MP4 edit list skips, or Opus
    /// pre-skip. `None` for none.
    pub initial_padding: Option<u32>,
    /// `nb_frames`, where the container counts packets.
    pub frames: Option<u64>,
    /// The stream's `Skip Samples` side data: samples to drop at its start
    /// and end.
    pub skip_samples: Option<u32>,
    pub discard_padding: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubtitleStreamProbe {
    pub index: u32,
    /// Position among all the container's subtitle streams, as ffmpeg's
    /// `0:s:N` and the `subtitles` filter's `si=N` count them. Counts the
    /// streams [`ProbeReport::from_ffprobe_json`] skipped, so it can run
    /// ahead of this stream's place in [`ProbeReport::subtitle`].
    pub position: u32,
    pub codec: SubtitleCodec,
    pub language: Option<String>,
    pub default: bool,
    pub forced: bool,
    pub external: bool,
    pub title: Option<String>,
}

#[derive(Debug, Error)]
pub enum ProbeError {
    #[error("ffprobe parse: {0}")]
    Parse(String),
    #[error("missing video stream")]
    MissingStream,
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("ffprobe timed out after {secs}s")]
    Timeout { secs: u64 },
}

impl ProbeReport {
    /// Parse the output of
    /// `ffprobe -v error -show_streams -show_format -show_chapters -of json`.
    ///
    /// The single source of truth for ffprobe's free-form
    /// string codec names (video in [`map_video_codec`], audio "aac",
    /// "ac-3", "eac3", "truehd", "flac", "opus", "mp3", "vorbis",
    /// "pcm_*" and subtitle "subrip", "hdmv_pgs_subtitle",
    /// "dvd_subtitle", "mov_text", "ass", "webvtt", ...) →
    /// typed enums in `noflex-core`.
    ///
    /// A video codec [`VideoCodec`] doesn't name is
    /// [`VideoCodec::Other`]. A subtitle stream whose codec isn't one of
    /// [`SubtitleCodec`] is left out with a warning, rather than failing
    /// the file over one track.
    pub fn from_ffprobe_json(json: serde_json::Value) -> Result<Self, ProbeError> {
        let streams = json
            .get("streams")
            .and_then(|s| s.as_array())
            .ok_or_else(|| ProbeError::Parse("missing `streams` array".to_string()))?;

        let mut video: Option<VideoStreamProbe> = None;
        let mut audio: Vec<AudioStreamProbe> = Vec::new();
        let mut subtitle: Vec<SubtitleStreamProbe> = Vec::new();
        let mut subtitle_position = 0_u32;

        for raw in streams {
            let codec_type = raw.get("codec_type").and_then(|v| v.as_str()).unwrap_or("");
            match codec_type {
                // Only the first video stream is retained; multi-angle drops.
                // Cover art is a video stream too, and may come first.
                "video" if video.is_none() && !is_attached_picture(raw) => {
                    video = Some(parse_video_stream(raw)?);
                }
                "audio" => audio.push(parse_audio_stream(raw)?),
                "subtitle" => {
                    subtitle.extend(parse_subtitle_stream(raw, subtitle_position));
                    subtitle_position += 1;
                }
                _ => {}
            }
        }

        let format_obj = json.get("format");
        let container = format_obj
            .and_then(|f| f.get("format_name"))
            .and_then(|v| v.as_str())
            .map(|s| s.split(',').next().unwrap_or(s).to_string());
        let format_bit_rate = format_obj
            .and_then(|f| f.get("bit_rate"))
            .and_then(parse_int_as_u64);

        let duration_ms = format_obj
            .and_then(|f| f.get("duration"))
            .and_then(|v| v.as_str())
            .and_then(|v| v.parse::<f64>().ok())
            .filter(|secs| secs.is_finite() && *secs > 0.0)
            .map(|secs| (secs * 1000.0).round() as u64);

        let mut chapters: Vec<ChapterProbe> = json
            .get("chapters")
            .and_then(|c| c.as_array())
            .map(|list| list.iter().filter_map(parse_chapter).collect())
            .unwrap_or_default();
        chapters.sort_by_key(|c| c.start_ms);

        let mut tags = BTreeMap::new();
        let first_audio = streams
            .iter()
            .find(|s| s.get("codec_type").and_then(|v| v.as_str()) == Some("audio"));
        for raw in [format_obj, first_audio].into_iter().flatten() {
            collect_tags(raw, &mut tags);
        }

        Ok(ProbeReport {
            container,
            video,
            audio,
            subtitle,
            format_bit_rate,
            duration_ms,
            chapters,
            tags,
        })
    }
}

/// Add `raw`'s `tags` to `into`, keeping keys already there.
fn collect_tags(raw: &serde_json::Value, into: &mut BTreeMap<String, String>) {
    let Some(tags) = raw.get("tags").and_then(|t| t.as_object()) else {
        return;
    };
    for (key, value) in tags {
        let Some(value) = value.as_str().map(str::trim).filter(|v| !v.is_empty()) else {
            continue;
        };
        let mut end = value.len().min(MAX_TAG_BYTES);
        while !value.is_char_boundary(end) {
            end -= 1;
        }
        into.entry(key.to_lowercase())
            .or_insert_with(|| value[..end].to_string());
    }
}

/// A chapter with a usable `start_time`; its `title` tag when it has one.
fn parse_chapter(raw: &serde_json::Value) -> Option<ChapterProbe> {
    let start_ms = raw
        .get("start_time")
        .and_then(|v| v.as_str())
        .and_then(|v| v.parse::<f64>().ok())
        .filter(|secs| secs.is_finite() && *secs >= 0.0)
        .map(|secs| (secs * 1000.0).round() as i64)?;
    let title = raw
        .get("tags")
        .and_then(|t| t.get("title"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string);
    Some(ChapterProbe { start_ms, title })
}

fn parse_video_stream(raw: &serde_json::Value) -> Result<VideoStreamProbe, ProbeError> {
    let codec_name = raw
        .get("codec_name")
        .and_then(|v| v.as_str())
        .ok_or_else(|| ProbeError::Parse("video stream missing `codec_name`".to_string()))?;
    let codec = map_video_codec(codec_name);

    let profile = raw
        .get("profile")
        .and_then(|v| v.as_str())
        .and_then(|p| map_video_profile_for_codec(codec, p));

    let level = raw.get("level").and_then(parse_level);

    let width = raw
        .get("width")
        .and_then(parse_int_as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .ok_or_else(|| ProbeError::Parse("video stream missing/invalid `width`".to_string()))?;
    let height = raw
        .get("height")
        .and_then(parse_int_as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .ok_or_else(|| ProbeError::Parse("video stream missing/invalid `height`".to_string()))?;

    let pix_fmt = raw.get("pix_fmt").and_then(|v| v.as_str());
    let pixel_format = pix_fmt.and_then(|p| p.parse::<PixelFormat>().ok());
    let bit_depth = pix_fmt.and_then(bit_depth_from_pix_fmt);

    let frame_rate = raw
        .get("r_frame_rate")
        .and_then(|v| v.as_str())
        .and_then(parse_frame_rate);

    let color_space = raw
        .get("color_primaries")
        .and_then(|v| v.as_str())
        .and_then(map_color_primaries);
    let transfer = raw
        .get("color_transfer")
        .and_then(|v| v.as_str())
        .and_then(map_hdr_transfer);
    let matrix = raw
        .get("color_space")
        .and_then(|v| v.as_str())
        .and_then(map_matrix_coefficients);

    let mut side_data = ProbeSideData::default();
    let mut dovi_profile: Option<DolbyVisionProfile> = None;
    if let Some(list) = raw.get("side_data_list").and_then(|v| v.as_array()) {
        for entry in list {
            let kind = entry
                .get("side_data_type")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            match kind {
                "Mastering display metadata" => {
                    if let Some(m) = parse_mastering_display(entry) {
                        side_data.mastering = Some(m);
                    }
                }
                "Content light level metadata" => {
                    if let Some(max_cll) = entry
                        .get("max_content_light_level")
                        .and_then(parse_int_as_u64)
                        .and_then(|v| u32::try_from(v).ok())
                    {
                        side_data.max_cll = Some(max_cll);
                    }
                    if let Some(max_fall) = entry
                        .get("max_frame_average_light_level")
                        .and_then(parse_int_as_u64)
                        .and_then(|v| u32::try_from(v).ok())
                    {
                        side_data.max_fall = Some(max_fall);
                    }
                }
                // ffprobe's name for the container's `dvcC`/`dvvC` record.
                "DOVI configuration record" => {
                    if let Some(p) = entry
                        .get("dv_profile")
                        .and_then(parse_int_as_u64)
                        .and_then(|v| u8::try_from(v).ok())
                        .and_then(|n| DolbyVisionProfile::try_from(n).ok())
                    {
                        dovi_profile = Some(p);
                    }
                }
                _ => {}
            }
        }
    }

    Ok(VideoStreamProbe {
        codec,
        codec_name: codec_name.to_string(),
        profile,
        level,
        width,
        height,
        bit_depth,
        pixel_format,
        frame_rate,
        color_space,
        transfer,
        matrix,
        dovi_profile,
        side_data,
    })
}

fn parse_audio_stream(raw: &serde_json::Value) -> Result<AudioStreamProbe, ProbeError> {
    let index = raw
        .get("index")
        .and_then(parse_int_as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(0);
    let codec = raw
        .get("codec_name")
        .and_then(|v| v.as_str())
        .ok_or_else(|| ProbeError::Parse("audio stream missing `codec_name`".to_string()))?
        .to_string();
    let profile = raw
        .get("profile")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    // FLAC and ALAC report their depth only as `bits_per_raw_sample`, and
    // lossy codecs a `bits_per_sample` of 0, which says nothing.
    let bit_depth = ["bits_per_raw_sample", "bits_per_sample"]
        .into_iter()
        .filter_map(|key| raw.get(key).and_then(parse_int_as_u64))
        .find(|bits| *bits > 0)
        .and_then(|v| u8::try_from(v).ok());
    let sample_rate = raw
        .get("sample_rate")
        .and_then(|v| v.as_str())
        .and_then(|s| s.parse::<u32>().ok());
    let bit_rate = raw
        .get("bit_rate")
        .and_then(parse_int_as_u64)
        .filter(|bps| *bps > 0);
    let timing = sample_rate
        .map(|rate| parse_audio_timing(raw, rate))
        .unwrap_or_default();
    let channels = raw
        .get("channels")
        .and_then(parse_int_as_u64)
        .and_then(|v| u8::try_from(v).ok())
        .unwrap_or(2);
    let channel_layout = raw
        .get("channel_layout")
        .and_then(|v| v.as_str())
        .and_then(map_channel_layout);
    let language = raw
        .get("tags")
        .and_then(|t| t.get("language"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let default = raw
        .get("disposition")
        .and_then(|d| d.get("default"))
        .and_then(|v| v.as_i64())
        .map(|n| n != 0)
        .unwrap_or(false);
    let forced = raw
        .get("disposition")
        .and_then(|d| d.get("forced"))
        .and_then(|v| v.as_i64())
        .map(|n| n != 0)
        .unwrap_or(false);
    let title = raw
        .get("tags")
        .and_then(|t| t.get("title"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let audio_object_type = raw
        .get("tags")
        .and_then(|t| t.get("audio_object_type"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());

    Ok(AudioStreamProbe {
        index,
        codec,
        profile,
        bit_depth,
        sample_rate,
        channels,
        channel_layout,
        language,
        default,
        forced,
        title,
        audio_object_type,
        bit_rate,
        timing,
    })
}

/// `raw`'s timing in samples at `rate`: from its exact `start_pts` and
/// `duration_ts` in `time_base` where it has them, else its rounded seconds.
fn parse_audio_timing(raw: &serde_json::Value, rate: u32) -> AudioTiming {
    let time_base = raw
        .get("time_base")
        .and_then(|v| v.as_str())
        .and_then(|tb| tb.split_once('/'))
        .and_then(|(num, den)| {
            Some((
                num.trim().parse::<i128>().ok()?,
                den.trim().parse::<i128>().ok()?,
            ))
        })
        .filter(|(num, den)| *num > 0 && *den > 0);
    let in_samples = |ticks: i128| {
        let (num, den) = time_base?;
        let scaled = ticks * i128::from(rate) * num;
        // Rounded to the nearest sample, halves away from zero.
        let rounded = (scaled.abs() * 2 + den) / (den * 2);
        i64::try_from(if scaled < 0 { -rounded } else { rounded }).ok()
    };
    let seconds = |key: &str| {
        raw.get(key)
            .and_then(parse_f64)
            .filter(|secs| secs.is_finite())
            .map(|secs| (secs * f64::from(rate)).round() as i64)
    };
    let start_samples = raw
        .get("start_pts")
        .and_then(|v| v.as_i64())
        .and_then(|pts| in_samples(i128::from(pts)))
        .or_else(|| seconds("start_time"));
    let duration_samples = raw
        .get("duration_ts")
        .and_then(parse_int_as_u64)
        .and_then(|ts| in_samples(i128::from(ts)))
        .or_else(|| seconds("duration"))
        .and_then(|samples| u64::try_from(samples).ok());
    let mut timing = AudioTiming {
        start_samples,
        duration_samples,
        initial_padding: raw
            .get("initial_padding")
            .and_then(parse_int_as_u64)
            .filter(|samples| *samples > 0)
            .and_then(|samples| u32::try_from(samples).ok()),
        frames: raw.get("nb_frames").and_then(parse_int_as_u64),
        skip_samples: None,
        discard_padding: None,
    };
    let side_data = raw.get("side_data_list").and_then(|v| v.as_array());
    for entry in side_data.into_iter().flatten() {
        if entry.get("side_data_type").and_then(|v| v.as_str()) == Some("Skip Samples") {
            let samples = |key: &str| {
                entry
                    .get(key)
                    .and_then(parse_int_as_u64)
                    .filter(|samples| *samples > 0)
                    .and_then(|samples| u32::try_from(samples).ok())
            };
            timing.skip_samples = samples("skip_samples");
            timing.discard_padding = samples("discard_padding");
        }
    }
    timing
}

/// `None`, with a warning, for a stream whose codec ffprobe couldn't name
/// or [`SubtitleCodec`] doesn't cover.
fn parse_subtitle_stream(raw: &serde_json::Value, position: u32) -> Option<SubtitleStreamProbe> {
    let index = raw
        .get("index")
        .and_then(parse_int_as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(0);
    let codec_name = raw.get("codec_name").and_then(|v| v.as_str());
    let Some(codec) = codec_name.and_then(map_subtitle_codec) else {
        tracing::warn!(
            stream = index,
            codec = codec_name.unwrap_or("unknown"),
            "probe: skipping a subtitle stream of an unsupported codec"
        );
        return None;
    };
    let language = raw
        .get("tags")
        .and_then(|t| t.get("language"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let default = raw
        .get("disposition")
        .and_then(|d| d.get("default"))
        .and_then(|v| v.as_i64())
        .map(|n| n != 0)
        .unwrap_or(false);
    let forced = raw
        .get("disposition")
        .and_then(|d| d.get("forced"))
        .and_then(|v| v.as_i64())
        .map(|n| n != 0)
        .unwrap_or(false);
    // ffprobe doesn't distinguish muxed-vs-sidecar; the
    // scanner's filename walker resolves that separately.
    let external = false;
    let title = raw
        .get("tags")
        .and_then(|t| t.get("title"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());

    Some(SubtitleStreamProbe {
        index,
        position,
        codec,
        language,
        default,
        forced,
        external,
        title,
    })
}

/// ST 2086 metadata as ffprobe writes it: each chromaticity and luminance a
/// rational of its own, `"red_x": "17/25"`, `"max_luminance": "4000/1"`.
fn parse_mastering_display(entry: &serde_json::Value) -> Option<MasteringDisplay> {
    let value = |key: &str| entry.get(key).and_then(parse_rational);
    let pair = |x: &str, y: &str| Some(scale_chroma((value(x)?, value(y)?)));
    Some(MasteringDisplay {
        primary_r: pair("red_x", "red_y")?,
        primary_g: pair("green_x", "green_y")?,
        primary_b: pair("blue_x", "blue_y")?,
        white_point: pair("white_point_x", "white_point_y")?,
        min_luminance: scale_min_luminance(value("min_luminance")?),
        max_luminance: scale_max_luminance(value("max_luminance")?),
    })
}

/// `"num/den"`, or a plain number. `None` for a zero denominator, which
/// ffprobe writes for a value the stream leaves out.
fn parse_rational(v: &serde_json::Value) -> Option<f64> {
    match v.as_str().and_then(|s| s.split_once('/')) {
        Some((num, den)) => {
            let den: f64 = den.trim().parse().ok()?;
            (den != 0.0).then_some(num.trim().parse::<f64>().ok()? / den)
        }
        None => parse_f64(v),
    }
}

fn scale_chroma(p: (f64, f64)) -> (u16, u16) {
    let x = (p.0 * 50_000.0).round().clamp(0.0, 50_000.0) as u16;
    let y = (p.1 * 50_000.0).round().clamp(0.0, 50_000.0) as u16;
    (x, y)
}

fn scale_min_luminance(v: f64) -> u32 {
    // 0.0001 cd/m² resolution; SMPTE ST 2086 floor.
    (v * 10_000.0).round().max(0.0) as u32
}

fn scale_max_luminance(v: f64) -> u32 {
    v.round().max(0.0) as u32
}

fn parse_level(v: &serde_json::Value) -> Option<f32> {
    if let Some(n) = v.as_f64() {
        return Some(n as f32);
    }
    // H.264: "4.0", "4.1"; HEVC: "120", "150" (× 30).
    if let Some(s) = v.as_str() {
        return s.parse::<f32>().ok();
    }
    None
}

fn parse_frame_rate(s: &str) -> Option<f32> {
    // ffprobe emits "24000/1001", "25/1", "60/1", etc.
    let (num, den) = s.split_once('/')?;
    let n: f32 = num.parse().ok()?;
    let d: f32 = den.parse().ok()?;
    if d == 0.0 {
        return None;
    }
    Some(n / d)
}

fn parse_int_as_u64(v: &serde_json::Value) -> Option<u64> {
    if let Some(n) = v.as_u64() {
        return Some(n);
    }
    if let Some(n) = v.as_i64() {
        return u64::try_from(n).ok();
    }
    if let Some(s) = v.as_str() {
        return s.parse::<u64>().ok();
    }
    None
}

fn parse_f64(v: &serde_json::Value) -> Option<f64> {
    if let Some(n) = v.as_f64() {
        return Some(n);
    }
    if let Some(s) = v.as_str() {
        return s.parse::<f64>().ok();
    }
    None
}

fn bit_depth_from_pix_fmt(pix_fmt: &str) -> Option<u8> {
    // yuv420p (8) / yuv420p10le (10) / yuv422p12le (12) / gray10le (10) …
    // Bit depth is the digit run that ends the string, immediately
    // followed by `le` or `be` (the FFmpeg endianness suffix). Bare
    // 8-bit forms have no such suffix.
    let lower = pix_fmt.to_ascii_lowercase();
    for suffix in ["le", "be"] {
        if let Some(stripped) = lower.strip_suffix(suffix)
            && let Some(digits) = stripped.rsplit(|c: char| !c.is_ascii_digit()).next()
            && !digits.is_empty()
        {
            return digits.parse::<u8>().ok();
        }
    }
    Some(8)
}

/// ffprobe's video codec name onto [`VideoCodec`], [`VideoCodec::Other`]
/// for any it doesn't name.
pub fn map_video_codec(name: &str) -> VideoCodec {
    match name {
        "h264" => VideoCodec::H264,
        "hevc" | "h265" => VideoCodec::H265,
        "av1" => VideoCodec::Av1,
        "vp9" => VideoCodec::Vp9,
        "vp8" => VideoCodec::Vp8,
        "mpeg1video" => VideoCodec::Mpeg1,
        "mpeg2video" => VideoCodec::Mpeg2,
        "mpeg4" => VideoCodec::Mpeg4,
        "msmpeg4v1" | "msmpeg4v2" | "msmpeg4v3" => VideoCodec::Msmpeg4,
        "wmv1" | "wmv2" | "wmv3" => VideoCodec::Wmv,
        "vc1" => VideoCodec::Vc1,
        "h263" | "h263p" => VideoCodec::H263,
        "vvc" => VideoCodec::Vvc,
        "prores" => VideoCodec::Prores,
        "dnxhd" => VideoCodec::Dnxhd,
        "mjpeg" => VideoCodec::Mjpeg,
        "rv30" | "rv40" => VideoCodec::RealVideo,
        "theora" => VideoCodec::Theora,
        _ => VideoCodec::Other,
    }
}

/// Whether ffprobe marks `raw` as a picture attached to the file, such as
/// cover art, rather than video.
fn is_attached_picture(raw: &serde_json::Value) -> bool {
    raw.get("disposition")
        .and_then(|d| d.get("attached_pic"))
        .and_then(serde_json::Value::as_i64)
        == Some(1)
}

fn map_video_profile(name: &str) -> Option<VideoProfile> {
    Some(match name {
        "Baseline" => VideoProfile::H264Baseline,
        "Constrained Baseline" => VideoProfile::H264ConstrainedBaseline,
        "High 10" => VideoProfile::H264High10,
        "Main 10" | "Main 10+" => VideoProfile::HevcMain10,
        "Main Still Picture" => VideoProfile::HevcMain,
        "Format Range Extensions" => VideoProfile::HevcHigh,
        "High Throughput" => VideoProfile::HevcHigh10,
        "Professional" => VideoProfile::Av1Professional,
        "Profile 0" => VideoProfile::Vp9Profile0,
        "Profile 1" => VideoProfile::Vp9Profile1,
        "Profile 2" => VideoProfile::Vp9Profile2,
        "Profile 3" => VideoProfile::Vp9Profile3,
        _ => return None,
    })
}

/// Disambiguated profile mapping. ffprobe emits the `profile`
/// string without saying which spec it belongs to, so a bare
/// `"Main"` is routed to H.264, HEVC, AV1, or VP9 by the codec
/// name.
pub fn map_video_profile_for_codec(codec: VideoCodec, name: &str) -> Option<VideoProfile> {
    match name {
        "Main" => Some(match codec {
            VideoCodec::H264 => VideoProfile::H264Main,
            VideoCodec::H265 => VideoProfile::HevcMain,
            VideoCodec::Av1 => VideoProfile::Av1Main,
            VideoCodec::Vp9 => VideoProfile::Vp9Profile0,
            _ => return None,
        }),
        "High" => Some(match codec {
            VideoCodec::H264 => VideoProfile::H264High,
            VideoCodec::Av1 => VideoProfile::Av1High,
            _ => return map_video_profile(name),
        }),
        other => map_video_profile(other),
    }
}

/// ffprobe's open-ended audio codec names onto the closed enum the
/// capability model speaks. `None` for codecs no client declares
/// (DTS-HD MA still maps to `Dts`; WMA, WavPack, … don't map).
pub fn map_audio_codec(name: &str) -> Option<AudioCodec> {
    Some(match name {
        "aac" => AudioCodec::Aac,
        "ac3" | "ac-3" => AudioCodec::Ac3,
        "eac3" | "ec-3" => AudioCodec::Eac3,
        "mp3" | "mp3float" => AudioCodec::Mp3,
        "opus" => AudioCodec::Opus,
        "vorbis" => AudioCodec::Vorbis,
        "flac" => AudioCodec::Flac,
        "alac" => AudioCodec::Alac,
        "truehd" | "mlp" => AudioCodec::Truehd,
        "dts" => AudioCodec::Dts,
        pcm if pcm.starts_with("pcm_") => AudioCodec::Pcm,
        _ => return None,
    })
}

fn map_color_primaries(name: &str) -> Option<ColorPrimaries> {
    ColorPrimaries::from_str(name).ok()
}

fn map_hdr_transfer(name: &str) -> Option<HdrTransfer> {
    // ffprobe emits the spec-defined transfer names; the
    // enum's serde form is the short label.
    let normalised = match name {
        "smpte2084" => "pq",
        "arib-std-b67" => "hlg",
        "bt709" | "smpte170m" | "smpte240m" | "bt601" | "iec61966-2-1" => "sdr",
        other => other,
    };
    HdrTransfer::from_str(normalised).ok()
}

fn map_channel_layout(name: &str) -> Option<ChannelLayout> {
    // ffprobe emits the consumer-facing surround form
    // ("stereo", "5.1", "7.1"); the enum's serde form is the
    // short channel count label.
    let normalised = match name {
        "stereo" | "2.0" => "stereo",
        "2.1" => "3.0",
        "4.1" => "5.0",
        "5.1" | "5.1(side)" => "6.0",
        "6.1" | "7.0" | "7.1(wide)" | "7.1(wide-side)" => "7.1",
        "octagonal" => "8.0",
        "joc" | "atmos" | "ambisonic" => "object_based",
        other => other,
    };
    ChannelLayout::from_str(normalised).ok()
}

fn map_matrix_coefficients(name: &str) -> Option<MatrixCoefficients> {
    // ffprobe emits `bt2020nc` (NCL) / `bt2020c` (CL) /
    // `chroma-derived-nc` / `chroma-derived-c`; the enum's
    // serde form is `bt2020_ncl` / `bt2020_cl` /
    // `chroma_derived_nc` / `chroma_derived_cl`.
    let normalised = match name {
        "bt2020nc" => "bt2020_ncl",
        "bt2020c" => "bt2020_cl",
        "chroma-derived-nc" => "chroma_derived_nc",
        "chroma-derived-c" => "chroma_derived_cl",
        other => other,
    };
    MatrixCoefficients::from_str(normalised).ok()
}

fn map_subtitle_codec(name: &str) -> Option<SubtitleCodec> {
    Some(match name {
        "subrip" | "srt" => SubtitleCodec::SubRip,
        "hdmv_pgs_subtitle" | "pgs" => SubtitleCodec::PgsImage,
        "mov_text" => SubtitleCodec::MovText,
        "ass" => SubtitleCodec::Ass,
        "ssa" => SubtitleCodec::Ssa,
        "dvb_subtitle" | "dvbsub" => SubtitleCodec::DvbSub,
        "dvd_subtitle" | "dvdsub" => SubtitleCodec::DvdSub,
        "xsub" => SubtitleCodec::Xsub,
        "dvb_teletext" => SubtitleCodec::DvbTeletext,
        "eia_608" => SubtitleCodec::Eia608,
        "arib_caption" => SubtitleCodec::AribCaption,
        "text" => SubtitleCodec::PlainText,
        "webvtt" => SubtitleCodec::WebVtt,
        "ttml" => SubtitleCodec::Ttml,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(json: serde_json::Value) -> Result<ProbeReport, ProbeError> {
        ProbeReport::from_ffprobe_json(json)
    }

    #[test]
    fn missing_streams_array_is_parse_error() {
        let v = serde_json::json!({});
        let err = parse(v).expect_err("parse should fail");
        assert!(matches!(err, ProbeError::Parse(_)));
    }

    /// The audio stream of a real ffprobe run, with `fields` over it.
    fn audio_stream(fields: serde_json::Value) -> AudioStreamProbe {
        let mut stream = serde_json::json!({
            "index": 0, "codec_type": "audio", "channels": 2, "bits_per_sample": 0,
        });
        if let (Some(into), Some(from)) = (stream.as_object_mut(), fields.as_object()) {
            into.extend(from.clone());
        }
        let mut report = parse(serde_json::json!({ "streams": [stream] })).expect("parse");
        report.audio.remove(0)
    }

    #[test]
    fn flac_depth_comes_from_its_raw_sample_bits() {
        let flac = audio_stream(serde_json::json!({
            "codec_name": "flac", "sample_rate": "96000", "bits_per_raw_sample": "24",
            "time_base": "1/96000", "start_pts": 0, "duration_ts": 288000,
        }));
        assert_eq!(flac.bit_depth, Some(24));
        assert_eq!(flac.timing.duration_samples, Some(288_000));
        assert_eq!(flac.timing.initial_padding, None);
        let aac = audio_stream(serde_json::json!({"codec_name": "aac", "sample_rate": "44100"}));
        assert_eq!(aac.bit_depth, None, "a lossy stream has no depth");
    }

    #[test]
    fn opus_pre_skip_and_length_in_samples() {
        let opus = audio_stream(serde_json::json!({
            "codec_name": "opus", "sample_rate": "48000", "initial_padding": 312,
            "time_base": "1/48000", "start_pts": 0, "start_time": "0.000000",
            "duration_ts": 144312, "duration": "3.006500",
        }));
        assert_eq!(opus.timing.initial_padding, Some(312));
        assert_eq!(opus.timing.duration_samples, Some(144_312));
        assert_eq!(opus.timing.start_samples, Some(0));
    }

    #[test]
    fn mp3_lame_delay_shows_as_its_start() {
        // ffmpeg's own LAME encode of 3 s at 44.1 kHz: 576 + 529 samples in.
        let mp3 = audio_stream(serde_json::json!({
            "codec_name": "mp3", "sample_rate": "44100", "bit_rate": "256000",
            "time_base": "1/14112000", "start_pts": 353600, "start_time": "0.025057",
            "duration_ts": 42336000, "duration": "3.000000",
        }));
        assert_eq!(mp3.timing.start_samples, Some(1105));
        assert_eq!(mp3.timing.duration_samples, Some(132_300));
        assert_eq!(mp3.bit_rate, Some(256_000));
    }

    #[test]
    fn aac_priming_frames_and_skip_side_data() {
        let aac = audio_stream(serde_json::json!({
            "codec_name": "aac", "sample_rate": "44100", "initial_padding": 1024,
            "time_base": "1/44100", "start_pts": 0, "duration_ts": 132300, "nb_frames": "131",
            "side_data_list": [{"side_data_type": "Skip Samples", "skip_samples": 1024, "discard_padding": 820}],
        }));
        assert_eq!(aac.timing.initial_padding, Some(1024));
        assert_eq!(aac.timing.frames, Some(131));
        assert_eq!(aac.timing.skip_samples, Some(1024));
        assert_eq!(aac.timing.discard_padding, Some(820));
    }

    #[test]
    fn timing_falls_back_to_seconds_without_a_time_base() {
        let opus = audio_stream(serde_json::json!({
            "codec_name": "opus", "sample_rate": "48000",
            "start_time": "-0.006500", "duration": "3.006500",
        }));
        assert_eq!(opus.timing.start_samples, Some(-312));
        assert_eq!(opus.timing.duration_samples, Some(144_312));
    }

    #[test]
    fn audio_only_file_has_no_video_stream() {
        let v = serde_json::json!({
            "streams": [
                {"codec_type": "audio", "codec_name": "aac", "channels": 2, "index": 1}
            ]
        });
        let r = parse(v).expect("parse");
        assert!(r.video.is_none());
        assert_eq!(r.audio.len(), 1);
        assert_eq!(r.audio[0].codec, "aac");
    }

    #[test]
    fn unknown_video_codec_is_other_and_keeps_its_name() {
        let v = serde_json::json!({
            "streams": [
                {"codec_type": "video", "codec_name": "xxyzz", "width": 1280, "height": 720, "index": 0}
            ]
        });
        let video = parse(v).expect("parse").video.expect("video");
        assert_eq!(video.codec, VideoCodec::Other);
        assert_eq!(video.codec_name, "xxyzz");
    }

    #[test]
    fn cover_art_ahead_of_the_video_is_skipped() {
        let v = serde_json::json!({
            "streams": [
                {"codec_type": "video", "codec_name": "mjpeg", "width": 600, "height": 600, "index": 0,
                 "disposition": {"attached_pic": 1}},
                {"codec_type": "video", "codec_name": "vc1", "width": 1920, "height": 1080, "index": 1,
                 "disposition": {"attached_pic": 0}}
            ]
        });
        let video = parse(v).expect("parse").video.expect("video");
        assert_eq!(video.codec, VideoCodec::Vc1);
        assert_eq!(video.width, 1920);
    }

    #[test]
    fn h264_high_with_aac_stereo() {
        let v = serde_json::json!({
            "streams": [
                {
                    "codec_type": "video",
                    "codec_name": "h264",
                    "profile": "High",
                    "level": 40,
                    "width": 1920,
                    "height": 1080,
                    "pix_fmt": "yuv420p",
                    "r_frame_rate": "24000/1001",
                    "color_primaries": "bt709",
                    "color_transfer": "bt709",
                    "color_space": "bt709",
                    "index": 0
                },
                {
                    "codec_type": "audio",
                    "codec_name": "aac",
                    "profile": "LC",
                    "channels": 2,
                    "channel_layout": "stereo",
                    "sample_rate": "48000",
                    "bits_per_sample": 16,
                    "index": 1,
                    "disposition": {"default": 1, "forced": 0},
                    "tags": {"language": "eng"}
                }
            ],
            "format": {"format_name": "mov,mp4,m4a,3gp,3g2,mj2", "bit_rate": "5000000", "duration": "5400.250000"}
        });
        let r = parse(v).expect("parse");
        let v0 = r.video.as_ref().expect("video");
        assert_eq!(v0.codec, VideoCodec::H264);
        assert_eq!(v0.profile, Some(VideoProfile::H264High));
        assert_eq!(v0.level, Some(40.0));
        assert_eq!(v0.width, 1920);
        assert_eq!(v0.height, 1080);
        assert_eq!(v0.pixel_format, Some(PixelFormat::Yuv420p));
        assert_eq!(v0.bit_depth, Some(8));
        assert_eq!(v0.frame_rate, Some(23.976025));
        assert_eq!(v0.color_space, Some(ColorPrimaries::Bt709));
        assert_eq!(v0.transfer, Some(HdrTransfer::Sdr));
        assert_eq!(r.container.as_deref(), Some("mov"));
        assert_eq!(r.format_bit_rate, Some(5_000_000));
        assert_eq!(r.duration_ms, Some(5_400_250));
        assert_eq!(r.audio.len(), 1);
        assert_eq!(r.audio[0].codec, "aac");
        assert_eq!(r.audio[0].channels, 2);
        assert_eq!(r.audio[0].channel_layout, Some(ChannelLayout::Stereo));
        assert!(r.audio[0].default);
        assert!(!r.audio[0].forced);
        assert_eq!(r.audio[0].language.as_deref(), Some("eng"));
    }

    #[test]
    fn chapters_come_in_start_order_with_their_titles() {
        let v = serde_json::json!({
            "streams": [],
            "chapters": [
                {"id": 2, "start_time": "1290.500000", "tags": {"title": "End Credits"}},
                {"id": 0, "start_time": "0.000000", "tags": {"title": " Opening "}},
                {"id": 1, "start_time": "85.042000", "tags": {"title": ""}},
                {"id": 3, "start_time": "N/A"}
            ]
        });
        let r = parse(v).expect("parse");
        assert_eq!(
            r.chapters,
            [
                ChapterProbe {
                    start_ms: 0,
                    title: Some("Opening".into())
                },
                ChapterProbe {
                    start_ms: 85_042,
                    title: None
                },
                ChapterProbe {
                    start_ms: 1_290_500,
                    title: Some("End Credits".into())
                },
            ]
        );
    }

    #[test]
    fn container_tags_win_and_ogg_comments_fill_in() {
        let v = serde_json::json!({
            "streams": [{
                "index": 0,
                "codec_type": "audio",
                "codec_name": "opus",
                "channels": 1,
                "tags": {"ARTIST": "Stream Artist", "NARRATOR": " Kate Reading "}
            }],
            "format": {
                "format_name": "ogg",
                "tags": {"artist": "Container Artist", "comment": "", "Album": "Book"}
            }
        });
        let r = parse(v).expect("parse");
        let tags: Vec<_> = r
            .tags
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        assert_eq!(
            tags,
            [
                ("album", "Book"),
                ("artist", "Container Artist"),
                ("narrator", "Kate Reading")
            ]
        );
    }

    #[test]
    fn av1_main_with_opus_stereo_in_webm() {
        let v = serde_json::json!({
            "streams": [
                {
                    "codec_type": "video",
                    "codec_name": "av1",
                    "profile": "Main",
                    "width": 1280,
                    "height": 720,
                    "pix_fmt": "yuv420p",
                    "r_frame_rate": "25/1",
                    "index": 0
                },
                {
                    "codec_type": "audio",
                    "codec_name": "opus",
                    "channels": 2,
                    "channel_layout": "stereo",
                    "index": 1
                }
            ],
            "format": {"format_name": "matroska,webm"}
        });
        let r = parse(v).expect("parse");
        let v0 = r.video.as_ref().expect("video");
        assert_eq!(v0.codec, VideoCodec::Av1);
        assert_eq!(v0.profile, Some(VideoProfile::Av1Main));
        assert_eq!(r.container.as_deref(), Some("matroska"));
        assert_eq!(r.audio[0].codec, "opus");
    }

    #[test]
    fn hevc_ac3_mkv_sdr() {
        let v = serde_json::json!({
            "streams": [
                {
                    "codec_type": "video",
                    "codec_name": "hevc",
                    "profile": "Main",
                    "width": 1920,
                    "height": 1080,
                    "pix_fmt": "yuv420p",
                    "index": 0
                },
                {
                    "codec_type": "audio",
                    "codec_name": "ac3",
                    "channels": 6,
                    "channel_layout": "5.1",
                    "index": 1
                }
            ],
            "format": {"format_name": "matroska,webm"}
        });
        let r = parse(v).expect("parse");
        let v0 = r.video.as_ref().expect("video");
        assert_eq!(v0.codec, VideoCodec::H265);
        assert_eq!(v0.profile, Some(VideoProfile::HevcMain));
        assert_eq!(r.audio[0].codec, "ac3");
        assert_eq!(r.audio[0].channels, 6);
        assert_eq!(r.audio[0].channel_layout, Some(ChannelLayout::Six));
    }

    #[test]
    fn hevc_main10_hdr10_parses_mastering_and_cll() {
        let v = serde_json::json!({
            "streams": [
                {
                    "codec_type": "video",
                    "codec_name": "hevc",
                    "profile": "Main 10",
                    "width": 3840,
                    "height": 2160,
                    "pix_fmt": "yuv420p10le",
                    "color_primaries": "bt2020",
                    "color_transfer": "smpte2084",
                    "color_space": "bt2020nc",
                    "r_frame_rate": "24/1",
                    "index": 0,
                    "side_data_list": [
                        {
                            "side_data_type": "Mastering display metadata",
                            "red_x": "17/25",
                            "red_y": "8/25",
                            "green_x": "53/200",
                            "green_y": "69/100",
                            "blue_x": "3/20",
                            "blue_y": "3/50",
                            "white_point_x": "3127/10000",
                            "white_point_y": "329/1000",
                            "min_luminance": "1/200",
                            "max_luminance": "1000/1"
                        },
                        {
                            "side_data_type": "Content light level metadata",
                            "max_content_light_level": 1000,
                            "max_frame_average_light_level": 400
                        }
                    ]
                }
            ],
            "format": {"format_name": "mov,mp4,m4a,3gp,3g2,mj2"}
        });
        let r = parse(v).expect("parse");
        let v0 = r.video.as_ref().expect("video");
        assert_eq!(v0.codec, VideoCodec::H265);
        assert_eq!(v0.profile, Some(VideoProfile::HevcMain10));
        assert_eq!(v0.pixel_format, Some(PixelFormat::Yuv420p10le));
        assert_eq!(v0.bit_depth, Some(10));
        assert_eq!(v0.color_space, Some(ColorPrimaries::Bt2020));
        assert_eq!(v0.transfer, Some(HdrTransfer::Pq));
        assert_eq!(v0.matrix, Some(MatrixCoefficients::Bt2020Ncl));
        assert_eq!(v0.frame_rate, Some(24.0));
        assert_eq!(v0.side_data.max_cll, Some(1000));
        assert_eq!(v0.side_data.max_fall, Some(400));
        let m = v0.side_data.mastering.as_ref().expect("mastering");
        assert_eq!(m.primary_r, (34000, 16000));
        assert_eq!(m.primary_g, (13250, 34500));
        assert_eq!(m.primary_b, (7500, 3000));
        assert_eq!(m.white_point, (15635, 16450));
        assert_eq!(m.min_luminance, 50);
        assert_eq!(m.max_luminance, 1000);
    }

    #[test]
    fn hevc_dolby_vision_profile_8() {
        let v = serde_json::json!({
            "streams": [
                {
                    "codec_type": "video",
                    "codec_name": "hevc",
                    "profile": "Main 10",
                    "width": 1920,
                    "height": 1080,
                    "pix_fmt": "yuv420p10le",
                    "color_transfer": "smpte2084",
                    "index": 0,
                    "side_data_list": [
                        {
                            "side_data_type": "DOVI configuration record",
                            "dv_version_major": 1,
                            "dv_version_minor": 0,
                            "dv_profile": 8,
                            "dv_level": 9
                        }
                    ]
                }
            ],
            "format": {"format_name": "mp4"}
        });
        let r = parse(v).expect("parse");
        let v0 = r.video.as_ref().expect("video");
        assert_eq!(v0.dovi_profile, Some(DolbyVisionProfile::Profile8));
        assert_eq!(v0.transfer, Some(HdrTransfer::Pq));
    }

    /// What the pinned ffprobe says of an iPhone's Dolby Vision 8.4 clip,
    /// HLG underneath.
    #[test]
    fn hevc_dolby_vision_as_ffprobe_9_names_it() {
        let v = serde_json::json!({
            "streams": [{
                "codec_type": "video",
                "codec_name": "hevc",
                "profile": "Main 10",
                "width": 1920,
                "height": 1080,
                "pix_fmt": "yuv420p10le",
                "color_transfer": "arib-std-b67",
                "index": 0,
                "side_data_list": [
                    {
                        "side_data_type": "DOVI configuration record",
                        "dv_version_major": 1,
                        "dv_version_minor": 0,
                        "dv_profile": 8,
                        "dv_level": 4,
                        "rpu_present_flag": 1,
                        "el_present_flag": 0,
                        "bl_present_flag": 1,
                        "dv_bl_signal_compatibility_id": 4
                    },
                    {"side_data_type": "Display Matrix", "rotation": -90}
                ]
            }],
            "format": {"format_name": "mov,mp4,m4a,3gp,3g2,mj2"}
        });
        let r = parse(v).expect("parse");
        let v0 = r.video.as_ref().expect("video");
        assert_eq!(v0.dovi_profile, Some(DolbyVisionProfile::Profile8));
        assert_eq!(v0.transfer, Some(HdrTransfer::Hlg));
    }

    #[test]
    fn subtitle_pgs_track_decodes() {
        let v = serde_json::json!({
            "streams": [
                {
                    "codec_type": "video",
                    "codec_name": "h264",
                    "width": 1280,
                    "height": 720,
                    "index": 0
                },
                {
                    "codec_type": "subtitle",
                    "codec_name": "hdmv_pgs_subtitle",
                    "index": 2,
                    "disposition": {"default": 0, "forced": 0},
                    "tags": {"language": "eng"}
                }
            ]
        });
        let r = parse(v).expect("parse");
        assert_eq!(r.subtitle.len(), 1);
        assert_eq!(r.subtitle[0].codec, SubtitleCodec::PgsImage);
        assert_eq!(r.subtitle[0].index, 2);
        assert!(!r.subtitle[0].default);
        assert!(!r.subtitle[0].forced);
    }

    #[test]
    fn unknown_subtitle_streams_are_skipped_but_still_counted() {
        let v = serde_json::json!({
            "streams": [
                {"codec_type": "subtitle", "codec_name": "hdmv_text_subtitle", "index": 2},
                {"codec_type": "subtitle", "index": 3},
                {"codec_type": "subtitle", "codec_name": "dvd_subtitle", "index": 4}
            ]
        });
        let r = parse(v).expect("one unknown track doesn't fail the file");
        assert_eq!(r.subtitle.len(), 1);
        assert_eq!(r.subtitle[0].codec, SubtitleCodec::DvdSub);
        assert_eq!(r.subtitle[0].position, 2);
    }

    #[test]
    fn parse_frame_rate_handles_fractional_and_zero() {
        // 24000/1001 in f32 is the closest representable; the
        // exact f64 result is 23.976023976…; f32 rounds to 23.976025.
        assert_eq!(parse_frame_rate("24000/1001").unwrap(), 23.976025);
        assert_eq!(parse_frame_rate("25/1").unwrap(), 25.0);
        assert!(parse_frame_rate("0/0").is_none());
        assert!(parse_frame_rate("nope").is_none());
    }

    #[test]
    fn bit_depth_from_pix_fmt_extraction() {
        assert_eq!(bit_depth_from_pix_fmt("yuv420p"), Some(8));
        assert_eq!(bit_depth_from_pix_fmt("yuv420p10le"), Some(10));
        assert_eq!(bit_depth_from_pix_fmt("yuv420p12le"), Some(12));
        assert_eq!(bit_depth_from_pix_fmt("yuv422p10le"), Some(10));
        assert_eq!(bit_depth_from_pix_fmt("yuv444p"), Some(8));
    }

    #[test]
    fn mastering_without_a_value_is_not_reported() {
        // A stream may give only its luminance, which ffprobe writes as 0/0
        // primaries.
        let entry = serde_json::json!({
            "red_x": "0/0", "red_y": "0/0", "green_x": "0/0", "green_y": "0/0",
            "blue_x": "0/0", "blue_y": "0/0", "white_point_x": "0/0", "white_point_y": "0/0",
            "min_luminance": "1/10000", "max_luminance": "1000/1"
        });
        assert_eq!(parse_mastering_display(&entry), None);
    }

    #[test]
    fn map_video_profile_for_codec_disambiguates_main() {
        assert_eq!(
            map_video_profile_for_codec(VideoCodec::H264, "Main"),
            Some(VideoProfile::H264Main)
        );
        assert_eq!(
            map_video_profile_for_codec(VideoCodec::H265, "Main"),
            Some(VideoProfile::HevcMain)
        );
        assert_eq!(
            map_video_profile_for_codec(VideoCodec::Av1, "Main"),
            Some(VideoProfile::Av1Main)
        );
    }

    #[test]
    fn map_video_profile_for_codec_disambiguates_high() {
        assert_eq!(
            map_video_profile_for_codec(VideoCodec::H264, "High"),
            Some(VideoProfile::H264High)
        );
        assert_eq!(
            map_video_profile_for_codec(VideoCodec::Av1, "High"),
            Some(VideoProfile::Av1High)
        );
    }

    #[test]
    fn map_video_profile_for_codec_names_vp9_profiles() {
        assert_eq!(
            map_video_profile_for_codec(VideoCodec::Vp9, "Profile 2"),
            Some(VideoProfile::Vp9Profile2)
        );
    }

    #[test]
    fn map_audio_codec_covers_ffprobe_names() {
        assert_eq!(map_audio_codec("eac3"), Some(AudioCodec::Eac3));
        assert_eq!(map_audio_codec("pcm_s24le"), Some(AudioCodec::Pcm));
        assert_eq!(map_audio_codec("alac"), Some(AudioCodec::Alac));
        assert_eq!(map_audio_codec("wavpack"), None);
    }

    #[test]
    fn map_video_profile_for_codec_keeps_unique_strings() {
        assert_eq!(
            map_video_profile_for_codec(VideoCodec::H265, "Main 10"),
            Some(VideoProfile::HevcMain10)
        );
        assert_eq!(
            map_video_profile_for_codec(VideoCodec::H264, "High 10"),
            Some(VideoProfile::H264High10)
        );
        assert_eq!(
            map_video_profile_for_codec(VideoCodec::H265, "Format Range Extensions"),
            Some(VideoProfile::HevcHigh)
        );
    }
}
