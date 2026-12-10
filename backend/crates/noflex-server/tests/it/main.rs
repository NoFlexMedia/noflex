// SPDX-License-Identifier: AGPL-3.0-only

// One integration-test binary per crate: a target per file would link
// its own copy of the dependency graph, Wasmtime included.

// The merged GraphQL Query root's resolver future is laid out past
// rustc's default query depth.
#![recursion_limit = "512"]

mod api_mounts;
mod artwork_candidates;
mod attributions;
mod audio_delivery;
mod download;
mod episode_thumbs;
mod erasure;
mod external_auth;
mod fixtures;
mod graphql_ws;
mod images;
mod library_watchers;
mod movie_art;
mod music_waveforms;
mod optimize;
mod photo_caching;
mod photo_edits;
mod photo_gain_maps;
mod photo_heic;
mod photo_inputs;
mod photo_motion;
mod photo_people;
mod photo_plain;
mod photo_privacy;
mod photo_raw;
mod photo_saver;
mod photo_saver_policy;
mod photo_sharing;
mod photo_streams;
mod photo_tasks;
mod photo_vault;
mod photo_videos;
mod photos;
#[cfg(unix)]
mod plugin_analysis;
mod plugin_lifecycle;
mod plugin_links;
#[cfg(any(target_os = "linux", windows))]
mod plugin_photos;
mod restrictions;
mod segments;
mod stream;
mod trickplay;
