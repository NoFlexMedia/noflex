// SPDX-License-Identifier: AGPL-3.0-only
//
// noflex-plugin-wit is the single source of truth for the NoFlex plugin WIT
// world. The host (noflex-plugin-host) and the plugin SDK (noflex-plugin-sdk)
// both `wasmtime::component::bindgen!` against the same `wit/` directory.
//
// This crate intentionally contains almost no Rust — just stable constants
// for the package name and version. Its build-time path stays out of them, so
// the crate compiles the same in every checkout and the build cache can share it.

/// The WIT package name plugins target.
pub const PACKAGE: &str = "noflex:plugin";

/// The WIT package version this build of NoFlex understands.
///
/// Plugins declare `noflex_api_version = "0.4"` in their manifest. While the
/// major is 0 the host requires an exact `MAJOR.MINOR` match and rejects
/// anything else at load.
pub const VERSION: &str = "0.4.0";

/// Major component of [`VERSION`] used for the manifest compatibility check.
pub const API_MAJOR: u32 = 0;

/// Minor component of [`VERSION`].
pub const API_MINOR: u32 = 4;
