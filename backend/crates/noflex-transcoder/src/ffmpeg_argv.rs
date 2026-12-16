// SPDX-License-Identifier: AGPL-3.0-only

use std::path::{Path, PathBuf};

use noflex_core::{AudioCodec, TonemapCurve, VideoCodec, VideoProfile};
use serde::{Deserialize, Serialize};

use crate::{
    decision::{AudioPlan, HlsSegmentContainer, TranscodePlan, VideoPlan, VideoRange},
    encoder::{Encoder, HwBackend},
    hls::{HlsVariant, audio_bitrate_bps},
    hwdecode::HwAccel,
    probe::VideoStreamProbe,
    reasons::TranscodeReasons,
};

/// What ffmpeg reads from. Kept typed so every argv carries the
/// matching `-protocol_whitelist`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TranscodeInput {
    /// A library file; only the `file` protocol is allowed.
    File(PathBuf),
    /// A file another process lends over plain HTTP on the loopback
    /// interface for as long as the job runs, read only as one of `formats`
    /// (`-format_whitelist`). ffmpeg reaches it through `proxy`, which goes
    /// in its environment, never its arguments, as it carries the lender's
    /// secret. It's a user's upload, so its container's metadata (where it
    /// was taken) and chapters never reach the output.
    Lent {
        url: String,
        proxy: LendingProxy,
        formats: &'static str,
    },
}

/// `http_proxy` for an ffmpeg reading a [`TranscodeInput::Lent`] file: the
/// lender's address with its secret as the credentials. Never printed.
#[derive(Clone, PartialEq, Eq)]
pub struct LendingProxy(pub String);

impl std::fmt::Debug for LendingProxy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("LendingProxy(..)")
    }
}

impl TranscodeInput {
    pub fn protocol_whitelist(&self) -> &'static str {
        match self {
            TranscodeInput::File(_) => "file",
            TranscodeInput::Lent { .. } => "http,tcp",
        }
    }

    /// What ffmpeg's environment needs to read it: a lent file's proxy.
    /// `no_proxy` is cleared, as the lender is on the loopback interface,
    /// which it commonly names.
    pub fn apply_env(&self, command: &mut tokio::process::Command) {
        if let TranscodeInput::Lent { proxy, .. } = self {
            command
                .env("http_proxy", &proxy.0)
                .env_remove("no_proxy")
                .env_remove("NO_PROXY");
        }
    }

    /// The `-i` argument. Paths get an explicit `file:` so a name
    /// containing `:` is never parsed as a protocol prefix.
    pub fn ffmpeg_arg(&self) -> String {
        match self {
            TranscodeInput::File(path) => format!("file:{}", path.display()),
            TranscodeInput::Lent { url, .. } => url.clone(),
        }
    }

    pub fn as_path(&self) -> Option<&Path> {
        match self {
            TranscodeInput::File(path) => Some(path),
            TranscodeInput::Lent { .. } => None,
        }
    }
}

/// One rung of the transcode ladder: what a re-encode in `video_codec` can
/// produce, up to `max_pixels` of picture area at `bitrate_kbps`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LadderEntry {
    pub max_pixels: u64,
    pub video_codec: VideoCodec,
    /// The most capable profile to encode at; a client that decodes less gets
    /// its own best.
    pub video_profile: VideoProfile,
    pub audio_codec: AudioCodec,
    pub container: String,
    pub bitrate_kbps: u32,
}

impl LadderEntry {
    /// Audio encode preferences in ladder order, with AAC as a fallback.
    pub fn audio_preferences(ladder: &[Self]) -> Vec<AudioCodec> {
        let mut codecs = Vec::new();
        for codec in ladder
            .iter()
            .map(|rung| rung.audio_codec)
            .chain([AudioCodec::Opus, AudioCodec::Aac])
        {
            if !codecs.contains(&codec) {
                codecs.push(codec);
            }
        }
        codecs
    }

    /// `client`, unless this rung holds its codec to something lower.
    pub fn cap_profile(&self, client: VideoProfile) -> VideoProfile {
        // Encodes are 8-bit, so only H.264 has a choice of profile to rank.
        let rank = |profile| match profile {
            VideoProfile::H264Baseline | VideoProfile::H264ConstrainedBaseline => Some(0),
            VideoProfile::H264Main => Some(1),
            VideoProfile::H264High => Some(2),
            VideoProfile::H264High10 => Some(3),
            _ => None,
        };
        match (rank(self.video_profile), rank(client)) {
            (Some(rung), Some(wanted)) if rung < wanted => self.video_profile,
            _ => client,
        }
    }

    /// The rung for a `pixels`-sized encode in `codec`: the smallest that holds
    /// it, else the largest. A ladder with no rung for `codec` lends its others,
    /// and rungs over `max_bitrate_bps` are out. `None` when none are left.
    pub fn pick(
        ladder: &[Self],
        codec: VideoCodec,
        pixels: u64,
        max_bitrate_bps: Option<u64>,
    ) -> Option<&Self> {
        let has_codec = ladder.iter().any(|rung| rung.video_codec == codec);
        let usable = ladder
            .iter()
            .filter(|rung| !has_codec || rung.video_codec == codec)
            .filter(|rung| {
                max_bitrate_bps
                    .is_none_or(|max| u64::from(rung.bitrate_kbps).saturating_mul(1000) <= max)
            });
        usable
            .clone()
            .filter(|rung| rung.max_pixels >= pixels)
            .min_by_key(|rung| rung.max_pixels)
            .or_else(|| usable.max_by_key(|rung| rung.max_pixels))
    }
}

#[derive(Debug, Clone, Copy)]
pub struct SegmentConfig {
    pub duration_secs: u32,
    /// Set for one run of an on-demand session (`crate::segmented`): the
    /// first segment's index on the session's grid. Segments are numbered
    /// from it and carry source time (plus [`PTS_PAD_SECS`]), and the init
    /// segment comes out the same whichever segment a run starts at, so
    /// runs' segments splice.
    pub start_number: Option<u32>,
}

/// Added to every on-demand run's timestamps. A run from the very start
/// would otherwise begin with negative decode times (B-frames, audio
/// priming), which the muxer shifts for that run alone.
pub const PTS_PAD_SECS: f64 = 1.0;

impl Default for SegmentConfig {
    fn default() -> Self {
        Self {
            duration_secs: 4,
            start_number: None,
        }
    }
}

/// Where a burned-in subtitle track comes from. An embedded stream is
/// named by its position among the input's subtitle streams (0-based), as
/// ffmpeg's `0:s:N` and `subtitles=:si=` count them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubtitleBurnSource {
    /// A text stream, drawn by the `subtitles` filter.
    Embedded(usize),
    /// An image stream (PGS, DVD, DVB, ...), overlaid on the picture: the
    /// `subtitles` filter draws only text.
    EmbeddedImage(usize),
    /// A text sidecar on disk, scanner-discovered or downloaded.
    External(PathBuf),
}

/// One HLS transcode. Output is always an HLS media playlist plus
/// segments next to it.
#[derive(Debug, Clone)]
pub struct TranscodeRequest {
    pub input: TranscodeInput,
    /// Media playlist path; segments land in its directory.
    pub output: PathBuf,
    pub plan: TranscodePlan,
    pub reasons: TranscodeReasons,
    /// Video encoder for `VideoPlan::Encode`; ignored otherwise.
    pub encoder: Encoder,
    pub ladder: LadderEntry,
    pub segment: SegmentConfig,
    /// Resolved VAAPI render node for `-vaapi_device` / `hwupload`.
    pub vaapi_device: Option<PathBuf>,
    /// Decodes the source on the GPU, as
    /// [`HwDecoder::accel_for`](crate::hwdecode::HwDecoder::accel_for) found
    /// for it; `None` decodes on the CPU. Only an encode decodes.
    pub hw_decode: Option<HwAccel>,
    /// How to tone-map, when the plan does.
    pub tonemap: TonemapOptions,
    pub start_secs: Option<f64>,
    /// Bounds the output; also lets progress report a percentage.
    pub duration_secs: Option<f64>,
    /// Index among the source's audio streams; `None` is the first.
    pub audio_stream: Option<usize>,
    pub subtitle_burn: Option<SubtitleBurnSource>,
    /// Shifts the burned-in subtitle by this many ms, later when positive.
    pub subtitle_offset_ms: i64,
    /// Filters an encoded audio stream (`-af`), as [`dialogue_boost_filter`]
    /// does; a copied one is left alone.
    pub audio_filter: Option<String>,
    /// What the master playlist announces for this job, carried here so
    /// the playlist route renders from the job registry alone.
    pub variant: HlsVariant,
    /// Segment files are `<stem>_00000.m4s` and the init `<stem>_init.mp4`,
    /// so several variants share a directory; `None` is `segment_…`/`init.mp4`.
    pub segment_stem: Option<String>,
}

impl TranscodeRequest {
    /// A VOD request with every optional knob off.
    pub fn new(
        input: TranscodeInput,
        output: impl Into<PathBuf>,
        plan: TranscodePlan,
        encoder: Encoder,
        ladder: LadderEntry,
    ) -> Self {
        Self {
            input,
            output: output.into(),
            plan,
            reasons: TranscodeReasons::empty(),
            encoder,
            ladder,
            segment: SegmentConfig::default(),
            vaapi_device: None,
            hw_decode: None,
            tonemap: TonemapOptions::default(),
            start_secs: None,
            duration_secs: None,
            audio_stream: None,
            subtitle_burn: None,
            subtitle_offset_ms: 0,
            audio_filter: None,
            variant: HlsVariant {
                bandwidth_bps: 1,
                resolution: None,
                codecs: String::new(),
                supplemental_codecs: None,
                video_range: None,
                path: "index.m3u8".to_string(),
            },
            segment_stem: None,
        }
    }
}

/// The argv the ffmpeg subprocess receives, `argv[0] == "ffmpeg"`.
/// Pure over the request. Progress is written as `key=value` blocks
/// to stdout (`-progress pipe:1`).
pub fn build_ffmpeg_argv(req: &TranscodeRequest) -> Vec<String> {
    let mut argv: Vec<String> = [
        "ffmpeg",
        "-hide_banner",
        "-loglevel",
        "error",
        "-nostdin",
        "-y",
        "-progress",
        "pipe:1",
        "-nostats",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();

    argv.extend(req.device_args());
    push_input(&mut argv, req, req.duration_secs);
    if req.image_subtitle_input() == 1 {
        argv.push("-noaccurate_seek".to_string());
        push_subtitle_input(&mut argv, req);
    }

    push_streams(&mut argv, req);
    if req.start_secs.is_some() {
        // The seek lands on a keyframe before `start_secs`; in Matroska with
        // B-frames it aims 3/23 s early, a whole GOP back from a keyframe
        // asked for exactly. The muxer would shift every stream to start
        // with the copied packets from there, so dropping them keeps the
        // stream's zero at `start_secs`, where the session reports it.
        argv.extend(["-copypriorss", "0"].map(String::from));
    }
    if matches!(req.input, TranscodeInput::Lent { .. }) {
        argv.extend(["-map_metadata", "-1", "-map_chapters", "-1"].map(String::from));
    }
    if req.segment.start_number.is_some() {
        let start = req.start_secs.unwrap_or(0.0);
        argv.extend([
            "-output_ts_offset".to_string(),
            format!("{}", start + PTS_PAD_SECS),
            "-use_editlist".to_string(),
            "0".to_string(),
        ]);
        if req.plan.segment_container == HlsSegmentContainer::Fmp4 {
            // Each fragment's decode time from its own packets, not from
            // zero at the run's start.
            argv.extend(["-hls_segment_options", "movflags=+frag_discont"].map(String::from));
        }
    }
    push_hls(&mut argv, req);
    argv.push(req.output.display().to_string());
    argv
}

fn push_input(argv: &mut Vec<String>, req: &TranscodeRequest, duration: Option<f64>) {
    if let Some(start) = req.start_secs {
        argv.extend(["-ss".to_string(), format!("{start}")]);
    }
    if let Some(d) = duration {
        argv.extend(["-t".to_string(), format!("{d}")]);
    }
    argv.extend([
        "-protocol_whitelist".to_string(),
        req.input.protocol_whitelist().to_string(),
    ]);
    if let TranscodeInput::Lent { formats, .. } = &req.input {
        argv.extend(["-format_whitelist".to_string(), (*formats).to_string()]);
    }
    argv.extend(["-i".to_string(), req.input.ffmpeg_arg()]);
}

/// The second opening an image burn-in reads its subtitles from, seeked so
/// they land `req.subtitle_offset_ms` later than the picture: the output
/// time of an input's packet is its time less `-ss`, plus `-itsoffset`.
/// A later shift seeks that much earlier, so a cue that runs into the
/// start is still read.
fn push_subtitle_input(argv: &mut Vec<String>, req: &TranscodeRequest) {
    let lead = req.start_secs.unwrap_or(0.0) - req.subtitle_offset_ms as f64 / 1000.0;
    if lead > 0.0 {
        argv.extend(["-ss".to_string(), format!("{lead}")]);
    } else if lead < 0.0 {
        argv.extend(["-itsoffset".to_string(), format!("{}", -lead)]);
    }
    argv.extend([
        "-protocol_whitelist".to_string(),
        req.input.protocol_whitelist().to_string(),
        "-i".to_string(),
        req.input.ffmpeg_arg(),
    ]);
}

fn push_streams(argv: &mut Vec<String>, req: &TranscodeRequest) {
    push_video(argv, req);
    match req.plan.audio {
        AudioPlan::None => argv.push("-an".to_string()),
        AudioPlan::Copy { .. } => {
            argv.extend([
                "-map".to_string(),
                audio_map(req),
                "-c:a".to_string(),
                "copy".to_string(),
            ]);
        }
        AudioPlan::Encode { codec, channels } => {
            argv.extend([
                "-map".to_string(),
                audio_map(req),
                "-c:a".to_string(),
                audio_encoder_flag(codec).to_string(),
                "-ac".to_string(),
                channels.to_string(),
            ]);
            if let Some(filter) = &req.audio_filter {
                argv.extend(["-af".to_string(), filter.clone()]);
            }
            if !matches!(codec, AudioCodec::Flac | AudioCodec::Pcm) {
                argv.extend([
                    "-b:a".to_string(),
                    format!("{}", audio_bitrate_bps(codec, channels)),
                ]);
            }
        }
    }
    // HLS renditions never carry subtitles: text tracks are delivered
    // out of band, image tracks only via burn-in.
    argv.push("-sn".to_string());
}

/// The arguments mapping and encoding `req.plan.video`.
pub(crate) fn push_video(argv: &mut Vec<String>, req: &TranscodeRequest) {
    let fmp4 = req.plan.segment_container == HlsSegmentContainer::Fmp4;
    match req.plan.video {
        VideoPlan::None => argv.push("-vn".to_string()),
        VideoPlan::Copy {
            codec,
            range,
            source,
        } => {
            argv.extend(["-map", "0:v:0", "-c:v", "copy"].map(String::from));
            if range == VideoRange::Dovi && fmp4 && codec == VideoCodec::H265 {
                // Profile 5 has no HEVC base to fall back on, and the
                // playlist names it `dvh1`.
                argv.extend(["-tag:v", "dvh1"].map(String::from));
            } else {
                push_hevc_tag(argv, codec, fmp4);
            }
            if range.dovi_over_hls() {
                // ffmpeg's MP4 muxer drops the `dvcC`/`dvvC` box otherwise,
                // and without it no player knows the stream is Dolby Vision.
                argv.extend(["-strict", "unofficial"].map(String::from));
            } else if source.is_dovi() && matches!(codec, VideoCodec::H265 | VideoCodec::Av1) {
                // A Dolby Vision decoder handed RPUs it wasn't told about
                // can misread the picture. H.264's (profile 9) have no
                // filter, and its decoders ignore them.
                argv.extend(["-bsf:v", "dovi_rpu=strip=1"].map(String::from));
            }
        }
        VideoPlan::Encode {
            codec,
            width,
            height,
            tonemap,
            profile,
        } => {
            let filter = video_filter(req, width, height, tonemap);
            let map = match &filter {
                VideoFilter::Chain(_) => "0:v:0",
                VideoFilter::Graph(graph) => {
                    argv.extend(["-filter_complex".to_string(), graph.clone()]);
                    "[v]"
                }
            };
            argv.extend(["-map", map, "-c:v", req.encoder.video_flag()].map(String::from));
            push_hevc_tag(argv, codec, fmp4);
            if let Some(name) = profile_flag(profile, req.encoder.backend()) {
                argv.extend(["-profile:v".to_string(), name.to_string()]);
            }
            let kbps = scaled_bitrate_kbps(&req.ladder, u64::from(width) * u64::from(height));
            argv.extend([
                "-b:v".to_string(),
                format!("{kbps}k"),
                "-maxrate".to_string(),
                format!("{}k", kbps.saturating_mul(3) / 2),
                "-bufsize".to_string(),
                format!("{}k", kbps.saturating_mul(2)),
                // Keyframes on segment boundaries keep segments even
                // and seekable.
                "-force_key_frames".to_string(),
                format!("expr:gte(t,n_forced*{})", req.segment.duration_secs.max(1)),
            ]);
            argv.extend(
                req.encoder
                    .forced_keyframe_args()
                    .iter()
                    .map(|arg| arg.to_string()),
            );
            if req.tonemaps_on_cpu() {
                let flag = match filter {
                    VideoFilter::Chain(_) => "-filter_threads",
                    VideoFilter::Graph(_) => "-filter_complex_threads",
                };
                argv.extend([flag.to_string(), CPU_TONEMAP_THREADS.to_string()]);
            }
            if let VideoFilter::Chain(chain) = filter {
                argv.extend(["-vf".to_string(), chain]);
            }
        }
    }
}

/// MSE and Safari only accept HEVC in MP4 under the `hvc1` sample entry.
/// Video bitrate for a `pixels`-sized encode on `ladder`'s rung: the rung's
/// rate scaled by area (a 480p encode on a 1080p rung doesn't need 1080p's
/// bits), floored at 15% so small outputs stay clean, and never above the
/// rung's rate.
pub fn scaled_bitrate_kbps(ladder: &LadderEntry, pixels: u64) -> u32 {
    if ladder.max_pixels == 0 || pixels >= ladder.max_pixels {
        return ladder.bitrate_kbps;
    }
    let scale = (pixels as f64 / ladder.max_pixels as f64).max(0.15);
    (f64::from(ladder.bitrate_kbps) * scale).round() as u32
}

/// `-profile:v` value for `profile` on `backend`'s encoder; `None`
/// where the encoder's default is the only option offered.
fn profile_flag(profile: VideoProfile, backend: HwBackend) -> Option<&'static str> {
    Some(match profile {
        VideoProfile::H264High | VideoProfile::H264High10 => "high",
        VideoProfile::H264Main => "main",
        VideoProfile::H264Baseline | VideoProfile::H264ConstrainedBaseline => match backend {
            HwBackend::Vaapi | HwBackend::Amf => "constrained_baseline",
            _ => "baseline",
        },
        VideoProfile::HevcMain | VideoProfile::HevcMain10 => "main",
        _ => return None,
    })
}

fn push_hevc_tag(argv: &mut Vec<String>, codec: VideoCodec, fmp4: bool) {
    if fmp4 && codec == VideoCodec::H265 {
        argv.extend(["-tag:v".to_string(), "hvc1".to_string()]);
    }
}

fn audio_map(req: &TranscodeRequest) -> String {
    format!("0:a:{}", req.audio_stream.unwrap_or(0))
}

/// Dialogue boost, as an audio filter chain over a source track of
/// `channels`, out in stereo. Every client that shapes sound itself mirrors
/// these numbers:
///
/// 1. Downmix with the centre lifted: L = 0.6·FL + 1.0·FC + 0.4·SL (BL
///    where there are no side channels), R mirrored, LFE dropped. Stereo
///    keeps its mix, and mono goes to both sides.
/// 2. High-pass at 120 Hz.
/// 3. Peaking EQ, +4 dB at 2.5 kHz, Q 0.9.
/// 4. Compressor: threshold −24 dBFS, ratio 3:1, attack 10 ms, release
///    250 ms, soft knee (9 dB), makeup +6 dB.
/// 5. Limiter at −1 dBFS.
pub fn dialogue_boost_filter(channels: u8) -> String {
    // `pan` skips a channel its source lacks. Below seven channels no common
    // layout has both side and back pairs, so naming both takes whichever is
    // there; from seven on, every common layout has sides.
    let downmix = match channels {
        0..=1 => Some("pan=stereo|c0=c0|c1=c0"),
        2 => None,
        3..=6 => Some("pan=stereo|FL=0.6*FL+FC+0.4*SL+0.4*BL|FR=0.6*FR+FC+0.4*SR+0.4*BR"),
        _ => Some("pan=stereo|FL=0.6*FL+FC+0.4*SL|FR=0.6*FR+FC+0.4*SR"),
    };
    downmix
        .into_iter()
        .chain([DIALOGUE_BOOST_SHAPING])
        .collect::<Vec<_>>()
        .join(",")
}

/// Steps 2 to 5 of [`dialogue_boost_filter`]. `knee` is linear: 2.82843 is
/// 9 dB. The limiter's `level` is off, as it would otherwise raise the
/// output back to full scale.
const DIALOGUE_BOOST_SHAPING: &str = "highpass=f=120,equalizer=f=2500:t=q:w=0.9:g=4,\
    acompressor=threshold=-24dB:ratio=3:attack=10:release=250:knee=2.82843:makeup=6dB,\
    alimiter=limit=-1dB:level=disabled";

/// ffmpeg encoder for an audio codec the decision may target.
pub fn audio_encoder_flag(codec: AudioCodec) -> &'static str {
    match codec {
        AudioCodec::Opus => "libopus",
        AudioCodec::Ac3 => "ac3",
        AudioCodec::Eac3 => "eac3",
        AudioCodec::Mp3 => "libmp3lame",
        AudioCodec::Flac => "flac",
        _ => "aac",
    }
}

/// How to tone-map an HDR source.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TonemapOptions {
    /// Run on the GPU where the encoder allows it; see
    /// [`crate::hwdetect::gpu_tonemap_works`].
    pub gpu: bool,
    /// A VAAPI encode tone-maps on its own surfaces, with this. Set only where
    /// [`crate::hwdetect::vaapi_tonemap`] found one that works and
    /// [`TonemapOptions::vaapi_takes`] the source. A run that fails with it
    /// is run again on the CPU, as [`TranscodeRequest::fall_back_to_cpu`]
    /// clears it.
    pub vaapi: Option<VaapiTonemap>,
    /// The curve on the CPU, with libplacebo and with OpenCL; the driver's
    /// tone-mapper has its own.
    pub curve: TonemapCurve,
}

/// What tone-maps HDR on VAAPI surfaces, so the frames never leave the GPU.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VaapiTonemap {
    /// [`opencl_tonemap_filter`], on the same surfaces mapped into OpenCL and
    /// back. Preferred wherever it works: the driver's tone-mapper crushes
    /// shadows, and this one doesn't.
    OpenCl,
    /// The driver's own tone-mapper, [`VAAPI_TONEMAP`], where OpenCL isn't
    /// available (no OpenCL runtime installed, or a driver without VAAPI
    /// sharing).
    Driver,
}

impl TonemapOptions {
    /// Whether a [`VaapiTonemap`] takes `video`: PQ in BT.2020, which takes in
    /// Dolby Vision with an HDR10 base layer (profiles 7 and 8.1). HLG and Dolby Vision profile 5
    /// are neither, and tone-map on the CPU. The driver's tone-mapper also
    /// wants mastering display metadata, which isn't asked for here: Dolby
    /// Vision carries its base layer's in the stream, where a probe doesn't
    /// see it.
    pub fn vaapi_takes(video: &VideoStreamProbe) -> bool {
        matches!(
            VideoRange::of(video),
            VideoRange::Hdr10
                | VideoRange::Hdr10Plus
                | VideoRange::DoviWithHdr10
                | VideoRange::DoviWithEl
        )
    }
}

/// Filter threads for tone-mapping on the CPU. Its passes scale poorly: past
/// this, more threads mostly burn CPU waiting on each other, and ffmpeg's
/// default of one per core costs twice the CPU for about the same speed.
const CPU_TONEMAP_THREADS: &str = "8";

/// HDR to SDR at `width`×`height` on the CPU. Each pass touches every pixel in
/// floating point, so there are as few as possible and they run at the output
/// size: converting and scaling together means a 1080p encode of a 4K source
/// never does this work at 4K.
pub fn cpu_tonemap_filter(width: u32, height: u32, curve: TonemapCurve) -> String {
    format!(
        "zscale=w={width}:h={height}:t=linear:npl=100:p=bt709,format=gbrpf32le,\
         tonemap=tonemap={}:desat=0,zscale=t=bt709:m=bt709:r=tv",
        curve.cpu_name()
    )
}

/// HDR10 to SDR on VAAPI surfaces, by the driver's tone-mapper: on an Arc
/// A380, a 4K HDR10 AV1 source re-encodes at 6.8× real time this way, against
/// 0.44× decoding and tone-mapping on the CPU. Only a fallback for
/// [`opencl_tonemap_filter`], as its fixed curve crushes shadows: on a dark
/// scene of a 4K HDR10 AV1 episode, its frame averaged a luma of 12.8 against
/// 24-32 from libplacebo, the CPU and OpenCL, and a face in shadow all but
/// vanished. The curve can't be changed.
pub const VAAPI_TONEMAP: &str = "tonemap_vaapi=format=nv12:t=bt709:m=bt709:p=bt709";

/// HDR to SDR on VAAPI surfaces with ffmpeg's OpenCL tone-mapper, on
/// P010 frames at the output size. The surfaces are mapped into OpenCL
/// and back without a copy, so this keeps nearly all of [`VAAPI_TONEMAP`]'s
/// speed (5.7× real time for that 4K HDR10 AV1 source on an Arc A380,
/// against 7.4×) while tone-mapping with `curve` as the CPU does, shadows
/// included. libplacebo, which would be better still, can't share VAAPI
/// surfaces there, and copying frames through memory to it runs at 0.45×.
///
/// Unlike the libplacebo path this can't hold the peak still: the filter
/// always measures it, averaged over the scene so far, from the frame
/// before. A run's first frame is tone-mapped by the mastering display's
/// peak alone, so it can differ from what follows for that one frame after
/// each seek. Within a run the result is steady, and a dark scene isn't
/// compressed for a peak it never reaches.
///
/// The `format=vaapi` after mapping back is what lets `hwdownload` follow,
/// as a burned-in subtitle needs.
pub fn opencl_tonemap_filter(curve: TonemapCurve) -> String {
    format!(
        "hwmap=derive_device=opencl,tonemap_opencl=format=nv12:t=bt709:m=bt709:p=bt709:\
         tonemap={}:desat=0,hwmap=derive_device=vaapi:reverse=1,format=vaapi",
        curve.cpu_name()
    )
}

/// Arguments creating the device [`gpu_tonemap_filter`] runs on.
pub const GPU_TONEMAP_DEVICE_ARGS: [&str; 4] =
    ["-init_hw_device", "vulkan=vk", "-filter_hw_device", "vk"];

/// [`cpu_tonemap_filter`] on the GPU, for a fraction of the CPU time. Peak
/// detection stays off because a seek starts a new encode, and adapting from
/// nothing would visibly shift the brightness each time.
pub fn gpu_tonemap_filter(width: u32, height: u32, curve: TonemapCurve) -> String {
    let curve = curve.gpu_name();
    format!(
        "format=yuv420p10le,hwupload,libplacebo=w={width}:h={height}:tonemapping={curve}:\
         peak_detect=false:colorspace=bt709:color_primaries=bt709:color_trc=bt709:range=tv:\
         format=yuv420p,hwdownload,format=yuv420p"
    )
}

impl TranscodeRequest {
    /// The input an image burn-in reads its subtitle stream from. A file is
    /// opened a second time for it, so ffmpeg's sub2video sees nothing but
    /// subtitle packets: on the video's input it also replays the picture
    /// at each video packet's pts, which runs ahead of display order in a
    /// source with B-frames, and a cue or a PGS clear landing behind that
    /// is shown late or dropped. That opening has no accurate seek, whose
    /// trim would drop a cue already on screen when a run starts, and no
    /// `-t`, whose trim counts from the first cue read, before the seek
    /// point; [`image_burn_graph`] ends the run instead. A network input
    /// can't be opened twice, so it reads its own.
    fn image_subtitle_input(&self) -> usize {
        match (&self.subtitle_burn, &self.input) {
            (Some(SubtitleBurnSource::EmbeddedImage(_)), TranscodeInput::File(_)) => 1,
            _ => 0,
        }
    }

    /// Whether this request's tone-mapping runs on the GPU with libplacebo.
    /// VAAPI and QSV can't: they bind the filter device to their own, which
    /// their final upload needs. VAAPI has [`Self::on_vaapi_surfaces`]
    /// instead.
    pub(crate) fn tonemaps_on_gpu(&self) -> bool {
        self.tonemap.gpu
            && matches!(self.plan.video, VideoPlan::Encode { tonemap: true, .. })
            && !matches!(self.encoder.backend(), HwBackend::Vaapi | HwBackend::Qsv)
    }

    /// Stops leaning on the GPU for more than encoding: decoding, which a
    /// stream can trip up in ways the startup probe didn't, and tone-mapping
    /// on VAAPI surfaces, which refuses HDR10 without mastering display
    /// metadata. `false` when it did neither, so failing again on the CPU
    /// is all that's left.
    pub fn fall_back_to_cpu(&mut self) -> bool {
        let leaned = self.hw_decode.is_some() || self.tonemap.vaapi.is_some();
        self.hw_decode = None;
        self.tonemap.vaapi = None;
        leaned
    }

    /// Whether this request's tone-mapping runs on the CPU.
    fn tonemaps_on_cpu(&self) -> bool {
        matches!(self.plan.video, VideoPlan::Encode { tonemap: true, .. })
            && !self.tonemaps_on_gpu()
            && !self.on_vaapi_surfaces()
    }

    /// Whether the picture is scaled and tone-mapped on VAAPI surfaces, which
    /// a VAAPI encode does unless its tone-mapping can't be done there.
    pub(crate) fn on_vaapi_surfaces(&self) -> bool {
        self.encoder.backend() == HwBackend::Vaapi
            && match self.plan.video {
                VideoPlan::Encode { tonemap, .. } => !tonemap || self.tonemap.vaapi.is_some(),
                _ => false,
            }
    }

    /// Options creating the encode's devices and choosing its decoder, for
    /// before the first input. A decode on VAAPI surfaces keeps its frames
    /// there; any other copies them back to memory for the filters.
    pub(crate) fn device_args(&self) -> Vec<String> {
        if !matches!(self.plan.video, VideoPlan::Encode { .. }) {
            return Vec::new();
        }
        let mut args = self.encoder.extra_args(self.vaapi_device.as_deref());
        if self.tonemaps_on_gpu() {
            args.extend(GPU_TONEMAP_DEVICE_ARGS.map(String::from));
        }
        if let Some(accel) = self.hw_decode {
            args.extend(accel.args(self.vaapi_device.as_deref()));
            if self.on_vaapi_surfaces() && Some(accel) == HwBackend::Vaapi.hwaccel() {
                args.extend([
                    "-hwaccel_output_format".to_string(),
                    accel.frames.to_string(),
                ]);
            }
        }
        args
    }
}

/// The picture on VAAPI surfaces at `height`: frames decoded on the GPU stay
/// there, and frames decoded on the CPU are uploaded, at 10 bits where the
/// source has them so the GPU does the conversion. Then it's scaled to 8 bits,
/// or, with `tonemap`, scaled and tone-mapped by it (with `curve`, for OpenCL).
fn vaapi_picture_filter(height: u32, tonemap: Option<VaapiTonemap>, curve: TonemapCurve) -> String {
    let upload = "format=p010|vaapi,hwupload";
    match tonemap {
        Some(VaapiTonemap::OpenCl) => format!(
            "{upload},scale_vaapi=w=-2:h={height}:format=p010,{}",
            opencl_tonemap_filter(curve)
        ),
        Some(VaapiTonemap::Driver) => {
            format!("{upload},scale_vaapi=w=-2:h={height},{VAAPI_TONEMAP}")
        }
        None => {
            format!("format=nv12|p010|vaapi,hwupload,scale_vaapi=w=-2:h={height}:format=nv12")
        }
    }
}

/// An encode's video filters.
enum VideoFilter {
    /// One chain over the first video stream, for `-vf`.
    Chain(String),
    /// A graph that also reads a subtitle stream, for `-filter_complex`;
    /// its output is labelled `[v]`.
    Graph(String),
}

/// Scale / tonemap / burn-in filters. VAAPI and QSV encode from hardware
/// frames, so the chain ends in an upload; software-side work (tonemap,
/// subtitles) always runs before it. On VAAPI surfaces
/// ([`TranscodeRequest::on_vaapi_surfaces`]) the picture is ready on the GPU
/// and only burned-in subtitles come down for the CPU, at the output size.
/// Software and other encoders get an explicit 8-bit 4:2:0 format, or a
/// 10-bit or tonemapped source would make libx264 emit High 10 / 4:4:4 that
/// browsers can't decode.
fn video_filter(req: &TranscodeRequest, width: u32, height: u32, tonemap: bool) -> VideoFilter {
    let width = width & !1;
    let mut image = None;
    let subtitles = req.subtitle_burn.as_ref().and_then(|source| match source {
        SubtitleBurnSource::Embedded(idx) => {
            let path = req
                .input
                .as_path()
                .map(|p| p.display().to_string())
                .unwrap_or_default();
            Some(format!(
                "subtitles=filename={}:si={idx}",
                quoted_filter_value(&path)
            ))
        }
        SubtitleBurnSource::EmbeddedImage(idx) => {
            image = Some(*idx);
            None
        }
        SubtitleBurnSource::External(path) => Some(format!(
            "subtitles=filename={}",
            quoted_filter_value(&path.display().to_string())
        )),
    });
    let burns = req.subtitle_burn.is_some();
    let mut chain: Vec<String> = Vec::new();
    let output = if req.on_vaapi_surfaces() {
        // On VAAPI surfaces, a tone-map has a `VaapiTonemap`.
        let tonemapper = req.tonemap.vaapi.filter(|_| tonemap);
        chain.push(vaapi_picture_filter(height, tonemapper, req.tonemap.curve));
        if !burns {
            return VideoFilter::Chain(chain.join(","));
        }
        chain.push("hwdownload,format=nv12".to_string());
        "format=nv12,hwupload"
    } else {
        let backend = req.encoder.backend();
        if req.tonemaps_on_cpu() {
            chain.push(cpu_tonemap_filter(width, height, req.tonemap.curve));
        }
        if backend == HwBackend::Qsv && !tonemap && !burns {
            // scale_qsv takes no `-2`: the width is spelled out.
            chain.push(format!(
                "format=nv12,hwupload=extra_hw_frames=64,scale_qsv=w={width}:h={height}"
            ));
            return VideoFilter::Chain(chain.join(","));
        }
        if req.tonemaps_on_gpu() {
            chain.push(gpu_tonemap_filter(width, height, req.tonemap.curve));
        } else if !tonemap {
            chain.push(format!("scale=-2:{height}"));
        }
        match backend {
            HwBackend::Vaapi => "format=nv12,hwupload",
            HwBackend::Qsv => "format=nv12,hwupload=extra_hw_frames=64",
            _ => "format=yuv420p",
        }
    };
    if let Some(subtitles) = subtitles {
        // An input seek restarts timestamps at zero, but the subtitles filter
        // matches cues by source time: shift frames back to source time for
        // it, then rebase. A frame shown at `t` gets the cue for `t` less the
        // viewer's shift.
        let shift = req.subtitle_offset_ms as f64 / 1000.0;
        match req.start_secs.filter(|start| *start > 0.0) {
            Some(start) => chain.extend([
                setpts_by(start - shift),
                subtitles,
                "setpts=PTS-STARTPTS".to_string(),
            ]),
            None if shift != 0.0 => {
                chain.extend([setpts_by(-shift), subtitles, setpts_by(shift)]);
            }
            None => chain.push(subtitles),
        }
    }
    if let Some(stream) = image {
        let output = match req.duration_secs {
            Some(d) => format!("trim=end={d},{output}"),
            None => output.to_string(),
        };
        return VideoFilter::Graph(image_burn_graph(
            &chain.join(","),
            &format!("{}:s:{stream}", req.image_subtitle_input()),
            width,
            height,
            &output,
        ));
    }
    chain.push(output.to_string());
    VideoFilter::Chain(chain.join(","))
}

/// `setpts` moving every frame by `secs`.
fn setpts_by(secs: f64) -> String {
    if secs < 0.0 {
        format!("setpts=PTS-{}/TB", -secs)
    } else {
        format!("setpts=PTS+{secs}/TB")
    }
}

/// `picture` over the first video stream, then the `subtitles` stream
/// overlaid, then `output`. The subtitles' canvas is fitted into the
/// `width`×`height` picture and centred, rather than stretched: a
/// Blu-ray's 1080p canvas over a 2160p encode scales up exactly, and over
/// a remux cropped to 800 lines it keeps its shape and stays in frame.
/// Once the video ends, overlay goes on emitting a frame for each new
/// subtitle until those end too, so a bounded run's `output` trims.
fn image_burn_graph(
    picture: &str,
    subtitles: &str,
    width: u32,
    height: u32,
    output: &str,
) -> String {
    format!(
        "[0:v:0]{picture}[base];\
         [{subtitles}]scale=w={width}:h={height}:force_original_aspect_ratio=decrease[sub];\
         [base][sub]overlay=x=(W-w)/2:y=(H-h)/2,{output}[v]"
    )
}

fn push_hls(argv: &mut Vec<String>, req: &TranscodeRequest) {
    let dir = req.output.parent().unwrap_or_else(|| Path::new("."));
    argv.extend([
        "-f".to_string(),
        "hls".to_string(),
        "-hls_time".to_string(),
        req.segment.duration_secs.to_string(),
    ]);
    // Grows as the encode goes; ffmpeg writes a VOD playlist only at the end.
    argv.extend(["-hls_playlist_type", "event"].map(String::from));
    if let Some(start) = req.segment.start_number {
        // Another run may be reading a segment this one rewrites.
        argv.extend([
            "-start_number".to_string(),
            start.to_string(),
            "-hls_flags".to_string(),
            "temp_file".to_string(),
        ]);
    }
    let stem = req.segment_stem.as_deref();
    let pattern = match req.plan.segment_container {
        HlsSegmentContainer::Fmp4 => {
            argv.extend([
                "-hls_segment_type".to_string(),
                "fmp4".to_string(),
                "-hls_fmp4_init_filename".to_string(),
                stem.map_or_else(|| "init.mp4".to_string(), |stem| format!("{stem}_init.mp4")),
            ]);
            format!("{}_%05d.m4s", stem.unwrap_or("segment"))
        }
        HlsSegmentContainer::Ts => format!("{}_%05d.ts", stem.unwrap_or("segment")),
    };
    argv.extend([
        "-hls_segment_filename".to_string(),
        dir.join(pattern).display().to_string(),
    ]);
}

fn quoted_filter_value(value: &str) -> String {
    // argv reaches ffmpeg directly (no shell), so only ffmpeg's parser matters.
    format!("'{}'", value.replace('\\', "\\\\").replace('\'', "\\'"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decision::VideoRange;

    fn encode_plan(tonemap: bool) -> TranscodePlan {
        TranscodePlan {
            segment_container: HlsSegmentContainer::Ts,
            video: VideoPlan::Encode {
                codec: VideoCodec::H264,
                width: 1920,
                height: 1080,
                tonemap,
                profile: VideoProfile::H264High,
            },
            audio: AudioPlan::Encode {
                codec: AudioCodec::Aac,
                channels: 2,
            },
        }
    }

    fn req(encoder: Encoder) -> TranscodeRequest {
        TranscodeRequest::new(
            TranscodeInput::File("/data/movies/blade_runner.mkv".into()),
            "/cache/transcode/br/index.m3u8",
            encode_plan(false),
            encoder,
            LadderEntry {
                max_pixels: 2_073_600,
                video_codec: VideoCodec::H264,
                video_profile: VideoProfile::H264High,
                audio_codec: AudioCodec::Aac,
                container: "ts".to_string(),
                bitrate_kbps: 8000,
            },
        )
    }

    fn after<'a>(argv: &'a [String], flag: &str) -> &'a str {
        let i = argv
            .iter()
            .position(|a| a == flag)
            .unwrap_or_else(|| panic!("{flag} missing: {argv:?}"));
        &argv[i + 1]
    }

    fn vf(argv: &[String]) -> &str {
        after(argv, "-vf")
    }

    #[test]
    fn file_input_is_whitelisted_and_prefixed() {
        let argv = build_ffmpeg_argv(&req(Encoder::Software264));
        let wl = argv
            .iter()
            .position(|a| a == "-protocol_whitelist")
            .unwrap();
        let i = argv.iter().position(|a| a == "-i").unwrap();
        assert!(wl < i, "whitelist must be an input option");
        assert_eq!(argv[wl + 1], "file");
        assert_eq!(argv[i + 1], "file:/data/movies/blade_runner.mkv");
    }

    #[test]
    fn colon_in_filename_stays_a_file() {
        let mut r = req(Encoder::Software264);
        r.input = TranscodeInput::File("concat:/etc/passwd|x.mkv".into());
        let argv = build_ffmpeg_argv(&r);
        assert_eq!(after(&argv, "-i"), "file:concat:/etc/passwd|x.mkv");
        assert_eq!(after(&argv, "-protocol_whitelist"), "file");
    }

    /// A lent file is read as its container alone, its secret stays out of
    /// the arguments, and nothing of where it was taken reaches the output.
    #[test]
    fn lent_input_is_read_as_its_container_without_its_metadata() {
        let mut r = req(Encoder::Software264);
        r.input = TranscodeInput::Lent {
            url: "http://127.0.0.1:4000/lease".into(),
            proxy: LendingProxy("http://lease:secret@127.0.0.1:4000".into()),
            formats: "mov,matroska",
        };
        let argv = build_ffmpeg_argv(&r);
        assert_eq!(after(&argv, "-protocol_whitelist"), "http,tcp");
        assert_eq!(after(&argv, "-format_whitelist"), "mov,matroska");
        assert_eq!(after(&argv, "-i"), "http://127.0.0.1:4000/lease");
        assert_eq!(after(&argv, "-map_metadata"), "-1");
        assert_eq!(after(&argv, "-map_chapters"), "-1");
        assert!(!argv.iter().any(|a| a.contains("secret")), "{argv:?}");
        assert!(!format!("{r:?}").contains("secret"));
    }

    #[test]
    fn software_encode_args() {
        let argv = build_ffmpeg_argv(&req(Encoder::Software264));
        assert_eq!(after(&argv, "-c:v"), "libx264");
        assert_eq!(after(&argv, "-c:a"), "aac");
        assert_eq!(after(&argv, "-b:v"), "8000k");
        assert_eq!(after(&argv, "-ac"), "2");
        assert_eq!(after(&argv, "-b:a"), "128000");
        assert_eq!(vf(&argv), "scale=-2:1080,format=yuv420p");
        assert_eq!(after(&argv, "-progress"), "pipe:1");
        assert!(argv.contains(&"-nostats".to_string()));
        assert!(argv.contains(&"-sn".to_string()));
        assert_eq!(argv[0], "ffmpeg");
    }

    #[test]
    fn nvenc_and_vaapi_flags() {
        let argv = build_ffmpeg_argv(&req(Encoder::Nvenc264));
        assert_eq!(after(&argv, "-c:v"), "h264_nvenc");
        let argv = build_ffmpeg_argv(&req(Encoder::Vaapi265));
        assert_eq!(after(&argv, "-vaapi_device"), "/dev/dri/renderD128");
        assert_eq!(
            vf(&argv),
            "format=nv12|p010|vaapi,hwupload,scale_vaapi=w=-2:h=1080:format=nv12"
        );
        let argv = build_ffmpeg_argv(&req(Encoder::Qsv264));
        assert!(!argv.contains(&"-vaapi_device".to_string()));
        assert_eq!(after(&argv, "-filter_hw_device"), "qs");
        assert!(
            after(&argv, "-init_hw_device").starts_with("qsv=qs:hw_any"),
            "{argv:?}"
        );
        assert_eq!(
            vf(&argv),
            "format=nv12,hwupload=extra_hw_frames=64,scale_qsv=w=1920:h=1080"
        );
    }

    #[test]
    fn copy_plan_emits_no_encoder_or_filter() {
        let mut r = req(Encoder::Vaapi264);
        r.plan = TranscodePlan {
            segment_container: HlsSegmentContainer::Fmp4,
            video: VideoPlan::Copy {
                codec: VideoCodec::H265,
                range: VideoRange::Hdr10,
                source: VideoRange::Hdr10,
            },
            audio: AudioPlan::Copy {
                codec: AudioCodec::Eac3,
            },
        };
        let argv = build_ffmpeg_argv(&r);
        assert_eq!(after(&argv, "-c:v"), "copy");
        assert_eq!(after(&argv, "-c:a"), "copy");
        assert_eq!(after(&argv, "-tag:v"), "hvc1");
        assert!(!argv.contains(&"-vf".to_string()));
        assert!(!argv.contains(&"-vaapi_device".to_string()));
        assert!(!argv.contains(&"-strict".to_string()));
        assert!(!argv.contains(&"-bsf:v".to_string()));
        assert_eq!(after(&argv, "-hls_segment_type"), "fmp4");
        assert_eq!(after(&argv, "-hls_fmp4_init_filename"), "init.mp4");
        assert_eq!(
            after(&argv, "-hls_segment_filename"),
            "/cache/transcode/br/segment_%05d.m4s"
        );
    }

    #[test]
    fn a_dolby_vision_copy_keeps_it_only_for_a_client_presenting_it() {
        let copy = |codec, range, source| {
            let mut r = req(Encoder::Software264);
            r.plan = TranscodePlan {
                segment_container: HlsSegmentContainer::Fmp4,
                video: VideoPlan::Copy {
                    codec,
                    range,
                    source,
                },
                audio: AudioPlan::None,
            };
            build_ffmpeg_argv(&r)
        };
        let kept = copy(
            VideoCodec::H265,
            VideoRange::DoviWithHdr10,
            VideoRange::DoviWithHdr10,
        );
        assert_eq!(after(&kept, "-strict"), "unofficial");
        assert_eq!(after(&kept, "-tag:v"), "hvc1");
        assert!(!kept.contains(&"-bsf:v".to_string()));

        let profile_5 = copy(VideoCodec::H265, VideoRange::Dovi, VideoRange::Dovi);
        assert_eq!(after(&profile_5, "-strict"), "unofficial");
        assert_eq!(after(&profile_5, "-tag:v"), "dvh1");

        for (codec, source) in [
            (VideoCodec::H265, VideoRange::DoviWithHdr10),
            (VideoCodec::H265, VideoRange::DoviWithEl),
            (VideoCodec::Av1, VideoRange::DoviWithHdr10),
        ] {
            let stripped = copy(codec, VideoRange::Hdr10, source);
            assert_eq!(after(&stripped, "-bsf:v"), "dovi_rpu=strip=1");
            assert!(!stripped.contains(&"-strict".to_string()));
        }
        let profile_9 = copy(VideoCodec::H264, VideoRange::Sdr, VideoRange::DoviWithSdr);
        assert!(!profile_9.contains(&"-bsf:v".to_string()));
        assert!(!profile_9.contains(&"-strict".to_string()));
    }

    #[test]
    fn ts_segments_and_vod_playlist() {
        let argv = build_ffmpeg_argv(&req(Encoder::Software264));
        assert_eq!(after(&argv, "-f"), "hls");
        assert_eq!(after(&argv, "-hls_time"), "4");
        assert_eq!(after(&argv, "-hls_playlist_type"), "event");
        assert_eq!(
            after(&argv, "-hls_segment_filename"),
            "/cache/transcode/br/segment_%05d.ts"
        );
        assert!(!argv.contains(&"-hls_segment_type".to_string()));
        assert_eq!(argv.last().unwrap(), "/cache/transcode/br/index.m3u8");
    }

    #[test]
    fn audio_only_and_video_only_plans() {
        let mut r = req(Encoder::Software264);
        r.plan.video = VideoPlan::None;
        r.audio_stream = Some(2);
        let argv = build_ffmpeg_argv(&r);
        assert!(argv.contains(&"-vn".to_string()));
        assert!(!argv.contains(&"0:v:0".to_string()));
        assert_eq!(after(&argv, "-map"), "0:a:2");
        r.plan = encode_plan(false);
        r.plan.audio = AudioPlan::None;
        let argv = build_ffmpeg_argv(&r);
        assert!(argv.contains(&"-an".to_string()));
    }

    #[test]
    fn opus_encode_uses_libopus() {
        let mut r = req(Encoder::Software264);
        r.plan.audio = AudioPlan::Encode {
            codec: AudioCodec::Opus,
            channels: 6,
        };
        let argv = build_ffmpeg_argv(&r);
        assert_eq!(after(&argv, "-c:a"), "libopus");
        assert_eq!(after(&argv, "-b:a"), "384000");
    }

    #[test]
    fn gpu_tonemap_replaces_the_cpu_chain_and_its_scale() {
        let mut r = req(Encoder::Nvenc264);
        r.plan = encode_plan(true);
        r.tonemap.gpu = true;
        let argv = build_ffmpeg_argv(&r);
        assert!(!argv.contains(&"-filter_threads".to_string()));
        let filter = vf(&argv);
        assert!(
            filter.starts_with(
                "format=yuv420p10le,hwupload,libplacebo=w=1920:h=1080:tonemapping=hable:"
            ),
            "{filter}"
        );
        assert!(
            !filter.contains("zscale") && !filter.contains("scale=-2"),
            "{filter}"
        );
        assert!(
            filter.ends_with("hwdownload,format=yuv420p,format=yuv420p"),
            "{filter}"
        );
        // The device has to exist before the input opens.
        let device = argv
            .iter()
            .position(|arg| arg == "-init_hw_device")
            .expect("device");
        assert!(device < argv.iter().position(|arg| arg == "-i").unwrap());
        // An SDR encode has nothing to tone-map, so it wants no GPU device.
        r.plan = encode_plan(false);
        assert!(!build_ffmpeg_argv(&r).contains(&"-init_hw_device".to_string()));
    }

    #[test]
    fn gpu_tonemap_leaves_vaapi_and_qsv_on_the_cpu_path() {
        for encoder in [Encoder::Vaapi264, Encoder::Qsv264] {
            let mut r = req(encoder);
            r.plan = encode_plan(true);
            r.tonemap.gpu = true;
            let argv = build_ffmpeg_argv(&r);
            assert!(vf(&argv).starts_with("zscale=w=1920:h=1080:"));
            assert!(!argv.contains(&"vulkan=vk".to_string()));
        }
    }

    fn vaapi() -> Option<HwAccel> {
        HwBackend::Vaapi.hwaccel()
    }

    fn before_input(argv: &[String]) -> String {
        let input = argv.iter().position(|arg| arg == "-i").expect("input");
        argv[..input].join(" ")
    }

    #[test]
    fn vaapi_decodes_and_tonemaps_on_its_own_surfaces() {
        let mut r = req(Encoder::Vaapi264);
        r.plan = encode_plan(true);
        r.hw_decode = vaapi();
        r.tonemap.vaapi = Some(VaapiTonemap::Driver);
        let argv = build_ffmpeg_argv(&r);
        assert!(
            before_input(&argv).contains(
                "-vaapi_device /dev/dri/renderD128 -hwaccel vaapi \
                 -hwaccel_device /dev/dri/renderD128 -hwaccel_output_format vaapi"
            ),
            "{argv:?}"
        );
        assert_eq!(
            vf(&argv),
            format!("format=p010|vaapi,hwupload,scale_vaapi=w=-2:h=1080,{VAAPI_TONEMAP}")
        );
        assert!(!argv.contains(&"-filter_threads".to_string()));
        // OpenCL tone-maps the same surfaces, at 10 bits, with the curve asked for.
        r.tonemap.vaapi = Some(VaapiTonemap::OpenCl);
        r.tonemap.curve = TonemapCurve::Mobius;
        let argv = build_ffmpeg_argv(&r);
        assert!(before_input(&argv).contains("-hwaccel_output_format vaapi"));
        assert_eq!(
            vf(&argv),
            "format=p010|vaapi,hwupload,scale_vaapi=w=-2:h=1080:format=p010,\
             hwmap=derive_device=opencl,tonemap_opencl=format=nv12:t=bt709:m=bt709:p=bt709:\
             tonemap=mobius:desat=0,hwmap=derive_device=vaapi:reverse=1,format=vaapi"
        );
        assert!(!argv.contains(&"-filter_threads".to_string()));
        // Decoded on the CPU, the same chain uploads the frames itself.
        r.hw_decode = None;
        let argv = build_ffmpeg_argv(&r);
        assert!(!argv.contains(&"-hwaccel".to_string()));
        assert!(vf(&argv).starts_with("format=p010|vaapi,hwupload,"));
    }

    #[test]
    fn a_cpu_tonemap_takes_decoded_frames_back_to_memory() {
        let mut r = req(Encoder::Vaapi264);
        r.plan = encode_plan(true);
        r.hw_decode = vaapi();
        let argv = build_ffmpeg_argv(&r);
        assert!(argv.contains(&"-hwaccel".to_string()));
        assert!(!argv.contains(&"-hwaccel_output_format".to_string()));
        assert!(vf(&argv).starts_with("zscale="));
        // Another backend's encoder copies them back to memory as well.
        let mut r = req(Encoder::Nvenc264);
        r.hw_decode = HwBackend::Nvenc.hwaccel();
        let argv = build_ffmpeg_argv(&r);
        assert_eq!(after(&argv, "-hwaccel"), "cuda");
        assert!(!argv.contains(&"-hwaccel_output_format".to_string()));
        // A stream copy decodes nothing.
        r.plan.video = VideoPlan::Copy {
            codec: VideoCodec::H264,
            range: VideoRange::Sdr,
            source: VideoRange::Sdr,
        };
        assert!(!build_ffmpeg_argv(&r).contains(&"-hwaccel".to_string()));
    }

    #[test]
    fn vaapi_tonemaps_pq_but_not_hlg_or_profile_5() {
        use noflex_core::{DolbyVisionProfile, HdrTransfer};
        let video = |transfer, dovi_profile| VideoStreamProbe {
            codec: VideoCodec::H265,
            codec_name: "hevc".to_string(),
            profile: None,
            level: None,
            width: 3840,
            height: 2160,
            bit_depth: Some(10),
            pixel_format: None,
            frame_rate: None,
            color_space: None,
            transfer: Some(transfer),
            matrix: None,
            dovi_profile,
            side_data: Default::default(),
        };
        let takes = |v: VideoStreamProbe| TonemapOptions::vaapi_takes(&v);
        assert!(takes(video(HdrTransfer::Pq, None)));
        assert!(takes(video(
            HdrTransfer::Pq,
            Some(DolbyVisionProfile::Profile8)
        )));
        assert!(!takes(video(HdrTransfer::Hlg, None)));
        assert!(!takes(video(
            HdrTransfer::Pq,
            Some(DolbyVisionProfile::Profile5)
        )));
    }

    #[test]
    fn falling_back_to_the_cpu_keeps_the_encoder() {
        let mut r = req(Encoder::Vaapi264);
        r.plan = encode_plan(true);
        r.hw_decode = vaapi();
        r.tonemap.vaapi = Some(VaapiTonemap::OpenCl);
        assert!(r.fall_back_to_cpu());
        let argv = build_ffmpeg_argv(&r);
        assert!(!argv.contains(&"-hwaccel".to_string()));
        assert!(vf(&argv).starts_with("zscale="));
        assert_eq!(after(&argv, "-c:v"), "h264_vaapi");
        // Nothing left to drop.
        assert!(!r.fall_back_to_cpu());
    }

    #[test]
    fn tonemap_runs_first_and_vaapi_uploads_last() {
        let mut r = req(Encoder::Vaapi264);
        r.plan = encode_plan(true);
        let argv = build_ffmpeg_argv(&r);
        let chain = vf(&argv);
        assert!(
            chain.starts_with(&cpu_tonemap_filter(1920, 1080, TonemapCurve::Hable)),
            "{chain}"
        );
        assert!(chain.ends_with("r=tv,format=nv12,hwupload"), "{chain}");
        let mut r = req(Encoder::Qsv264);
        r.plan = encode_plan(true);
        let argv = build_ffmpeg_argv(&r);
        assert!(vf(&argv).ends_with("hwupload=extra_hw_frames=64"));
        let mut r = req(Encoder::Software264);
        r.plan = encode_plan(true);
        let argv = build_ffmpeg_argv(&r);
        assert!(vf(&argv).ends_with("r=tv,format=yuv420p"));
    }

    #[test]
    fn the_curve_reaches_the_filter_and_falls_back_where_cpu_lacks_it() {
        let mut r = req(Encoder::Software264);
        r.plan = encode_plan(true);
        r.tonemap.curve = TonemapCurve::Mobius;
        assert!(vf(&build_ffmpeg_argv(&r)).contains("tonemap=tonemap=mobius:"));
        r.tonemap.curve = TonemapCurve::Bt2390;
        assert!(vf(&build_ffmpeg_argv(&r)).contains("tonemap=tonemap=hable:"));
        r.tonemap.gpu = true;
        assert!(vf(&build_ffmpeg_argv(&r)).contains("tonemapping=bt.2390:"));
    }

    #[test]
    fn cpu_tonemap_holds_back_filter_threads() {
        let mut r = req(Encoder::Software264);
        r.plan = encode_plan(true);
        let argv = build_ffmpeg_argv(&r);
        assert_eq!(after(&argv, "-filter_threads"), CPU_TONEMAP_THREADS);
        // Nothing else needs the cap.
        r.plan = encode_plan(false);
        assert!(!build_ffmpeg_argv(&r).contains(&"-filter_threads".to_string()));
    }

    #[test]
    fn burn_in_chains_after_scale_and_before_upload() {
        let mut r = req(Encoder::Qsv264);
        r.subtitle_burn = Some(SubtitleBurnSource::External("/subs/a\\b's file.srt".into()));
        let argv = build_ffmpeg_argv(&r);
        let chain = vf(&argv);
        assert_eq!(
            chain,
            "scale=-2:1080,subtitles=filename='/subs/a\\\\b\\'s file.srt',format=nv12,\
             hwupload=extra_hw_frames=64"
        );
        // VAAPI draws them on its picture brought down at the output size.
        let mut r = req(Encoder::Vaapi264);
        r.subtitle_burn = Some(SubtitleBurnSource::External("/subs/a.srt".into()));
        assert_eq!(
            vf(&build_ffmpeg_argv(&r)),
            "format=nv12|p010|vaapi,hwupload,scale_vaapi=w=-2:h=1080:format=nv12,\
             hwdownload,format=nv12,subtitles=filename='/subs/a.srt',format=nv12,hwupload"
        );
        // Tone-mapped by OpenCL, it comes down from the surfaces mapped back.
        r.plan = encode_plan(true);
        r.tonemap.vaapi = Some(VaapiTonemap::OpenCl);
        assert!(vf(&build_ffmpeg_argv(&r)).contains(
            "hwmap=derive_device=vaapi:reverse=1,format=vaapi,hwdownload,format=nv12,subtitles="
        ));
        let mut r = req(Encoder::Software264);
        r.subtitle_burn = Some(SubtitleBurnSource::Embedded(2));
        let argv = build_ffmpeg_argv(&r);
        assert!(vf(&argv).contains("subtitles=filename='/data/movies/blade_runner.mkv':si=2"));
    }

    #[test]
    fn image_burn_in_overlays_a_second_opening_of_the_file() {
        let mut r = req(Encoder::Vaapi264);
        r.plan = encode_plan(true);
        r.start_secs = Some(12.0);
        r.duration_secs = Some(4.0);
        r.subtitle_burn = Some(SubtitleBurnSource::EmbeddedImage(1));
        let argv = build_ffmpeg_argv(&r);

        let opens: Vec<usize> = (0..argv.len()).filter(|&i| argv[i] == "-i").collect();
        assert_eq!(opens.len(), 2, "{argv:?}");
        let before = |i: usize, n: usize| argv[i + 1 - n..=i].join(" ");
        assert_eq!(
            before(opens[0], 7),
            "-ss 12 -t 4 -protocol_whitelist file -i"
        );
        assert_eq!(
            before(opens[1], 6),
            "-noaccurate_seek -ss 12 -protocol_whitelist file -i"
        );

        assert!(!argv.iter().any(|a| a == "-vf"), "{argv:?}");
        assert_eq!(after(&argv, "-map"), "[v]");
        assert_eq!(after(&argv, "-filter_complex_threads"), CPU_TONEMAP_THREADS);
        assert_eq!(
            after(&argv, "-filter_complex"),
            format!(
                "[0:v:0]{}[base];\
                 [1:s:1]scale=w=1920:h=1080:force_original_aspect_ratio=decrease[sub];\
                 [base][sub]overlay=x=(W-w)/2:y=(H-h)/2,trim=end=4,format=nv12,hwupload[v]",
                cpu_tonemap_filter(1920, 1080, r.tonemap.curve)
            )
        );
    }

    #[test]
    fn encode_carries_the_profile_and_a_resolution_scaled_bitrate() {
        let mut r = req(Encoder::Software264);
        r.plan.video = VideoPlan::Encode {
            codec: VideoCodec::H264,
            width: 854,
            height: 480,
            tonemap: false,
            profile: VideoProfile::H264Main,
        };
        let argv = build_ffmpeg_argv(&r);
        assert_eq!(after(&argv, "-profile:v"), "main");
        // 8000k on the 1080p rung → 854×480 is ≈ 0.198 of its area.
        assert_eq!(after(&argv, "-b:v"), "1581k");
        assert_eq!(after(&argv, "-maxrate"), "2371k");
    }

    #[test]
    fn bitrate_scaling_is_floored_and_capped() {
        let rung = LadderEntry {
            max_pixels: 2_073_600,
            video_codec: VideoCodec::H264,
            video_profile: VideoProfile::H264High,
            audio_codec: AudioCodec::Aac,
            container: "mp4".into(),
            bitrate_kbps: 8000,
        };
        assert_eq!(scaled_bitrate_kbps(&rung, 2_073_600), 8000);
        assert_eq!(scaled_bitrate_kbps(&rung, 8_294_400), 8000);
        assert_eq!(scaled_bitrate_kbps(&rung, 921_600), 3556);
        assert_eq!(scaled_bitrate_kbps(&rung, 102_240), 1200, "15% floor");
    }

    #[test]
    fn baseline_profile_name_follows_the_backend() {
        assert_eq!(
            profile_flag(VideoProfile::H264ConstrainedBaseline, HwBackend::Vaapi),
            Some("constrained_baseline")
        );
        // h264_amf offers no plain baseline.
        assert_eq!(
            profile_flag(VideoProfile::H264Baseline, HwBackend::Amf),
            Some("constrained_baseline")
        );
        assert_eq!(
            profile_flag(VideoProfile::H264ConstrainedBaseline, HwBackend::Nvenc),
            Some("baseline")
        );
        assert_eq!(
            profile_flag(VideoProfile::Av1Main, HwBackend::Software),
            None
        );
    }

    fn rung(max_pixels: u64, video_codec: VideoCodec, bitrate_kbps: u32) -> LadderEntry {
        LadderEntry {
            max_pixels,
            video_codec,
            video_profile: VideoProfile::H264High,
            audio_codec: AudioCodec::Aac,
            container: "mp4".into(),
            bitrate_kbps,
        }
    }

    #[test]
    fn picks_the_smallest_rung_holding_the_size_in_that_codec() {
        let ladder = [
            rung(2_073_600, VideoCodec::Av1, 3_500),
            rung(8_294_400, VideoCodec::Av1, 12_000),
            rung(921_600, VideoCodec::H264, 4_000),
            rung(2_073_600, VideoCodec::H264, 8_000),
        ];
        let picked = |codec, pixels, limit| {
            LadderEntry::pick(&ladder, codec, pixels, limit).map(|rung| rung.bitrate_kbps)
        };
        // A scope 4K picture is under 4K's area and still takes its rung.
        assert_eq!(picked(VideoCodec::Av1, 6_174_720, None), Some(12_000));
        // Bigger than anything on offer: the largest, for fitting down.
        assert_eq!(picked(VideoCodec::H264, 8_294_400, None), Some(8_000));
        // The limit rules out the rung that would have held it.
        assert_eq!(
            picked(VideoCodec::H264, 2_073_600, Some(5_000_000)),
            Some(4_000)
        );
        // No H.265 rungs: borrow the closest fit from the others.
        assert_eq!(picked(VideoCodec::H265, 921_600, None), Some(4_000));
        assert_eq!(picked(VideoCodec::H264, 921_600, Some(1_000)), None);
    }

    #[test]
    fn a_rung_only_lowers_the_clients_profile() {
        let mut main = rung(2_073_600, VideoCodec::H264, 8_000);
        main.video_profile = VideoProfile::H264Main;
        assert_eq!(
            main.cap_profile(VideoProfile::H264High),
            VideoProfile::H264Main
        );
        assert_eq!(
            main.cap_profile(VideoProfile::H264Baseline),
            VideoProfile::H264Baseline
        );
        assert_eq!(
            main.cap_profile(VideoProfile::Av1Main),
            VideoProfile::Av1Main
        );
    }

    #[test]
    fn seek_and_duration_precede_input() {
        let mut r = req(Encoder::Software264);
        r.start_secs = Some(30.5);
        r.duration_secs = Some(120.0);
        let argv = build_ffmpeg_argv(&r);
        let i = argv.iter().position(|a| a == "-i").unwrap();
        assert!(argv.iter().position(|a| a == "-ss").unwrap() < i);
        assert_eq!(after(&argv, "-ss"), "30.5");
        assert_eq!(after(&argv, "-t"), "120");
    }

    #[test]
    fn dialogue_boost_filters_an_encoded_track_down_to_stereo() {
        let mut r = req(Encoder::Software264);
        r.audio_filter = Some(dialogue_boost_filter(6));
        let argv = build_ffmpeg_argv(&r);
        assert_eq!(
            after(&argv, "-af"),
            "pan=stereo|FL=0.6*FL+FC+0.4*SL+0.4*BL|FR=0.6*FR+FC+0.4*SR+0.4*BR,\
             highpass=f=120,equalizer=f=2500:t=q:w=0.9:g=4,\
             acompressor=threshold=-24dB:ratio=3:attack=10:release=250:knee=2.82843:makeup=6dB,\
             alimiter=limit=-1dB:level=disabled"
        );
        assert_eq!(after(&argv, "-ac"), "2");
        // Audio alone, as music and audiobooks transcode, is filtered too.
        r.plan.video = VideoPlan::None;
        assert!(build_ffmpeg_argv(&r).contains(&"-af".to_string()));
        r.plan.audio = AudioPlan::Copy {
            codec: AudioCodec::Aac,
        };
        assert!(!build_ffmpeg_argv(&r).contains(&"-af".to_string()));

        assert!(dialogue_boost_filter(2).starts_with("highpass="));
        assert!(dialogue_boost_filter(1).starts_with("pan=stereo|c0=c0|c1=c0,highpass="));
        assert!(dialogue_boost_filter(8).starts_with("pan=stereo|FL=0.6*FL+FC+0.4*SL|FR="));
    }

    #[test]
    fn a_burned_in_text_track_shows_its_cues_shifted() {
        let mut r = req(Encoder::Software264);
        r.subtitle_burn = Some(SubtitleBurnSource::External("/s/a.srt".into()));
        r.subtitle_offset_ms = 1_500;
        assert_eq!(
            vf(&build_ffmpeg_argv(&r)),
            "scale=-2:1080,setpts=PTS-1.5/TB,subtitles=filename='/s/a.srt',setpts=PTS+1.5/TB,\
             format=yuv420p"
        );
        r.start_secs = Some(600.0);
        r.subtitle_offset_ms = -2_000;
        assert!(
            vf(&build_ffmpeg_argv(&r))
                .contains("setpts=PTS+602/TB,subtitles=filename='/s/a.srt',setpts=PTS-STARTPTS")
        );
    }

    #[test]
    fn a_burned_in_image_track_is_read_shifted() {
        let opening = |start_secs, subtitle_offset_ms| {
            let mut r = req(Encoder::Software264);
            r.start_secs = start_secs;
            r.subtitle_offset_ms = subtitle_offset_ms;
            r.subtitle_burn = Some(SubtitleBurnSource::EmbeddedImage(0));
            let argv = build_ffmpeg_argv(&r);
            let second = argv.iter().rposition(|a| a == "-i").expect("-i");
            let from = argv
                .iter()
                .position(|a| a == "-noaccurate_seek")
                .expect("second opening");
            argv[from + 1..second].join(" ")
        };
        // Later reads from that much earlier; earlier from that much later.
        assert_eq!(
            opening(Some(12.0), 2_000),
            "-ss 10 -protocol_whitelist file"
        );
        assert_eq!(opening(None, -500), "-ss 0.5 -protocol_whitelist file");
        assert_eq!(
            opening(Some(1.0), 3_000),
            "-itsoffset 2 -protocol_whitelist file"
        );
        assert_eq!(opening(None, 0), "-protocol_whitelist file");
    }

    #[test]
    fn seeked_burn_in_matches_cues_by_source_time() {
        let mut r = req(Encoder::Software264);
        r.subtitle_burn = Some(SubtitleBurnSource::External("/s/a.srt".into()));
        r.start_secs = Some(600.0);
        let argv = build_ffmpeg_argv(&r);
        let chain = vf(&argv);
        let shift = chain.find("setpts=PTS+600/TB").expect("shift");
        let subs = chain.find("subtitles=").expect("subtitles");
        let rebase = chain.find("setpts=PTS-STARTPTS").expect("rebase");
        assert!(shift < subs && subs < rebase, "{chain}");
    }
}
