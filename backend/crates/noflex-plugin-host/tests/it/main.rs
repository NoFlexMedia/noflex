// SPDX-License-Identifier: AGPL-3.0-only

// One integration-test binary per crate: a target per file would link
// its own copy of the dependency graph, Wasmtime included.

mod api_mount;
mod background_tasks;
mod concurrent_instance;
mod dispatcher;
mod embedder;
mod embedding_worker;
mod enqueue_task;
mod external_auth;
mod fill_in;
mod fixtures;
mod host_library;
mod http_routes;
mod library_writes;
mod metadata_service;
mod model_store;
mod net;
mod plugin_photos;
mod plugin_settings;
mod post_scan;
mod pressure;
mod provider_independence;
mod providers;
mod real_plugin;
mod real_webhook;
mod remote_embedder;
mod reports;
mod requests;
mod scrobbler;
mod subtitle_search;
mod subtitle_service;
mod user_link;
