// SPDX-License-Identifier: AGPL-3.0-only

//! Each user's own Photos library on disk: its keys, uploads into it, and
//! serving what's in it.
//!
//! An encrypted library's files are sealed with `noflex-crypto`, each under
//! its own key derived from the library's data key, which the server's
//! `photos.key` wraps; bytes are sealed as they arrive and opened as they're
//! read, so nothing is on disk in the clear. A library its owner keeps
//! unencrypted has plain files, and a Locked Folder's are always sealed
//! under its own key. Each file's name says which (`files`).

mod analysis;
mod avif;
mod cluster_worker;
mod colour;
mod convert;
mod derive;
mod edit;
mod encode;
mod export;
mod files;
mod import;
mod ingest;
mod jpeg_copy;
mod keys;
mod locked;
mod loopback;
mod map;
mod optimize;
mod people;
#[cfg(any(unix, windows))]
pub(crate) mod plugin_preview;
mod privacy;
mod routes;
mod saver;
#[cfg(all(test, unix))]
mod saver_bench;
mod shared;
mod still;
mod stream;
mod trash;
mod trim;
mod unlocks;
mod vault;
pub mod video;
mod zip;

pub use analysis::{InferenceRunner, PhotoAnalysisWorker, face_model, pet_model, workloads};
pub use convert::{Converted, Converter};
pub use derive::{Deriver, PREVIEW_EDGE, Pictures, THUMB_EDGE};
pub use edit::{EditRenderer, apply as apply_edit};
pub use ingest::{DEFAULT_GRACE_DAYS, Ingest, IngestError};
pub use keys::{KEY_FILE, PhotoKeyError, PhotoKeys};
pub use loopback::Lease;
#[cfg(any(unix, windows))]
pub(crate) use loopback::Loopback;
pub use map::map_routes;
pub use optimize::Optimizer;
pub use people::People;
pub use routes::{PhotoRouteState, routes, spawn_upload_sweeper, sweep_abandoned_uploads};
pub use shared::shared_routes;
pub use stream::{Candidate, PhotoSource, PhotoStreams};
pub use trash::TrashSweeper;
pub use unlocks::{UNLOCK_TTL, Unlocks};
pub use vault::PhotoVault;
pub use zip::ZipWriter;
