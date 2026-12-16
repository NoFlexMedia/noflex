// SPDX-License-Identifier: AGPL-3.0-only
//
// Progressive delivery of audio-only media, for a music player: the file as
// it is, its stream copied into a container the client takes, or a whole
// encode to one file, with the numbers a player needs to trim each track to
// its real samples. HLS isn't used here: a track is minutes long and encodes
// in a second or two, so one cached file seeks better than segments.

use std::path::Path;

use async_graphql::{Enum, InputObject};
use noflex_core::AudioCodec;
use serde::{Deserialize, Serialize};

use crate::{
    ffmpeg_argv::TranscodeInput,
    probe::{AudioStreamProbe, ProbeReport, map_audio_codec},
    reasons::TranscodeReasons,
};

/// How much of a track a client wants sent.
#[derive(Enum, Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AudioQuality {
    /// The file as stored wherever the client plays it, lossless staying
    /// lossless; otherwise the closest the client takes.
    #[default]
    Original,
    /// Overkill: 96/128/160 kb/s per channel for Opus/AAC/MP3.
    Overkill,
    /// Transparent: 80/96/128 kb/s per channel for Opus/AAC/MP3.
    High,
    /// Normal: 64/80/96 kb/s per channel for Opus/AAC/MP3.
    Medium,
    /// Low: 48/64/80 kb/s per channel for Opus/AAC/MP3.
    Low,
    /// Data saver: 32/48/64 kb/s per channel for Opus/AAC/MP3.
    Minimum,
}

impl AudioQuality {
    /// The preset's total bitrate for the delivered codec and channel count.
    /// `Original` sets no target. Lossy sources we only copy, such as Vorbis,
    /// are compared against AAC.
    pub fn bitrate_bps(self, codec: AudioCodec, channels: u8) -> Option<u64> {
        let [minimum, low, medium, high, overkill] = preset_bitrates(codec, channels);
        Some(match self {
            Self::Original => return None,
            Self::Overkill => overkill,
            Self::High => high,
            Self::Medium => medium,
            Self::Low => low,
            Self::Minimum => minimum,
        })
    }
}

fn preset_bitrates(codec: AudioCodec, channels: u8) -> [u64; 5] {
    let per_channel = match codec {
        AudioCodec::Opus => [32, 48, 64, 80, 96],
        AudioCodec::Mp3 => [64, 80, 96, 128, 160],
        _ => [48, 64, 80, 96, 128],
    };
    per_channel.map(|kbps| kbps * 1000 * u64::from(channels))
}

/// A container an audio file is in, as a client names what it plays.
#[derive(Enum, Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AudioContainer {
    Flac,
    Ogg,
    #[graphql(name = "MP3")]
    Mp3,
    /// ISO BMFF as a whole file, its index up front: `.m4a`, `.mp4`, `.m4b`.
    #[graphql(name = "M4A")]
    M4a,
    /// Fragmented ISO BMFF, what Media Source Extensions append.
    #[graphql(name = "FMP4")]
    Fmp4,
    /// Matroska and WebM, which ffprobe doesn't tell apart.
    Matroska,
    Wav,
    /// Bare AAC frames.
    Adts,
}

impl AudioContainer {
    /// The container of a source as ffprobe names it (the first of its
    /// `format_name`s); `None` for one no client names.
    pub fn of_source(format: &str) -> Option<Self> {
        Some(match format {
            "flac" => AudioContainer::Flac,
            "ogg" => AudioContainer::Ogg,
            "mp3" => AudioContainer::Mp3,
            "mov" | "mp4" | "m4a" => AudioContainer::M4a,
            "matroska" | "webm" => AudioContainer::Matroska,
            "wav" => AudioContainer::Wav,
            "aac" => AudioContainer::Adts,
            _ => return None,
        })
    }

    /// Whether the server writes `codec` into this container. Only these
    /// five are written; any other is played only as a source is.
    pub fn carries(self, codec: AudioCodec) -> bool {
        match self {
            AudioContainer::Flac => codec == AudioCodec::Flac,
            AudioContainer::Ogg => matches!(
                codec,
                AudioCodec::Opus | AudioCodec::Flac | AudioCodec::Vorbis
            ),
            AudioContainer::M4a => matches!(codec, AudioCodec::Aac | AudioCodec::Alac),
            AudioContainer::Mp3 => codec == AudioCodec::Mp3,
            AudioContainer::Fmp4 => matches!(
                codec,
                AudioCodec::Aac
                    | AudioCodec::Alac
                    | AudioCodec::Flac
                    | AudioCodec::Opus
                    | AudioCodec::Mp3
            ),
            _ => false,
        }
    }

    /// The extension a delivered file is named with.
    pub fn extension(self) -> &'static str {
        match self {
            AudioContainer::Flac => "flac",
            AudioContainer::Ogg => "ogg",
            AudioContainer::Mp3 => "mp3",
            AudioContainer::M4a => "m4a",
            AudioContainer::Fmp4 => "mp4",
            AudioContainer::Matroska => "mka",
            AudioContainer::Wav => "wav",
            AudioContainer::Adts => "aac",
        }
    }

    /// The `Content-Type` a delivered file is served as.
    pub fn mime_type(self) -> &'static str {
        match self {
            AudioContainer::Flac => "audio/flac",
            AudioContainer::Ogg => "audio/ogg",
            AudioContainer::Mp3 => "audio/mpeg",
            AudioContainer::M4a | AudioContainer::Fmp4 => "audio/mp4",
            AudioContainer::Matroska => "audio/x-matroska",
            AudioContainer::Wav => "audio/wav",
            AudioContainer::Adts => "audio/aac",
        }
    }

    /// Whether a reader can follow the file while ffmpeg writes it. An
    /// M4A's index moves to its front only once it's whole, rewriting it.
    pub fn streams_while_written(self) -> bool {
        self != AudioContainer::M4a
    }
}

/// One container a client plays and the codecs it plays in it.
#[derive(InputObject, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioFormatSupport {
    pub container: AudioContainer,
    pub codecs: Vec<AudioCodec>,
}

/// How a client wants a file with no video delivered: progressively, as
/// one file, rather than over HLS.
#[derive(InputObject, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioPlaybackOptions {
    #[graphql(default)]
    pub quality: AudioQuality,
    /// What the client plays, preferred first: a remux or encode goes into
    /// the first that carries its codec.
    pub formats: Vec<AudioFormatSupport>,
    /// Highest sample rate it plays; above it, audio is resampled.
    pub max_sample_rate: Option<u32>,
    /// Deepest lossless audio it plays, in bits; deeper is requantized.
    pub max_bit_depth: Option<u8>,
    /// Most channels it plays; more are downmixed.
    pub max_channels: Option<u8>,
}

/// How a delivered audio file is made.
#[derive(Enum, Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AudioRoute {
    /// The file as stored.
    Direct,
    /// Its audio copied into another container.
    Remux,
    /// Its audio encoded again.
    Transcode,
}

/// Where the real audio sits among the samples a delivered stream decodes
/// to, at its own rate, so a player can play tracks back to back without a
/// gap.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Gapless {
    /// Samples decoded before the first real one: Opus pre-skip, AAC
    /// priming, an MP3's encoder delay and its decoder's 529. An MP4's edit
    /// list or an Opus header says the same, so a decoder that honours them
    /// has dropped these already.
    pub encoder_delay: u32,
    /// Samples decoded after the last real one; `None` where nothing says.
    pub padding: Option<u32>,
    /// The real audio's length; `None` where nothing says.
    pub duration_samples: Option<u64>,
}

/// What [`decide_audio`] settled on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioDeliveryPlan {
    pub route: AudioRoute,
    /// Index into [`ProbeReport::audio`] of the stream delivered.
    pub stream: usize,
    pub container: AudioContainer,
    pub codec: AudioCodec,
    pub sample_rate: u32,
    pub channels: u8,
    /// Bits a sample of lossless audio; `None` for lossy.
    pub bit_depth: Option<u8>,
    /// The encode's target for a transcode, else the source's where known.
    pub bitrate_bps: Option<u64>,
    /// Why the file isn't played as stored; empty for
    /// [`AudioRoute::Direct`].
    pub reasons: TranscodeReasons,
    pub gapless: Gapless,
}

/// Why [`decide_audio`] found nothing to deliver.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum AudioDecisionError {
    /// The file has no audio stream at that index.
    #[error("no such audio stream")]
    NoStream,
    /// The client declared no container and codec the file plays as or the
    /// server can write.
    #[error("no audio format the client plays can be delivered")]
    NoFormat,
}

/// Opus' pre-skip as libopus encodes at 48 kHz: its 6.5 ms lookahead.
const OPUS_PRE_SKIP: u32 = 312;
/// ffmpeg's AAC encoder primes one frame.
const AAC_PRIMING: u32 = 1024;
/// LAME's encoder delay plus the 529 samples an MP3 decoder lags by.
const MP3_DELAY: u32 = 576 + 529;
/// Lossless output is at most 24 bits: no DAC resolves more.
const MAX_LOSSLESS_DEPTH: u8 = 24;

/// Decide how to deliver audio stream `stream` of `probe` to a client that
/// asked for `options`, under `max_bitrate_bps` (the user's or client's
/// bitrate limit). Plays the file as stored when the client takes it within
/// its limits and the quality asked for, copies its stream into a container
/// the client takes when only the container is wrong, and otherwise encodes:
/// to FLAC or ALAC when a lossless original only breaks a limit the client
/// set on rate, depth or channels, else to Opus, or AAC or MP3 for a client
/// that doesn't play Opus.
///
/// # Errors
/// [`AudioDecisionError::NoStream`] for a stream `probe` doesn't have, and
/// [`AudioDecisionError::NoFormat`] when nothing the client declared fits.
pub fn decide_audio(
    probe: &ProbeReport,
    stream: usize,
    options: &AudioPlaybackOptions,
    max_bitrate_bps: Option<u64>,
) -> Result<AudioDeliveryPlan, AudioDecisionError> {
    plan_audio(probe, stream, options, None, max_bitrate_bps)
}

/// Like [`decide_audio`], for a player asking for one format and an optional
/// numeric bitrate rather than a listening preset. An encode aims at that
/// total bitrate, never above the user's `max_bitrate_bps`.
pub fn decide_audio_for_format(
    probe: &ProbeReport,
    stream: usize,
    format: AudioFormatSupport,
    bitrate_bps: Option<u64>,
    max_bitrate_bps: Option<u64>,
) -> Result<AudioDeliveryPlan, AudioDecisionError> {
    let options = AudioPlaybackOptions {
        quality: AudioQuality::Original,
        formats: vec![format],
        max_sample_rate: None,
        max_bit_depth: None,
        max_channels: None,
    };
    plan_audio(probe, stream, &options, bitrate_bps, max_bitrate_bps)
}

fn plan_audio(
    probe: &ProbeReport,
    stream: usize,
    options: &AudioPlaybackOptions,
    target_bps: Option<u64>,
    max_bitrate_bps: Option<u64>,
) -> Result<AudioDeliveryPlan, AudioDecisionError> {
    let source = probe
        .audio
        .get(stream)
        .ok_or(AudioDecisionError::NoStream)?;
    if options.max_channels == Some(0) || options.max_sample_rate == Some(0) {
        return Err(AudioDecisionError::NoFormat);
    }
    let codec = map_audio_codec(&source.codec);
    let lossless = is_lossless(&source.codec);
    // A stream with no rate of its own is taken at the rate Opus decodes to.
    let rate = source.sample_rate.unwrap_or(48_000);
    let bitrate = source.bit_rate.or(probe.format_bit_rate);
    let max_bitrate_bps = target_bps.into_iter().chain(max_bitrate_bps).min();
    let channels = source
        .channels
        .min(options.max_channels.unwrap_or(u8::MAX))
        .max(1);
    // Surround is kept on the lossless path, but not at the cost of
    // multiplying a listening preset's data budget.
    let lossy_channels = channels.min(2);

    let mut reasons = TranscodeReasons::empty();
    if options.max_sample_rate.is_some_and(|max| rate > max) {
        reasons |= TranscodeReasons::AudioSampleRateNotSupported;
    }
    let depth = lossless.then_some(source.bit_depth).flatten();
    if options
        .max_bit_depth
        .is_some_and(|max| depth.is_some_and(|depth| depth > max))
    {
        reasons |= TranscodeReasons::AudioBitDepthNotSupported;
    }
    if options
        .max_channels
        .is_some_and(|max| source.channels > max)
    {
        reasons |= TranscodeReasons::AudioChannelsNotSupported;
    }
    // Judge a copy by its own codec, not the one we'd encode to. VBR can
    // overshoot a preset by a tenth, but never relax a hard ceiling.
    if let Some(tier) = options
        .quality
        .bitrate_bps(codec.unwrap_or(AudioCodec::Aac), lossy_channels)
        && (lossless || bitrate.is_some_and(|bps| bps > tier + tier / 10))
    {
        reasons |= TranscodeReasons::AudioBitrateExceedsLimit;
    }
    if max_bitrate_bps.is_some_and(|max| bitrate.is_none_or(|bps| bps > max)) {
        reasons |= TranscodeReasons::ContainerBitrateExceedsLimit;
    }
    let plays = |format: &&AudioFormatSupport, codec: AudioCodec| format.codecs.contains(&codec);
    if !codec.is_some_and(|codec| options.formats.iter().any(|f| plays(&f, codec))) {
        reasons |= TranscodeReasons::AudioCodecNotSupported;
    }

    if reasons.is_empty()
        && let Some(codec) = codec
    {
        let kept = |route, container, reasons| AudioDeliveryPlan {
            route,
            stream,
            container,
            codec,
            sample_rate: rate,
            channels: source.channels,
            bit_depth: depth,
            bitrate_bps: bitrate,
            reasons,
            gapless: source_gapless(probe, source),
        };
        let stored = probe
            .container
            .as_deref()
            .and_then(AudioContainer::of_source);
        if let Some(stored) = stored
            && options
                .formats
                .iter()
                .any(|f| f.container == stored && plays(&f, codec))
        {
            return Ok(kept(AudioRoute::Direct, stored, TranscodeReasons::empty()));
        }
        if let Some(format) = options
            .formats
            .iter()
            .find(|f| f.container.carries(codec) && plays(f, codec))
        {
            return Ok(kept(
                AudioRoute::Remux,
                format.container,
                TranscodeReasons::ContainerNotSupported,
            ));
        }
        reasons |= TranscodeReasons::ContainerNotSupported;
    }

    let into = |codec: AudioCodec| {
        options
            .formats
            .iter()
            .find(|f| f.container.carries(codec) && plays(f, codec))
            .map(|f| f.container)
    };
    let real = source_gapless(probe, source).duration_samples;
    let encoded = |codec, container, sample_rate, channels, bit_depth, bitrate_bps| {
        Ok(AudioDeliveryPlan {
            route: AudioRoute::Transcode,
            stream,
            container,
            codec,
            sample_rate,
            channels,
            bit_depth,
            bitrate_bps,
            reasons,
            gapless: encoded_gapless(codec, real, rate, sample_rate),
        })
    };

    // A lossless original goes out lossless unless a bitrate rules it out.
    let over_bitrate = reasons.intersects(
        TranscodeReasons::AudioBitrateExceedsLimit | TranscodeReasons::ContainerBitrateExceedsLimit,
    );
    if lossless && !over_bitrate {
        for codec in [AudioCodec::Flac, AudioCodec::Alac] {
            if let Some(container) = into(codec) {
                let ceiling = options
                    .max_bit_depth
                    .unwrap_or(u8::MAX)
                    .clamp(16, MAX_LOSSLESS_DEPTH);
                let depth = depth.unwrap_or(16).clamp(16, ceiling);
                let sample_rate = fit_rate(rate, options.max_sample_rate);
                return encoded(codec, container, sample_rate, channels, Some(depth), None);
            }
        }
    }

    for codec in [AudioCodec::Opus, AudioCodec::Aac, AudioCodec::Mp3] {
        let Some(container) = into(codec) else {
            continue;
        };
        let target = target_bps
            .or_else(|| options.quality.bitrate_bps(codec, lossy_channels))
            .unwrap_or_else(|| {
                // A lossy original that needs another encode gets the next
                // tier up. A lossless or unmeasured one gets the best.
                let [_, low, medium, high, overkill] = preset_bitrates(codec, lossy_channels);
                [low, medium, high]
                    .into_iter()
                    .find(|tier| !lossless && bitrate.is_some_and(|bps| bps <= *tier))
                    .unwrap_or(overkill)
            })
            .min(max_bitrate_bps.unwrap_or(u64::MAX));
        let Some((sample_rate, bps)) =
            encoder_rates(codec, rate, options.max_sample_rate, lossy_channels, target)
        else {
            continue;
        };
        return encoded(
            codec,
            container,
            sample_rate,
            lossy_channels,
            None,
            Some(bps),
        );
    }
    Err(AudioDecisionError::NoFormat)
}

/// A sample rate and bitrate ffmpeg can actually set, so the cache key and
/// the rates reported to the player agree with the encoder.
fn encoder_rates(
    codec: AudioCodec,
    rate: u32,
    max_rate: Option<u32>,
    channels: u8,
    target: u64,
) -> Option<(u32, u64)> {
    // Past 48 kHz a lossy encode spends bits on what nobody hears.
    let max = max_rate.unwrap_or(48_000).min(48_000);
    let channels = u64::from(channels);
    match codec {
        // Opus decodes to 48 kHz even if the encoder ran at a lower rate.
        AudioCodec::Opus if max == 48_000 && target >= 500 => {
            Some((48_000, target.min(256_000 * channels)))
        }
        AudioCodec::Aac if target >= 500 => {
            let rate = standard_rate(rate, max.min(rate))?;
            // AAC-LC allows 6144 bits per channel in each 1024-sample frame.
            Some((rate, target.min(6 * u64::from(rate) * channels)))
        }
        AudioCodec::Mp3 => {
            // Below 32 kb/s only the lower sample rates have a CBR step.
            let max = if target < 32_000 {
                max.min(24_000)
            } else {
                max
            };
            let rate = standard_rate(rate, max.min(rate))?;
            // LAME rounds to the nearest CBR step, which can go over a cap.
            // MPEG-2 and 2.5 have smaller tables than MPEG-1.
            let steps: &[u64] = match rate {
                32_000.. => &[
                    320, 256, 224, 192, 160, 128, 112, 96, 80, 64, 56, 48, 40, 32,
                ],
                16_000.. => &[160, 144, 128, 112, 96, 80, 64, 56, 48, 40, 32, 24, 16, 8],
                8_000.. => &[64, 56, 48, 40, 32, 24, 16, 8],
                _ => return None,
            };
            let bps = steps
                .iter()
                .map(|kbps| kbps * 1000)
                .find(|bps| *bps <= target)?;
            Some((rate, bps))
        }
        _ => None,
    }
}

/// Whether ffprobe's `codec` name is a lossless one.
fn is_lossless(codec: &str) -> bool {
    codec.starts_with("pcm_")
        || codec.starts_with("dsd_")
        || matches!(
            codec,
            "flac" | "alac" | "wavpack" | "ape" | "tta" | "mlp" | "truehd" | "shorten" | "tak"
        )
}

/// `rate` brought to at most `max`, in its own family (44.1 or 48 kHz
/// multiples) where one fits, so the resampler's ratio stays simple.
fn fit_rate(rate: u32, max: Option<u32>) -> u32 {
    let Some(max) = max.filter(|max| rate > *max) else {
        return rate;
    };
    standard_rate(rate, max).unwrap_or(max)
}

fn standard_rate(rate: u32, max: u32) -> Option<u32> {
    const RATES: [u32; 14] = [
        192_000, 176_400, 96_000, 88_200, 48_000, 44_100, 32_000, 24_000, 22_050, 16_000, 12_000,
        11_025, 8_000, 7_350,
    ];
    let family = |r: u32| r.is_multiple_of(11_025);
    RATES
        .iter()
        .copied()
        .find(|r| *r <= max && family(*r) == family(rate))
        .or_else(|| RATES.iter().copied().find(|r| *r <= max))
}

/// The gapless numbers of `source` as stored, which a stream copy keeps.
fn source_gapless(probe: &ProbeReport, source: &AudioStreamProbe) -> Gapless {
    let timing = &source.timing;
    let rate = source.sample_rate.unwrap_or(48_000);
    let smpb = probe
        .tags
        .get("itunsmpb")
        .and_then(|tag| ITunSmpb::parse(tag));
    let duration = timing.duration_samples.or_else(|| {
        probe
            .duration_ms
            .map(|ms| (u128::from(ms) * u128::from(rate) / 1000) as u64)
    });
    let frame_padding = |frame: u64, delay: u32, duration: Option<u64>| {
        let total = timing.frames? * frame;
        u32::try_from(total.checked_sub(u64::from(delay) + duration?)?).ok()
    };
    match source.codec.as_str() {
        // ffprobe counts pre-skip in an Opus stream's length.
        "opus" => {
            let delay = timing.initial_padding.unwrap_or(OPUS_PRE_SKIP);
            Gapless {
                encoder_delay: delay,
                padding: None,
                duration_samples: duration.map(|d| d.saturating_sub(u64::from(delay))),
            }
        }
        "aac" => match smpb {
            Some(smpb) => smpb.gapless(),
            None => {
                let delay = timing.initial_padding.or(timing.skip_samples).unwrap_or(0);
                Gapless {
                    encoder_delay: delay,
                    padding: timing
                        .discard_padding
                        .or_else(|| frame_padding(1024, delay, duration)),
                    duration_samples: duration,
                }
            }
        },
        // ffmpeg reads a LAME header's delay into the start, its decoder lag
        // included, and its padding off the length.
        "mp3" => match (timing.start_samples.filter(|s| *s > 0), smpb) {
            (Some(start), _) => Gapless {
                encoder_delay: u32::try_from(start).unwrap_or(0),
                padding: smpb.map(|smpb| smpb.padding),
                duration_samples: duration,
            },
            (None, Some(smpb)) => Gapless {
                encoder_delay: smpb.delay + 529,
                ..smpb.gapless()
            },
            (None, None) => Gapless {
                encoder_delay: 0,
                padding: None,
                duration_samples: duration,
            },
        },
        _ => Gapless {
            encoder_delay: 0,
            padding: Some(0),
            duration_samples: duration,
        },
    }
}

/// The gapless numbers of `codec` encoded from `real` samples of audio at
/// `from` Hz, resampled to `to`: the encoder's priming, its last frame's
/// fill, and the length at the new rate, which swr rounds up as it flushes.
fn encoded_gapless(codec: AudioCodec, real: Option<u64>, from: u32, to: u32) -> Gapless {
    let duration = real.map(|samples| {
        let scaled = u128::from(samples) * u128::from(to);
        scaled.div_ceil(u128::from(from.max(1))) as u64
    });
    let (delay, frame) = match codec {
        AudioCodec::Opus => (OPUS_PRE_SKIP, 960),
        AudioCodec::Aac => (AAC_PRIMING, 1024),
        AudioCodec::Mp3 => (MP3_DELAY, if to >= 32_000 { 1152 } else { 576 }),
        _ => {
            return Gapless {
                encoder_delay: 0,
                padding: Some(0),
                duration_samples: duration,
            };
        }
    };
    let padding = duration.and_then(|duration| {
        let total = duration + u64::from(delay);
        u32::try_from(total.div_ceil(frame) * frame - total).ok()
    });
    Gapless {
        encoder_delay: delay,
        padding,
        duration_samples: duration,
    }
}

/// iTunes' gapless tag: `" 00000000 00000840 000001CA 00000000003F31F6 …"`,
/// hex for its priming, padding and real length in samples.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ITunSmpb {
    delay: u32,
    padding: u32,
    samples: u64,
}

impl ITunSmpb {
    fn parse(tag: &str) -> Option<Self> {
        let mut fields = tag.split_whitespace().skip(1);
        let mut next = || u64::from_str_radix(fields.next()?, 16).ok();
        let delay = u32::try_from(next()?).ok()?;
        let padding = u32::try_from(next()?).ok()?;
        let samples = next()?;
        (samples > 0).then_some(Self {
            delay,
            padding,
            samples,
        })
    }

    fn gapless(self) -> Gapless {
        Gapless {
            encoder_delay: self.delay,
            padding: Some(self.padding),
            duration_samples: Some(self.samples),
        }
    }
}

impl AudioDeliveryPlan {
    /// ffmpeg's arguments, after the binary, to make this plan's file from
    /// `input` at `output`; empty for [`AudioRoute::Direct`], which makes
    /// nothing. The output is named by `container` alone, so `output` may
    /// carry any extension.
    pub fn ffmpeg_args(
        &self,
        input: &TranscodeInput,
        source: &ProbeReport,
        output: &Path,
    ) -> Vec<String> {
        if self.route == AudioRoute::Direct {
            return Vec::new();
        }
        let mut argv: Vec<String> = [
            "-hide_banner",
            "-nostdin",
            "-v",
            "error",
            "-y",
            // One thread to decode, filter and encode: the server runs many
            // of these at once, and a burst of them must leave the
            // processor to video.
            "-threads",
            "1",
            "-filter_threads",
            "1",
            "-protocol_whitelist",
            input.protocol_whitelist(),
            "-i",
        ]
        .map(str::to_string)
        .to_vec();
        argv.push(input.ffmpeg_arg());
        argv.extend(
            [
                "-map",
                &format!("0:a:{}", self.stream),
                "-vn",
                "-sn",
                "-dn",
                // Tags and cover art are the API's to give; the file carries
                // only sound.
                "-map_metadata",
                "-1",
                "-map_chapters",
                "-1",
                "-threads",
                "1",
            ]
            .map(str::to_string),
        );
        let source = source.audio.get(self.stream);
        if self.route == AudioRoute::Remux {
            argv.extend(["-c:a", "copy"].map(str::to_string));
        } else {
            self.encode_args(source, &mut argv);
        }
        let format: &[&str] = match self.container {
            AudioContainer::Flac => &["-f", "flac"],
            AudioContainer::Ogg => &["-f", "ogg"],
            // The LAME header after the ID3 tag is written again once the
            // encode ends, in place and at the same size, with the frame
            // count and padding; a reader following the file gets the
            // same audio frames, its header still unfilled.
            AudioContainer::Mp3 => &["-f", "mp3"],
            AudioContainer::M4a => &["-f", "mp4", "-movflags", "+faststart"],
            // `delay_moov` holds the index until the first fragment, so its
            // edit list can skip the encoder's priming; one-second fragments
            // reach a reader as soon as they're made.
            _ => &[
                "-f",
                "mp4",
                "-movflags",
                "+empty_moov+delay_moov+default_base_moof",
                "-frag_duration",
                "1000000",
            ],
        };
        argv.extend(format.iter().map(|arg| arg.to_string()));
        argv.push(format!("file:{}", output.display()));
        argv
    }

    fn encode_args(&self, source: Option<&AudioStreamProbe>, argv: &mut Vec<String>) {
        let from_rate = source.and_then(|s| s.sample_rate);
        let from_depth = source.and_then(|s| s.bit_depth);
        let resample = from_rate.is_some_and(|rate| rate != self.sample_rate);
        let requantize =
            matches!((self.bit_depth, from_depth), (Some(to), Some(from)) if to < from);
        let sample_format = match (self.codec, self.bit_depth) {
            (AudioCodec::Flac, Some(16)) => Some("s16"),
            (AudioCodec::Flac, Some(_)) => Some("s32"),
            (AudioCodec::Alac, Some(16)) => Some("s16p"),
            (AudioCodec::Alac, Some(_)) => Some("s32p"),
            _ => None,
        };
        if resample || requantize {
            // The pinned ffmpeg has no soxr; swr with a long filter and a
            // fine phase table, in float, resamples transparently at a few
            // milliseconds a minute of music.
            let mut resampler = format!(
                "aresample={}:resampler=swr:filter_size=128:phase_shift=12:linear_interp=1:cutoff=0.97:internal_sample_fmt=fltp",
                self.sample_rate
            );
            // Rounding float to 16 bits leaves distortion that dither turns
            // into a noise floor; at 24 bits it's below any DAC's.
            if let Some(format) = sample_format {
                resampler.push_str(":osf=");
                resampler.push_str(format);
                if self.bit_depth == Some(16) {
                    resampler.push_str(":dither_method=triangular_hp");
                }
            }
            argv.extend(["-af".to_string(), resampler]);
        }
        let channels = source.map(|s| s.channels);
        if channels != Some(self.channels) {
            argv.extend(["-ac".to_string(), self.channels.to_string()]);
        }
        argv.extend(["-ar".to_string(), self.sample_rate.to_string()]);
        argv.extend(["-c:a".to_string(), self.encoder().to_string()]);
        if let Some(format) = sample_format {
            argv.extend(["-sample_fmt".to_string(), format.to_string()]);
        }
        if let Some(depth) = self.bit_depth.filter(|depth| *depth > 16) {
            argv.extend(["-bits_per_raw_sample".to_string(), depth.to_string()]);
        }
        if let Some(bps) = self.bitrate_bps {
            argv.extend(["-b:a".to_string(), bps.to_string()]);
        }
    }

    /// The ffmpeg encoder a transcode runs.
    pub fn encoder(&self) -> &'static str {
        match self.codec {
            AudioCodec::Opus => "libopus",
            AudioCodec::Mp3 => "libmp3lame",
            AudioCodec::Flac => "flac",
            AudioCodec::Alac => "alac",
            _ => "aac",
        }
    }

    /// Whether the delivered audio is lossless.
    pub fn lossless(&self) -> bool {
        matches!(
            self.codec,
            AudioCodec::Flac | AudioCodec::Alac | AudioCodec::Pcm | AudioCodec::Truehd
        )
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::probe::AudioTiming;

    /// A file holding one audio stream of `codec`, as the scanner keeps its
    /// probe.
    fn track(container: &str, codec: &str, rate: u32, depth: Option<u8>, bps: u64) -> ProbeReport {
        ProbeReport {
            container: Some(container.to_string()),
            audio: vec![AudioStreamProbe {
                index: 0,
                codec: codec.to_string(),
                profile: None,
                bit_depth: depth,
                sample_rate: Some(rate),
                channels: 2,
                channel_layout: None,
                language: None,
                default: true,
                forced: false,
                title: None,
                audio_object_type: None,
                bit_rate: Some(bps),
                timing: AudioTiming {
                    duration_samples: Some(u64::from(rate) * 180),
                    ..Default::default()
                },
            }],
            format_bit_rate: Some(bps),
            duration_ms: Some(180_000),
            ..Default::default()
        }
    }

    fn flac(rate: u32, depth: u8) -> ProbeReport {
        track("flac", "flac", rate, Some(depth), 900_000)
    }

    fn options(
        quality: AudioQuality,
        formats: &[(AudioContainer, &[AudioCodec])],
    ) -> AudioPlaybackOptions {
        AudioPlaybackOptions {
            quality,
            formats: formats
                .iter()
                .map(|(container, codecs)| AudioFormatSupport {
                    container: *container,
                    codecs: codecs.to_vec(),
                })
                .collect(),
            max_sample_rate: None,
            max_bit_depth: None,
            max_channels: None,
        }
    }

    /// What a browser's Media Source Extensions take.
    fn mse() -> AudioPlaybackOptions {
        options(
            AudioQuality::Original,
            &[(
                AudioContainer::Fmp4,
                &[AudioCodec::Flac, AudioCodec::Opus, AudioCodec::Aac],
            )],
        )
    }

    #[test]
    fn the_original_plays_as_stored_where_the_client_takes_it() {
        let opts = options(
            AudioQuality::Original,
            &[(AudioContainer::Flac, &[AudioCodec::Flac])],
        );
        let plan = decide_audio(&flac(44_100, 16), 0, &opts, None).unwrap();
        assert_eq!(plan.route, AudioRoute::Direct);
        assert!(plan.reasons.is_empty());
        assert_eq!(
            (plan.codec, plan.sample_rate, plan.bit_depth),
            (AudioCodec::Flac, 44_100, Some(16))
        );
        assert_eq!(plan.gapless.encoder_delay, 0);
        assert_eq!(plan.gapless.duration_samples, Some(44_100 * 180));
    }

    #[test]
    fn a_container_the_client_lacks_is_remuxed_into_one_it_has() {
        let plan = decide_audio(&flac(96_000, 24), 0, &mse(), None).unwrap();
        assert_eq!(plan.route, AudioRoute::Remux);
        assert_eq!(plan.container, AudioContainer::Fmp4);
        assert_eq!(plan.codec, AudioCodec::Flac);
        assert_eq!(plan.bit_depth, Some(24), "a remux stays lossless");
        assert_eq!(plan.reasons, TranscodeReasons::ContainerNotSupported);
        let alac = track("mov", "alac", 44_100, Some(16), 800_000);
        let plan = decide_audio(&alac, 0, &mse(), None).unwrap();
        assert_eq!(
            (plan.route, plan.codec),
            (AudioRoute::Transcode, AudioCodec::Flac),
            "ALAC the client can't decode goes out as FLAC, still lossless"
        );
        assert_eq!(plan.reasons, TranscodeReasons::AudioCodecNotSupported);
    }

    #[test]
    fn hi_res_past_the_clients_limits_is_brought_down_losslessly() {
        let mut opts = options(
            AudioQuality::Original,
            &[(AudioContainer::Flac, &[AudioCodec::Flac])],
        );
        opts.max_sample_rate = Some(48_000);
        opts.max_bit_depth = Some(16);
        let plan = decide_audio(&flac(96_000, 24), 0, &opts, None).unwrap();
        assert_eq!(plan.route, AudioRoute::Transcode);
        assert_eq!(
            (plan.codec, plan.sample_rate, plan.bit_depth),
            (AudioCodec::Flac, 48_000, Some(16))
        );
        assert_eq!(
            plan.reasons,
            TranscodeReasons::AudioSampleRateNotSupported
                | TranscodeReasons::AudioBitDepthNotSupported
        );
        assert_eq!(plan.gapless.duration_samples, Some(48_000 * 180));
        // 88.2 kHz stays in its family, which resamples by a simple ratio.
        let plan = decide_audio(&flac(88_200, 24), 0, &opts, None).unwrap();
        assert_eq!(plan.sample_rate, 44_100);
        // Within the limits nothing is touched.
        let plan = decide_audio(&flac(44_100, 16), 0, &opts, None).unwrap();
        assert_eq!(plan.route, AudioRoute::Direct);
    }

    #[test]
    fn presets_set_the_encoder_and_the_plan_per_output_channel() {
        let qualities = [
            AudioQuality::Minimum,
            AudioQuality::Low,
            AudioQuality::Medium,
            AudioQuality::High,
            AudioQuality::Overkill,
        ];
        for (codec, per_channel) in [
            (AudioCodec::Opus, [32, 48, 64, 80, 96]),
            (AudioCodec::Aac, [48, 64, 80, 96, 128]),
            (AudioCodec::Mp3, [64, 80, 96, 128, 160]),
        ] {
            for (quality, kbps) in qualities.into_iter().zip(per_channel) {
                for channels in [1, 2] {
                    let mut probe = flac(44_100, 16);
                    probe.audio[0].channels = channels;
                    let opts = options(quality, &[(AudioContainer::Fmp4, &[codec])]);
                    let plan = decide_audio(&probe, 0, &opts, None).unwrap();
                    let bps = kbps * 1000 * u64::from(channels);
                    assert_eq!(
                        (plan.codec, plan.channels, plan.bitrate_bps),
                        (codec, channels, Some(bps)),
                        "{quality:?}"
                    );
                    assert_eq!(after(&args(&plan, &probe), "-b:a"), bps.to_string());
                }
            }
        }
    }

    #[test]
    fn a_lossy_tier_encodes_to_opus_first() {
        let opts = options(
            AudioQuality::Medium,
            &[
                (AudioContainer::Fmp4, &[AudioCodec::Aac]),
                (AudioContainer::Ogg, &[AudioCodec::Opus]),
            ],
        );
        let plan = decide_audio(&flac(96_000, 24), 0, &opts, None).unwrap();
        assert_eq!(plan.route, AudioRoute::Transcode);
        assert_eq!(
            (plan.codec, plan.container),
            (AudioCodec::Opus, AudioContainer::Ogg),
            "Opus wins wherever the client takes it"
        );
        assert_eq!(plan.bitrate_bps, Some(128_000));
        assert_eq!((plan.sample_rate, plan.bit_depth), (48_000, None));
        assert_eq!(
            plan.reasons,
            TranscodeReasons::AudioCodecNotSupported | TranscodeReasons::AudioBitrateExceedsLimit
        );
        assert_eq!(plan.gapless.encoder_delay, 312);
        assert_eq!(plan.gapless.duration_samples, Some(48_000 * 180));
        // 312 + 8,640,000 samples fill 9,001 frames of 960 but for 648.
        assert_eq!(plan.gapless.padding, Some(648));
    }

    #[test]
    fn a_client_without_opus_gets_aac_at_the_tier() {
        let opts = options(
            AudioQuality::High,
            &[(AudioContainer::M4a, &[AudioCodec::Aac])],
        );
        let plan = decide_audio(&flac(96_000, 24), 0, &opts, None).unwrap();
        assert_eq!(
            (plan.codec, plan.container, plan.bitrate_bps),
            (AudioCodec::Aac, AudioContainer::M4a, Some(192_000))
        );
        assert_eq!(plan.sample_rate, 48_000, "AAC is sent at 48 kHz at most");
        assert_eq!(plan.gapless.encoder_delay, 1024);
        // So is a client capped below 48 kHz, which Opus can't be.
        let mut opts = options(
            AudioQuality::High,
            &[(
                AudioContainer::Fmp4,
                &[AudioCodec::Mp3, AudioCodec::Opus, AudioCodec::Aac],
            )],
        );
        opts.max_sample_rate = Some(44_100);
        opts.max_channels = Some(1);
        let plan = decide_audio(&flac(44_100, 16), 0, &opts, None).unwrap();
        assert_eq!((plan.codec, plan.sample_rate), (AudioCodec::Aac, 44_100));
        assert_eq!((plan.channels, plan.bitrate_bps), (1, Some(96_000)));
    }

    #[test]
    fn a_copy_gets_its_own_codecs_vbr_tolerance_but_not_past_a_limit() {
        let opts = options(
            AudioQuality::High,
            &[
                (AudioContainer::Ogg, &[AudioCodec::Opus]),
                (AudioContainer::Mp3, &[AudioCodec::Mp3]),
            ],
        );
        let mut near = track("mp3", "mp3", 44_100, None, 281_600);
        let plan = decide_audio(&near, 0, &opts, None).unwrap();
        assert_eq!(
            (plan.route, plan.bitrate_bps),
            (AudioRoute::Direct, Some(281_600))
        );
        near.container = Some("matroska".into());
        let plan = decide_audio(&near, 0, &opts, None).unwrap();
        assert_eq!(
            (plan.route, plan.codec),
            (AudioRoute::Remux, AudioCodec::Mp3)
        );
        let plan = decide_audio(&near, 0, &opts, Some(256_000)).unwrap();
        assert_eq!(plan.reasons, TranscodeReasons::ContainerBitrateExceedsLimit);
        assert_eq!(
            (plan.codec, plan.bitrate_bps),
            (AudioCodec::Opus, Some(160_000))
        );

        let over = track("mp3", "mp3", 44_100, None, 281_601);
        let plan = decide_audio(&over, 0, &opts, None).unwrap();
        assert_eq!(plan.reasons, TranscodeReasons::AudioBitrateExceedsLimit);
        assert_eq!(
            (plan.codec, plan.bitrate_bps),
            (AudioCodec::Opus, Some(160_000))
        );
    }

    #[test]
    fn a_client_playing_only_mp3_gets_an_mp3_file() {
        let opts = options(
            AudioQuality::Medium,
            &[(AudioContainer::Mp3, &[AudioCodec::Mp3])],
        );
        let probe = flac(44_100, 16);
        let plan = decide_audio(&probe, 0, &opts, None).unwrap();
        assert_eq!(plan.route, AudioRoute::Transcode);
        assert_eq!(
            (plan.container, plan.codec, plan.bitrate_bps),
            (AudioContainer::Mp3, AudioCodec::Mp3, Some(192_000))
        );
        let argv = args(&plan, &probe);
        assert_eq!(after(&argv, "-c:a"), "libmp3lame");
        assert_eq!(after(&argv, "-f"), "mp3");
        let threads: Vec<_> = argv
            .iter()
            .enumerate()
            .filter(|(_, arg)| *arg == "-threads")
            .map(|(at, _)| argv[at + 1].as_str())
            .collect();
        assert_eq!(threads, ["1", "1"], "decoder and encoder alike");
    }

    #[test]
    fn a_lossy_original_the_client_cant_decode_goes_at_the_tier_it_fits() {
        let vorbis = track("ogg", "vorbis", 44_100, None, 128_000);
        let opts = options(
            AudioQuality::Original,
            &[(AudioContainer::M4a, &[AudioCodec::Aac])],
        );
        let plan = decide_audio(&vorbis, 0, &opts, None).unwrap();
        assert_eq!(
            (plan.codec, plan.bitrate_bps),
            (AudioCodec::Aac, Some(128_000))
        );
        assert_eq!(plan.reasons, TranscodeReasons::AudioCodecNotSupported);
    }

    #[test]
    fn surround_is_downmixed_for_a_lossy_tier_and_kept_for_the_original() {
        let mut surround = flac(48_000, 24);
        surround.audio[0].channels = 6;
        let low = options(
            AudioQuality::Low,
            &[(AudioContainer::Ogg, &[AudioCodec::Opus])],
        );
        let plan = decide_audio(&surround, 0, &low, None).unwrap();
        assert_eq!((plan.channels, plan.bitrate_bps), (2, Some(96_000)));
        let original = options(
            AudioQuality::Original,
            &[(AudioContainer::Flac, &[AudioCodec::Flac])],
        );
        let plan = decide_audio(&surround, 0, &original, None).unwrap();
        assert_eq!((plan.route, plan.channels), (AudioRoute::Direct, 6));
        let mut stereo_only = original;
        stereo_only.max_channels = Some(2);
        let plan = decide_audio(&surround, 0, &stereo_only, None).unwrap();
        assert_eq!(
            (plan.codec, plan.channels, plan.reasons),
            (
                AudioCodec::Flac,
                2,
                TranscodeReasons::AudioChannelsNotSupported
            )
        );
    }

    #[test]
    fn a_bitrate_limit_turns_lossless_into_lossy() {
        let plan = decide_audio(&flac(44_100, 16), 0, &mse(), Some(500_000)).unwrap();
        assert_eq!(
            (plan.codec, plan.bitrate_bps),
            (AudioCodec::Opus, Some(192_000))
        );
        assert_eq!(plan.reasons, TranscodeReasons::ContainerBitrateExceedsLimit);
        let plan = decide_audio(&flac(44_100, 16), 0, &mse(), Some(100_000)).unwrap();
        assert_eq!(plan.bitrate_bps, Some(100_000));
    }

    #[test]
    fn a_numeric_bitrate_is_a_total_not_a_preset() {
        let probe = flac(44_100, 16);
        let format = AudioFormatSupport {
            container: AudioContainer::Ogg,
            codecs: vec![AudioCodec::Opus],
        };
        let plan = decide_audio_for_format(&probe, 0, format.clone(), Some(224_000), None).unwrap();
        assert_eq!(plan.bitrate_bps, Some(224_000));
        let plan = decide_audio_for_format(&probe, 0, format, Some(224_000), Some(24_000)).unwrap();
        assert_eq!(plan.bitrate_bps, Some(24_000));
    }

    #[test]
    fn an_encoder_never_rounds_a_limit_up() {
        let mut opts = options(
            AudioQuality::Overkill,
            &[(AudioContainer::Mp3, &[AudioCodec::Mp3])],
        );
        let probe = flac(48_000, 24);
        let plan = decide_audio(&probe, 0, &opts, Some(127_000)).unwrap();
        assert_eq!(plan.bitrate_bps, Some(112_000));
        assert_eq!(after(&args(&plan, &probe), "-b:a"), "112000");
        assert_eq!(
            decide_audio(&probe, 0, &opts, Some(0)),
            Err(AudioDecisionError::NoFormat)
        );
        let plan = decide_audio(&probe, 0, &opts, Some(24_000)).unwrap();
        assert_eq!((plan.sample_rate, plan.bitrate_bps), (24_000, Some(24_000)));
        opts.max_sample_rate = Some(24_000);
        let plan = decide_audio(&probe, 0, &opts, None).unwrap();
        assert_eq!(plan.bitrate_bps, Some(160_000));
        opts.max_sample_rate = Some(8_000);
        let plan = decide_audio(&probe, 0, &opts, None).unwrap();
        assert_eq!(plan.bitrate_bps, Some(64_000));
        opts.formats = mse().formats;
        let plan = decide_audio(&probe, 0, &opts, None).unwrap();
        assert_eq!(
            (plan.codec, plan.bitrate_bps),
            (AudioCodec::Aac, Some(96_000))
        );
        opts.max_sample_rate = Some(7_000);
        assert_eq!(
            decide_audio(&probe, 0, &opts, None),
            Err(AudioDecisionError::NoFormat)
        );
    }

    #[test]
    fn nothing_deliverable_is_an_error() {
        let opts = options(
            AudioQuality::Original,
            &[(AudioContainer::Wav, &[AudioCodec::Pcm])],
        );
        assert_eq!(
            decide_audio(&flac(44_100, 16), 0, &opts, None),
            Err(AudioDecisionError::NoFormat)
        );
        assert_eq!(
            decide_audio(&flac(44_100, 16), 3, &mse(), None),
            Err(AudioDecisionError::NoStream)
        );
    }

    #[test]
    fn a_sources_gapless_numbers_come_from_its_probe() {
        let mut aac = track("mov", "aac", 44_100, None, 256_000);
        aac.audio[0].timing = AudioTiming {
            initial_padding: Some(1024),
            duration_samples: Some(132_300),
            frames: Some(131),
            ..Default::default()
        };
        let opts = options(
            AudioQuality::Original,
            &[(AudioContainer::M4a, &[AudioCodec::Aac])],
        );
        let gapless = decide_audio(&aac, 0, &opts, None).unwrap().gapless;
        assert_eq!(
            gapless,
            Gapless {
                encoder_delay: 1024,
                padding: Some(820),
                duration_samples: Some(132_300)
            }
        );
        // iTunes' own tag wins over what the edit list let ffmpeg see.
        aac.tags.insert(
            "itunsmpb".to_string(),
            " 00000000 00000840 000001CA 00000000003F31F6 00000000 00000000".to_string(),
        );
        let gapless = decide_audio(&aac, 0, &opts, None).unwrap().gapless;
        assert_eq!(
            gapless,
            Gapless {
                encoder_delay: 0x840,
                padding: Some(0x1CA),
                duration_samples: Some(0x3F_31F6)
            }
        );

        let mut mp3 = track("mp3", "mp3", 44_100, None, 256_000);
        mp3.audio[0].timing = AudioTiming {
            start_samples: Some(1105),
            duration_samples: Some(132_300),
            ..Default::default()
        };
        let opts = options(
            AudioQuality::Original,
            &[(AudioContainer::Mp3, &[AudioCodec::Mp3])],
        );
        let gapless = decide_audio(&mp3, 0, &opts, None).unwrap().gapless;
        assert_eq!(
            (gapless.encoder_delay, gapless.duration_samples),
            (1105, Some(132_300))
        );

        let mut opus = track("ogg", "opus", 48_000, None, 160_000);
        opus.audio[0].timing = AudioTiming {
            initial_padding: Some(312),
            duration_samples: Some(144_312),
            ..Default::default()
        };
        let opts = options(
            AudioQuality::Original,
            &[(AudioContainer::Ogg, &[AudioCodec::Opus])],
        );
        let gapless = decide_audio(&opus, 0, &opts, None).unwrap().gapless;
        assert_eq!(
            (gapless.encoder_delay, gapless.duration_samples),
            (312, Some(144_000)),
            "ffprobe counts pre-skip in an Opus stream's length"
        );
    }

    #[test]
    fn rates_are_fitted_within_their_family() {
        assert_eq!(fit_rate(192_000, Some(96_000)), 96_000);
        assert_eq!(fit_rate(176_400, Some(96_000)), 88_200);
        assert_eq!(fit_rate(176_400, Some(48_000)), 44_100);
        assert_eq!(fit_rate(96_000, Some(44_100)), 32_000);
        assert_eq!(fit_rate(44_100, Some(48_000)), 44_100);
        assert_eq!(fit_rate(44_100, None), 44_100);
    }

    fn args(plan: &AudioDeliveryPlan, probe: &ProbeReport) -> Vec<String> {
        plan.ffmpeg_args(
            &TranscodeInput::File(PathBuf::from("/music/a.flac")),
            probe,
            Path::new("/cache/a.part"),
        )
    }

    fn after<'a>(argv: &'a [String], flag: &str) -> &'a str {
        let at = argv.iter().position(|arg| arg == flag).expect(flag);
        &argv[at + 1]
    }

    #[test]
    fn a_remux_copies_into_fragments_that_skip_the_priming() {
        let probe = flac(96_000, 24);
        let plan = decide_audio(&probe, 0, &mse(), None).unwrap();
        let argv = args(&plan, &probe);
        assert_eq!(after(&argv, "-c:a"), "copy");
        assert_eq!(after(&argv, "-map"), "0:a:0");
        assert_eq!(
            after(&argv, "-movflags"),
            "+empty_moov+delay_moov+default_base_moof"
        );
        assert_eq!(after(&argv, "-i"), "file:/music/a.flac");
        assert_eq!(argv.last().map(String::as_str), Some("file:/cache/a.part"));
        assert!(!argv.iter().any(|arg| arg == "-af"));
    }

    #[test]
    fn requantizing_dithers_and_resampling_uses_the_long_filter() {
        let probe = flac(96_000, 24);
        let mut opts = options(
            AudioQuality::Original,
            &[(AudioContainer::Flac, &[AudioCodec::Flac])],
        );
        opts.max_sample_rate = Some(48_000);
        opts.max_bit_depth = Some(16);
        let argv = args(&decide_audio(&probe, 0, &opts, None).unwrap(), &probe);
        let filter = after(&argv, "-af");
        assert!(filter.starts_with("aresample=48000:resampler=swr:filter_size=128"));
        assert!(filter.contains(":osf=s16:dither_method=triangular_hp"));
        assert_eq!(after(&argv, "-sample_fmt"), "s16");
        assert_eq!(after(&argv, "-c:a"), "flac");
        assert_eq!(after(&argv, "-f"), "flac");
        // 24 bits out of 24 resampled keeps its depth, undithered.
        opts.max_bit_depth = None;
        let argv = args(&decide_audio(&probe, 0, &opts, None).unwrap(), &probe);
        assert!(!after(&argv, "-af").contains("dither"));
        assert_eq!(after(&argv, "-bits_per_raw_sample"), "24");
    }

    #[test]
    fn an_opus_encode_names_its_bitrate_and_rate() {
        let probe = flac(44_100, 16);
        let opts = options(
            AudioQuality::Low,
            &[(AudioContainer::Ogg, &[AudioCodec::Opus])],
        );
        let plan = decide_audio(&probe, 0, &opts, None).unwrap();
        let argv = args(&plan, &probe);
        assert_eq!(after(&argv, "-c:a"), "libopus");
        assert_eq!(after(&argv, "-b:a"), "96000");
        assert_eq!(after(&argv, "-ar"), "48000");
        assert_eq!(after(&argv, "-f"), "ogg");
        assert!(after(&argv, "-af").starts_with("aresample=48000:"));
        let direct = decide_audio(
            &probe,
            0,
            &options(
                AudioQuality::Original,
                &[(AudioContainer::Flac, &[AudioCodec::Flac])],
            ),
            None,
        )
        .unwrap();
        assert!(args(&direct, &probe).is_empty(), "direct play runs nothing");
    }
}
