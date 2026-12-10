// SPDX-License-Identifier: AGPL-3.0-only
//
// Filesystem scanner with Plex-style filename + folder resolution.
//
// Two entrypoints:
//
//   - [`FilesystemScanner::scan_library`] — one-shot. Tests use this.
//   - [`FilesystemScanner::watch`] — long-lived `notify`-based watcher that
//     debounces filesystem events and triggers full rescans.

use std::{path::PathBuf, sync::Arc};

use async_trait::async_trait;
use noflex_core::{DomainEventBus, LibraryId, turns::Turns};
use noflex_storage::Storage;
use tokio_util::sync::CancellationToken;

mod artwork;
pub mod book_layout;
mod books;
pub mod ffprobe;
pub mod music_tags;
pub mod parser;
mod prefetch;
pub mod registry;
mod scan;
mod subtitles;
pub mod walker;
mod watcher;

pub use parser::{
    EpisodeClassification, MovieClassification, MovieIdentity, ParsedEpisode, ParsedMovie,
    SeasonFolderInfo, classify_episode, classify_movie, parse_filename_movie, parse_season_folder,
    slugify,
};
pub use registry::{ScanRegistry, ScanStatus, ScanStatusReader};
pub use scan::{BOOK_COVER_DIR, music_artist_key};
pub use walker::VIDEO_EXTS;
pub use watcher::Watcher;

#[async_trait]
pub trait Scanner: Send + Sync {
    /// Scan `library`, ending early, with what it wrote kept, once `stop`
    /// is cancelled.
    async fn scan_library(
        &self,
        library: LibraryId,
        stop: &CancellationToken,
    ) -> anyhow::Result<ScanSummary>;
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScanSummary {
    pub added: u32,
    pub updated: u32,
    pub removed: u32,
    pub errored: u32,
}

pub struct FilesystemScanner {
    storage: Arc<dyn Storage>,
    events: Option<DomainEventBus>,
    image_dir: Option<PathBuf>,
    turns: Option<Turns>,
}

impl FilesystemScanner {
    pub fn new(storage: Arc<dyn Storage>) -> Self {
        Self {
            storage,
            events: None,
            image_dir: None,
            turns: None,
        }
    }

    /// The image cache, under which a book's cover found inside its files
    /// (an EPUB's, an audiobook's attached picture) is kept, as
    /// [`BOOK_COVER_DIR`]`/<work id>.<ext>`. Without one, only covers
    /// beside the files are found.
    pub fn with_image_dir(mut self, dir: PathBuf) -> Self {
        self.image_dir = Some(dir);
        self
    }

    /// Hold background media work back while a scan runs, so a library's
    /// titles land before their pictures, previews and intros are made.
    pub fn with_turns(mut self, turns: Turns) -> Self {
        self.turns = Some(turns);
        self
    }

    /// Domain-event sink for scan lifecycle and per-work creates.
    /// Optional so tests and lean embeddings stay silent.
    pub fn with_events(mut self, events: DomainEventBus) -> Self {
        self.events = Some(events);
        self
    }

    pub async fn scan_library(&self, library: LibraryId) -> anyhow::Result<ScanSummary> {
        self.scan_library_until(library, &CancellationToken::new())
            .await
    }

    /// [`scan_library`](Self::scan_library), ending early once `stop` is
    /// cancelled: files it didn't reach are left as they were.
    pub async fn scan_library_until(
        &self,
        library: LibraryId,
        stop: &CancellationToken,
    ) -> anyhow::Result<ScanSummary> {
        let _scanning = self.turns.as_ref().map(Turns::scanning);
        scan::run(
            self.storage.as_ref(),
            library,
            self.events.as_ref(),
            self.image_dir.as_deref(),
            stop,
        )
        .await
    }

    /// Start a `notify`-based watcher on every root of the library. The
    /// returned handle stops watching when dropped or when `shutdown()` is
    /// called.
    pub async fn watch(&self, library: LibraryId) -> anyhow::Result<Watcher> {
        let libs = self.storage.list_libraries().await?;
        let lib = libs
            .into_iter()
            .find(|l| l.id == library)
            .ok_or_else(|| anyhow::anyhow!("library {library} not found"))?;
        let roots: Vec<PathBuf> = lib.paths.iter().map(PathBuf::from).collect();
        watcher::start(
            self.storage.clone(),
            library,
            roots,
            self.events.clone(),
            self.image_dir.clone(),
            self.turns.clone(),
        )
    }
}

#[async_trait]
impl Scanner for FilesystemScanner {
    async fn scan_library(
        &self,
        library: LibraryId,
        stop: &CancellationToken,
    ) -> anyhow::Result<ScanSummary> {
        self.scan_library_until(library, stop).await
    }
}
