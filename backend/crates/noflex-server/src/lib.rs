// SPDX-License-Identifier: AGPL-3.0-only
//
// Library surface for the `noflex-server` crate. The `main.rs`
// binary is a thin wrapper around this — the heavy lifting
// (config, metrics, download worker) lives here so the
// integration tests in `tests/` can reach it. The
// `ExportEventBroadcaster` itself lives in `noflex-graphql`
// (where the GQL subscription resolver lives) and is
// re-exported here as `subscriptions` for the worker's
// convenience.

// The merged GraphQL Query root's resolver future, embedded in the
// server's handlers, is laid out past rustc's default query depth.
#![recursion_limit = "256"]

pub mod api_mounts;
pub mod artwork_candidates;
pub mod attributions;
pub mod cli;
pub mod config;
pub mod database_encryption;
pub mod database_key;
pub mod discover_images;
pub mod download;
pub mod download_serve;
pub mod episode_thumbs;
pub mod erasure;
pub mod external_auth;
pub mod file_serve;
pub mod graphql_ws;
pub mod hwaccel;
pub mod images;
pub mod library_watchers;
pub mod local_network;
pub mod metrics;
pub mod models;
pub mod movie_art;
pub mod music_loudness;
pub mod music_sonic;
pub mod music_waveform;
pub mod optimize_worker;
pub mod optimized_serve;
pub mod photos;
pub mod plugin_links;
pub mod plugin_media;
pub mod request_worker;
pub mod restricted_routes;
pub mod scan_scheduler;
pub mod segment_fetch;
pub mod segments;
pub mod storage_locations;
pub mod stream;
pub mod subprocess;
pub mod system_status;
pub mod traffic;
pub mod trickplay;
pub mod trickplay_serve;
pub mod web;

/// Re-export the broadcaster from `noflex-graphql` so
/// `download::DownloadWorker` and the rest of the server
/// don't have to import a `noflex-graphql::` path.
pub use noflex_graphql::ExportEventBroadcaster as ExportEvents;
