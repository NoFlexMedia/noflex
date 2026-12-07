// SPDX-License-Identifier: AGPL-3.0-only
//
// The server's `AdminStatusService`: a background sampler that keeps a
// fresh host/process snapshot (every `FAST_TICK`) plus slower-moving
// figures (filesystems, database) and folder sizes walked on their own
// loop, so admin queries and the live subscription only ever read the
// latest value.

mod ffmpeg;
mod logs;
mod recorder;
mod redact;
mod sampler;

use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, Weak},
    time::{Duration, Instant},
};

use async_graphql::ID;
pub use logs::{LogBuffer, LogCaptureLayer};
use noflex_core::LibraryId;
use noflex_graphql::{
    AdminStatusError, AdminStatusService,
    admin_status::{
        CodecMediaKind, CodecSupport, ConfigEntry, DatabaseStatus, DiskActivity, IndexScanRun,
        LadderRung, LibraryActivity, LibraryRootStatus, LogFilter, LogPage, LogSummary,
        PluginEventPage, PluginHealthSummary, SearchIndexStatus, ServerRuntime, StatusSample,
        StorageLocation, StorageLocationKind, SystemStatus, TranscoderInfo, embedder_plugin_ids,
    },
};
use noflex_plugin_host::{
    PluginRegistry,
    pressure::{PressureHandle, PressureMonitor, Readings},
};
use noflex_storage::{Storage, domain::Library};
use noflex_transcoder::{HwBackend, HwDetect};
pub use recorder::Recorder;
use sampler::{DirSize, HostSample, HostSampler, TrafficTotals};
use time::OffsetDateTime;
use tokio::sync::{OnceCell, watch};

use crate::{
    config::{Config, HwAccel, TranscodeFallback},
    hwaccel,
    metrics::{HostGauges, Metrics},
    traffic::TrafficCounter,
};

const FAST_TICK: Duration = Duration::from_secs(2);
const SLOW_TICK: Duration = Duration::from_secs(15);
/// How often the folder-size loop looks for folders due a walk.
const CONTENT_TICK: Duration = Duration::from_secs(60);
/// How stale a folder's size may get. Library roots are large, often on
/// network mounts, and change only as media is added.
const CONTENT_MAX_AGE: Duration = Duration::from_secs(60);
const LIBRARY_CONTENT_MAX_AGE: Duration = Duration::from_secs(15 * 60);
/// A walk still running after this is left to finish on its own while
/// the loop moves on to other folders.
const DIR_WALK_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// Six minutes of sparkline at `FAST_TICK`.
const HISTORY_LEN: usize = 180;
/// A filesystem that doesn't answer statvfs this fast is reported as
/// unresponsive (typically a dead network mount).
const FS_PROBE_TIMEOUT: Duration = Duration::from_secs(5);
const DIR_WALK_MAX_ENTRIES: usize = 2_000_000;
/// Works counted toward the embedding backlog before giving up.
const EMBED_BACKLOG_CAP: u32 = 1_000;
const FAILURES_PER_LIBRARY: usize = 50;

/// Everything the service reads. Built once in `main`.
pub struct SystemStatusDeps {
    pub config: Config,
    pub storage: Arc<dyn Storage>,
    pub plugins: Arc<PluginRegistry>,
    pub logs: Arc<LogBuffer>,
    pub recorder: Arc<Recorder>,
    pub metrics: Arc<Metrics>,
    pub hw_detect: HwDetect,
    pub resolved_backend: HwBackend,
    pub ffmpeg_path: PathBuf,
    /// Local database file, for size reporting.
    pub db_path: Option<PathBuf>,
    /// Bytes over the HTTP listener's connections.
    pub client_traffic: Arc<TrafficCounter>,
    /// Judges host pressure from each fast sample.
    pub pressure: Mutex<PressureMonitor>,
    /// Streams playing now, `None` when it can't be told without waiting.
    pub playing: Arc<dyn Fn() -> Option<u32> + Send + Sync>,
}

#[derive(Default)]
struct SlowState {
    database: DatabaseStatus,
    storage: Vec<StorageLocation>,
    /// Block devices under `storage`, each with the mount points of
    /// NoFlex's folders on it, in the order the folders are listed.
    devices: Vec<(String, Vec<String>)>,
}

/// One folder's latest walk.
#[derive(Debug, Clone, Copy)]
struct Measured {
    size: DirSize,
    at: OffsetDateTime,
    taken: Instant,
}

pub struct SystemStatusService {
    deps: SystemStatusDeps,
    started_at: OffsetDateTime,
    config_entries: Vec<ConfigEntry>,
    tx: watch::Sender<Arc<SystemStatus>>,
    history: Mutex<VecDeque<StatusSample>>,
    slow: Mutex<SlowState>,
    /// Paths with a statvfs still outstanding, so a hung mount costs
    /// one blocked thread rather than one per tick.
    fs_in_flight: Arc<Mutex<HashSet<PathBuf>>>,
    /// Folder sizes by path, kept apart from `slow` so a long walk
    /// never holds up the filesystem and database figures.
    contents: Mutex<HashMap<String, Measured>>,
    /// Folders with a walk still running past `DIR_WALK_TIMEOUT`.
    walks_in_flight: Arc<Mutex<HashSet<PathBuf>>>,
    transcoder: OnceCell<Arc<TranscoderInfo>>,
    pressure: PressureHandle,
    /// The last count `playing` gave, for samples where it couldn't.
    last_playing: std::sync::atomic::AtomicU32,
}

impl SystemStatusService {
    /// Take a first sample and start the background samplers. The loops
    /// hold only a weak reference and stop once the service is dropped.
    pub async fn start(deps: SystemStatusDeps) -> Arc<Self> {
        let config_entries = serde_json::to_value(&deps.config)
            .map(|v| redact::flatten_config(&v))
            .unwrap_or_default();
        let traffic = deps.client_traffic.clone();
        let mut sampler = HostSampler::new();
        let (sampler_back, first) = blocking_sample(sampler, &traffic).await;
        sampler = sampler_back.unwrap_or_default();

        let started_at = OffsetDateTime::now_utc();
        let (tx, _) = watch::channel(Arc::new(empty_status(started_at)));
        let pressure = Self::lock(&deps.pressure).handle();
        let service = Arc::new(Self {
            deps,
            started_at,
            config_entries,
            tx,
            history: Mutex::new(VecDeque::with_capacity(HISTORY_LEN)),
            slow: Mutex::new(SlowState::default()),
            fs_in_flight: Arc::new(Mutex::new(HashSet::new())),
            contents: Mutex::new(HashMap::new()),
            walks_in_flight: Arc::new(Mutex::new(HashSet::new())),
            transcoder: OnceCell::new(),
            pressure,
            last_playing: Default::default(),
        });
        service.refresh_slow().await;
        service.publish(first);

        let weak = Arc::downgrade(&service);
        tokio::spawn(fast_loop(weak, sampler, traffic));
        let weak = Arc::downgrade(&service);
        tokio::spawn(slow_loop(weak));
        let weak = Arc::downgrade(&service);
        tokio::spawn(content_loop(weak));
        service
    }

    pub fn metrics(&self) -> Arc<Metrics> {
        self.deps.metrics.clone()
    }

    fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
        m.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn publish(&self, host: HostSample) {
        let now = OffsetDateTime::now_utc();
        let (warnings, errors) = self.deps.logs.counts();
        let (load_failures, traps) = self.deps.recorder.plugin_failure_counts();
        let plugins = self.deps.plugins.snapshot();
        let (database, storage, devices) = {
            let slow = Self::lock(&self.slow);
            (
                slow.database.clone(),
                slow.storage.clone(),
                slow.devices.clone(),
            )
        };
        let disk_activity = DiskActivity {
            server: host.server_io,
            devices: devices
                .into_iter()
                .filter_map(|(name, mount_points)| {
                    let mut device = host.disks.get(&name)?.clone();
                    device.mount_points = mount_points;
                    Some(device)
                })
                .collect(),
        };
        let pressure = self.judge_pressure(&host, &disk_activity);
        let cfg = &self.deps.config;
        let active_scans = self.deps.recorder.active_scans();
        let status = SystemStatus {
            sampled_at: now,
            server: ServerRuntime {
                version: env!("CARGO_PKG_VERSION").to_owned(),
                started_at: self.started_at,
                uptime_seconds: u64::try_from((now - self.started_at).whole_seconds()).unwrap_or(0),
                bind: cfg.bind.clone(),
                public_url: cfg.public_url.clone(),
                data_dir: cfg.data_dir.display().to_string(),
                cache_dir: cfg.cache_dir.display().to_string(),
                config: self.config_entries.clone(),
                database,
            },
            host: host.host,
            cpu: host.cpu,
            memory: host.memory,
            process: host.process,
            network: host.network,
            network_total: host.network_total,
            server_traffic: host.server_traffic,
            disk_activity,
            storage,
            plugins: PluginHealthSummary {
                loaded: u32::try_from(plugins.len()).unwrap_or(u32::MAX),
                circuit_open: u32::try_from(plugins.iter().filter(|p| p.circuit_open).count())
                    .unwrap_or(u32::MAX),
                instance_restarts: plugins
                    .iter()
                    .fold(0u32, |acc, p| acc.saturating_add(p.instance_restarts)),
                load_failures,
                traps,
            },
            logs: LogSummary {
                warnings,
                errors,
                last_error: self.deps.logs.last_error(),
            },
            active_scans,
            pressure,
        };
        let sample = StatusSample {
            at: now,
            cpu_percent: status.cpu.usage_percent,
            memory_used_bytes: status.memory.used_bytes,
            process_cpu_percent: status.process.cpu_percent,
            process_rss_bytes: status.process.rss_bytes,
            server_cpu_percent_of_host: status.process.cpu_percent_of_host
                + status.process.children_cpu_percent.unwrap_or(0.0)
                    / status.cpu.logical_cores.max(1) as f32,
            rx_bytes_per_sec: status.network_total.rx_bytes_per_sec,
            tx_bytes_per_sec: status.network_total.tx_bytes_per_sec,
            server_rx_bytes_per_sec: status.server_traffic.clients.rx_bytes_per_sec
                + status.server_traffic.plugins.rx_bytes_per_sec,
            server_tx_bytes_per_sec: status.server_traffic.clients.tx_bytes_per_sec
                + status.server_traffic.plugins.tx_bytes_per_sec,
            disk_read_bytes_per_sec: status
                .disk_activity
                .devices
                .iter()
                .map(|d| d.read_bytes_per_sec)
                .sum(),
            disk_write_bytes_per_sec: status
                .disk_activity
                .devices
                .iter()
                .map(|d| d.write_bytes_per_sec)
                .sum(),
            server_disk_read_bytes_per_sec: status
                .disk_activity
                .server
                .map_or(0.0, |io| io.read_bytes_per_sec),
            server_disk_write_bytes_per_sec: status
                .disk_activity
                .server
                .map_or(0.0, |io| io.write_bytes_per_sec),
            load_one: status.cpu.load_average.map(|l| l.one),
        };
        {
            let mut history = Self::lock(&self.history);
            while history.len() >= HISTORY_LEN {
                history.pop_front();
            }
            history.push_back(sample);
        }
        self.deps.metrics.set_host_gauges(HostGauges {
            host_cpu_percent: f64::from(status.cpu.usage_percent),
            host_memory_used_bytes: status.memory.used_bytes,
            host_memory_total_bytes: status.memory.total_bytes,
            process_cpu_percent: f64::from(status.process.cpu_percent),
            process_rss_bytes: status.process.rss_bytes,
            log_warnings_total: warnings,
            log_errors_total: errors,
            active_scans: u64::from(active_scans),
            pressure: [
                ("overall", status.pressure.overall),
                ("cpu", status.pressure.cpu),
                ("memory", status.pressure.memory),
                ("disk", status.pressure.disk),
                ("network", status.pressure.network),
            ],
        });
        self.tx.send_replace(Arc::new(status));
    }

    /// Feed one sample to the pressure monitor and return its judgement.
    fn judge_pressure(
        &self,
        host: &HostSample,
        disks: &DiskActivity,
    ) -> noflex_plugin_host::pressure::Pressure {
        use std::sync::atomic::Ordering;
        let playing = match (self.deps.playing)() {
            Some(n) => {
                self.last_playing.store(n, Ordering::Relaxed);
                n
            }
            None => self.last_playing.load(Ordering::Relaxed),
        };
        let readings = Readings {
            // The first sample has no interval to measure CPU over.
            cpu_others_percent: (host.cpu.usage_percent > 0.0).then(|| {
                (host.cpu.usage_percent
                    - host.process.cpu_percent_of_host
                    - host.pressure.background_cpu_percent.unwrap_or(0.0))
                .max(0.0)
            }),
            mem_available_bytes: host.pressure.mem_available_bytes,
            mem_limit_bytes: host.pressure.mem_limit_bytes,
            mem_psi: host.pressure.mem_psi,
            disk_busy_percent: disks
                .devices
                .iter()
                .map(|d| d.busy_percent)
                .reduce(f32::max),
            io_psi: host.pressure.io_psi,
            disk_background_share: background_share(
                host.pressure.background_io_bytes_per_sec,
                disks
                    .devices
                    .iter()
                    .map(|d| d.read_bytes_per_sec + d.write_bytes_per_sec)
                    .sum(),
            ),
            tcp_segments: host.pressure.tcp_segments,
            playing,
        };
        Self::lock(&self.deps.pressure).observe(readings, tokio::time::Instant::now());
        self.pressure.current()
    }

    async fn refresh_slow(&self) {
        let database = self.database_status().await;
        let (storage, devices) = self.storage_locations().await;
        let mut slow = Self::lock(&self.slow);
        slow.database = database;
        slow.storage = storage;
        slow.devices = devices;
    }

    async fn database_status(&self) -> DatabaseStatus {
        let mut status = match self.deps.storage.health().await {
            Ok(h) => DatabaseStatus {
                backend: h.backend,
                engine_version: h.version,
                schema_version: h.schema_version,
                healthy: h.healthy,
                notes: h.notes,
                ..DatabaseStatus::default()
            },
            Err(e) => DatabaseStatus {
                error: Some(e.to_string()),
                ..DatabaseStatus::default()
            },
        };
        if let Some(path) = &self.deps.db_path {
            status.path = Some(path.display().to_string());
            status.size_bytes = tokio::fs::metadata(path).await.ok().map(|m| m.len());
            // Turso's MVCC log: commits not yet checkpointed into the file.
            let mut wal = path.as_os_str().to_owned();
            wal.push("-log");
            status.wal_size_bytes = tokio::fs::metadata(PathBuf::from(wal))
                .await
                .ok()
                .map(|m| m.len());
        }
        status
    }

    /// Each folder's filesystem figures and latest size, and the block
    /// devices holding them.
    async fn storage_locations(&self) -> (Vec<StorageLocation>, Vec<(String, Vec<String>)>) {
        let cfg = &self.deps.config;
        let mut targets: Vec<(StorageLocationKind, PathBuf, Option<&Library>)> = vec![
            (StorageLocationKind::Data, cfg.data_dir.clone(), None),
            (StorageLocationKind::Cache, cfg.cache_dir.clone(), None),
            (
                StorageLocationKind::TranscodeCache,
                cache_dir(cfg, &cfg.cache.transcode_dir, "transcode"),
                None,
            ),
            (
                StorageLocationKind::ImageCache,
                cache_dir(cfg, &cfg.cache.image_dir, "image"),
                None,
            ),
            (
                StorageLocationKind::EmbedCache,
                cache_dir(cfg, &cfg.cache.embed_dir, "embed"),
                None,
            ),
            (
                StorageLocationKind::Recordings,
                cfg.data_dir.join("recordings"),
                None,
            ),
        ];
        let libraries = self.deps.storage.list_libraries().await.unwrap_or_default();
        for library in &libraries {
            for root in &library.paths {
                targets.push((
                    StorageLocationKind::LibraryRoot,
                    PathBuf::from(root),
                    Some(library),
                ));
            }
        }
        let (mounts, mount_devices) = tokio::task::spawn_blocking(|| {
            let mounts = sampler::read_mounts();
            let devices: HashMap<PathBuf, String> = mounts
                .iter()
                .filter_map(|m| Some((m.mount_point.clone(), m.device()?)))
                .collect();
            (mounts, devices)
        })
        .await
        .unwrap_or_default();

        let mut devices: Vec<(String, Vec<String>)> = Vec::new();
        let mut out = Vec::with_capacity(targets.len());
        for (kind, path, library) in targets {
            let display = path.display().to_string();
            let mut loc = StorageLocation {
                kind,
                path: display.clone(),
                library_id: library.map(|l| ID(l.id.to_string())),
                library_name: library.map(|l| l.name.clone()),
                exists: false,
                mount_point: None,
                file_system: None,
                total_bytes: None,
                available_bytes: None,
                used_bytes: None,
                content_bytes: None,
                content_files: None,
                content_complete: false,
                content_measured_at: None,
                error: None,
            };
            match self.probe_fs(&path).await {
                Ok(usage) => {
                    loc.exists = true;
                    if let Some(usage) = usage {
                        loc.total_bytes = Some(usage.total);
                        loc.available_bytes = Some(usage.available);
                        loc.used_bytes = Some(usage.used);
                    }
                    let canonical = tokio::fs::canonicalize(&path)
                        .await
                        .map_or_else(|_| path.clone(), |p| sampler::plain_path(&p));
                    if let Some(m) = sampler::mount_for(&mounts, &canonical) {
                        let mount_point = m.mount_point.display().to_string();
                        if let Some(name) = mount_devices.get(&m.mount_point) {
                            match devices.iter_mut().find(|(n, _)| n == name) {
                                Some((_, points)) if !points.contains(&mount_point) => {
                                    points.push(mount_point.clone());
                                }
                                Some(_) => {}
                                None => devices.push((name.clone(), vec![mount_point.clone()])),
                            }
                        }
                        loc.mount_point = Some(mount_point);
                        loc.file_system = Some(m.fs_type.clone());
                    }
                }
                Err(e) => loc.error = Some(e),
            }
            if loc.exists
                && let Some(measured) = Self::lock(&self.contents).get(&display)
            {
                set_content(&mut loc, measured);
            }
            out.push(loc);
        }
        (out, devices)
    }

    /// Walk every folder whose size is due, one at a time, publishing
    /// each as it lands. Folders whose filesystem didn't answer the last
    /// probe are skipped, so a dead mount costs no walk.
    async fn refresh_contents(&self) {
        let due: Vec<String> = {
            let slow = Self::lock(&self.slow);
            let contents = Self::lock(&self.contents);
            let mut seen = HashSet::new();
            slow.storage
                .iter()
                .filter(|loc| loc.exists && loc.error.is_none())
                .filter(|loc| seen.insert(loc.path.clone()))
                .filter_map(|loc| {
                    let max_age = if loc.kind == StorageLocationKind::LibraryRoot {
                        LIBRARY_CONTENT_MAX_AGE
                    } else {
                        CONTENT_MAX_AGE
                    };
                    let fresh = contents
                        .get(&loc.path)
                        // A tick's jitter shouldn't skip a round.
                        .is_some_and(|m| m.taken.elapsed() + CONTENT_TICK / 2 < max_age);
                    (!fresh).then(|| loc.path.clone())
                })
                .collect()
        };
        for path in due {
            let Some(size) = self.walk(PathBuf::from(&path)).await else {
                continue;
            };
            let measured = Measured {
                size,
                at: OffsetDateTime::now_utc(),
                taken: Instant::now(),
            };
            Self::lock(&self.contents).insert(path.clone(), measured);
            let mut slow = Self::lock(&self.slow);
            for loc in slow.storage.iter_mut().filter(|l| l.path == path) {
                set_content(loc, &measured);
            }
        }
        // Forget folders no longer listed: a removed library root.
        let listed: HashSet<String> = Self::lock(&self.slow)
            .storage
            .iter()
            .map(|l| l.path.clone())
            .collect();
        Self::lock(&self.contents).retain(|path, _| listed.contains(path));
    }

    /// Size one folder on the blocking pool. `None` when a previous walk
    /// of it is still running or this one outlives `DIR_WALK_TIMEOUT`.
    async fn walk(&self, path: PathBuf) -> Option<DirSize> {
        if !Self::lock(&self.walks_in_flight).insert(path.clone()) {
            return None;
        }
        let in_flight = self.walks_in_flight.clone();
        let task = tokio::task::spawn_blocking(move || {
            let size = sampler::dir_size(&path, DIR_WALK_MAX_ENTRIES);
            Self::lock(&in_flight).remove(&path);
            size
        });
        match tokio::time::timeout(DIR_WALK_TIMEOUT, task).await {
            Ok(Ok(size)) => Some(size),
            Ok(Err(_)) | Err(_) => None,
        }
    }

    /// The filesystem's capacity, `Ok(None)` when the folder exists but
    /// the OS can't say (a share Windows lists no volume for).
    async fn probe_fs(&self, path: &Path) -> Result<Option<sampler::FsUsage>, String> {
        if !Self::lock(&self.fs_in_flight).insert(path.to_path_buf()) {
            return Err("previous filesystem probe has not returned (unresponsive mount?)".into());
        }
        let in_flight = self.fs_in_flight.clone();
        let owned = path.to_path_buf();
        let task = tokio::task::spawn_blocking(move || {
            let result = sampler::fs_usage(&owned);
            Self::lock(&in_flight).remove(&owned);
            result
        });
        match tokio::time::timeout(FS_PROBE_TIMEOUT, task).await {
            Ok(Ok(Ok(usage))) => Ok(Some(usage)),
            Ok(Ok(Err(e))) if e.kind() == std::io::ErrorKind::Unsupported => Ok(None),
            Ok(Ok(Err(e))) => Err(e.to_string()),
            Ok(Err(e)) => Err(format!("filesystem probe failed: {e}")),
            Err(_) => Err(format!(
                "filesystem did not respond within {FS_PROBE_TIMEOUT:?}"
            )),
        }
    }

    async fn probe_transcoder(&self) -> TranscoderInfo {
        let cfg = &self.deps.config;
        let det = &self.deps.hw_detect;
        let ffprobe_cmd = noflex_core::bundle::ffmpeg_tool("ffprobe", "FFPROBE_BIN");
        let (ffmpeg, ffprobe) = tokio::join!(
            ffmpeg::probe_binary(&self.deps.ffmpeg_path, "FFMPEG_BIN"),
            ffmpeg::probe_binary(&ffprobe_cmd, "FFPROBE_BIN"),
        );
        let decoder_names: HashSet<String> = match &ffmpeg.path {
            Some(path) => ffmpeg::decoder_names(Path::new(path))
                .await
                .into_iter()
                .collect(),
            None => HashSet::new(),
        };
        let encoder_names: HashSet<&str> = det.encoders.iter().map(String::as_str).collect();
        let resolved = self.deps.resolved_backend;

        let mut encoders: Vec<CodecSupport> = hwaccel::ALL_VIDEO_ENCODERS
            .iter()
            .map(|e| CodecSupport {
                name: e.video_flag().to_owned(),
                media: CodecMediaKind::Video,
                backend: hwaccel::backend_name(e.backend()).to_owned(),
                available: encoder_names.contains(e.video_flag()),
            })
            .collect();
        encoders.extend(hwaccel::AUDIO_ENCODERS.iter().map(|name| CodecSupport {
            name: (*name).to_owned(),
            media: CodecMediaKind::Audio,
            backend: "software".to_owned(),
            available: encoder_names.contains(name),
        }));
        let decoders = hwaccel::DECODERS
            .iter()
            .map(|(name, backend, video)| CodecSupport {
                name: (*name).to_owned(),
                media: if *video {
                    CodecMediaKind::Video
                } else {
                    CodecMediaKind::Audio
                },
                backend: (*backend).to_owned(),
                available: decoder_names.contains(*name),
            })
            .collect();
        let ladder = cfg
            .transcoder
            .ladder
            .iter()
            .map(|rung| {
                let encoder = hwaccel::pick_encoder(resolved, rung.video_codec).video_flag();
                LadderRung {
                    max_pixels: rung.max_pixels,
                    video_codec: rung.video_codec,
                    video_profile: rung.video_profile,
                    audio_codec: rung.audio_codec,
                    container: rung.container.clone(),
                    bitrate_kbps: rung.bitrate_kbps,
                    encoder: encoder.to_owned(),
                    encoder_available: encoder_names.contains(encoder),
                }
            })
            .collect();
        let configured = hwaccel::configured_backend(cfg.transcoder.hwaccel);
        TranscoderInfo {
            ffmpeg,
            ffprobe,
            configured_hwaccel: hwaccel_name(cfg.transcoder.hwaccel).to_owned(),
            fallback: match cfg.transcoder.fallback {
                TranscodeFallback::Auto => "auto",
                TranscodeFallback::Software => "software",
            }
            .to_owned(),
            resolved_backend: hwaccel::backend_name(resolved).to_owned(),
            hardware_accelerated: resolved != HwBackend::Software,
            fell_back: configured.is_some_and(|c| c != resolved),
            hwaccels: det.hwaccels.clone(),
            vaapi_device: det.vaapi_device.as_ref().map(|p| p.display().to_string()),
            gpu_tonemap: det.gpu_tonemap,
            encoders,
            decoders,
            ladder,
            transcode_dir: cache_dir(cfg, &cfg.cache.transcode_dir, "transcode")
                .display()
                .to_string(),
        }
    }
}

#[async_trait::async_trait]
impl AdminStatusService for SystemStatusService {
    fn system_status(&self) -> Arc<SystemStatus> {
        self.tx.borrow().clone()
    }

    fn status_history(&self) -> Vec<StatusSample> {
        Self::lock(&self.history).iter().copied().collect()
    }

    fn watch_system_status(&self) -> watch::Receiver<Arc<SystemStatus>> {
        self.tx.subscribe()
    }

    async fn transcoder_info(&self) -> Arc<TranscoderInfo> {
        self.transcoder
            .get_or_init(|| async { Arc::new(self.probe_transcoder().await) })
            .await
            .clone()
    }

    async fn library_activity(&self, library: &Library) -> LibraryActivity {
        let (active_scan, last_scan, watcher) = self.deps.recorder.library(library.id);
        let (recent_failures, failure_count) = self
            .deps
            .logs
            .scan_failures_under(&library.paths, FAILURES_PER_LIBRARY);
        let mut roots = Vec::with_capacity(library.paths.len());
        for root in &library.paths {
            roots.push(root_status(root).await);
        }
        LibraryActivity {
            active_scan,
            last_scan,
            watcher,
            roots,
            recent_failures,
            failure_count,
        }
    }

    fn active_scan(&self, library: LibraryId) -> Option<IndexScanRun> {
        self.deps.recorder.library(library).0
    }

    async fn search_index_status(&self) -> Result<SearchIndexStatus, AdminStatusError> {
        let plugins = embedder_plugin_ids(&self.deps.plugins);
        let Some(claim) = self.deps.plugins.embedder_claim() else {
            return Ok(SearchIndexStatus {
                embedder_plugins: plugins,
                ..SearchIndexStatus::default()
            });
        };
        let mut pending = 0u32;
        let mut cursor = None;
        let lower_bound = loop {
            let page = self
                .deps
                .storage
                .works_missing_embedding(&claim.namespace, 500, cursor)
                .await?;
            pending = pending.saturating_add(u32::try_from(page.items.len()).unwrap_or(u32::MAX));
            match page.next_cursor {
                Some(next) if pending < EMBED_BACKLOG_CAP => cursor = Some(next),
                Some(_) => break true,
                None => break false,
            }
        };
        Ok(SearchIndexStatus {
            embedder_plugins: plugins,
            remote_host: self
                .deps
                .plugins
                .remote_embedder()
                .and_then(|remote| remote.host()),
            inference_device: self
                .deps
                .plugins
                .inference()
                .workload(noflex_plugin_host::SEARCH_WORKLOAD.id)
                .and_then(|search| search.in_use)
                .map(|in_use| in_use.to_string()),
            namespace: Some(claim.namespace),
            model_id: Some(claim.model_id),
            dimensions: Some(claim.dimensions),
            pending_works: pending,
            pending_is_lower_bound: lower_bound,
        })
    }

    fn recent_logs(&self, filter: &LogFilter, before: Option<u64>, first: usize) -> LogPage {
        self.deps.logs.query(filter, before, first)
    }

    fn plugin_events(&self, before: Option<u64>, first: usize) -> PluginEventPage {
        self.deps.recorder.plugin_events(before, first)
    }

    fn watch_logs(&self) -> tokio::sync::watch::Receiver<u64> {
        self.deps.logs.watch()
    }

    fn watch_plugin_events(&self) -> tokio::sync::watch::Receiver<u64> {
        self.deps.recorder.watch_plugin_events()
    }
}

async fn fast_loop(
    service: Weak<SystemStatusService>,
    mut sampler: HostSampler,
    traffic: Arc<TrafficCounter>,
) {
    let mut tick = tokio::time::interval(FAST_TICK);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    tick.tick().await;
    loop {
        tick.tick().await;
        let (back, sample) = blocking_sample(sampler, &traffic).await;
        let Some(service) = service.upgrade() else {
            return;
        };
        service.publish(sample);
        sampler = back.unwrap_or_default();
    }
}

async fn slow_loop(service: Weak<SystemStatusService>) {
    let mut tick = tokio::time::interval(SLOW_TICK);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    tick.tick().await;
    loop {
        tick.tick().await;
        let Some(service) = service.upgrade() else {
            return;
        };
        service.refresh_slow().await;
    }
}

/// Starts at once, so sizes show soon after startup without delaying it.
async fn content_loop(service: Weak<SystemStatusService>) {
    let mut tick = tokio::time::interval(CONTENT_TICK);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        let Some(service) = service.upgrade() else {
            return;
        };
        service.refresh_contents().await;
    }
}

/// The share of NoFlex's disks' traffic its background tools moved, from
/// `background` bytes a second of `total`. Unknown with nothing moving.
fn background_share(background: Option<f64>, total: f64) -> Option<f32> {
    let background = background?;
    (total > 0.0).then(|| (background / total).min(1.0) as f32)
}

fn set_content(loc: &mut StorageLocation, measured: &Measured) {
    loc.content_bytes = Some(measured.size.bytes);
    loc.content_files = Some(measured.size.files);
    loc.content_complete = measured.size.complete;
    loc.content_measured_at = Some(measured.at);
}

/// Run one sample on the blocking pool, handing the sampler back. A
/// panicked sample loses the sampler (rates restart from zero) but
/// never the loop.
async fn blocking_sample(
    mut sampler: HostSampler,
    clients: &TrafficCounter,
) -> (Option<HostSampler>, HostSample) {
    let traffic = TrafficTotals {
        clients: clients.totals(),
        plugins: noflex_plugin_host::egress_totals(),
    };
    match tokio::task::spawn_blocking(move || {
        let sample = sampler.sample(traffic);
        (sampler, sample)
    })
    .await
    {
        Ok((sampler, sample)) => (Some(sampler), sample),
        Err(_) => (None, HostSample::default()),
    }
}

async fn root_status(root: &str) -> LibraryRootStatus {
    let mut status = LibraryRootStatus {
        path: root.to_owned(),
        ..LibraryRootStatus::default()
    };
    let probe = async {
        match tokio::fs::metadata(root).await {
            Ok(meta) => {
                status.exists = true;
                status.is_dir = meta.is_dir();
                match tokio::fs::read_dir(root).await {
                    Ok(_) => status.readable = true,
                    Err(e) => status.error = Some(e.to_string()),
                }
            }
            Err(e) => status.error = Some(e.to_string()),
        }
    };
    if tokio::time::timeout(FS_PROBE_TIMEOUT, probe).await.is_err() {
        return LibraryRootStatus {
            path: root.to_owned(),
            error: Some(format!(
                "filesystem did not respond within {FS_PROBE_TIMEOUT:?}"
            )),
            ..LibraryRootStatus::default()
        };
    }
    status
}

/// A cache directory: the configured path, or `<cache_dir>/<name>`
/// when unset — the same rule `main` uses when creating them.
pub fn cache_dir(cfg: &Config, configured: &str, name: &str) -> PathBuf {
    if configured.is_empty() {
        cfg.cache_dir.join(name)
    } else {
        PathBuf::from(configured)
    }
}

fn hwaccel_name(h: HwAccel) -> &'static str {
    match h {
        HwAccel::None => "none",
        HwAccel::Auto => "auto",
        HwAccel::Vaapi => "vaapi",
        HwAccel::VideoToolbox => "videotoolbox",
        HwAccel::Mf => "mf",
        HwAccel::Nvenc => "nvenc",
        HwAccel::Qsv => "qsv",
        HwAccel::Amf => "amf",
    }
}

fn empty_status(started_at: OffsetDateTime) -> SystemStatus {
    SystemStatus {
        sampled_at: started_at,
        server: ServerRuntime {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            started_at,
            uptime_seconds: 0,
            bind: String::new(),
            public_url: None,
            data_dir: String::new(),
            cache_dir: String::new(),
            config: Vec::new(),
            database: DatabaseStatus::default(),
        },
        host: Default::default(),
        cpu: Default::default(),
        memory: Default::default(),
        process: Default::default(),
        network: Vec::new(),
        network_total: Default::default(),
        server_traffic: Default::default(),
        disk_activity: Default::default(),
        storage: Vec::new(),
        plugins: Default::default(),
        logs: Default::default(),
        active_scans: 0,
        pressure: Default::default(),
    }
}
