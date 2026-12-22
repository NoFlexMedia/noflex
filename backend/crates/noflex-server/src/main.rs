// SPDX-License-Identifier: AGPL-3.0-only
//
// NoFlex server binary wires up:
//   - tracing
//   - default Turso storage backend
//   - the canonical GraphQL endpoint (`/graphql`)
//
// Feature work lands incrementally on top of this scaffold.

// The merged GraphQL Query root's resolver future is laid out past
// rustc's default query depth in release builds of this crate.
#![recursion_limit = "512"]

use std::{future::Future, sync::Arc, time::Duration};

use anyhow::Context;
use async_graphql::http::GraphiQLSource;
use async_graphql_axum::{GraphQLRequest, GraphQLResponse};
use axum::{
    Router,
    extract::State,
    middleware,
    response::{Html, IntoResponse},
    routing::{get, post},
};
use noflex_auth::{JwtConfig, auth_middleware};
use noflex_graphql::{
    Erasure, ExportEventBroadcaster, MetadataSearch, NoflexSchema, SchemaContext, build_schema,
};
use noflex_plugin_host::{
    EngineConfig, LifecycleBus, PluginRegistry, SearchPath, build_engine, spawn_epoch_ticker,
    watcher as plugin_watcher,
};
use noflex_scanner::{FilesystemScanner, ScanRegistry};
use noflex_server::{
    config::{Config, PluginConfig},
    download::DownloadWorker,
    download_serve::serve_download_job,
    file_serve::RootCapability,
    storage_locations::{ServerStorageLocations, relocate_data},
    stream,
};
use noflex_storage::Storage;
use noflex_storage_turso::TursoStore;
use tracing::info;
use tracing_subscriber::{EnvFilter, fmt};

#[derive(Clone)]
struct AppState {
    storage: Arc<dyn Storage>,
    schema: NoflexSchema,
    jwt: Arc<JwtConfig>,
    plugin_registry: Arc<PluginRegistry>,
    metrics: Arc<noflex_server::metrics::Metrics>,
    download_root: RootCapability,
    /// Per-user plugin link flow; the callback route calls its
    /// concrete `complete_link`.
    plugin_links: Arc<noflex_server::plugin_links::ServerPluginLinks>,
    external_auth: Arc<noflex_server::external_auth::ServerExternalAuth>,
}

/// Worker threads' stack. Executing a GraphQL request polls the merged schema
/// root's future, which grows with every resolver and sits close to tokio's
/// 2 MiB default in debug builds. Untouched pages cost nothing.
const WORKER_STACK_BYTES: usize = 8 * 1024 * 1024;

/// How long a blocking task can hold up exit once asked to stop.
const SHUTDOWN_GRACE: std::time::Duration = std::time::Duration::from_secs(5);

/// How long a server asked to erase itself keeps serving, so the answer to
/// `deleteAccount` reaches whoever asked.
const RESTART_GRACE: Duration = Duration::from_secs(1);

/// Why [`run`] returned.
enum Exit {
    Stopped,
    /// An erasure was recorded, which the next start carries out.
    Restart,
    /// An administrator asked, to apply changed settings: the config files
    /// are read again. Logging isn't set up again, so `log.*` takes a real
    /// restart.
    Reload,
}

mod plugin_routes;
#[cfg(windows)]
mod service;

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("reset-password") {
        return noflex_server::cli::reset_password(&args[1..]);
    }
    #[cfg(windows)]
    {
        if !args.is_empty() {
            return service::command(&args);
        }
    }
    serve()
}

/// Runs the server until it's asked to stop, starting it again in process
/// after an erasure or when an administrator asks.
fn serve() -> anyhow::Result<()> {
    let mut cfg = Config::load().context("load config")?;
    let log_buffer = init_tracing(&cfg.log);
    // A panic's report goes to stderr, which a service or `log.file` loses.
    let report = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        tracing::error!(%panic, "panicked");
        report(panic);
    }));
    let mut relocation_error = relocate_data(&mut cfg);
    loop {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .thread_stack_size(WORKER_STACK_BYTES)
            .build()
            .context("start runtime")?;
        let reload = Arc::new(tokio::sync::Notify::new());
        let result = runtime.block_on(run(
            &cfg,
            log_buffer.clone(),
            reload,
            relocation_error.take(),
        ));
        // Drops every task, and with them the ffmpeg each one is watching, and
        // every hold on the database before it's opened again.
        runtime.shutdown_timeout(SHUTDOWN_GRACE);
        match result? {
            Exit::Stopped => return Ok(()),
            Exit::Restart => info!("restarting to erase the server"),
            Exit::Reload => {
                info!("restarting to apply changed settings");
                match Config::load() {
                    Ok(next) => cfg = next,
                    Err(error) => {
                        tracing::error!(%error, "config unreadable; keeping the last one")
                    }
                }
                relocation_error = relocate_data(&mut cfg);
            }
        }
    }
}

/// Resolves when the process is asked to stop. Without a handler those signals
/// end it on the spot, leaving its ffmpeg children running.
async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut terminate) => {
                tokio::select! {
                    _ = terminate.recv() => {}
                    _ = tokio::signal::ctrl_c() => {}
                }
            }
            Err(error) => {
                tracing::warn!(%error, "can't listen for SIGTERM");
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    }
    #[cfg(windows)]
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        () = service::stopped() => {}
    }
    #[cfg(not(any(unix, windows)))]
    let _ = tokio::signal::ctrl_c().await;
}

async fn run(
    cfg: &Config,
    log_buffer: Arc<noflex_server::system_status::LogBuffer>,
    reload: Arc<tokio::sync::Notify>,
    relocation_error: Option<String>,
) -> anyhow::Result<Exit> {
    std::fs::create_dir_all(&cfg.data_dir)
        .with_context(|| format!("create data dir {}", cfg.data_dir.display()))?;
    let db_path = cfg.data_dir.join("noflex.db");

    // Before anything opens the database, which an encryption change replaces.
    noflex_server::database_encryption::apply_request(&cfg.data_dir, &db_path).await;
    let encryption_key =
        noflex_server::database_key::database_key(&cfg.data_dir, &db_path, cfg.database_encryption)
            .context("open the database key")?
            .map(|key| *key.as_bytes());
    let database_encryption = Arc::new(
        noflex_server::database_encryption::ServerDatabaseEncryption::new(
            cfg.data_dir.clone(),
            encryption_key.is_some(),
            reload.clone(),
        ),
    );
    let store = TursoStore::open_with_options(
        &db_path,
        noflex_storage_turso::TursoOptions {
            encryption_key,
            ..noflex_storage_turso::TursoOptions::default()
        },
    )
    .await
    .context("open turso store")?;
    store.migrate().await.context("run migrations")?;
    let storage: Arc<dyn Storage> = Arc::new(store);
    // Ahead of everything that reads what it erases, the signing key included.
    let erased = match storage.pending_server_reset().await? {
        Some(_) => finish_reset(cfg, storage.as_ref()).await?,
        None => None,
    };

    // Separate by purpose, so a deployer can put the transcode cache on a fast
    // scratch disk without putting the image cache next to it.
    for path in [cfg.transcode_dir(), cfg.image_dir(), cfg.embed_dir()] {
        if let Err(e) = std::fs::create_dir_all(&path) {
            tracing::warn!(error = %e, path = %path.display(), "cache dir create failed");
        }
    }
    let jwt: Arc<JwtConfig> =
        Arc::new(JwtConfig::for_server(&cfg.data_dir).context("load or create JWT signing key")?);
    let photo_keys = Arc::new(
        noflex_server::photos::PhotoKeys::open(&cfg.data_dir, storage.clone())
            .await
            .context("open the Photos key")?,
    );

    // Bring up the plugin runtime. Loads any `.wasm` plugins from the
    // tiered search path; missing directories are tolerated. The epoch
    // ticker enforces per-call deadlines during dispatch.
    // Judged from the status sampler's readings once it starts; until then
    // the host reads as normal.
    let pressure_monitor = noflex_plugin_host::PressureMonitor::new(cfg.pressure.settings());
    let pressure = pressure_monitor.handle();
    let background_priority = Arc::new(noflex_graphql::BackgroundPriorityControl::new(
        pressure.clone(),
    ));
    if let Err(error) = background_priority.restore(storage.as_ref()).await {
        tracing::warn!(%error, "can't read the background priority; using the configuration's");
    }
    let plugin_engine_cfg = EngineConfig {
        pressure: pressure.clone(),
        inference: Arc::new(noflex_plugin_host::Inference::new(
            noflex_plugin_host::InferenceConfig {
                threads: cfg.search.threads,
                library: cfg.search.onnxruntime_library.clone(),
                packs_dir: cfg.inference.packs_dir.clone(),
                download_dir: Some(cfg.accelerators_dir()),
                cache_dir: Some(cfg.cache_dir.join("inference")),
            },
        )),
        ..EngineConfig::default()
    };
    let engine =
        build_engine(&plugin_engine_cfg).map_err(|e| anyhow::anyhow!("build wasm engine: {e}"))?;
    let _epoch_handle =
        spawn_epoch_ticker(engine.clone(), plugin_engine_cfg.epoch_ticker_period_ms);
    let lifecycle_bus = LifecycleBus::default();
    let event_bus = noflex_core::DomainEventBus::default();
    // Subscribes before the plugin watcher and library watchers start,
    // so boot-time lifecycle and scan events reach the admin view.
    let metrics = noflex_server::metrics::Metrics::new();
    let status_recorder = noflex_server::system_status::Recorder::spawn(
        &lifecycle_bus,
        &event_bus,
        storage.clone(),
        log_buffer.clone(),
        metrics.clone(),
    );
    // Pinned models, found in the assets or downloaded when first needed.
    let models = Arc::new(
        noflex_server::models::ModelStore::new(
            cfg.plugin.assets_dir.clone(),
            cfg.pinned_models_dir(),
            noflex_server::models::ModelSettings {
                download: cfg.models.download,
                mirror: cfg.models.mirror.clone(),
            },
        )
        .context("build the model downloader")?
        .with_storage(
            storage.clone(),
            storage
                .enabled_models()
                .await
                .context("read the models administrators enabled")?,
        ),
    );
    let ffmpeg_path = noflex_core::bundle::ffmpeg_tool("ffmpeg", "FFMPEG_BIN");
    let photo_ingest = Arc::new(
        noflex_server::photos::Ingest::new(storage.clone(), photo_keys, cfg.photos_dir())
            .with_grace_days(cfg.photos.original_grace_days)
            .with_tools(
                ffmpeg_path.clone(),
                noflex_core::bundle::ffmpeg_tool("ffprobe", "FFPROBE_BIN"),
            ),
    );
    // What administrators granted plugins, shared by everything that checks it.
    let plugin_grants = Arc::new(
        noflex_plugin_host::PluginGrants::load(storage.clone())
            .await
            .context("read plugin grants")?,
    );
    let plugin_media = Arc::new(
        noflex_server::plugin_media::ServerPluginMedia::new(
            storage.clone(),
            plugin_grants.clone(),
            ffmpeg_path.clone(),
            pressure.clone(),
        )
        .with_photo_previews(photo_ingest.clone()),
    );
    let background_tasks =
        Arc::new(noflex_plugin_host::BackgroundTasks::default().with_events(event_bus.clone()));
    let admin_disabled_plugins = storage.disabled_plugins().await.unwrap_or_else(|error| {
        tracing::warn!(%error, "reading disabled plugins failed");
        Vec::new()
    });
    // Shared by GraphQL's queues and plugins' `host-music`, so a queue saved
    // through a music app's protocol tells GraphQL's subscribers.
    let play_queue_hub = Arc::new(noflex_graphql::PlayQueueHub::default());
    // One count of wrong credentials for sign-in and API mounts alike.
    let login_throttle = Arc::new(noflex_auth::LoginThrottle::default());
    let music_api = Arc::new(noflex_graphql::MusicApi::new(
        storage.clone(),
        Some(event_bus.clone()),
        play_queue_hub.clone(),
    ));
    let plugin_registry = Arc::new(
        PluginRegistry::new_with_config(engine.clone(), plugin_engine_cfg.clone())
            .map_err(|e| anyhow::anyhow!("init plugin registry: {e}"))?
            // Storage for `host-library` lookups and background-task state.
            .with_storage(storage.clone())
            .with_grants(plugin_grants)
            .with_media_service(plugin_media.clone())
            .with_music_service(music_api.clone())
            .with_analysis(storage.clone(), plugin_media)
            // Administrators' own models, served to plugins under `models/`.
            .with_models_dir(Some(cfg.models_dir()))
            // Model weights for `host-assets` and `host-inference`.
            .with_assets(Some(Arc::new(noflex_server::models::PluginAssets(
                models.clone(),
            ))))
            .with_durable_events(
                cfg.plugin.durable_event_retry.clone(),
                background_tasks
                    .register(noflex_plugin_host::BackgroundTaskKind::PluginEventRetention),
            )
            .context("configure durable plugin events")?
            .with_event_bus(event_bus.clone())
            .with_lifecycle_bus(lifecycle_bus.clone())
            // `[plugin.overrides.<id>] disabled = true` keeps a plugin from loading.
            .with_disabled(
                cfg.plugin
                    .overrides
                    .iter()
                    .filter(|(_, o)| o.disabled)
                    .map(|(id, _)| id.clone()),
            )
            .with_admin_disabled(admin_disabled_plugins)
            // What admin-set settings layer over in each plugin's config.
            .with_plugin_config(cfg.plugin.per_plugin_config.clone()),
    );
    // While memory is critical, recycle idle plugins that grew and unload
    // idle models.
    let _reclaimer = cfg
        .pressure
        .reclaim
        .then(|| noflex_plugin_host::spawn_reclaimer(&plugin_registry));
    let plugin_links = Arc::new(noflex_server::plugin_links::ServerPluginLinks::new(
        plugin_registry.clone(),
        storage.clone(),
    ));
    let external_auth = Arc::new(noflex_server::external_auth::ServerExternalAuth::new(
        plugin_registry.clone(),
        storage.clone(),
        cfg.public_url.clone(),
        cfg.external_auth.auto_provision,
    ));
    // Before plugins load, so the embedder's first instance already has them:
    // where an administrator wants each kind of model to run, and which model.
    let inference = plugin_registry.inference();
    inference.register_workload(noflex_plugin_host::SEARCH_WORKLOAD, Some(cfg.search.device));
    // Photos' and music's models, each on the CPU until an administrator
    // moves it.
    for workload in noflex_server::photos::workloads::ALL.into_iter().chain([
        noflex_plugin_host::PHOTO_SEARCH_WORKLOAD,
        noflex_server::music_sonic::workloads::AUDIO,
        noflex_plugin_host::MUSIC_SEARCH_WORKLOAD,
    ]) {
        inference.register_workload(workload, None);
    }
    match storage.workload_devices().await {
        Ok(devices) => {
            for (workload, device) in devices {
                // A workload this server doesn't run (yet) keeps its choice
                // stored for when it does.
                if let Err(e) = inference.set_device(&workload, Some(device)) {
                    tracing::debug!(workload, error = %e, "inference: stored device not applied");
                }
            }
        }
        Err(e) => tracing::warn!(error = %e, "reading the inference device settings failed"),
    }
    match storage.local_embedding_model().await {
        Ok(Some(model)) => {
            if let Err(e) = plugin_registry.set_local_model(Some(model)).await {
                tracing::warn!(error = %e, "restoring the chosen embedding model failed");
            }
        }
        Ok(None) => {}
        Err(e) => tracing::warn!(error = %e, "reading the embedding model setting failed"),
    }
    let search_path = SearchPath::from_explicit(cfg.plugin.search_path.iter().cloned());
    let _plugin_watcher = plugin_watcher::start(
        plugin_registry.clone(),
        lifecycle_bus.clone(),
        search_path.clone(),
    )
    .await
    .context("start plugin watcher")?;

    // An administrator's embeddings API wins over any plugin, from the first sweep.
    match storage.embedding_endpoint().await {
        Ok(Some(endpoint)) => match noflex_plugin_host::RemoteEmbedder::new(endpoint) {
            Ok(remote) => plugin_registry.set_remote_embedder(Some(Arc::new(remote))),
            Err(e) => tracing::warn!(error = %e, "embeddings API unusable; using embedder plugins"),
        },
        Ok(None) => {}
        Err(e) => tracing::warn!(error = %e, "reading the embeddings API setting failed"),
    }

    // Host-driven embedding worker: backfills the vector index on boot, on scan
    // completion, when the embedder changes, and hourly, while the host is idle.
    let _embedding_worker = noflex_plugin_host::spawn_embedding_worker(
        plugin_registry.clone(),
        storage.clone(),
        &event_bus,
        noflex_plugin_host::embeddings::EmbeddingWorkerConfig {
            batch_size: cfg.search.batch_size,
            busy_percent: cfg.search.busy_percent,
            ..Default::default()
        },
    );
    let _search_model_keeper =
        noflex_plugin_host::spawn_search_model_keeper(plugin_registry.clone(), storage.clone());
    match plugin_registry.embedder_claim() {
        Some(claim) => info!(
            namespace = %claim.namespace,
            model = %claim.model_id,
            "embedder plugin active; embedding worker started"
        ),
        None => info!("no embedder plugin loaded; embedding worker idles until one appears"),
    }

    // One turn at reading media, for every sweep that reads files whole,
    // and none while a scan runs: on a spinning disk they'd only slow each
    // other, and the scan with them.
    let media_turns = noflex_core::turns::Turns::new();
    let scanner = Arc::new(
        FilesystemScanner::new(storage.clone())
            .with_events(event_bus.clone())
            .with_image_dir(cfg.image_dir())
            .with_turns(media_turns.clone()),
    );
    let scan_registry = Arc::new(ScanRegistry::new(scanner.clone()));
    music_api.with_scans(scan_registry.clone());
    // Auto-scan on filesystem change: one watcher per watch-enabled
    // library, kept in step with library mutations through the schema.
    let library_watchers = Arc::new(noflex_server::library_watchers::LibraryWatchers::new(
        storage.clone(),
        scanner.clone(),
        status_recorder.clone(),
    ));
    library_watchers.start_all().await;
    let _watcher_retries = library_watchers.spawn_retries();
    let _scan_scheduler = noflex_server::scan_scheduler::spawn(
        storage.clone(),
        scan_registry.clone(),
        status_recorder.clone(),
    );
    let priority_table = Arc::new(tokio::sync::RwLock::new({
        let plugins: Vec<(
            noflex_plugin_host::PluginId,
            noflex_plugin_host::PluginManifest,
        )> = plugin_registry
            .snapshot()
            .into_iter()
            .map(|p| (noflex_plugin_host::PluginId(p.id), p.manifest))
            .collect();
        let plugin_refs: Vec<(
            &noflex_plugin_host::PluginId,
            &noflex_plugin_host::PluginManifest,
        )> = plugins.iter().map(|(id, m)| (id, m)).collect();
        noflex_plugin_host::PriorityTable::build(plugin_refs, &build_host_overrides(&cfg.plugin))
    }));
    // Admin overrides from `setPluginOverride` win over manifest and
    // config priorities, and must survive restarts.
    match storage.list_plugin_overrides().await {
        Ok(rows) => {
            let mut table = priority_table.write().await;
            for row in rows {
                if let Err(error) =
                    table.set(&row.plugin_id, &row.hook, &row.work_kind, row.priority)
                {
                    tracing::warn!(plugin = %row.plugin_id, %error, "skipping stored plugin override");
                }
            }
        }
        Err(error) => tracing::warn!(%error, "loading stored plugin overrides failed"),
    }
    // Hot-loaded and removed plugins change who can be dispatched to;
    // without a rebuild a new plugin's manifest priorities never apply.
    {
        let table = priority_table.clone();
        let registry = plugin_registry.clone();
        let host_overrides = build_host_overrides(&cfg.plugin);
        let mut events = lifecycle_bus.subscribe();
        let ratings_storage = storage.clone();
        let configured_sources = cfg.metadata.rating_sources.clone();
        // Every start, as the configuration may have changed since the last.
        set_rating_sources(storage.as_ref(), &configured_sources, &plugin_registry)
            .await
            .context("set the rating sources")?;
        tokio::spawn(async move {
            use noflex_plugin_host::PluginLifecycleEvent as Event;
            use tokio::sync::broadcast::error::RecvError;
            loop {
                match events.recv().await {
                    Ok(Event::Loaded { .. } | Event::Unloaded { .. })
                    | Err(RecvError::Lagged(_)) => {
                        let plugins: Vec<_> = registry
                            .snapshot()
                            .into_iter()
                            .map(|p| (noflex_plugin_host::PluginId(p.id), p.manifest))
                            .collect();
                        table
                            .write()
                            .await
                            .rebuild(plugins.iter().map(|(id, m)| (id, m)), &host_overrides);
                        if configured_sources.is_empty()
                            && let Err(error) = set_rating_sources(
                                ratings_storage.as_ref(),
                                &configured_sources,
                                &registry,
                            )
                            .await
                        {
                            tracing::warn!(%error, "rating sources not updated");
                        }
                    }
                    Ok(_) => {}
                    Err(RecvError::Closed) => break,
                }
            }
        });
    }
    let metadata = Arc::new(MetadataSearch::new(plugin_registry.clone()));
    let export_events = Arc::new(ExportEventBroadcaster::default());
    let transcode_dir = cfg.transcode_dir();
    let transcoder = Arc::new(noflex_transcoder::FfmpegJobManager::new(
        ffmpeg_path.clone(),
        transcode_dir.clone(),
    ));
    // Probe the local ffmpeg once at startup and resolve a single
    // hardware backend. Detection never fails startup; a missing or
    // limited ffmpeg just means we transcode in software.
    let hw_detect = noflex_transcoder::hwdetect::detect(&ffmpeg_path).await;
    let resolved_hwaccel = noflex_server::hwaccel::resolve_backend(
        cfg.transcoder.hwaccel,
        cfg.transcoder.fallback,
        &hw_detect,
    );
    let configured = noflex_server::hwaccel::configured_backend(cfg.transcoder.hwaccel);
    if configured.is_some() && configured != Some(resolved_hwaccel) {
        tracing::warn!(
            hwaccel = ?cfg.transcoder.hwaccel,
            fallback = ?cfg.transcoder.fallback,
            resolved = ?resolved_hwaccel,
            "configured hardware backend unavailable at runtime; fell back"
        );
    }
    tracing::info!(
        hwaccel = ?cfg.transcoder.hwaccel,
        fallback = ?cfg.transcoder.fallback,
        detected_hwaccels = ?hw_detect.hwaccels,
        detected_encoders = ?hw_detect.encoders,
        resolved = ?resolved_hwaccel,
        gpu_tonemap = hw_detect.gpu_tonemap,
        vaapi_tonemap = ?hw_detect.vaapi_tonemap,
        "transcoder hardware acceleration resolved"
    );
    let decoder = noflex_transcoder::hwdecode::probe(
        &ffmpeg_path,
        &hw_detect.encoders,
        resolved_hwaccel,
        hw_detect.vaapi_device.as_deref(),
    )
    .await;
    tracing::info!(targets = ?decoder.targets(), "hardware decoding verified");
    let image_cache_dir = cfg.image_dir();
    std::fs::create_dir_all(&image_cache_dir).ok();
    let task = |kind| background_tasks.register(kind);
    let _analysis_worker = plugin_registry.analysis().map(|analysis| {
        analysis.clone().spawn(
            pressure.clone(),
            media_turns.clone(),
            task(noflex_plugin_host::BackgroundTaskKind::MediaAnalysis),
        )
    });
    // Every music track's loudness, measured through the analysis queue.
    let _music_loudness_worker = Arc::new(
        noflex_server::music_loudness::MusicLoudnessWorker::new(
            storage.clone(),
            plugin_registry.clone(),
        )
        .with_pressure(pressure.clone())
        .with_task(task(noflex_plugin_host::BackgroundTaskKind::MusicLoudness)),
    )
    .spawn(&event_bus);
    // Every music track heard by CLAP: music that sounds alike, searching it
    // by its sound, and its moods and styles.
    let _music_sonic_worker = Arc::new(
        noflex_server::music_sonic::MusicSonicWorker::new(
            storage.clone(),
            Arc::new(noflex_server::music_sonic::PinnedModels(models.clone())),
            Arc::new(noflex_server::music_sonic::PluginText(
                plugin_registry.clone(),
            )),
            Arc::new(noflex_server::photos::InferenceRunner::new(
                plugin_engine_cfg.inference.clone(),
                noflex_server::music_sonic::workloads::AUDIO,
            )),
            ffmpeg_path.clone(),
        )
        .with_pressure(pressure.clone())
        .with_turns(media_turns.clone())
        .with_task(task(noflex_plugin_host::BackgroundTaskKind::MusicSonic)),
    )
    .spawn(&event_bus);
    // Every music track's waveform, for players' seek bars; asked for by
    // `MediaFile.waveform` too.
    let music_waveforms = Arc::new(
        noflex_server::music_waveform::MusicWaveforms::new(storage.clone(), ffmpeg_path.clone())
            .with_pressure(pressure.clone())
            .with_turns(media_turns.clone())
            .with_task(task(noflex_plugin_host::BackgroundTaskKind::MusicWaveforms)),
    );
    let _music_waveform_worker = music_waveforms.clone().spawn(&event_bus);
    let trickplay_worker = Arc::new(
        noflex_server::trickplay::TrickplayWorker::new(
            storage.clone(),
            ffmpeg_path.clone(),
            image_cache_dir.clone(),
        )
        .with_ffprobe_path(noflex_core::bundle::ffmpeg_tool("ffprobe", "FFPROBE_BIN"))
        .with_decoder(decoder.clone())
        .with_pressure(pressure.clone())
        .with_turns(media_turns.clone())
        .with_task(task(noflex_plugin_host::BackgroundTaskKind::Trickplay)),
    );
    let _trickplay_worker = trickplay_worker.spawn(&event_bus);
    let _episode_thumb_worker = Arc::new(
        noflex_server::episode_thumbs::EpisodeThumbWorker::new(
            storage.clone(),
            ffmpeg_path.clone(),
            image_cache_dir.clone(),
        )
        .with_decoder(decoder.clone())
        .with_pressure(pressure.clone())
        .with_turns(media_turns.clone())
        .with_task(task(
            noflex_plugin_host::BackgroundTaskKind::EpisodeThumbnails,
        )),
    )
    .spawn(&event_bus);
    let _movie_art_worker = Arc::new(
        noflex_server::movie_art::MovieArtWorker::new(
            storage.clone(),
            ffmpeg_path.clone(),
            image_cache_dir.clone(),
        )
        .with_decoder(decoder.clone())
        .with_pressure(pressure.clone())
        .with_turns(media_turns.clone())
        .with_task(task(noflex_plugin_host::BackgroundTaskKind::MovieArt)),
    )
    .spawn(&event_bus);
    // Provider metadata + artwork: refresh/identify through GraphQL, and
    // a worker that auto-identifies new works after scans and backfills
    // provider art for identified ones.
    let metadata_service = Arc::new(
        noflex_plugin_host::MetadataService::new(plugin_registry.clone(), storage.clone())
            .with_priority_table(priority_table.clone())
            .with_image_dir(image_cache_dir.clone()),
    );
    let _metadata_worker = noflex_plugin_host::spawn_metadata_worker(
        metadata_service.clone(),
        &event_bus,
        task(noflex_plugin_host::BackgroundTaskKind::Metadata),
    );
    // Marker providers (TheIntroDB, ...) time intros and credits beside the
    // server's own detection.
    let segment_providers = Arc::new(
        noflex_plugin_host::segment_providers::SegmentProviders::new(
            storage.clone(),
            metadata_service.clone(),
        ),
    );
    let segment_wake = Arc::new(tokio::sync::Notify::new());
    let _segment_worker = Arc::new(
        noflex_server::segments::SegmentWorker::new(storage.clone(), ffmpeg_path.clone())
            .with_decoder(decoder.clone())
            .with_pressure(pressure.clone())
            .with_turns(media_turns.clone())
            .with_task(task(noflex_plugin_host::BackgroundTaskKind::Segments))
            .with_marker_providers({
                let providers = segment_providers.clone();
                move || providers.any()
            }),
    )
    .spawn(&event_bus, segment_wake.clone());
    let segment_fetch_wake = Arc::new(tokio::sync::Notify::new());
    let _segment_fetch_worker = Arc::new(
        noflex_server::segment_fetch::SegmentFetchWorker::new(
            storage.clone(),
            segment_providers.clone(),
        )
        .with_pressure(pressure.clone())
        .with_task(task(
            noflex_plugin_host::BackgroundTaskKind::SegmentProviders,
        ))
        .with_detector(segment_wake.clone()),
    )
    .spawn(&event_bus, segment_fetch_wake.clone());
    // Titles outside the library, and viewers' requests for them.
    let catalog = Arc::new(noflex_plugin_host::catalog::Catalog::new(
        metadata_service.clone(),
    ));
    let request_service = Arc::new(
        noflex_plugin_host::requests::RequestService::new(
            storage.clone(),
            metadata_service.clone(),
            catalog.clone(),
        )
        .with_events(event_bus.clone())
        .with_image_dir(Some(cfg.image_dir())),
    );
    let report_service = Arc::new(
        noflex_plugin_host::reports::ReportService::new(storage.clone(), request_service.clone())
            .with_events(event_bus.clone()),
    );
    let _request_worker =
        noflex_server::request_worker::RequestWorker::new(request_service.clone())
            .with_task(task(noflex_plugin_host::BackgroundTaskKind::Requests))
            .spawn(&event_bus);
    // Downloaded subtitles live in the server's cache, never beside the media.
    let subtitles = Arc::new(noflex_plugin_host::SubtitleService::new(
        plugin_registry.clone(),
        storage.clone(),
        cfg.subtitle_dir(),
    ));
    let _subtitle_sweeper =
        noflex_plugin_host::spawn_subtitle_sweeper(subtitles.clone(), cfg.subtitle_unused_for());
    // The session control plane lives behind GraphQL; it mints the
    // scoped media tokens the byte routes accept.
    // In ladder order, then anything smart transcoding wants on top.
    let mut wanted_codecs: Vec<noflex_core::VideoCodec> = Vec::new();
    let ladder_codecs = cfg.transcoder.ladder.iter().map(|rung| rung.video_codec);
    for codec in ladder_codecs.chain(cfg.transcoder.optimize.encode_video.iter().copied()) {
        if !wanted_codecs.contains(&codec) {
            wanted_codecs.push(codec);
        }
    }
    let usable_codecs = noflex_server::hwaccel::usable_codecs(
        &ffmpeg_path,
        resolved_hwaccel,
        &hw_detect,
        &wanted_codecs,
    )
    .await;
    tracing::info!(codecs = ?usable_codecs, "usable transcode codecs");
    let photo_video_encoders = noflex_server::photos::video::VideoEncoders::detect(
        &ffmpeg_path,
        resolved_hwaccel,
        &hw_detect,
    )
    .await;
    tracing::info!(encoders = ?photo_video_encoders, "photos: video copy encoders");
    let live_codecs = usable_codecs
        .iter()
        .copied()
        .filter(|codec| {
            cfg.transcoder
                .ladder
                .iter()
                .any(|rung| rung.video_codec == *codec)
        })
        .collect::<Vec<_>>();
    let audio_cache = stream::AudioCache::new(
        cfg.audio_dir(),
        cfg.audio_cache_bytes(),
        ffmpeg_path.clone(),
    );
    let playback_sessions = Arc::new(
        stream::ServerPlaybackSessions::new(
            storage.clone(),
            transcoder.clone(),
            Arc::new(cfg.transcoder.clone()),
            resolved_hwaccel,
            hw_detect.vaapi_device.clone(),
            jwt.clone(),
        )
        .with_encode_video(noflex_server::hwaccel::live_codec_order(
            resolved_hwaccel,
            &live_codecs,
        ))
        .with_gpu_tonemap(hw_detect.gpu_tonemap)
        .with_vaapi_tonemap(hw_detect.vaapi_tonemap)
        .with_decoder(decoder.clone())
        .with_events(event_bus.clone())
        .with_subtitles(subtitles.clone())
        .with_photos(Arc::new(noflex_server::photos::PhotoStreams::new(
            photo_ingest.clone(),
        )))
        .with_audio(audio_cache.clone()),
    );
    let client_traffic = noflex_server::traffic::TrafficCounter::new();
    let admin_status = noflex_server::system_status::SystemStatusService::start(
        noflex_server::system_status::SystemStatusDeps {
            config: cfg.clone(),
            storage: storage.clone(),
            plugins: plugin_registry.clone(),
            logs: log_buffer,
            recorder: status_recorder,
            metrics: metrics.clone(),
            hw_detect: hw_detect.clone(),
            resolved_backend: resolved_hwaccel,
            ffmpeg_path: ffmpeg_path.clone(),
            db_path: Some(db_path.clone()),
            client_traffic: client_traffic.clone(),
            pressure: std::sync::Mutex::new(pressure_monitor),
            playing: {
                let sessions = playback_sessions.clone();
                Arc::new(move || sessions.playing_count())
            },
        },
    )
    .await;
    let optimized_dir = cfg.optimized_dir();
    std::fs::create_dir_all(&optimized_dir)
        .with_context(|| format!("create optimized dir {}", optimized_dir.display()))?;
    let smart_transcode_wake = Arc::new(tokio::sync::Notify::new());
    let (photo_edit_wake, photo_edits_woken) = noflex_graphql::PhotoEditWake::channel();
    let photo_conversion_wake = noflex_graphql::PhotoConversionWake::default();
    let photo_events = Arc::new(noflex_graphql::PhotoEventsBus::default());
    let erasure = Arc::new(Erasure::default());
    let _purge_worker = Arc::new(noflex_server::erasure::PurgeWorker {
        storage: storage.clone(),
        erasure: erasure.clone(),
        task: task(noflex_plugin_host::BackgroundTaskKind::AccountPurge),
    })
    .spawn();
    let photo_vault = noflex_server::photos::PhotoVault::new(
        storage.clone(),
        jwt.clone(),
        photo_ingest.clone(),
        task(noflex_plugin_host::BackgroundTaskKind::PhotoImports),
    )
    .with_events(photo_events.clone());
    photo_vault.spawn(pressure.clone());
    let photo_people = Arc::new(noflex_server::photos::People::new(
        storage.clone(),
        noflex_server::photos::face_model(),
        noflex_server::photos::pet_model(),
    ));
    photo_people.clone().spawn(
        pressure.clone(),
        task(noflex_plugin_host::BackgroundTaskKind::PhotoPeople),
    );
    // Built before the schema, which asks it which models are in place.
    let photo_analysis = Arc::new(
        noflex_server::photos::PhotoAnalysisWorker::new(
            photo_ingest.clone(),
            ffmpeg_path.clone(),
            plugin_engine_cfg.inference.clone(),
            models.clone(),
            photo_people,
        )
        .with_pressure(pressure.clone())
        .with_task(task(noflex_plugin_host::BackgroundTaskKind::PhotoAnalysis)),
    );
    let schema = build_schema(SchemaContext {
        storage: Some(storage.clone()),
        scanner: Some(scan_registry.clone()),
        library_watch: Some(library_watchers),
        metadata: Some(metadata),
        priority_table: Some(priority_table),
        jwt: Some(jwt.clone()),
        export_events: Some(export_events.clone()),
        lifecycle_bus: Some(lifecycle_bus.clone()),
        event_bus: Some(event_bus.clone()),
        playback_sessions: Some(playback_sessions.clone()),
        plugins: Some(plugin_registry.clone()),
        plugin_links: Some(plugin_links.clone()),
        public_url: external_auth
            .public_url()
            .map(|url| noflex_graphql::PublicUrl(url.to_owned())),
        external_auth: Some(external_auth.clone()),
        media_url_signer: Some(Arc::new(noflex_server::stream::JwtMediaUrlSigner::new(
            jwt.clone(),
        ))),
        waveforms: Some(music_waveforms),
        watch_room_bus: Some(Arc::new(noflex_graphql::WatchRoomBus::default())),
        connect_hub: Some(Arc::new(noflex_graphql::ConnectHub::default())),
        cast_sdk: Some(noflex_graphql::CastSdk(cfg.cast_sdk)),
        server_identity: Some(noflex_graphql::ServerIdentity {
            id: noflex_server::local_network::server_id(&cfg.data_dir),
            local: Arc::new(noflex_server::local_network::LocalAddresses::new(
                cfg.local_urls
                    .iter()
                    .map(|url| url.trim_end_matches('/').to_string())
                    .collect(),
                &cfg.bind,
            )),
        }),
        admin_status: Some(admin_status),
        metadata_service: Some(metadata_service.clone()),
        subtitles: Some(subtitles.clone()),
        tonemap_curve: Some(cfg.transcoder.tonemap_curve),
        smart_transcoding: Some(noflex_graphql::SmartTranscodingDefaults {
            enabled: cfg.transcoder.optimize.enabled,
            directory: optimized_dir.display().to_string(),
            max_storage_gb: cfg.transcoder.optimize.max_storage_gb,
            max_version_gb: cfg.transcoder.optimize.max_version_gb,
        }),
        smart_transcode_wake: Some(smart_transcode_wake.clone()),
        segment_detection: Some(noflex_graphql::SegmentDetection(segment_wake)),
        requests: Some(request_service.clone()),
        reports: Some(report_service.clone()),
        segment_providers: Some(noflex_graphql::SegmentProvidersHandle {
            providers: segment_providers.clone(),
            wake: segment_fetch_wake.clone(),
        }),
        background_tasks: Some(background_tasks.clone()),
        background_priority: Some(background_priority),
        erasure: Some(erasure.clone()),
        photo_edit_wake: Some(photo_edit_wake),
        photo_conversion_wake: Some(photo_conversion_wake.clone()),
        photo_events: Some(photo_events.clone()),
        database_encryption: Some(database_encryption),
        storage_locations: Some(Arc::new(ServerStorageLocations::new(
            cfg.clone(),
            reload.clone(),
            relocation_error,
        ))),
        photo_vault: Some(photo_vault.clone()),
        photo_analysis: Some(photo_analysis.clone()),
        photos: Some(noflex_storage::PhotoServerSettings {
            original_grace_days: cfg.photos.original_grace_days,
        }),
        photo_video_encoders: Some(photo_video_encoders.summary()),
        play_queue_hub: Some(play_queue_hub),
        login_throttle: Some(login_throttle.clone()),
    });
    let download_output_dir = cfg.download_dir();
    std::fs::create_dir_all(&download_output_dir)
        .with_context(|| format!("create download dir {}", download_output_dir.display()))?;
    let download_root = RootCapability::new(&download_output_dir)
        .await
        .context("open download root")?;
    let _download_handle =
        DownloadWorker::new(storage.clone(), ffmpeg_path.clone(), download_output_dir)
            .with_events(export_events.clone())
            .spawn();
    let mut optimize_config = cfg.transcoder.optimize.clone();
    optimize_config
        .encode_video
        .retain(|codec| usable_codecs.contains(codec));
    let _optimize_worker = Arc::new(noflex_server::optimize_worker::OptimizeWorker {
        storage: storage.clone(),
        playback: playback_sessions.clone(),
        plugins: Some(plugin_registry.clone()),
        config: optimize_config,
        ladder: cfg.transcoder.ladder.clone(),
        ffmpeg_path: ffmpeg_path.clone(),
        backend: resolved_hwaccel,
        vaapi_device: hw_detect.vaapi_device.clone(),
        gpu_tonemap: hw_detect.gpu_tonemap,
        vaapi_tonemap: hw_detect.vaapi_tonemap,
        decoder,
        tonemap_curve: cfg.transcoder.tonemap_curve,
        dir: optimized_dir,
        wake: smart_transcode_wake,
        pressure: pressure.clone(),
        turns: media_turns.clone(),
    })
    .spawn();
    let photo_deriver = Arc::new(
        noflex_server::photos::Deriver::new(photo_ingest.clone(), ffmpeg_path.clone())
            .with_pressure(pressure.clone())
            .with_task(task(noflex_plugin_host::BackgroundTaskKind::PhotoPictures))
            .with_events(photo_events.clone()),
    );
    Arc::new(
        noflex_server::photos::Optimizer::new(photo_ingest.clone())
            .with_video_encoders(photo_video_encoders)
            .with_pressure(pressure.clone())
            .with_task(task(noflex_plugin_host::BackgroundTaskKind::PhotoOptimize))
            .after(photo_deriver.busy()),
    )
    .spawn();
    photo_deriver.spawn();
    noflex_server::photos::EditRenderer::new(photo_ingest.clone(), photo_edits_woken)
        .with_pressure(pressure.clone())
        .with_task(task(noflex_plugin_host::BackgroundTaskKind::PhotoEdits))
        .with_events(photo_events.clone())
        .spawn();
    photo_analysis.clone().spawn();
    Arc::new(
        noflex_server::photos::Converter::new(photo_ingest.clone(), photo_conversion_wake)
            .with_pressure(pressure.clone())
            .with_task(task(
                noflex_plugin_host::BackgroundTaskKind::PhotoEncryption,
            ))
            .with_events(photo_events),
    )
    .spawn();
    noflex_server::photos::spawn_upload_sweeper(
        photo_ingest.clone(),
        std::time::Duration::from_secs(u64::from(cfg.photos.abandon_upload_hours) * 60 * 60),
        task(noflex_plugin_host::BackgroundTaskKind::PhotoUploads),
    );
    noflex_server::photos::TrashSweeper::new(storage.clone())
        .with_task(task(noflex_plugin_host::BackgroundTaskKind::PhotoTrash))
        .spawn();
    let photo_state =
        noflex_server::photos::PhotoRouteState::new(storage.clone(), jwt.clone(), photo_ingest);
    let photo_routes = noflex_server::photos::routes(photo_state.clone())
        .merge(noflex_server::photos::shared_routes(photo_state))
        .merge(noflex_server::photos::map_routes(
            plugin_registry.clone(),
            cfg.cache_dir.join("maptiles"),
            jwt.clone(),
            storage.clone(),
        ));
    let image_cache_dir_for_mounts = image_cache_dir.clone();
    let restricted_routes = noflex_server::restricted_routes::routes(
        noflex_server::restricted_routes::RestrictedRouteState {
            storage: storage.clone(),
            jwt: jwt.clone(),
            transcoder: transcoder.clone(),
            playback_job_authorizer: playback_sessions,
            transcode_cache_dir: transcode_dir,
            image_cache_dir,
            subtitles: Some(subtitles.clone()),
            audio: Some(audio_cache.clone()),
        },
    );
    let artwork_candidate_routes = noflex_server::artwork_candidates::routes(
        noflex_server::artwork_candidates::ArtworkCandidateState {
            service: metadata_service,
            storage: storage.clone(),
            jwt: jwt.clone(),
        },
    );
    let state = AppState {
        storage: storage.clone(),
        schema,
        jwt: jwt.clone(),
        plugin_registry: plugin_registry.clone(),
        metrics,
        download_root,
        plugin_links,
        external_auth,
    };

    // When `cfg.backup.dir` is non-empty, run a backup once at startup and
    // then every `interval_hours`. Old
    // backups beyond `keep` are pruned. A disabled scheduler
    // (empty `dir`) is the default.
    if !cfg.backup.dir.is_empty() {
        let backup_storage = storage.clone();
        let backup_cfg = cfg.backup.clone();
        tokio::spawn(async move {
            run_backup_scheduler(backup_storage, backup_cfg).await;
        });
    }

    // Sessions untouched longer than the refresh-token TTL hold an
    // expired refresh token and can never be used again, so they're
    // pruned on a fixed hourly cadence (once immediately at startup),
    // matching the deliberately non-configurable TTLs.
    let prune_storage = storage.clone();
    let refresh_ttl_secs = jwt.refresh_token_ttl_secs;
    tokio::spawn(async move {
        run_session_pruner(prune_storage, refresh_ttl_secs).await;
    });

    let app = Router::new()
        .merge(noflex_server::web::routes())
        .merge(noflex_server::attributions::routes())
        .route("/health", get(health))
        .route("/healthz/deep", get(healthz_deep))
        .route("/graphql", post(graphql_handler).get(graphiql))
        .route("/graphql/ws", get(graphql_ws))
        .route(
            "/metrics",
            get(
                |axum::extract::State(s): axum::extract::State<AppState>| async move {
                    noflex_server::metrics::render_response(s.metrics).await
                },
            ),
        )
        .route("/download/{job_id}/file", get(download_file))
        .route(
            "/plugins/{plugin_id}/link/callback",
            get(plugin_link_callback),
        )
        .route("/auth/{plugin_id}/callback", get(external_auth_callback))
        .with_state(state.clone())
        .layer(middleware::from_fn(auth_middleware))
        .layer(axum::Extension(state.jwt.as_ref().clone()))
        // Published for the auth middleware's API-key lookups.
        .layer(axum::Extension(storage.clone()))
        .layer(axum::Extension(noflex_graphql::CastSdk(cfg.cast_sdk)))
        .merge(plugin_routes::routes(
            plugin_registry.clone(),
            jwt.clone(),
            storage.clone(),
        ))
        .merge(restricted_routes)
        .merge(photo_routes)
        .merge(photo_vault.routes())
        .merge(artwork_candidate_routes)
        .merge(noflex_server::discover_images::routes(
            noflex_server::discover_images::DiscoverImageState {
                catalog: catalog.clone(),
                jwt: jwt.clone(),
                requests: request_service.clone(),
            },
        ));
    // In front of every route: a granted mount's prefix is never one the
    // server serves itself, so it shadows nothing.
    let app = app.layer(axum::middleware::from_fn_with_state(
        Arc::new(noflex_server::api_mounts::ApiMounts {
            registry: plugin_registry.clone(),
            storage: storage.clone(),
            throttle: login_throttle,
            audio: Some(audio_cache.clone()),
            image_cache_dir: image_cache_dir_for_mounts,
        }),
        noflex_server::api_mounts::route,
    ));
    let app = if cfg.cross_origin {
        app.layer(noflex_server::web::cross_origin_layer(storage.clone()))
    } else {
        app
    };

    if let Some(answering) = erased {
        answering.stop().await;
    }
    let listener = tokio::net::TcpListener::bind(&cfg.bind)
        .await
        .context("bind tcp")?;
    info!(bind = %cfg.bind, "noflex server listening");
    event_bus.emit(noflex_core::DomainEvent::ServerStarted);
    // Peer addresses feed the login throttle (`ClientAddr`).
    let serve = axum::serve(
        noflex_server::traffic::CountingListener::new(listener, client_traffic),
        app.into_make_service_with_connect_info::<noflex_server::traffic::PeerAddr>(),
    );
    // Not a graceful shutdown: a stream can stay open for hours, and a client
    // whose connection drops just reconnects.
    let restart = async {
        erasure.restart_requested().await;
        tokio::time::sleep(RESTART_GRACE).await;
    };
    let reload = async {
        reload.notified().await;
        tokio::time::sleep(RESTART_GRACE).await;
    };
    tokio::select! {
        result = async { serve.await } => result.context("serve")?,
        () = shutdown_signal() => info!("shutting down"),
        () = restart => return Ok(Exit::Restart),
        () = reload => return Ok(Exit::Reload),
    }
    Ok(Exit::Stopped)
}

/// The configured address answering as a server being erased does while the
/// real one starts: `serverInfo` says so, everything else is refused, and the
/// web client loads to show it.
struct AnsweringWhileErased {
    stop: tokio::sync::oneshot::Sender<()>,
    serving: tokio::task::JoinHandle<()>,
}

impl AnsweringWhileErased {
    /// `None` when the address can't be had, which the erasure goes on without.
    async fn start(bind: &str) -> Option<Self> {
        let schema = build_schema(SchemaContext {
            erasure: Some(Arc::new(Erasure::resetting())),
            ..SchemaContext::default()
        });
        let app = Router::new()
            .merge(noflex_server::web::routes())
            .route("/health", get(|| async { "resetting" }))
            .route_service("/graphql", async_graphql_axum::GraphQL::new(schema));
        let listener = match tokio::net::TcpListener::bind(bind).await {
            Ok(listener) => listener,
            Err(error) => {
                tracing::warn!(%error, bind, "can't answer while erasing");
                return None;
            }
        };
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let serving = tokio::spawn(async move {
            let serve = axum::serve(listener, app).with_graceful_shutdown(async {
                stopped.await.ok();
            });
            if let Err(error) = serve.await {
                tracing::warn!(%error, "answering while erasing failed");
            }
        });
        Some(Self { stop, serving })
    }

    /// Free the address for the real server.
    async fn stop(self) {
        self.stop.send(()).ok();
        self.serving.await.ok();
    }
}

/// Carry out the pending erasure, answering on the configured address as a
/// server being erased until [`AnsweringWhileErased::stop`] hands it over.
async fn finish_reset(
    cfg: &Config,
    storage: &dyn Storage,
) -> anyhow::Result<Option<AnsweringWhileErased>> {
    let answering = AnsweringWhileErased::start(&cfg.bind).await;
    let result = noflex_server::erasure::finish_reset(
        storage,
        &noflex_server::erasure::ResetPaths::for_config(cfg),
    )
    .await;
    if let Err(error) = result {
        if let Some(answering) = answering {
            answering.stop().await;
        }
        return Err(error);
    }
    Ok(answering)
}

/// Serve a completed export job to its owner (or an admin). The
/// actual work lives in `noflex_server::download_serve::serve_download_job`;
/// this handler just parses the path id and forwards the Range
/// header and the caller's principal.
async fn download_file(
    State(state): State<AppState>,
    axum::Extension(principal): axum::Extension<noflex_auth::Principal>,
    axum::extract::Path(job_id): axum::extract::Path<String>,
    headers: axum::http::HeaderMap,
) -> impl IntoResponse {
    let job_id = match uuid::Uuid::parse_str(&job_id) {
        Ok(u) => noflex_core::ExportJobId::from_uuid(u),
        Err(e) => {
            return (
                axum::http::StatusCode::BAD_REQUEST,
                format!("invalid job id: {e}"),
            )
                .into_response();
        }
    };
    let range_header = headers
        .get(axum::http::header::RANGE)
        .and_then(|v| v.to_str().ok());
    serve_download_job(
        &state.storage,
        &principal,
        job_id,
        &state.download_root,
        range_header,
    )
    .await
}

/// The provider's redirect target for the per-user plugin link flow.
/// Deliberately unauthenticated: the browser arrives from the
/// provider's redirect without our session headers, so the pending
/// state — single-use, short-TTL, bound to the linking user — is the
/// credential. All failures return one generic 400.
async fn plugin_link_callback(
    State(state): State<AppState>,
    axum::extract::Path(plugin_id): axum::extract::Path<String>,
    axum::extract::RawQuery(raw): axum::extract::RawQuery,
    axum::extract::Query(params): axum::extract::Query<std::collections::HashMap<String, String>>,
) -> axum::response::Response {
    noflex_server::plugin_links::callback_response(
        &state.plugin_links,
        &plugin_id,
        raw.as_deref(),
        params.get("state").map(String::as_str),
    )
    .await
}

async fn external_auth_callback(
    State(state): State<AppState>,
    axum::extract::Path(plugin_id): axum::extract::Path<String>,
    axum::extract::Query(params): axum::extract::Query<std::collections::HashMap<String, String>>,
) -> axum::response::Response {
    noflex_server::external_auth::callback_response(
        &state.external_auth,
        &plugin_id,
        params.get("state").map(String::as_str),
        params.get("code").map(String::as_str),
    )
    .await
}

/// Install the global subscriber; returns the ring buffer the admin
/// `recentLogs` query reads.
fn init_tracing(
    log_cfg: &noflex_server::config::LogConfig,
) -> Arc<noflex_server::system_status::LogBuffer> {
    use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};

    // `NOFLEX_LOG` wins over `log.level`, for a filter set in passing.
    let filter = EnvFilter::try_from_env("NOFLEX_LOG")
        .or_else(|_| EnvFilter::try_new(&log_cfg.level))
        .unwrap_or_else(|error| {
            eprintln!(
                "can't use log.level {:?}, logging at info: {error}",
                log_cfg.level
            );
            EnvFilter::new("info")
        });
    // `log.file` replaces stdout, which a Windows service doesn't have.
    let file = log_cfg.file.as_ref().and_then(|path| {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .inspect_err(|error| {
                eprintln!(
                    "can't open log.file {}, logging to stdout: {error}",
                    path.display()
                );
            })
            .ok()
    });
    let (stdout_layer, file_layer) = match file {
        Some(file) => (
            None,
            Some(
                fmt::layer()
                    .with_target(true)
                    .with_ansi(false)
                    .with_writer(std::sync::Mutex::new(file)),
            ),
        ),
        None => (Some(fmt::layer().with_target(true)), None),
    };
    let log_buffer = Arc::new(noflex_server::system_status::LogBuffer::default());
    tracing_subscriber::registry()
        .with(filter)
        .with(stdout_layer)
        .with(file_layer)
        .with(log_buffer.layer())
        .init();
    log_buffer
}

fn build_host_overrides(cfg: &PluginConfig) -> noflex_plugin_host::Overrides {
    let mut by_plugin: std::collections::HashMap<String, noflex_plugin_host::PluginOverride> =
        std::collections::HashMap::new();
    for (plugin_id, override_) in &cfg.overrides {
        if !override_.priorities.is_empty() {
            by_plugin.insert(
                plugin_id.clone(),
                noflex_plugin_host::PluginOverride {
                    priorities: override_.priorities.clone(),
                },
            );
        }
    }
    noflex_plugin_host::Overrides { by_plugin }
}

async fn health(State(state): State<AppState>) -> impl IntoResponse {
    match state.storage.health().await {
        Ok(report) => axum::Json(report).into_response(),
        Err(e) => {
            tracing::error!(error = %e, "storage health check failed");
            (axum::http::StatusCode::INTERNAL_SERVER_ERROR, "unhealthy").into_response()
        }
    }
}

/// Deep health endpoint. Reports the status of every
/// component the host depends on, not just storage. Returns 200
/// when everything's healthy; 503 if any subsystem is down. Each
/// subsystem check is bounded so a single broken piece can't
/// stall the whole endpoint.
async fn healthz_deep(State(state): State<AppState>) -> impl IntoResponse {
    use std::time::Duration;

    use serde_json::json;

    let mut checks = serde_json::Map::new();
    let mut all_ok = true;

    // Storage
    match tokio::time::timeout(Duration::from_secs(3), state.storage.health()).await {
        Ok(Ok(report)) => {
            checks.insert(
                "storage".to_string(),
                json!({ "ok": true, "backend": report.backend }),
            );
        }
        Ok(Err(e)) => {
            all_ok = false;
            checks.insert(
                "storage".to_string(),
                json!({ "ok": false, "error": e.to_string() }),
            );
        }
        Err(_) => {
            all_ok = false;
            checks.insert(
                "storage".to_string(),
                json!({ "ok": false, "error": "timeout after 3s" }),
            );
        }
    }

    // Plugin host — does the wasmtime engine still respond? A no-op
    // plugin count is fine; we only need the engine to answer the
    // snapshot call. (Engines don't expose a synchronous "alive"
    // probe, but `snapshot()` is a cheap reader on a RwLock.)
    let snap = state.plugin_registry.snapshot();
    checks.insert(
        "plugin_host".to_string(),
        json!({ "ok": true, "loaded_plugins": snap.len() }),
    );

    // ffmpeg availability. ffmpeg is loaded for transcode + ffprobe;
    // its presence is a strong "the runtime can do media work"
    // signal.
    let ffmpeg_ok = runnable(&noflex_core::bundle::ffmpeg_tool("ffmpeg", "FFMPEG_BIN"));
    let ffprobe_ok = runnable(&noflex_core::bundle::ffmpeg_tool("ffprobe", "FFPROBE_BIN"));
    if !ffmpeg_ok || !ffprobe_ok {
        all_ok = false;
    }
    checks.insert(
        "ffmpeg".to_string(),
        json!({
            "ok": ffmpeg_ok && ffprobe_ok,
            "ffmpeg": ffmpeg_ok,
            "ffprobe": ffprobe_ok,
        }),
    );

    let body = json!({
        "ok": all_ok,
        "checks": checks,
    });
    let status = if all_ok {
        axum::http::StatusCode::OK
    } else {
        axum::http::StatusCode::SERVICE_UNAVAILABLE
    };
    (status, axum::Json(body)).into_response()
}

/// Whether `tool` names a file, directly or by a search of `PATH`.
fn runnable(tool: &std::path::Path) -> bool {
    if tool.components().count() > 1 {
        return tool.is_file();
    }
    std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join(tool).is_file()))
}

async fn run_backup_scheduler(
    storage: Arc<dyn noflex_storage::Storage>,
    cfg: noflex_server::config::BackupConfig,
) {
    use std::time::Duration;

    use time::{OffsetDateTime, format_description::well_known::Rfc3339};

    let dir = std::path::PathBuf::from(&cfg.dir);
    if let Err(e) = std::fs::create_dir_all(&dir) {
        tracing::error!(error = %e, dir = %dir.display(), "backup scheduler: cannot create dir");
        return;
    }

    loop {
        let stamp = OffsetDateTime::now_utc()
            .format(&Rfc3339)
            .unwrap_or_else(|_| "now".to_string())
            .replace(':', "-");
        let path = dir.join(format!("backup-{stamp}.sql"));
        match tokio::fs::File::create(&path).await {
            Ok(mut f) => {
                if let Err(e) = storage.backup_to(&mut f).await {
                    tracing::error!(error = %e, path = %path.display(), "backup write failed");
                } else {
                    tracing::info!(path = %path.display(), "backup written");
                }
            }
            Err(e) => {
                tracing::error!(error = %e, path = %path.display(), "backup file create failed");
            }
        }

        // Prune old backups beyond `keep`. Sort by name (which
        // is timestamp-prefixed) and remove the oldest.
        if cfg.keep > 0 {
            prune_old_backups(&dir, cfg.keep).await;
        }

        if cfg.interval_hours == 0 {
            return;
        }
        tokio::time::sleep(Duration::from_secs(u64::from(cfg.interval_hours) * 3600)).await;
    }
}

async fn run_session_pruner(storage: Arc<dyn noflex_storage::Storage>, refresh_ttl_secs: i64) {
    loop {
        let floor = time::OffsetDateTime::now_utc() - time::Duration::seconds(refresh_ttl_secs);
        match storage.prune_sessions_before(floor).await {
            Ok(0) => {}
            Ok(pruned) => tracing::info!(pruned, "pruned expired sessions"),
            Err(e) => tracing::warn!(error = %e, "session prune failed"),
        }
        tokio::time::sleep(std::time::Duration::from_secs(3600)).await;
    }
}

async fn prune_old_backups(dir: &std::path::Path, keep: u32) {
    let mut entries: Vec<_> = match std::fs::read_dir(dir) {
        Ok(e) => e
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().to_string();
                if name.starts_with("backup-") {
                    Some((e.path(), name))
                } else {
                    None
                }
            })
            .collect(),
        Err(_) => return,
    };
    // Sort lexicographically by name; the timestamp prefix makes
    // this the correct order.
    entries.sort_by(|a, b| a.1.cmp(&b.1));
    let to_remove = entries.len().saturating_sub(keep as usize);
    for (path, _) in entries.into_iter().take(to_remove) {
        if let Err(e) = tokio::fs::remove_file(&path).await {
            tracing::warn!(error = %e, path = %path.display(), "prune failed");
        }
    }
}

/// The throttle key for a connection: the TCP peer, never a forwarded
/// header (there is no trusted-proxy config, and those are spoofable).
/// IPv4-mapped IPv6 peers fold to IPv4 so dual-stack listeners key
/// one client one way.
fn client_addr(peer: std::net::SocketAddr) -> noflex_auth::ClientAddr {
    noflex_auth::ClientAddr(peer.ip().to_canonical())
}

async fn graphql_handler(
    State(state): State<AppState>,
    axum::Extension(principal): axum::Extension<noflex_auth::Principal>,
    axum::extract::ConnectInfo(noflex_server::traffic::PeerAddr(peer)): axum::extract::ConnectInfo<
        noflex_server::traffic::PeerAddr,
    >,
    req: GraphQLRequest,
) -> GraphQLResponse {
    let authenticated = principal.is_authenticated();
    let request_user = authenticated.then_some(noflex_storage::RequestUser {
        user_id: principal.user_id,
        is_admin: principal.is_admin,
    });
    let mut request = req.into_inner().data(principal).data(client_addr(peer));
    if let Some(request_user) = request_user {
        request = request.data(request_user);
    }
    if let Some(session) = principal.session_id {
        request = request.data(noflex_storage::CallerSession(session));
    }
    let Some(deadline) = request_deadline(&request) else {
        return state.schema.execute(request).await.into();
    };
    execute_with_deadline(state.schema.execute(request), deadline)
        .await
        .into()
}

async fn execute_with_deadline<F>(future: F, deadline: Duration) -> async_graphql::Response
where
    F: Future<Output = async_graphql::Response>,
{
    match tokio::time::timeout(deadline, future).await {
        Ok(response) => response,
        Err(_) => async_graphql::Response::from_errors(vec![async_graphql::ServerError::new(
            "GraphQL request timed out",
            None,
        )]),
    }
}

/// How long a request may run: subscriptions without end, and a search
/// long enough for an idle embedding model to load again. A search only
/// reads, so cutting it short later leaves nothing half done.
fn request_deadline(request: &async_graphql::Request) -> Option<Duration> {
    use async_graphql::parser::types::{OperationType, Selection};

    const DEADLINE: Duration = Duration::from_secs(10);
    let Ok(document) = async_graphql::parser::parse_query(&request.query) else {
        return Some(DEADLINE);
    };
    let mut operations = document.operations.iter();
    let operation = match &request.operation_name {
        Some(requested) => {
            operations.find(|(name, _)| name.is_some_and(|name| name.as_str() == requested))
        }
        // Unnamed, the request runs its document's only operation.
        None => operations.next().filter(|_| operations.next().is_none()),
    };
    let Some((_, operation)) = operation else {
        return Some(DEADLINE);
    };
    let operation = &operation.node;
    match operation.ty {
        OperationType::Subscription => None,
        OperationType::Query
            if operation.selection_set.node.items.iter().all(|item| {
                matches!(&item.node, Selection::Field(field)
                    if matches!(field.node.name.node.as_str(), "search" | "__typename"))
            }) =>
        {
            Some(Duration::from_secs(30))
        }
        _ => Some(DEADLINE),
    }
}

async fn graphql_ws(
    State(state): State<AppState>,
    axum::extract::ConnectInfo(noflex_server::traffic::PeerAddr(peer)): axum::extract::ConnectInfo<
        noflex_server::traffic::PeerAddr,
    >,
    protocol: async_graphql_axum::GraphQLProtocol,
    headers: axum::http::HeaderMap,
    ws: axum::extract::ws::WebSocketUpgrade,
) -> axum::response::Response {
    noflex_server::graphql_ws::upgrade(
        ws,
        protocol,
        state.schema,
        state.jwt,
        state.storage,
        &headers,
        client_addr(peer),
    )
}

async fn graphiql() -> impl IntoResponse {
    Html(
        GraphiQLSource::build()
            .endpoint("/graphql")
            .subscription_endpoint("/graphql/ws")
            .finish(),
    )
}

/// Tell storage which rating sources a work's single rating comes from:
/// those `configured`, else the community sources the loaded plugins'
/// manifests rank.
async fn set_rating_sources(
    storage: &dyn Storage,
    configured: &[String],
    registry: &PluginRegistry,
) -> Result<(), noflex_storage::StorageError> {
    let sources = if configured.is_empty() {
        registry.ranked_rating_sources()
    } else {
        configured.to_vec()
    };
    storage.set_rating_sources(&sources).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_addr_is_the_canonical_peer_ip() {
        let v4: std::net::SocketAddr = "192.0.2.7:5000".parse().unwrap();
        let mapped: std::net::SocketAddr = "[::ffff:192.0.2.7]:6000".parse().unwrap();
        let v6: std::net::SocketAddr = "[2001:db8::1]:7000".parse().unwrap();
        assert_eq!(client_addr(v4), client_addr(mapped));
        assert_eq!(client_addr(v6).0, v6.ip());
    }

    #[test]
    fn deadline_follows_the_operation_run() {
        let request = async_graphql::Request::new(
            "query Read { serverInfo { name } } subscription Events { exportEvents { id } }",
        )
        .operation_name("Events");
        assert_eq!(request_deadline(&request), None);

        let request = async_graphql::Request::new("{ serverInfo { name } }");
        assert_eq!(request_deadline(&request), Some(Duration::from_secs(10)));

        let request = async_graphql::Request::new(
            r#"query Search { search(text: "dune") { nodes { id } } }"#,
        );
        assert_eq!(request_deadline(&request), Some(Duration::from_secs(30)));

        // Riding along with a search doesn't buy anything else more time.
        let request = async_graphql::Request::new(
            r#"{ search(text: "dune") { nodes { id } } serverInfo { name } }"#,
        );
        assert_eq!(request_deadline(&request), Some(Duration::from_secs(10)));
    }

    #[tokio::test]
    async fn graphql_deadline_returns_stable_error() {
        let response = execute_with_deadline(
            std::future::pending::<async_graphql::Response>(),
            Duration::from_millis(1),
        )
        .await;
        assert_eq!(response.errors[0].message, "GraphQL request timed out");
    }
}
