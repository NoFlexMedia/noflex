// SPDX-License-Identifier: AGPL-3.0-only

// One integration-test binary per crate: a target per file would link
// its own copy of the dependency graph, Wasmtime included.

// The merged GraphQL Query root's resolver future is laid out past
// rustc's default query depth.
#![recursion_limit = "256"]

mod access_watch;
mod active_streams;
mod admin_status;
mod auth;
mod background_priority;
mod books;
mod canonical_identity;
mod client_contract;
mod client_operations;
mod collections;
mod connect;
mod database_encryption;
mod deletion;
mod device_download;
mod export_jobs;
mod external_auth;
mod filesystem;
mod indexing;
mod library_crud;
mod metadata_manage;
mod metadata_search;
mod multi_server;
mod music;
mod music_api;
mod photo_delight;
mod photo_intelligence;
mod photo_map;
mod photo_sharing;
mod photo_social;
mod photos;
mod play_stats;
mod playback_events;
mod plugin_grants;
mod plugin_lifecycle;
mod plugin_links;
mod plugin_settings;
mod plugin_webhooks;
mod preferences;
mod profile;
mod request_budget;
mod scan_jobs;
mod schema_snapshot;
mod search;
mod segments;
mod sessions;
mod setup_wizard;
mod smart_marks;
mod subtitles;
mod taxonomy;
mod ui_api;
mod users;
