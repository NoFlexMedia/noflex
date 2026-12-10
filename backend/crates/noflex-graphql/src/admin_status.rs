// SPDX-License-Identifier: AGPL-3.0-only
//
// Admin diagnostics surface: host resources, transcoder/codec
// capabilities, indexing health, plugin lifecycle history and the
// recent tracing log. The schema only shapes and gates the data; the
// sampling, ring buffers and ffmpeg probes live in the server behind
// [`AdminStatusService`], so this crate never touches `/proc`, sysinfo
// or a subprocess.

use std::{pin::Pin, sync::Arc};

use async_graphql::{
    Context, Enum, ID, Object, SimpleObject,
    connection::{Connection, Edge, EmptyFields},
};
use futures::Stream;
use noflex_core::{AudioCodec, VideoCodec, VideoProfile};
use noflex_plugin_host::{HookKind, PluginRegistry};
use noflex_storage::{
    Storage,
    domain::{Library, LibraryScanStatus, ScanState},
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

use crate::{
    PluginLifecycleEvent, access,
    error::{ClientError, gql_err},
};

/// Failure reading a diagnostic that depends on another subsystem.
/// Sampled host data never fails; only storage-backed reads can.
#[derive(Debug, thiserror::Error)]
pub enum AdminStatusError {
    #[error("storage: {0}")]
    Storage(#[from] noflex_storage::error::StorageError),
}

impl ClientError for AdminStatusError {
    fn into_client_error(self) -> async_graphql::Error {
        match self {
            Self::Storage(error) => error.into_client_error(),
        }
    }
}

/// Server-side diagnostics provider, implemented in `noflex-server`
/// and wired through [`crate::SchemaContext::admin_status`]. Every
/// method is cheap: host figures come from a background sampler's
/// latest snapshot and logs/events from bounded in-memory rings, so
/// resolvers never block on a probe.
#[async_trait::async_trait]
pub trait AdminStatusService: Send + Sync {
    /// The most recent host/process/server sample.
    fn system_status(&self) -> Arc<SystemStatus>;

    /// Retained samples, oldest first. The window is bounded by the
    /// implementation (minutes, not hours).
    fn status_history(&self) -> Vec<StatusSample>;

    /// Receiver that observes every new sample. The current value is
    /// the latest sample, so a fresh subscriber can render immediately.
    fn watch_system_status(&self) -> tokio::sync::watch::Receiver<Arc<SystemStatus>>;

    /// ffmpeg/ffprobe identity, hardware-acceleration resolution, codec
    /// availability and the configured ladder. Probed once, then cached.
    async fn transcoder_info(&self) -> Arc<TranscoderInfo>;

    /// Indexing detail for one library: observed scan runs (manual and
    /// watcher-triggered), filesystem watcher state, root reachability
    /// and per-file failures still in the retention window.
    async fn library_activity(&self, library: &Library) -> LibraryActivity;

    /// The scan run observed in flight for `library`, if any: the cheap
    /// part of [`Self::library_activity`], which also checks every root.
    fn active_scan(&self, library: noflex_core::LibraryId) -> Option<IndexScanRun>;

    /// Vector-index coverage for the active embedder.
    async fn search_index_status(&self) -> Result<SearchIndexStatus, AdminStatusError>;

    /// Retained log entries matching `filter`, newest first, starting
    /// strictly below sequence `before` (all when `None`). Returns at
    /// most `first` entries plus whether older matches remain.
    fn recent_logs(&self, filter: &LogFilter, before: Option<u64>, first: usize) -> LogPage;

    /// Retained plugin lifecycle events, newest first, strictly below
    /// sequence `before`. Returns at most `first` records plus whether
    /// older records remain.
    fn plugin_events(&self, before: Option<u64>, first: usize) -> PluginEventPage;

    /// The newest retained log entry's sequence, changing as entries
    /// arrive. Every entry up to the value seen is already retained.
    fn watch_logs(&self) -> tokio::sync::watch::Receiver<u64>;

    /// The newest plugin event's sequence, changing as events arrive.
    /// Every event up to the value seen is already retained.
    fn watch_plugin_events(&self) -> tokio::sync::watch::Receiver<u64>;
}

// ---- Host / server snapshot ---------------------------------------------

/// One sample of host, process and server state.
#[derive(SimpleObject, Debug, Clone)]
pub struct SystemStatus {
    pub sampled_at: OffsetDateTime,
    pub server: ServerRuntime,
    pub host: HostInfo,
    pub cpu: CpuStatus,
    pub memory: MemoryStatus,
    pub process: ProcessStatus,
    /// Every interface the OS reports, loopback included.
    pub network: Vec<NetworkInterface>,
    /// Aggregate rates across non-loopback interfaces.
    pub network_total: NetworkTotals,
    /// Traffic NoFlex itself moved, which the interface figures include
    /// along with everything else on the host.
    pub server_traffic: ServerTraffic,
    /// Reads and writes on the drives holding NoFlex's folders, and
    /// NoFlex's own share.
    pub disk_activity: DiskActivity,
    /// Usage of the filesystems backing NoFlex's directories and every
    /// library root.
    pub storage: Vec<StorageLocation>,
    pub plugins: PluginHealthSummary,
    pub logs: LogSummary,
    /// Libraries with a scan in flight (manual or watcher-triggered).
    pub active_scans: u32,
    /// How hard the host is working, which decides whether background
    /// work (plugin tasks, metadata and embedding sweeps) runs or waits.
    pub pressure: noflex_plugin_host::pressure::Pressure,
}

#[derive(SimpleObject, Debug, Clone)]
pub struct ServerRuntime {
    pub version: String,
    pub started_at: OffsetDateTime,
    pub uptime_seconds: u64,
    pub bind: String,
    pub public_url: Option<String>,
    pub data_dir: String,
    pub cache_dir: String,
    /// Resolved configuration, flattened to dotted keys. Secret-looking
    /// values are replaced and flagged `redacted`.
    pub config: Vec<ConfigEntry>,
    pub database: DatabaseStatus,
}

#[derive(SimpleObject, Debug, Clone, PartialEq, Eq)]
pub struct ConfigEntry {
    /// Dotted path, arrays indexed: `transcoder.ladder[0].max_pixels`.
    pub key: String,
    /// Scalar rendered as text; `null` for unset options.
    pub value: Option<String>,
    pub redacted: bool,
}

#[derive(SimpleObject, Debug, Clone, Default)]
pub struct DatabaseStatus {
    pub backend: String,
    pub engine_version: String,
    pub schema_version: u32,
    pub healthy: bool,
    pub notes: Vec<String>,
    /// Main database file. `None` for engines without a local file.
    pub path: Option<String>,
    /// Main file plus write-ahead log, in bytes.
    pub size_bytes: Option<u64>,
    pub wal_size_bytes: Option<u64>,
    /// Set when the health probe itself failed.
    pub error: Option<String>,
}

#[derive(SimpleObject, Debug, Clone, Default)]
pub struct HostInfo {
    pub hostname: Option<String>,
    pub os_name: Option<String>,
    pub os_version: Option<String>,
    pub kernel_version: Option<String>,
    pub arch: String,
    pub booted_at: Option<OffsetDateTime>,
    pub uptime_seconds: Option<u64>,
}

#[derive(SimpleObject, Debug, Clone, Default)]
pub struct CpuStatus {
    /// Whole-machine utilisation, 0–100.
    pub usage_percent: f32,
    pub brand: String,
    pub physical_cores: Option<u32>,
    pub logical_cores: u32,
    pub cores: Vec<CpuCore>,
    /// `None` where the OS has no load average (Windows).
    pub load_average: Option<LoadAverage>,
    /// Where the whole machine's time went. Linux only.
    pub breakdown: Option<CpuBreakdown>,
}

#[derive(SimpleObject, Debug, Clone, Default)]
pub struct CpuCore {
    pub index: u32,
    /// 0–100.
    pub usage_percent: f32,
    pub frequency_mhz: u64,
    /// Linux only.
    pub breakdown: Option<CpuBreakdown>,
}

/// Shares of an interval, each 0–100; what's left was idle. From
/// `/proc/stat`, so they can differ slightly from `usage_percent`.
#[derive(SimpleObject, Debug, Clone, Copy, Default, PartialEq)]
pub struct CpuBreakdown {
    /// Programs' own code, niced ones included.
    pub user_percent: f32,
    /// The kernel working for them, interrupts included.
    pub system_percent: f32,
    /// Idle with a disk read or write outstanding: waiting on storage.
    pub iowait_percent: f32,
    /// Taken by the hypervisor for other guests; 0 outside a VM.
    pub steal_percent: f32,
}

#[derive(SimpleObject, Debug, Clone, Copy, Default)]
pub struct LoadAverage {
    pub one: f64,
    pub five: f64,
    pub fifteen: f64,
}

#[derive(SimpleObject, Debug, Clone, Default)]
pub struct MemoryStatus {
    pub total_bytes: u64,
    pub used_bytes: u64,
    pub available_bytes: u64,
    pub swap_total_bytes: u64,
    pub swap_used_bytes: u64,
    /// Memory ceiling of the enclosing cgroup (containers), when one
    /// applies.
    pub cgroup_limit_bytes: Option<u64>,
}

/// The NoFlex server process itself.
#[derive(SimpleObject, Debug, Clone, Default)]
pub struct ProcessStatus {
    pub pid: u32,
    /// Summed across cores: 200 means two cores fully busy.
    pub cpu_percent: f32,
    /// `cpu_percent` divided by the logical core count, 0–100.
    pub cpu_percent_of_host: f32,
    pub rss_bytes: u64,
    pub virtual_bytes: u64,
    pub threads: Option<u32>,
    pub open_files: Option<u32>,
    pub open_files_limit: Option<u32>,
    /// Processes NoFlex is running now, ffmpeg mostly. Linux only, `None`
    /// elsewhere.
    pub child_processes: Option<u32>,
    /// Their CPU, summed across cores like `cpu_percent`. Linux only.
    pub children_cpu_percent: Option<f32>,
}

#[derive(SimpleObject, Debug, Clone, Default)]
pub struct NetworkInterface {
    pub name: String,
    pub loopback: bool,
    /// OS operational state (`up`, `down`, `unknown`, …).
    pub state: String,
    pub mac_address: Option<String>,
    pub addresses: Vec<String>,
    pub rx_bytes_per_sec: f64,
    pub tx_bytes_per_sec: f64,
    pub rx_total_bytes: u64,
    pub tx_total_bytes: u64,
    pub rx_errors_total: u64,
    pub tx_errors_total: u64,
}

#[derive(SimpleObject, Debug, Clone, Copy, Default)]
pub struct NetworkTotals {
    pub rx_bytes_per_sec: f64,
    pub tx_bytes_per_sec: f64,
}

/// NoFlex's own traffic, counted where it passes through the server.
/// Not counted: what the OS reads from network filesystems.
#[derive(SimpleObject, Debug, Clone, Copy, Default)]
pub struct ServerTraffic {
    /// Bytes over connections to the server's HTTP listener, headers
    /// included: playback, artwork, the API. `rx` is what clients sent.
    pub clients: Traffic,
    /// Request and response bodies of plugins' `host-net` requests to
    /// metadata providers and other services. `rx` is what came back.
    pub plugins: Traffic,
}

/// Drive throughput, read from the OS's block device counters. Linux
/// only: elsewhere `devices` is empty and `server` `None`.
#[derive(SimpleObject, Debug, Clone, Default)]
pub struct DiskActivity {
    /// What NoFlex and the processes it runs, such as ffmpeg, read from
    /// and wrote to storage. Reads the page cache answered aren't
    /// counted, and a network filesystem's are, which no device shows.
    pub server: Option<DiskIo>,
    /// Each block device holding one of NoFlex's folders, by name.
    pub devices: Vec<DiskDevice>,
}

#[derive(SimpleObject, Debug, Clone, Copy, Default, PartialEq)]
pub struct DiskIo {
    pub read_bytes_per_sec: f64,
    pub write_bytes_per_sec: f64,
    pub read_total_bytes: u64,
    pub write_total_bytes: u64,
}

/// A block device (a partition, or a mapped device such as LVM's).
#[derive(SimpleObject, Debug, Clone, Default, PartialEq)]
pub struct DiskDevice {
    /// Kernel name: `nvme0n1p2`, `sda1`, `dm-0`.
    pub name: String,
    /// Where NoFlex's folders on it are mounted.
    pub mount_points: Vec<String>,
    pub read_bytes_per_sec: f64,
    pub write_bytes_per_sec: f64,
    /// Share of the interval the device had I/O in flight, 0–100, as
    /// `iostat`'s `%util`. An SSD serving requests in parallel can be
    /// near 100 and still have room.
    pub busy_percent: f32,
    /// Since the host booted.
    pub read_total_bytes: u64,
    /// Since the host booted.
    pub write_total_bytes: u64,
}

/// One direction-split byte counter.
#[derive(SimpleObject, Debug, Clone, Copy, Default, PartialEq)]
pub struct Traffic {
    pub rx_bytes_per_sec: f64,
    pub tx_bytes_per_sec: f64,
    /// Since the server started.
    pub rx_total_bytes: u64,
    /// Since the server started.
    pub tx_total_bytes: u64,
}

#[derive(Enum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum StorageLocationKind {
    Data,
    Cache,
    TranscodeCache,
    ImageCache,
    EmbedCache,
    LibraryRoot,
}

/// A directory NoFlex depends on and the filesystem holding it.
#[derive(SimpleObject, Debug, Clone)]
pub struct StorageLocation {
    pub kind: StorageLocationKind,
    pub path: String,
    /// Set for `LIBRARY_ROOT`.
    pub library_id: Option<ID>,
    pub library_name: Option<String>,
    pub exists: bool,
    /// From the mount table on Linux, and the volumes the OS lists
    /// elsewhere (Windows' drives).
    pub mount_point: Option<String>,
    pub file_system: Option<String>,
    /// `None` with no `error` when the folder exists but the OS lists no
    /// volume holding it: a UNC share on Windows.
    pub total_bytes: Option<u64>,
    pub available_bytes: Option<u64>,
    pub used_bytes: Option<u64>,
    /// Bytes of the files under the directory, symlinks not followed.
    /// Walked in the background on a slower cadence than the filesystem
    /// figures, library roots least often; `None` until the first walk
    /// of the directory finishes.
    pub content_bytes: Option<u64>,
    /// Files counted in `content_bytes`.
    pub content_files: Option<u64>,
    /// False when the walk stopped at its entry cap, making the content
    /// figures a lower bound.
    pub content_complete: bool,
    /// When the content figures were taken.
    pub content_measured_at: Option<OffsetDateTime>,
    /// Why the filesystem figures are missing.
    pub error: Option<String>,
}

#[derive(SimpleObject, Debug, Clone, Default)]
pub struct PluginHealthSummary {
    pub loaded: u32,
    /// Plugins whose trap circuit breaker is open.
    pub circuit_open: u32,
    /// Instance recycles after traps, summed over loaded plugins.
    pub instance_restarts: u32,
    /// `LOAD_FAILED` events since startup.
    pub load_failures: u32,
    /// `TRAPPED` events since startup.
    pub traps: u32,
}

#[derive(SimpleObject, Debug, Clone, Default)]
pub struct LogSummary {
    /// WARN events since startup, including ones evicted from the ring.
    pub warnings: u64,
    /// ERROR events since startup, including ones evicted from the ring.
    pub errors: u64,
    pub last_error: Option<LogEntry>,
}

/// A compact point for sparklines.
#[derive(SimpleObject, Debug, Clone, Copy)]
pub struct StatusSample {
    pub at: OffsetDateTime,
    pub cpu_percent: f32,
    pub memory_used_bytes: u64,
    pub process_cpu_percent: f32,
    pub process_rss_bytes: u64,
    /// The server and its children, as a share of the whole machine:
    /// comparable with `cpu_percent`.
    pub server_cpu_percent_of_host: f32,
    pub rx_bytes_per_sec: f64,
    pub tx_bytes_per_sec: f64,
    /// [`ServerTraffic`] summed: clients and plugins.
    pub server_rx_bytes_per_sec: f64,
    pub server_tx_bytes_per_sec: f64,
    /// Summed over [`DiskActivity::devices`].
    pub disk_read_bytes_per_sec: f64,
    pub disk_write_bytes_per_sec: f64,
    /// [`DiskActivity::server`], 0 where unknown.
    pub server_disk_read_bytes_per_sec: f64,
    pub server_disk_write_bytes_per_sec: f64,
    pub load_one: Option<f64>,
}

// ---- Transcoder -------------------------------------------------------------

#[derive(SimpleObject, Debug, Clone)]
pub struct TranscoderInfo {
    pub ffmpeg: BinaryInfo,
    pub ffprobe: BinaryInfo,
    /// `transcoder.hwaccel` as configured (`auto`, `none`, `vaapi`, …).
    pub configured_hwaccel: String,
    /// `transcoder.fallback` as configured.
    pub fallback: String,
    /// Backend every transcode uses (`software`, `vaapi`, `nvenc`, …).
    pub resolved_backend: String,
    pub hardware_accelerated: bool,
    /// An explicitly configured backend was unavailable at startup and
    /// `fallback` picked `resolved_backend` instead.
    pub fell_back: bool,
    /// `ffmpeg -hwaccels`.
    pub hwaccels: Vec<String>,
    pub vaapi_device: Option<String>,
    /// HDR is tone-mapped on the GPU, where the encoder allows it; otherwise
    /// on the CPU.
    pub gpu_tonemap: bool,
    /// Encoders the ladder can map to, with availability in this ffmpeg.
    pub encoders: Vec<CodecSupport>,
    /// Decoders for common source codecs, including hardware variants.
    pub decoders: Vec<CodecSupport>,
    pub ladder: Vec<LadderRung>,
    pub transcode_dir: String,
}

#[derive(SimpleObject, Debug, Clone, Default)]
pub struct BinaryInfo {
    /// What NoFlex invokes: the configured override or the bare name.
    pub command: String,
    /// The environment variable that overrides `command`.
    pub override_env: String,
    /// Absolute path `command` resolves to, when found.
    pub path: Option<String>,
    /// First line of `-version`.
    pub version: Option<String>,
    /// `--enable-*` flags from the build configuration.
    pub build_flags: Vec<String>,
    pub error: Option<String>,
}

#[derive(Enum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodecMediaKind {
    Video,
    Audio,
}

#[derive(SimpleObject, Debug, Clone, PartialEq, Eq)]
pub struct CodecSupport {
    /// ffmpeg codec name (`hevc_vaapi`, `libx264`, `h264_cuvid`, …).
    pub name: String,
    pub media: CodecMediaKind,
    /// `software`, or the hardware backend the codec runs on.
    pub backend: String,
    pub available: bool,
}

#[derive(SimpleObject, Debug, Clone)]
pub struct LadderRung {
    /// Largest picture this rung produces, in luma samples.
    pub max_pixels: u64,
    pub video_codec: VideoCodec,
    /// Most capable profile it encodes at; lower when a client decodes less.
    pub video_profile: VideoProfile,
    pub audio_codec: AudioCodec,
    pub container: String,
    pub bitrate_kbps: u32,
    /// The video encoder this rung runs on the resolved backend.
    pub encoder: String,
    /// `encoder` is present in this ffmpeg build.
    pub encoder_available: bool,
}

// ---- Indexing ---------------------------------------------------------------

/// What the server observed about one library's indexing, beyond the
/// registry's manual-scan status.
#[derive(Debug, Clone, Default)]
pub struct LibraryActivity {
    pub active_scan: Option<IndexScanRun>,
    pub last_scan: Option<IndexScanRun>,
    pub watcher: LibraryWatcherStatus,
    pub roots: Vec<LibraryRootStatus>,
    /// Newest first, capped.
    pub recent_failures: Vec<ScanFailure>,
    /// All retained failures for this library (≥ `recent_failures.len()`).
    pub failure_count: u32,
}

#[derive(SimpleObject, Debug, Clone, Default, PartialEq)]
pub struct IndexScanRun {
    pub started_at: Option<OffsetDateTime>,
    /// `None` while running.
    pub finished_at: Option<OffsetDateTime>,
    /// Final counts once finished; works created so far while running.
    pub added: u32,
    pub updated: u32,
    pub removed: u32,
    /// Per-file failures logged during the run.
    pub failures: u32,
}

#[derive(Enum, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WatcherState {
    /// No watcher is running: watching is disabled, or the library is gone.
    #[default]
    NotStarted,
    Active,
    Failed,
}

#[derive(SimpleObject, Debug, Clone, Default, PartialEq)]
pub struct LibraryWatcherStatus {
    pub state: WatcherState,
    pub since: Option<OffsetDateTime>,
    pub error: Option<String>,
}

#[derive(SimpleObject, Debug, Clone, Default, PartialEq)]
pub struct LibraryRootStatus {
    pub path: String,
    pub exists: bool,
    pub is_dir: bool,
    pub readable: bool,
    pub error: Option<String>,
}

/// A media file the scanner failed on.
#[derive(SimpleObject, Debug, Clone, PartialEq)]
pub struct ScanFailure {
    pub at: OffsetDateTime,
    pub path: String,
    /// Scanner stage message (`scan: ffprobe failed`, …).
    pub stage: String,
    pub error: Option<String>,
}

#[derive(SimpleObject, Debug, Clone, PartialEq)]
pub struct LibraryIndexStatus {
    pub library: Library,
    /// Manual (`scanLibrary`) scan status from the scan registry.
    pub scan: LibraryScanStatus,
    pub active_scan: Option<IndexScanRun>,
    /// Most recent finished run; survives restarts via the activity log.
    pub last_scan: Option<IndexScanRun>,
    pub watcher: LibraryWatcherStatus,
    pub roots: Vec<LibraryRootStatus>,
    pub recent_failures: Vec<ScanFailure>,
    pub failure_count: u32,
}

#[derive(SimpleObject, Debug, Clone, Default, PartialEq)]
pub struct SearchIndexStatus {
    /// Plugins exporting the embedder hook; the first is active.
    pub embedder_plugins: Vec<String>,
    /// Host of the embeddings API in use; plugins are idle while there is one.
    pub remote_host: Option<String>,
    /// Where the local model actually loaded, once it has: "CPU", "TensorRT for
    /// RTX on NVIDIA GeForce RTX 4090". An accelerator that's asked for but
    /// unusable isn't here.
    pub inference_device: Option<String>,
    pub namespace: Option<String>,
    pub model_id: Option<String>,
    pub dimensions: Option<u32>,
    /// Works with no vector in `namespace`.
    pub pending_works: u32,
    /// `pending_works` hit the counting cap; the true backlog is larger.
    pub pending_is_lower_bound: bool,
}

// ---- Logs -------------------------------------------------------------------

/// Ordered least to most severe.
#[derive(Enum, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LogLevel {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
}

impl From<tracing::Level> for LogLevel {
    fn from(level: tracing::Level) -> Self {
        match level {
            tracing::Level::TRACE => LogLevel::Trace,
            tracing::Level::DEBUG => LogLevel::Debug,
            tracing::Level::INFO => LogLevel::Info,
            tracing::Level::WARN => LogLevel::Warn,
            tracing::Level::ERROR => LogLevel::Error,
        }
    }
}

/// One captured tracing event.
#[derive(SimpleObject, Debug, Clone, PartialEq)]
pub struct LogEntry {
    /// Monotonic capture sequence; also the pagination cursor.
    pub id: ID,
    #[graphql(skip)]
    pub seq: u64,
    pub at: OffsetDateTime,
    pub level: LogLevel,
    /// Emitting module path (`noflex_scanner::scan`, …).
    pub target: String,
    pub message: String,
    pub fields: Vec<LogField>,
    /// Enclosing spans, outermost first, as `name{k=v …}`.
    pub spans: Vec<String>,
}

#[derive(SimpleObject, Debug, Clone, PartialEq, Eq)]
pub struct LogField {
    pub name: String,
    pub value: String,
}

/// Retention filter for [`AdminStatusService::recent_logs`].
#[derive(Debug, Clone, Default)]
pub struct LogFilter {
    /// Inclusive floor; `None` keeps every retained level.
    pub min_level: Option<LogLevel>,
    /// Keeps entries whose target starts with this prefix.
    pub target_prefix: Option<String>,
    /// Case-insensitive substring over message and field values.
    pub contains: Option<String>,
    /// Keeps entries numbered above this, so a reader that has the rest
    /// stops there.
    pub after: Option<u64>,
}

#[derive(Debug, Clone, Default)]
pub struct LogPage {
    pub entries: Vec<LogEntry>,
    pub has_more: bool,
}

// ---- Plugin events ----------------------------------------------------------

#[derive(Debug, Clone)]
pub struct PluginEventRecord {
    pub seq: u64,
    pub at: OffsetDateTime,
    pub event: noflex_plugin_host::PluginLifecycleEvent,
}

#[derive(Debug, Clone, Default)]
pub struct PluginEventPage {
    pub records: Vec<PluginEventRecord>,
    pub has_more: bool,
}

/// A retained plugin lifecycle event with its capture time.
#[derive(SimpleObject)]
pub struct PluginEventEntry {
    pub id: ID,
    pub at: OffsetDateTime,
    pub event: PluginLifecycleEvent,
}

impl From<PluginEventRecord> for PluginEventEntry {
    fn from(record: PluginEventRecord) -> Self {
        Self {
            id: ID(record.seq.to_string()),
            at: record.at,
            event: record.event.into(),
        }
    }
}

// ---- Resolvers --------------------------------------------------------------

const DEFAULT_PAGE: i32 = 100;
const MAX_PAGE: i32 = 500;
/// Rows per complexity unit on ring-buffer connections: the reads are
/// in-memory, so cost scales with response size, not with rows.
const ROWS_PER_COMPLEXITY_UNIT: usize = 50;

fn service(ctx: &Context<'_>) -> async_graphql::Result<Arc<dyn AdminStatusService>> {
    ctx.data::<Arc<dyn AdminStatusService>>()
        .cloned()
        .map_err(|_| async_graphql::Error::new("admin status not configured"))
}

fn page_size(first: Option<i32>) -> async_graphql::Result<usize> {
    match first {
        Some(n) if n < 0 => Err(async_graphql::Error::new("first must be non-negative")),
        Some(n) => Ok(n.min(MAX_PAGE) as usize),
        None => Ok(DEFAULT_PAGE as usize),
    }
}

fn parse_cursor(after: Option<String>) -> async_graphql::Result<Option<u64>> {
    after
        .map(|s| {
            s.parse::<u64>()
                .map_err(|_| async_graphql::Error::new("invalid cursor"))
        })
        .transpose()
}

pub(crate) fn connection_complexity(first: Option<i32>, child_complexity: usize) -> usize {
    let rows = first.unwrap_or(DEFAULT_PAGE).clamp(1, MAX_PAGE) as usize;
    child_complexity * rows.div_ceil(ROWS_PER_COMPLEXITY_UNIT)
}

#[derive(Default)]
pub(crate) struct AdminStatusQuery;

#[Object]
impl AdminStatusQuery {
    /// Latest host, process and server sample. Administrator only.
    async fn system_status(&self, ctx: &Context<'_>) -> async_graphql::Result<Arc<SystemStatus>> {
        access::require_admin(ctx)?;
        Ok(service(ctx)?.system_status())
    }

    /// Retained samples for sparklines, oldest first. Administrator only.
    async fn system_status_history(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<Vec<StatusSample>> {
        access::require_admin(ctx)?;
        Ok(service(ctx)?.status_history())
    }

    /// ffmpeg, hardware acceleration and codec capabilities.
    /// Administrator only.
    async fn transcoder_info(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<Arc<TranscoderInfo>> {
        access::require_admin(ctx)?;
        Ok(service(ctx)?.transcoder_info().await)
    }

    /// What the server is busy with, for the status indicator; the
    /// `serverActivity` subscription pushes it as it changes. Administrator
    /// only.
    async fn server_activity(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<crate::live::ServerActivity> {
        crate::live::server_activity(ctx).await
    }

    /// How far music's loudness, sound and waveform sweeps have got, as
    /// "N of M tracks": counts across every library. Administrator only.
    async fn music_analysis_progress(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<noflex_storage::music::MusicAnalysisCounts> {
        access::require_admin(ctx)?;
        ctx.data::<Arc<dyn Storage>>()
            .map_err(|_| async_graphql::Error::new("storage not configured"))?
            .music_analysis_counts()
            .await
            .map_err(gql_err)
    }

    /// Indexing health of every library. Administrator only.
    async fn scanner_status(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<Vec<LibraryIndexStatus>> {
        access::require_admin(ctx)?;
        let service = service(ctx)?;
        let storage = ctx
            .data::<Arc<dyn Storage>>()
            .map_err(|_| async_graphql::Error::new("storage not configured"))?;
        let registry = ctx.data::<Arc<noflex_scanner::ScanRegistry>>().ok();
        read_scanner_status(
            service.as_ref(),
            storage.as_ref(),
            registry.map(Arc::as_ref),
        )
        .await
        .map_err(gql_err)
    }

    /// Vector-index coverage for the active embedder. Administrator only.
    async fn search_index_status(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<SearchIndexStatus> {
        access::require_admin(ctx)?;
        service(ctx)?.search_index_status().await.map_err(gql_err)
    }

    /// Recent server log events, newest first, from an in-memory ring
    /// (INFO and above; WARN/ERROR are retained longer). `minLevel` is
    /// an inclusive floor, `target` a module-path prefix, `contains` a
    /// case-insensitive match on message and field values. Lost on
    /// restart. Administrator only.
    #[graphql(complexity = "connection_complexity(first, child_complexity)")]
    async fn recent_logs(
        &self,
        ctx: &Context<'_>,
        first: Option<i32>,
        after: Option<String>,
        min_level: Option<LogLevel>,
        target: Option<String>,
        contains: Option<String>,
    ) -> async_graphql::Result<Connection<u64, LogEntry>> {
        access::require_admin(ctx)?;
        let service = service(ctx)?;
        let first = page_size(first)?;
        let before = parse_cursor(after)?;
        let filter = LogFilter {
            min_level,
            target_prefix: target.filter(|t| !t.is_empty()),
            contains: contains.filter(|c| !c.is_empty()),
            after: None,
        };
        let page = service.recent_logs(&filter, before, first);
        let mut conn = Connection::new(before.is_some(), page.has_more);
        conn.edges
            .extend(page.entries.into_iter().map(|e| Edge::new(e.seq, e)));
        Ok(conn)
    }

    /// Recent plugin lifecycle events (discovery, loads, load failures,
    /// unloads, traps), newest first. Lost on restart. Administrator
    /// only.
    #[graphql(complexity = "connection_complexity(first, child_complexity)")]
    async fn plugin_events(
        &self,
        ctx: &Context<'_>,
        first: Option<i32>,
        after: Option<String>,
    ) -> async_graphql::Result<Connection<u64, PluginEventEntry, EmptyFields, EmptyFields>> {
        access::require_admin(ctx)?;
        let service = service(ctx)?;
        let first = page_size(first)?;
        let before = parse_cursor(after)?;
        let page = service.plugin_events(before, first);
        let mut conn = Connection::new(before.is_some(), page.has_more);
        conn.edges.extend(
            page.records
                .into_iter()
                .map(|r| Edge::new(r.seq, PluginEventEntry::from(r))),
        );
        Ok(conn)
    }
}

/// Indexing health of every library, for `scannerStatus` and its feed.
///
/// # Errors
/// Listing the libraries failed.
pub(crate) async fn read_scanner_status(
    service: &dyn AdminStatusService,
    storage: &dyn Storage,
    registry: Option<&noflex_scanner::ScanRegistry>,
) -> Result<Vec<LibraryIndexStatus>, AdminStatusError> {
    let libraries = storage.list_libraries().await?;
    let mut out = Vec::with_capacity(libraries.len());
    for library in libraries {
        out.push(index_status(service, registry, library).await);
    }
    Ok(out)
}

/// The registry's scan status for `library`, idle without a registry.
pub(crate) async fn registry_scan(
    registry: Option<&noflex_scanner::ScanRegistry>,
    library: noflex_core::LibraryId,
) -> LibraryScanStatus {
    match registry {
        Some(registry) => crate::scan_status_to_wire(registry.status(library).await),
        None => LibraryScanStatus::default(),
    }
}

/// The observed run still in flight, given the registry's `scan`.
///
/// A failed scan emits no completion event, so the observed run would
/// otherwise stay "active" forever; the registry's failure record is what
/// closes it.
pub(crate) fn running_scan(
    scan: &LibraryScanStatus,
    active: Option<IndexScanRun>,
) -> Option<IndexScanRun> {
    let failed_at = (scan.state == ScanState::Failed)
        .then_some(scan.finished_at.as_deref())
        .flatten()
        .and_then(|t| OffsetDateTime::parse(t, &Rfc3339).ok());
    active.filter(|run| {
        !matches!((failed_at, run.started_at), (Some(failed), Some(started)) if failed >= started)
    })
}

async fn index_status(
    service: &dyn AdminStatusService,
    registry: Option<&noflex_scanner::ScanRegistry>,
    library: Library,
) -> LibraryIndexStatus {
    let scan = registry_scan(registry, library.id).await;
    let activity = service.library_activity(&library).await;
    let active_scan = running_scan(&scan, activity.active_scan);
    LibraryIndexStatus {
        library,
        scan,
        active_scan,
        last_scan: activity.last_scan,
        watcher: activity.watcher,
        roots: activity.roots,
        recent_failures: activity.recent_failures,
        failure_count: activity.failure_count,
    }
}

/// Body of the `systemStatusUpdates` subscription: the current sample
/// immediately, then one per sampler tick. Ends when the service drops.
pub(crate) fn system_status_stream(
    ctx: &Context<'_>,
) -> async_graphql::Result<Pin<Box<dyn Stream<Item = Arc<SystemStatus>> + Send + 'static>>> {
    access::require_admin(ctx)?;
    let mut rx = service(ctx)?.watch_system_status();
    Ok(Box::pin(async_stream::stream! {
        let current = rx.borrow_and_update().clone();
        yield current;
        while rx.changed().await.is_ok() {
            let next = rx.borrow_and_update().clone();
            yield next;
        }
    }))
}

/// Embedder plugins in dispatch order, for [`SearchIndexStatus`].
pub fn embedder_plugin_ids(registry: &PluginRegistry) -> Vec<String> {
    registry
        .exporters_of(HookKind::Embedder)
        .into_iter()
        .map(|id| id.0)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_levels_order_by_severity() {
        assert!(LogLevel::Error > LogLevel::Warn);
        assert!(LogLevel::Warn > LogLevel::Info);
        assert!(LogLevel::Debug > LogLevel::Trace);
    }

    #[test]
    fn connection_complexity_scales_per_page() {
        assert_eq!(connection_complexity(Some(10), 12), 12);
        assert_eq!(connection_complexity(Some(51), 12), 24);
        assert_eq!(connection_complexity(Some(10_000), 12), 120);
        assert_eq!(connection_complexity(None, 12), 24);
    }

    #[test]
    fn page_size_rejects_negative_and_caps() {
        assert!(page_size(Some(-1)).is_err());
        assert_eq!(page_size(Some(9999)).unwrap(), MAX_PAGE as usize);
        assert_eq!(page_size(None).unwrap(), DEFAULT_PAGE as usize);
    }
}
