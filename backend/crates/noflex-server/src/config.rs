// SPDX-License-Identifier: AGPL-3.0-only
//
// Typed runtime configuration. Loaded via figment from
// $XDG_CONFIG_HOME/noflex/config.toml, or the file `NOFLEX_CONFIG_FILE` names
// (with /etc/noflex/config.toml as a system-tier fallback), and overridden by
// `NOFLEX_*` env vars (see [`ENV_KEYS`]). The
// shape here is the single source of truth — main.rs and the rest of
// the server consume the resolved `Config`, not raw env reads.

use std::path::PathBuf;

use figment::{
    Figment,
    providers::{Env, Format, Serialized, Toml},
};
use serde::{Deserialize, Serialize};

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("config parse: {0}")]
    Parse(String),
    #[error("invalid value for `{field}`: {reason}")]
    Invalid { field: &'static str, reason: String },
    #[error("I/O: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    pub bind: String,
    /// Public HTTP(S) base URL used for provider callbacks. External
    /// authentication is unavailable when this is absent or invalid.
    #[serde(default)]
    pub public_url: Option<String>,
    /// Base URLs clients on the server's own network reach it at, for media
    /// bytes to take; empty derives them from `bind`. See
    /// [`crate::local_network`].
    #[serde(default)]
    pub local_urls: Vec<String>,
    pub data_dir: PathBuf,
    pub cache_dir: PathBuf,
    /// Answer cross-origin requests, so clients connected to several servers
    /// can reach this one from another's web page.
    pub cross_origin: bool,
    /// Let the web client load Google's Cast sender script, so it can start a
    /// session on a Cast device. Off by default: the page's policy then admits
    /// scripts from Google, which a server that never casts has no need of.
    #[serde(default)]
    pub cast_sdk: bool,
    pub log: LogConfig,
    pub transcoder: TranscoderConfig,
    pub plugin: PluginConfig,
    #[serde(default)]
    pub metadata: MetadataConfig,
    pub search: SearchConfig,
    #[serde(default)]
    pub inference: InferenceSection,
    #[serde(default)]
    pub pressure: PressureConfig,
    pub live_tv: LiveTvConfig,
    pub backup: BackupConfig,
    pub cache: CacheConfig,
    #[serde(default)]
    pub external_auth: ExternalAuthConfig,
    #[serde(default)]
    pub photos: PhotosConfig,
    #[serde(default)]
    pub models: ModelsConfig,
}

/// The pinned models Photos and the search plugins run, downloaded into
/// `pinned/` in the models directory when first needed.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelsConfig {
    /// Download a model the first time something needs it. Off, only an
    /// administrator's request downloads one; models placed in
    /// `plugin.assets_dir` are used either way.
    pub download: bool,
    /// A base URL serving `<dir>/<file>` as the assets folder lays them
    /// out, fetched in place of each pin's host. Hashes are checked all
    /// the same.
    pub mirror: Option<String>,
}

impl Default for ModelsConfig {
    fn default() -> Self {
        Self {
            download: true,
            mirror: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PhotosConfig {
    /// Every user's Photos library, encrypted; unset means `photos/` under
    /// `data_dir`. It holds originals, so it belongs on durable,
    /// backed-up storage, beside `photos.key`'s backup.
    pub dir: Option<PathBuf>,
    /// Days an optimized photo's original is kept after it lands. A library
    /// may ask for fewer, never more.
    pub original_grace_days: u32,
    /// Hours an unfinished upload waits before it's abandoned and its
    /// reservation freed.
    pub abandon_upload_hours: u32,
}

impl Default for PhotosConfig {
    fn default() -> Self {
        Self {
            dir: None,
            original_grace_days: 30,
            abandon_upload_hours: 7 * 24,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ExternalAuthConfig {
    /// Create a NoFlex account on first login for a verified external
    /// identity that isn't linked yet. Off: only identities an existing
    /// user has linked may log in.
    #[serde(default)]
    pub auto_provision: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogConfig {
    pub level: String,
    pub file: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TranscoderConfig {
    pub hwaccel: HwAccel,
    pub fallback: TranscodeFallback,
    pub ladder: Vec<LadderEntry>,
    pub optimize: OptimizeConfig,
    /// The curve HDR is tone-mapped with; administrators can override it.
    pub tonemap_curve: noflex_core::TonemapCurve,
}

/// Preparing versions ahead of time for registered devices.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OptimizeConfig {
    pub enabled: bool,
    /// Finished versions; unset means `optimized/` under `data_dir`.
    pub dir: Option<PathBuf>,
    pub max_storage_gb: u64,
    /// Skip versions estimated larger than this; unset has no limit.
    pub max_version_gb: Option<u64>,
    /// Jobs start only below this much CPU use. They also wait for playback
    /// to end, whatever this says.
    pub max_cpu_percent: f32,
    /// How often to work out what's likely to be watched next.
    pub plan_interval_secs: u64,
    /// Episodes to prepare beyond each next episode.
    pub lookahead_episodes: u32,
    /// Top recommendations to prepare.
    pub recommendations: u32,
    /// Codecs to encode to, preferred first; a device gets the first it
    /// decodes.
    pub encode_video: Vec<noflex_core::VideoCodec>,
}

impl Default for OptimizeConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            dir: None,
            max_storage_gb: 200,
            max_version_gb: None,
            max_cpu_percent: 40.0,
            plan_interval_secs: 900,
            lookahead_episodes: 3,
            recommendations: 5,
            // There's no audience waiting on these, so the slow, small codecs win.
            encode_video: vec![
                noflex_core::VideoCodec::Av1,
                noflex_core::VideoCodec::H265,
                noflex_core::VideoCodec::H264,
            ],
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum HwAccel {
    #[default]
    None,
    Auto,
    Vaapi,
    VideoToolbox,
    Mf,
    Nvenc,
    Qsv,
    Amf,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TranscodeFallback {
    #[default]
    Auto,
    Software,
}

pub use noflex_transcoder::LadderEntry;

/// The default transcode ladder, in order of preference: what a client decodes
/// best first. Each rung's rate is its codec's rate for that area; hardware or
/// not, see [`crate::hwaccel::live_codec_order`] for what's fast enough to pick.
pub(crate) fn default_ladder() -> Vec<LadderEntry> {
    use noflex_core::{AudioCodec, VideoCodec, VideoProfile};
    const P4K: u64 = 8_294_400;
    const P1440: u64 = 3_686_400;
    const P1080: u64 = 2_073_600;
    const P720: u64 = 921_600;
    const P480: u64 = 409_920;
    [
        (VideoCodec::Av1, VideoProfile::Av1Main, P4K, 12_000),
        (VideoCodec::Av1, VideoProfile::Av1Main, P1440, 6_000),
        (VideoCodec::Av1, VideoProfile::Av1Main, P1080, 3_500),
        (VideoCodec::H265, VideoProfile::HevcMain, P4K, 16_000),
        (VideoCodec::H265, VideoProfile::HevcMain, P1440, 8_000),
        (VideoCodec::H265, VideoProfile::HevcMain, P1080, 5_000),
        (VideoCodec::H264, VideoProfile::H264High, P4K, 24_000),
        (VideoCodec::H264, VideoProfile::H264High, P1440, 12_000),
        (VideoCodec::H264, VideoProfile::H264High, P1080, 8_000),
        (VideoCodec::H264, VideoProfile::H264High, P720, 4_000),
        (VideoCodec::H264, VideoProfile::H264High, P480, 2_000),
    ]
    .map(
        |(video_codec, video_profile, max_pixels, bitrate_kbps)| LadderEntry {
            max_pixels,
            video_codec,
            video_profile,
            audio_codec: AudioCodec::Aac,
            container: "mp4".to_string(),
            bitrate_kbps,
        },
    )
    .to_vec()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginConfig {
    pub search_path: Vec<PathBuf>,
    /// Root directory the `host-assets.read-file` import serves
    /// (embedding model weights, tokenizers, ...). Unset disables the
    /// import: guests get an `unavailable` plugin error. Defaults to the
    /// release bundle's `assets/`, when there is one.
    #[serde(default)]
    pub assets_dir: Option<PathBuf>,
    /// Administrators' own embedding models, downloaded or put there by hand.
    /// Unset means `models/` under `data_dir`.
    #[serde(default)]
    pub models_dir: Option<PathBuf>,
    pub overrides: std::collections::HashMap<String, PluginOverride>,
    pub per_plugin_config: std::collections::HashMap<String, toml::Table>,
    /// Direct user-event grants, by plugin ID, topic and user UUID (or `*`).
    #[serde(default)]
    pub event_user_grants: noflex_plugin_host::EventUserGrants,
    /// Opt in to durable delivery of selected existing topic subscriptions.
    #[serde(default)]
    pub durable_events: noflex_plugin_host::DurableEventGrants,
    /// Backoff and exhaustion policy for durable guest failures.
    #[serde(default)]
    pub durable_event_retry: noflex_plugin_host::DurableEventRetry,
    /// Provider dispatch grants, by caller and contract, in preference order.
    #[serde(default)]
    pub provider_routes: noflex_plugin_host::ProviderRoutes,
    /// Public HTTP ingress grants by plugin ID and exact manifest route key.
    #[serde(default)]
    pub public_routes: noflex_plugin_host::http_routes::PublicRoutes,
    /// Operator grants for `host-media`, separate from settings a guest sees.
    /// A missing or empty list grants no access.
    #[serde(default)]
    pub media_read_libraries: std::collections::HashMap<String, Vec<noflex_core::LibraryId>>,
    /// `photos.preview` grants by exact plugin ID and owner UUID. No wildcard.
    #[serde(default)]
    pub photos_preview_users: std::collections::HashMap<String, Vec<noflex_core::UserId>>,
    /// Libraries each analysis provider may process through a job-scoped input.
    #[serde(default)]
    pub analysis_libraries: noflex_plugin_host::analysis::AnalysisGrants,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct PluginOverride {
    pub disabled: bool,
    pub priorities: std::collections::HashMap<String, std::collections::HashMap<String, i32>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct MetadataConfig {
    /// The rating sources a work's single rating (what filters, smart lists
    /// and recommendations compare) is taken from, first preferred:
    /// slugs such as `imdb`, `tmdb` or `metacritic`. A source not listed is
    /// still shown beside the others, but never supplies it.
    pub rating_sources: Vec<String>,
}

impl Default for MetadataConfig {
    fn default() -> Self {
        Self {
            rating_sources: noflex_core::providers::DEFAULT_RATING_SOURCES
                .iter()
                .map(|source| source.to_string())
                .collect(),
        }
    }
}

/// How indexing and semantic search share the host. See
/// `docs/CONFIGURATION.md`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchConfig {
    pub device: noflex_plugin_host::InferenceDevice,
    /// CPU threads per inference run; 0 picks half the physical cores.
    pub threads: usize,
    pub batch_size: u32,
    pub busy_percent: f32,
    /// The ONNX Runtime shared library, overriding a bundle's or the system's.
    #[serde(default)]
    pub onnxruntime_library: Option<PathBuf>,
}

impl Default for SearchConfig {
    fn default() -> Self {
        let worker = noflex_plugin_host::embeddings::EmbeddingWorkerConfig::default();
        Self {
            device: noflex_plugin_host::InferenceDevice::default(),
            threads: 0,
            batch_size: worker.batch_size,
            busy_percent: worker.busy_percent,
            onnxruntime_library: None,
        }
    }
}

/// Where the server's models run, beyond search's own settings. See
/// `docs/CONFIGURATION.md`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct InferenceSection {
    /// Accelerator packs the host provides, one folder each, as a NixOS
    /// configuration lays them out. Downloaded packs go under `data_dir`.
    pub packs_dir: Option<PathBuf>,
}

/// How background work yields to a busy host. See `docs/CONFIGURATION.md`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PressureConfig {
    /// Longest background work waits for an elevated host to quiet before
    /// running anyway; six times this while critical.
    pub max_defer_secs: u64,
    /// Restart idle plugins that have grown, and unload idle models, while
    /// memory is critical.
    pub reclaim: bool,
}

impl Default for PressureConfig {
    fn default() -> Self {
        Self {
            max_defer_secs: noflex_plugin_host::PressureSettings::default()
                .max_defer
                .as_secs(),
            reclaim: true,
        }
    }
}

impl PressureConfig {
    pub fn settings(&self) -> noflex_plugin_host::PressureSettings {
        noflex_plugin_host::PressureSettings {
            max_defer: std::time::Duration::from_secs(self.max_defer_secs),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LiveTvConfig {
    pub recording_concurrency: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CacheConfig {
    /// Transcoded segment cache (HLS chunks, ffmpeg output).
    pub transcode_dir: String,
    /// Image cache (posters, backdrops, episode thumbnails).
    pub image_dir: String,
    /// Embedding cache (raw vectors, optional).
    pub embed_dir: String,
    /// Subtitles viewers downloaded from a provider; never the media folder.
    pub subtitle_dir: String,
    /// Days a downloaded subtitle nobody plays is kept.
    pub subtitle_keep_days: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupConfig {
    /// Directory under which timestamped backup files are written.
    /// Empty string disables the scheduler.
    pub dir: String,
    /// Hours between scheduled backups. Zero = run once at
    /// startup and never again.
    pub interval_hours: u32,
    /// How many old backups to keep. Older ones are pruned at
    /// the start of each run.
    pub keep: u32,
}

impl Default for Config {
    fn default() -> Self {
        let (data_dir, cache_dir) = default_paths();
        Self {
            bind: "127.0.0.1:28793".to_string(),
            public_url: None,
            local_urls: Vec::new(),
            data_dir,
            cache_dir,
            cross_origin: true,
            cast_sdk: false,
            log: LogConfig {
                level: "info".to_string(),
                file: None,
            },
            transcoder: TranscoderConfig {
                hwaccel: HwAccel::Auto,
                fallback: TranscodeFallback::Auto,
                ladder: default_ladder(),
                optimize: OptimizeConfig::default(),
                tonemap_curve: noflex_core::TonemapCurve::default(),
            },
            plugin: PluginConfig {
                search_path: default_search_path(),
                assets_dir: noflex_core::bundle::dir("assets"),
                models_dir: None,
                overrides: std::collections::HashMap::new(),
                per_plugin_config: std::collections::HashMap::new(),
                event_user_grants: Default::default(),
                durable_events: Default::default(),
                durable_event_retry: Default::default(),
                provider_routes: Default::default(),
                public_routes: Default::default(),
                media_read_libraries: std::collections::HashMap::new(),
                photos_preview_users: std::collections::HashMap::new(),
                analysis_libraries: std::collections::HashMap::new(),
            },
            metadata: MetadataConfig::default(),
            search: SearchConfig::default(),
            inference: InferenceSection::default(),
            pressure: PressureConfig::default(),
            live_tv: LiveTvConfig {
                recording_concurrency: 2,
            },
            backup: BackupConfig {
                dir: String::new(),
                interval_hours: 0,
                keep: 7,
            },
            cache: CacheConfig {
                transcode_dir: String::new(),
                image_dir: String::new(),
                embed_dir: String::new(),
                subtitle_dir: String::new(),
                subtitle_keep_days: 30,
            },
            external_auth: ExternalAuthConfig::default(),
            photos: PhotosConfig::default(),
            models: ModelsConfig::default(),
        }
    }
}

fn default_paths() -> (PathBuf, PathBuf) {
    if let Some(p) = directories::ProjectDirs::from("dev", "noflex", "NoFlex") {
        (p.data_dir().to_path_buf(), p.cache_dir().to_path_buf())
    } else {
        (PathBuf::from("./data"), PathBuf::from("./cache"))
    }
}

fn default_search_path() -> Vec<PathBuf> {
    let mut out = Vec::new();
    // First, so a plugin installed on the host shadows the bundle's copy.
    out.extend(noflex_core::bundle::dir("plugins"));
    out.push(noflex_core::system_dirs::config().join("plugins"));
    out.extend(noflex_core::system_dirs::state().map(|dir| dir.join("plugins")));
    out.extend(user_config_dir().map(|dir| dir.join("plugins")));
    out
}

impl Config {
    /// Load config from the standard search path + env-var overrides.
    /// The system-tier TOML (`/etc/noflex/config.toml`) is consulted
    /// first, then the user-tier
    /// (`$XDG_CONFIG_HOME/noflex/config.toml` or
    /// `~/.config/noflex/config.toml`, or whatever [`CONFIG_FILE_ENV`]
    /// names), then `NOFLEX_*` env vars override.
    pub fn load() -> Result<Self, ConfigError> {
        Self::load_from(&default_user_config_path())
    }

    /// The user-tier config file: the one [`CONFIG_FILE_ENV`] names, or the
    /// one under `$XDG_CONFIG_HOME`.
    pub fn user_config_path() -> PathBuf {
        default_user_config_path()
    }

    pub fn load_from(user_path: &std::path::Path) -> Result<Self, ConfigError> {
        let mut fig: Figment = Figment::from(Serialized::defaults(Config::default()));
        let system = noflex_core::system_dirs::config().join("config.toml");
        if system.exists() {
            fig = fig.merge(Toml::file(system));
        }
        if user_path.exists() {
            fig = fig.merge(Toml::file(user_path));
        }
        fig = fig.merge(Env::prefixed("NOFLEX_").filter_map(|key| {
            ENV_KEYS
                .iter()
                .find(|(env, _)| key.as_str().eq_ignore_ascii_case(env))
                .map(|(_, path)| (*path).into())
        }));
        if let Some(list) = std::env::var_os(PLUGIN_SEARCH_PATH_ENV).filter(|v| !v.is_empty()) {
            let paths: Vec<PathBuf> = std::env::split_paths(&list).collect();
            fig = fig.merge(Serialized::default("plugin.search_path", paths));
        }
        if let Some(list) = std::env::var(LOCAL_URLS_ENV).ok().filter(|v| !v.is_empty()) {
            let urls: Vec<&str> = list
                .split([',', ' '])
                .filter(|url| !url.is_empty())
                .collect();
            fig = fig.merge(Serialized::default("local_urls", urls));
        }
        let config = fig
            .extract::<Config>()
            .map_err(|e| ConfigError::Parse(e.to_string()))?;
        config.validate()?;
        Ok(config)
    }

    /// HLS segments and other ffmpeg output: `cache.transcode_dir`, or
    /// `transcode/` under `cache_dir`.
    pub fn transcode_dir(&self) -> PathBuf {
        cache_subdir(&self.cache.transcode_dir, &self.cache_dir, "transcode")
    }

    /// Posters, backdrops, thumbnails, trickplay and channel logos:
    /// `cache.image_dir`, or `image/` under `cache_dir`.
    pub fn image_dir(&self) -> PathBuf {
        cache_subdir(&self.cache.image_dir, &self.cache_dir, "image")
    }

    /// `cache.embed_dir`, or `embed/` under `cache_dir`.
    pub fn embed_dir(&self) -> PathBuf {
        cache_subdir(&self.cache.embed_dir, &self.cache_dir, "embed")
    }

    /// Downloaded subtitles: `cache.subtitle_dir`, or `subtitles/` under
    /// `cache_dir`.
    pub fn subtitle_dir(&self) -> PathBuf {
        cache_subdir(&self.cache.subtitle_dir, &self.cache_dir, "subtitles")
    }

    /// How long a downloaded subtitle nobody plays is kept.
    pub fn subtitle_unused_for(&self) -> std::time::Duration {
        std::time::Duration::from_secs(u64::from(self.cache.subtitle_keep_days) * 24 * 60 * 60)
    }

    /// Finished export copies: the transcode cache when one is configured, or
    /// `downloads/` under `data_dir`.
    pub fn download_dir(&self) -> PathBuf {
        if self.cache.transcode_dir.is_empty() {
            self.data_dir.join("downloads")
        } else {
            PathBuf::from(&self.cache.transcode_dir)
        }
    }

    /// Where optimized versions go until an administrator picks somewhere else.
    pub fn optimized_dir(&self) -> PathBuf {
        self.transcoder
            .optimize
            .dir
            .clone()
            .unwrap_or_else(|| self.data_dir.join("optimized"))
    }

    /// Administrators' own embedding models: `plugin.models_dir`, else
    /// `models/` under `data_dir`.
    pub fn models_dir(&self) -> PathBuf {
        self.plugin
            .models_dir
            .clone()
            .unwrap_or_else(|| self.data_dir.join("models"))
    }

    /// Accelerator packs an administrator downloaded, under `data_dir`.
    pub fn accelerators_dir(&self) -> PathBuf {
        self.data_dir.join("accelerators")
    }

    /// Photos libraries: `photos.dir`, or `photos/` under `data_dir`.
    pub fn photos_dir(&self) -> PathBuf {
        self.photos
            .dir
            .clone()
            .unwrap_or_else(|| self.data_dir.join("photos"))
    }

    /// Where the models the server pins download: their own folder in the
    /// models directory, apart from administrators' own.
    pub fn pinned_models_dir(&self) -> PathBuf {
        self.models_dir()
            .join(noflex_plugin_host::model_store::PINNED_FOLDER)
    }

    /// Live TV recordings, always under `data_dir`.
    pub fn recordings_dir(&self) -> PathBuf {
        self.data_dir.join("recordings")
    }

    fn validate(&self) -> Result<(), ConfigError> {
        use noflex_core::{VideoCodec, VideoProfile};
        for configured in &self.local_urls {
            if let Some(reason) = noflex_graphql::local_url_error(configured) {
                return Err(ConfigError::Invalid {
                    field: "local_urls",
                    reason: format!("{configured:?}: {reason}"),
                });
            }
        }
        if let Some(source) = self
            .metadata
            .rating_sources
            .iter()
            .find(|source| !noflex_core::providers::is_source_slug(source))
        {
            return Err(ConfigError::Invalid {
                field: "metadata.rating_sources",
                reason: format!(
                    "{source:?} isn't a source's slug: lowercase letters, digits and hyphens"
                ),
            });
        }
        if let Some(mirror) = &self.models.mirror {
            let fine = reqwest::Url::parse(mirror)
                .is_ok_and(|url| matches!(url.scheme(), "http" | "https") && url.has_host());
            if !fine {
                return Err(ConfigError::Invalid {
                    field: "models.mirror",
                    reason: format!("{mirror:?} isn't an http or https URL"),
                });
            }
        }
        for rung in &self.transcoder.ladder {
            let matches = match rung.video_codec {
                VideoCodec::H264 => matches!(
                    rung.video_profile,
                    VideoProfile::H264High
                        | VideoProfile::H264Main
                        | VideoProfile::H264Baseline
                        | VideoProfile::H264ConstrainedBaseline
                ),
                VideoCodec::H265 => rung.video_profile == VideoProfile::HevcMain,
                VideoCodec::Av1 => rung.video_profile == VideoProfile::Av1Main,
                _ => {
                    return Err(ConfigError::Invalid {
                        field: "transcoder.ladder",
                        reason: format!("can't encode to {:?}", rung.video_codec),
                    });
                }
            };
            if !matches {
                return Err(ConfigError::Invalid {
                    field: "transcoder.ladder",
                    reason: format!(
                        "{:?} can't encode at {:?}; encodes are 8-bit 4:2:0",
                        rung.video_codec, rung.video_profile
                    ),
                });
            }
            if rung.max_pixels == 0 {
                return Err(ConfigError::Invalid {
                    field: "transcoder.ladder",
                    reason: "max_pixels must be above 0".to_string(),
                });
            }
        }
        Ok(())
    }
}

/// An empty `configured` falls back to `<cache_dir>/<name>`.
fn cache_subdir(configured: &str, cache_dir: &std::path::Path, name: &str) -> PathBuf {
    if configured.is_empty() {
        cache_dir.join(name)
    } else {
        PathBuf::from(configured)
    }
}

/// The config file to read in place of the user-tier one, for a service or
/// container that keeps it elsewhere.
pub const CONFIG_FILE_ENV: &str = "NOFLEX_CONFIG_FILE";

/// `plugin.search_path` as the platform's path list (`:`-separated, `;` on
/// Windows), replacing the default tiers. The one array with a variable, since
/// a service manager sets it.
pub const PLUGIN_SEARCH_PATH_ENV: &str = "NOFLEX_PLUGIN_SEARCH_PATH";

/// `local_urls`, separated by commas or spaces.
pub const LOCAL_URLS_ENV: &str = "NOFLEX_LOCAL_URLS";

/// `NOFLEX_<NAME>` → config key. Explicit because keys themselves
/// contain `_`, so splitting the name on `_` can't recover the nesting
/// (`LIVE_TV_RECORDING_CONCURRENCY` would become
/// `live.tv.recording.concurrency`). Arrays and maps are TOML-only, but for
/// [`PLUGIN_SEARCH_PATH_ENV`] and [`LOCAL_URLS_ENV`]; unlisted `NOFLEX_*`
/// variables are ignored.
pub const ENV_KEYS: &[(&str, &str)] = &[
    ("BIND", "bind"),
    ("PUBLIC_URL", "public_url"),
    ("DATA_DIR", "data_dir"),
    ("CACHE_DIR", "cache_dir"),
    ("LOG_LEVEL", "log.level"),
    ("LOG_FILE", "log.file"),
    ("CROSS_ORIGIN", "cross_origin"),
    ("CAST_SDK", "cast_sdk"),
    ("TRANSCODER_HWACCEL", "transcoder.hwaccel"),
    ("TRANSCODER_FALLBACK", "transcoder.fallback"),
    ("TRANSCODER_TONEMAP_CURVE", "transcoder.tonemap_curve"),
    ("TRANSCODER_OPTIMIZE_ENABLED", "transcoder.optimize.enabled"),
    ("TRANSCODER_OPTIMIZE_DIR", "transcoder.optimize.dir"),
    ("PHOTOS_DIR", "photos.dir"),
    ("PHOTOS_ORIGINAL_GRACE_DAYS", "photos.original_grace_days"),
    ("PHOTOS_ABANDON_UPLOAD_HOURS", "photos.abandon_upload_hours"),
    (
        "TRANSCODER_OPTIMIZE_MAX_STORAGE_GB",
        "transcoder.optimize.max_storage_gb",
    ),
    (
        "TRANSCODER_OPTIMIZE_MAX_VERSION_GB",
        "transcoder.optimize.max_version_gb",
    ),
    (
        "TRANSCODER_OPTIMIZE_MAX_CPU_PERCENT",
        "transcoder.optimize.max_cpu_percent",
    ),
    (
        "TRANSCODER_OPTIMIZE_PLAN_INTERVAL_SECS",
        "transcoder.optimize.plan_interval_secs",
    ),
    (
        "TRANSCODER_OPTIMIZE_LOOKAHEAD_EPISODES",
        "transcoder.optimize.lookahead_episodes",
    ),
    (
        "TRANSCODER_OPTIMIZE_RECOMMENDATIONS",
        "transcoder.optimize.recommendations",
    ),
    ("PLUGIN_ASSETS_DIR", "plugin.assets_dir"),
    ("PLUGIN_MODELS_DIR", "plugin.models_dir"),
    (
        "PLUGIN_DURABLE_EVENT_RETRY_MAX_ATTEMPTS",
        "plugin.durable_event_retry.max_attempts",
    ),
    (
        "PLUGIN_DURABLE_EVENT_RETRY_INITIAL_BACKOFF_SECS",
        "plugin.durable_event_retry.initial_backoff_secs",
    ),
    (
        "PLUGIN_DURABLE_EVENT_RETRY_MAX_BACKOFF_SECS",
        "plugin.durable_event_retry.max_backoff_secs",
    ),
    (
        "PLUGIN_DURABLE_EVENT_RETRY_ON_FAILURE",
        "plugin.durable_event_retry.on_failure",
    ),
    ("MODELS_DOWNLOAD", "models.download"),
    ("MODELS_MIRROR", "models.mirror"),
    ("SEARCH_DEVICE", "search.device"),
    ("INFERENCE_PACKS_DIR", "inference.packs_dir"),
    ("SEARCH_THREADS", "search.threads"),
    ("SEARCH_BATCH_SIZE", "search.batch_size"),
    ("SEARCH_BUSY_PERCENT", "search.busy_percent"),
    ("SEARCH_ONNXRUNTIME_LIBRARY", "search.onnxruntime_library"),
    ("PRESSURE_MAX_DEFER_SECS", "pressure.max_defer_secs"),
    ("PRESSURE_RECLAIM", "pressure.reclaim"),
    (
        "LIVE_TV_RECORDING_CONCURRENCY",
        "live_tv.recording_concurrency",
    ),
    ("BACKUP_DIR", "backup.dir"),
    ("BACKUP_INTERVAL_HOURS", "backup.interval_hours"),
    ("BACKUP_KEEP", "backup.keep"),
    ("CACHE_TRANSCODE_DIR", "cache.transcode_dir"),
    ("CACHE_IMAGE_DIR", "cache.image_dir"),
    ("CACHE_EMBED_DIR", "cache.embed_dir"),
    ("CACHE_SUBTITLE_DIR", "cache.subtitle_dir"),
    ("CACHE_SUBTITLE_KEEP_DAYS", "cache.subtitle_keep_days"),
    (
        "EXTERNAL_AUTH_AUTO_PROVISION",
        "external_auth.auto_provision",
    ),
];

fn default_user_config_path() -> PathBuf {
    if let Some(path) = std::env::var_os(CONFIG_FILE_ENV).filter(|v| !v.is_empty()) {
        return PathBuf::from(path);
    }
    user_config_dir().map_or_else(
        || PathBuf::from("./config.toml"),
        |dir| dir.join("config.toml"),
    )
}

/// `$XDG_CONFIG_HOME/noflex`, or `~/.config/noflex` without it. `None` when
/// neither says where home is.
fn user_config_dir() -> Option<PathBuf> {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| directories::UserDirs::new().map(|u| u.home_dir().join(".config")))?;
    Some(config.join("noflex"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_sensible() {
        let c = Config::default();
        assert!(c.bind.contains("28793"));
        assert!(!c.plugin.search_path.is_empty());
    }

    #[test]
    fn rating_sources_are_slugs() {
        let mut c = Config::default();
        c.metadata.rating_sources = vec!["metacritic".into(), "imdb".into()];
        c.validate().expect("slugs");
        c.metadata.rating_sources = vec!["imdb".into(), "Rotten Tomatoes".into()];
        assert!(matches!(
            c.validate(),
            Err(ConfigError::Invalid {
                field: "metadata.rating_sources",
                ..
            })
        ));
    }

    // The only test that touches the process environment, so no other
    // test in this binary races its reads.
    #[test]
    fn load_reads_the_named_file_then_env() {
        let dir = tempfile::tempdir().expect("temp dir");
        let file = dir.path().join("elsewhere.toml");
        std::fs::write(&file, "cross_origin = false\nbind = \"127.0.0.1:1\"\n").expect("write");
        let plugins = std::env::join_paths(["/srv/a", "/srv/b"]).expect("path list");
        let vars = [
            ("NOFLEX_CONFIG_FILE", file.as_os_str()),
            ("NOFLEX_PLUGIN_SEARCH_PATH", plugins.as_os_str()),
            ("NOFLEX_BIND", "0.0.0.0:9999".as_ref()),
            ("NOFLEX_PUBLIC_URL", "https://media.example".as_ref()),
            ("NOFLEX_LIVE_TV_RECORDING_CONCURRENCY", "7".as_ref()),
            ("NOFLEX_EXTERNAL_AUTH_AUTO_PROVISION", "true".as_ref()),
            ("NOFLEX_CACHE_IMAGE_DIR", "/srv/images".as_ref()),
            (
                "NOFLEX_LOCAL_URLS",
                "http://192.168.1.5:28793, http://nas.lan:28793".as_ref(),
            ),
            ("NOFLEX_NOT_A_KEY", "ignored".as_ref()),
        ];
        // SAFETY: no other test in this binary reads or writes the environment.
        unsafe {
            for (key, value) in vars {
                std::env::set_var(key, value);
            }
        }
        let loaded = Config::load();
        unsafe {
            for (key, _) in vars {
                std::env::remove_var(key);
            }
        }
        let c = loaded.expect("load");
        assert!(!c.cross_origin, "read from NOFLEX_CONFIG_FILE");
        assert_eq!(c.bind, "0.0.0.0:9999", "env outranks the file");
        assert_eq!(
            c.plugin.search_path,
            [PathBuf::from("/srv/a"), PathBuf::from("/srv/b")]
        );
        assert_eq!(c.public_url.as_deref(), Some("https://media.example"));
        assert_eq!(c.live_tv.recording_concurrency, 7);
        assert!(c.external_auth.auto_provision);
        assert_eq!(c.cache.image_dir, "/srv/images");
        assert_eq!(
            c.local_urls,
            ["http://192.168.1.5:28793", "http://nas.lan:28793"]
        );
    }

    #[test]
    fn local_urls_are_bare_origins() {
        let mut c = Config {
            local_urls: vec!["http://192.168.1.5:28793".into(), "https://nas.lan".into()],
            ..Config::default()
        };
        c.validate().expect("origins");
        for bad in [
            "192.168.1.5:28793",
            "ftp://nas.lan",
            "http://nas.lan/noflex",
            "http://u@nas.lan",
        ] {
            c.local_urls = vec![bad.into()];
            assert!(
                matches!(
                    c.validate(),
                    Err(ConfigError::Invalid {
                        field: "local_urls",
                        ..
                    })
                ),
                "{bad}"
            );
        }
    }

    /// Service units, images and installers configure the server through its
    /// environment, and a misspelled variable is silently ignored.
    #[test]
    fn packaging_sets_only_variables_the_server_reads() {
        fn files(dir: &std::path::Path, out: &mut Vec<PathBuf>) {
            for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    files(&path, out);
                } else {
                    out.push(path);
                }
            }
        }
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let mut paths = Vec::new();
        // What installs and runs the server, not the scripts that build it.
        for dir in [
            "nix",
            "packaging/linux",
            "packaging/container",
            "packaging/windows",
        ] {
            files(&root.join(dir), &mut paths);
        }
        let known = |name: &str| {
            name == CONFIG_FILE_ENV
                || name == PLUGIN_SEARCH_PATH_ENV
                || name == LOCAL_URLS_ENV
                || name == "NOFLEX_LOG"
                || ENV_KEYS
                    .iter()
                    .any(|(env, _)| name.strip_prefix("NOFLEX_") == Some(env))
        };
        let mut unknown = Vec::new();
        for path in paths {
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            for (at, _) in text.match_indices("NOFLEX_") {
                let name: String = text[at..]
                    .chars()
                    .take_while(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == '_')
                    .collect();
                if !known(&name) {
                    unknown.push(format!("{} sets {name}", path.display()));
                }
            }
        }
        assert!(unknown.is_empty(), "{}", unknown.join("\n"));
    }

    #[test]
    fn plugin_override_fields_are_optional() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("config.toml");
        std::fs::write(
            &path,
            "[plugin.overrides.tmdb]\npriorities.metadata.movie = 200\n\n[plugin.overrides.tvdb]\ndisabled = true\n",
        )
        .expect("write config");
        let figment =
            Figment::from(Serialized::defaults(Config::default())).merge(Toml::file(&path));
        let c = figment.extract::<Config>().expect("parse overrides");
        assert_eq!(
            c.plugin.overrides["tmdb"].priorities["metadata"]["movie"],
            200
        );
        assert!(!c.plugin.overrides["tmdb"].disabled);
        assert!(c.plugin.overrides["tvdb"].disabled);
    }

    #[test]
    fn event_user_grants_default_to_none_and_parse_per_topic() {
        assert!(Config::default().plugin.event_user_grants.is_empty());
        let c = Figment::from(Serialized::defaults(Config::default()))
            .merge(Toml::string(
                "[plugin.event_user_grants.webhook]\nwork-played = ['*']\n",
            ))
            .extract::<Config>()
            .expect("parse event grants");
        assert_eq!(c.plugin.event_user_grants["webhook"]["work-played"], ["*"]);
        assert!(!c.plugin.event_user_grants["webhook"].contains_key("favorite"));
    }

    #[test]
    fn env_keys_cover_every_scalar_setting() {
        fn leaves(prefix: &str, value: &serde_json::Value, out: &mut Vec<String>) {
            match value {
                serde_json::Value::Object(map) => {
                    for (key, child) in map {
                        let path = if prefix.is_empty() {
                            key.clone()
                        } else {
                            format!("{prefix}.{key}")
                        };
                        leaves(&path, child, out);
                    }
                }
                serde_json::Value::Array(_) => {}
                _ => out.push(prefix.to_owned()),
            }
        }
        let mut paths = Vec::new();
        leaves(
            "",
            &serde_json::to_value(Config::default()).expect("serialize defaults"),
            &mut paths,
        );
        for path in paths {
            let env = path.replace('.', "_").to_ascii_uppercase();
            assert!(
                ENV_KEYS.contains(&(env.as_str(), path.as_str())),
                "no NOFLEX_{env} mapping for `{path}`"
            );
        }
        assert!(
            !ENV_KEYS
                .iter()
                .any(|(_, path)| path.starts_with("plugin.overrides"))
        );
    }
}
