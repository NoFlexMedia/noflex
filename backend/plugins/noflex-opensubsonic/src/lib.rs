// SPDX-License-Identifier: AGPL-3.0-only
//
// OpenSubsonic: serves the Subsonic API, with OpenSubsonic's extensions, at
// the `/rest/` mount an administrator grants, so Subsonic apps play from a
// NoFlex music library. The host checks the API key and binds each request
// to its user; this plugin only reads and writes through `host-music`.
//
// Everything but the bindings is plain Rust: the endpoints are written
// against the `Library` trait, so `cargo test` runs them on the host target
// against fixtures.

pub mod api;
pub mod library;
pub mod model;
pub mod render;
pub mod time;

#[cfg(test)]
mod fixtures;
#[cfg(target_arch = "wasm32")]
mod guest;
