// SPDX-License-Identifier: AGPL-3.0-only
//
// The one-shot scan pipeline.
//
// Each candidate gets a scan key. Music and photos are keyed by their path
// under the library root. A movie is keyed by its own folder, or by its
// title and year where one folder (or the root) holds several movies, so a
// movie's versions share a key wherever they sit side by side; nothing
// merges works after the scan. Seasons and episodes are keyed by show name and number
// instead: quality-split season folders (`Season 01 (1080p)`,
// `Season 01 (4K)`) hold versions of the same episodes, not new ones.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, LazyLock},
};

use noflex_core::{
    DomainEvent, DomainEventBus, EditionId, ImageKind, LibraryId, MetadataStatus, WorkId, WorkKind,
};
use noflex_storage::{
    Storage,
    domain::{
        Chapter, Edition, Image, ImageSource, ImageTarget, Library, LibraryKind, MediaFile,
        PluginEventId, ScanChanges, ScanEvent, Work,
    },
    query::{ListWorksQuery, SortOrder},
    store::atomic,
};
use noflex_transcoder::probe::ProbeReport;
use serde::Deserialize;
use time::OffsetDateTime;
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

use crate::{
    ScanSummary,
    artwork::{ArtClaims, ArtRole},
    book_layout::{UNAMBIGUOUS_BOOK_EXTS, has_ext},
    parser::{
        EpisodeClassification, MovieClassification, MovieIdentity, MusicClassification,
        PhotoClassification, classify_episode, classify_movie, classify_music, classify_photo,
        in_season_folder, parse_season_folder, slugify,
    },
    prefetch::{Prefetch, ProbeResult},
    walker::{MediaFileCandidate, normalize_excluded_folder, walk_media},
};

mod books;
mod music;

pub use music::artist_key as music_artist_key;

static SCAN_LOCKS: LazyLock<Mutex<HashMap<LibraryId, Arc<Mutex<()>>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Directory under the image cache holding the covers found inside books'
/// files, as `<work id>.<ext>`.
pub const BOOK_COVER_DIR: &str = "book-covers";

pub(crate) struct ScanRun<'a> {
    storage: &'a dyn Storage,
    library: Library,
    library_roots: Vec<PathBuf>,
    excluded_folders: Vec<PathBuf>,
    started_at: OffsetDateTime,
    existing: HashMap<String, MediaFile>,
    edition_cache: HashMap<(WorkId, String), EditionId>,
    summary: ScanSummary,
    events: Option<DomainEventBus>,
    /// Works created / touched / pruned this run, for the `ScanCompleted`
    /// event.
    added_works: HashSet<WorkId>,
    updated_works: HashSet<WorkId>,
    removed_works: HashSet<WorkId>,
    /// Local-artwork claims from every walked file, changed or not.
    art: ArtClaims,
    /// Where covers found inside books' files are kept; `None` keeps none.
    image_dir: Option<PathBuf>,
    /// How many stored files each edition has, to tell a book that lost a
    /// part from one that's unchanged.
    stored_per_edition: HashMap<EditionId, usize>,
    /// Books written this scan whose cover may be inside their files.
    book_covers: Vec<(WorkId, books::EmbeddedCover)>,
}

impl<'a> ScanRun<'a> {
    pub(crate) async fn new(
        storage: &'a dyn Storage,
        library_id: LibraryId,
        events: Option<&DomainEventBus>,
        image_dir: Option<&Path>,
    ) -> anyhow::Result<Self> {
        let libs = storage.list_libraries().await?;
        let library = libs
            .into_iter()
            .find(|l| l.id == library_id)
            .ok_or_else(|| anyhow::anyhow!("library {library_id} not found"))?;

        let library_roots: Vec<PathBuf> = library.paths.iter().map(PathBuf::from).collect();
        let excluded_folders = library
            .config
            .excluded_folders
            .iter()
            .map(|path| normalize_excluded_folder(path).map_err(anyhow::Error::msg))
            .collect::<anyhow::Result<Vec<_>>>()?;

        let existing: HashMap<String, MediaFile> = storage
            .list_media_files_for_library(library.id)
            .await?
            .into_iter()
            .map(|mf| (mf.path.clone(), mf))
            .collect();
        let mut stored_per_edition = HashMap::new();
        for file in existing.values() {
            *stored_per_edition.entry(file.edition_id).or_default() += 1;
        }

        let events = events
            .filter(|_| library.kind != LibraryKind::Photos)
            .cloned();
        Ok(Self {
            storage,
            library,
            library_roots,
            excluded_folders,
            started_at: OffsetDateTime::now_utc(),
            existing,
            edition_cache: HashMap::new(),
            summary: ScanSummary::default(),
            events,
            added_works: HashSet::new(),
            updated_works: HashSet::new(),
            removed_works: HashSet::new(),
            art: ArtClaims::default(),
            image_dir: image_dir.map(Path::to_path_buf),
            stored_per_edition,
            book_covers: Vec::new(),
        })
    }

    /// Scan the library. Once `stop` is cancelled the scan finishes the
    /// file in hand and ends early, keeping what it wrote: everything it
    /// didn't reach is left as it was rather than counted missing.
    pub(crate) async fn run(mut self, stop: &CancellationToken) -> anyhow::Result<ScanSummary> {
        let library = self.library.id;
        if let Some(bus) = &self.events {
            match self.storage.plugin_event_library_name(library).await {
                Ok(Some(library_name)) => bus.emit(DomainEvent::ScanStarted {
                    library,
                    library_name,
                }),
                Ok(None) => {}
                Err(err) => {
                    tracing::warn!(%library, %err, "scan: cannot verify start notification scope")
                }
            }
        }
        let mut stopped = false;
        'roots: for root in self.library_roots.clone() {
            let kind = self.library.kind;
            let excluded_folders = self.excluded_folders.clone();
            let walked =
                tokio::task::spawn_blocking(move || walk_media(&root, kind, &excluded_folders))
                    .await?;
            let (book_files, files): (Vec<_>, Vec<_>) =
                walked.into_iter().partition(|vf| match kind {
                    LibraryKind::Audiobooks | LibraryKind::Books => true,
                    LibraryKind::Mixed => has_ext(&vf.path, UNAMBIGUOUS_BOOK_EXTS),
                    _ => false,
                });
            let classified: Vec<_> = files.iter().map(|vf| self.classify(&vf.path)).collect();
            let mut probes = Prefetch::new(
                files
                    .iter()
                    .zip(&classified)
                    .filter(|(vf, c)| c.is_ok() && !self.is_unchanged(vf))
                    .map(|(vf, _)| vf.path.clone())
                    .collect(),
            );
            // Writes stay serial, in walk order. They and ffprobe's start-up bound a
            // cold scan, not the walk: about 5 ms a file, a quarter of it the FTS indexes.
            for (vf, classified) in files.into_iter().zip(classified) {
                if stop.is_cancelled() {
                    stopped = true;
                    break 'roots;
                }
                let probe = probes.take(&vf.path).await;
                match &classified {
                    Ok(Classified::Music(c)) => {
                        let fresh = probe.as_ref().and_then(|p| p.as_ref().ok());
                        let tags = self.music_tags(&vf.path, fresh);
                        self.claim_music_artwork(&vf.path, c, &tags);
                    }
                    Ok(c) => self.claim_artwork(&vf.path, c),
                    Err(_) => {}
                }
                if let Err(err) = self.handle_file(&vf, classified, probe).await {
                    tracing::warn!(path = ?vf.path, %err, "scan: file errored");
                    self.summary.errored += 1;
                }
            }
            if !book_files.is_empty() && self.scan_books(book_files, stop).await? {
                stopped = true;
                break 'roots;
            }
        }

        // Anything still in `existing` was not seen on disk, unless the scan
        // stopped before looking.
        let removed: Vec<MediaFile> = if stopped {
            tracing::info!(library = %self.library.id, "scan: stopped early");
            Vec::new()
        } else {
            self.existing.values().cloned().collect()
        };
        for mf in removed {
            let id = PluginEventId::default();
            let media_file = mf.id;
            match atomic(self.storage, |tx| {
                Box::pin(async move { tx.remove_scanned_media_file(library, media_file, id).await })
            })
            .await
            {
                Ok(Some((pruned, change))) => {
                    self.summary.removed += 1;
                    self.removed_works.extend(pruned.removed_works);
                    if let (Some(bus), Some(change)) = (&self.events, change) {
                        bus.emit(change.event(id, library));
                    }
                }
                Ok(None) => {}
                Err(err) => {
                    tracing::warn!(path = %mf.path, %err, "scan: failed to delete missing file");
                    self.summary.errored += 1;
                }
            }
        }

        // Artwork is cosmetic: never let it fail or count against the scan.
        if let Err(err) = self.reconcile_artwork().await {
            tracing::warn!(%err, "scan: artwork discovery failed");
        }
        if let Err(err) = self.extract_book_covers().await {
            tracing::warn!(%err, "scan: book covers not kept");
        }

        let event = ScanEvent {
            library_id: self.library.id,
            started_at: self.started_at,
            finished_at: Some(OffsetDateTime::now_utc()),
            added: self.summary.added,
            updated: self.summary.updated,
            removed: self.summary.removed,
            errored: self.summary.errored,
        };
        let changes = ScanChanges {
            added: sorted_ids(&self.added_works),
            updated: sorted_ids(&self.updated_works),
            removed: sorted_ids(&self.removed_works),
        };
        let id = PluginEventId::default();
        let published = self.storage.complete_scan(id, &event, &changes).await?;

        if published && let Some(bus) = &self.events {
            bus.emit(DomainEvent::ScanCompleted {
                id,
                library,
                library_name: self.library.name.clone(),
                added: u64::from(self.summary.added),
                updated: u64::from(self.summary.updated),
                removed: u64::from(self.summary.removed),
                added_works: changes.added,
                updated_works: changes.updated,
                removed_works: changes.removed,
            });
        }

        Ok(self.summary)
    }

    /// Whether `vf` is stored with the size and mtime it has on disk.
    fn is_unchanged(&self, vf: &MediaFileCandidate) -> bool {
        let (Some(prev), Ok(mtime)) = (
            vf.path.to_str().and_then(|p| self.existing.get(p)),
            vf.meta.modified(),
        ) else {
            return false;
        };
        prev.mtime == OffsetDateTime::from(mtime) && prev.size_bytes == vf.meta.len()
    }

    /// `probe` is `vf`'s, when it was probed ahead.
    async fn handle_file(
        &mut self,
        vf: &MediaFileCandidate,
        classified: anyhow::Result<Classified>,
        probe: Option<ProbeResult>,
    ) -> anyhow::Result<()> {
        let path_str = vf
            .path
            .to_str()
            .ok_or_else(|| anyhow::anyhow!("path is not valid UTF-8: {:?}", vf.path))?
            .to_string();

        let mtime: OffsetDateTime = vf.meta.modified()?.into();

        let unchanged = self.is_unchanged(vf);
        let existing_mf = self.existing.remove(&path_str);
        if unchanged {
            tracing::trace!(path = %path_str, "scan: unchanged");
            return Ok(());
        }
        self.write_file(vf, classified, probe, path_str, mtime, existing_mf)
            .await
    }

    /// Plan and apply the rows for a new or changed file.
    async fn write_file(
        &mut self,
        vf: &MediaFileCandidate,
        classified: anyhow::Result<Classified>,
        probe: Option<ProbeResult>,
        path_str: String,
        mtime: OffsetDateTime,
        existing_mf: Option<MediaFile>,
    ) -> anyhow::Result<()> {
        // Plan the writes (reads on the main connection), then apply
        // them in a single `atomic` block so a media-file failure
        // rolls back the work / edition we just created.
        let Some(plan) = self
            .plan_file_target(
                vf,
                classified?,
                probe,
                &path_str,
                mtime,
                existing_mf.as_ref(),
            )
            .await?
        else {
            tracing::trace!(path = %path_str, "scan: re-planned in place");
            return Ok(());
        };
        // A file whose target moved leaves its old edition behind; it and
        // any ancestry it leaves empty are pruned in the same transaction.
        let prior_edition = existing_mf.as_ref().map(|m| m.edition_id);
        // Use the file's committed publication decision for its new works too:
        // a library can become private after this plan is built.
        let new_works: Vec<_> = plan
            .writes
            .iter()
            .filter_map(|op| match op {
                WriteOp::Work(w) => Some((w.id, self.events.as_ref().map(|_| w.title.clone()))),
                _ => None,
            })
            .collect();
        let target_work = plan.work_id;
        let refreshed_works: Vec<WorkId> = plan
            .writes
            .iter()
            .filter_map(|op| match op {
                WriteOp::UpdateWork(w) => Some(w.id),
                _ => None,
            })
            .collect();
        let id = PluginEventId::default();
        let library = self.library.id;
        let planned_editions: Vec<EditionId> = plan
            .writes
            .iter()
            .filter_map(|op| match op {
                WriteOp::Edition(e) => Some(e.id),
                _ => None,
            })
            .collect();
        let committed = atomic(self.storage, |tx| {
            let writes = plan.writes;
            Box::pin(async move {
                let mut edition_aliases = HashMap::new();
                let mut pruned = Vec::new();
                let mut change = None;
                for op in writes {
                    match op {
                        WriteOp::Work(w) | WriteOp::UpdateWork(w) => tx.upsert_work(&w).await?,
                        WriteOp::MusicAlbum(album, info) => {
                            tx.set_music_album(album, &info).await?
                        }
                        WriteOp::MusicTrack(track, artists) => {
                            pruned.extend(tx.set_music_track(&track, &artists).await?);
                        }
                        WriteOp::FileTags(target, tags) => {
                            tx.replace_provider_tags(
                                target,
                                books::FILE_TAG_SOURCE,
                                &tags,
                                |_, _| None,
                            )
                            .await?;
                        }
                        WriteOp::PruneWork(work) => {
                            pruned.extend(tx.prune_work(work).await?.removed_works);
                        }
                        WriteOp::Edition(e) => {
                            let planned = e.id;
                            let actual = tx.upsert_edition(&e).await?;
                            edition_aliases.insert(planned, actual);
                        }
                        WriteOp::MediaFile(mut m) => {
                            if let Some(actual) = edition_aliases.get(&m.edition_id) {
                                m.edition_id = *actual;
                            }
                            change = tx.upsert_scanned_media_file(library, &m, id).await?;
                            if let Some(prior) = prior_edition
                                && prior != m.edition_id
                            {
                                pruned.extend(tx.prune_edition(prior).await?.removed_works);
                            }
                        }
                    }
                }
                Ok((edition_aliases, pruned, change))
            })
        })
        .await;
        reconcile_edition_cache(
            &mut self.edition_cache,
            &planned_editions,
            committed.as_ref().ok().map(|(aliases, _, _)| aliases),
        );
        let (_, pruned, change) = committed?;
        if !pruned.is_empty() {
            self.edition_cache
                .retain(|(work, _), _| !pruned.contains(work));
            self.removed_works.extend(pruned);
        }

        self.updated_works.extend(refreshed_works);
        if existing_mf.is_some() {
            self.summary.updated += 1;
            self.updated_works.insert(target_work);
            tracing::debug!(path = %path_str, "scan: updated");
        } else {
            self.summary.added += 1;
            tracing::debug!(path = %path_str, "scan: added");
        }
        for (work, title) in new_works {
            self.added_works.insert(work);
            if change.is_some()
                && let (Some(bus), Some(title)) = (&self.events, title)
            {
                bus.emit(DomainEvent::WorkAdded {
                    work,
                    library: self.library.id,
                    title,
                });
            }
        }
        if let (Some(bus), Some(change)) = (&self.events, change) {
            bus.emit(change.event(id, library));
        }
        Ok(())
    }

    async fn plan_file_target(
        &mut self,
        vf: &MediaFileCandidate,
        classified: Classified,
        probe: Option<ProbeResult>,
        path_str: &str,
        mtime: OffsetDateTime,
        existing: Option<&MediaFile>,
    ) -> anyhow::Result<Option<TargetPlan>> {
        let size_bytes = vf.meta.len();
        // An unchanged file is only here to be re-planned: keep its probe,
        // and skip it entirely when its target hasn't moved.
        let unchanged =
            existing.filter(|prev| prev.mtime == mtime && prev.size_bytes == size_bytes);
        let probe = match unchanged {
            Some(prev) => ProbeReport::deserialize(&prev.probe.0).ok(),
            // Best-effort probe. Failure to run ffprobe (binary missing,
            // timeout, parse error) is logged and the scan continues
            // without the codec/HDR fields.
            None => match probe {
                Some(probe) => probe,
                None => crate::ffprobe::probe_media_file(&vf.path, None).await,
            }
            .inspect_err(|err| tracing::warn!(path = %path_str, %err, "scan: ffprobe failed"))
            .ok(),
        };
        // Music is filed by what its tags say, so it's planned from the probe.
        let target = match classified {
            Classified::Movie(c) => self.plan_movie_from(c).await?,
            Classified::Episode(c) => self.plan_episode_from(c).await?,
            Classified::Music(c) => {
                let tags = crate::music_tags::MusicTags::read(
                    &probe.as_ref().map(|p| p.tags.clone()).unwrap_or_default(),
                );
                self.plan_music_from(c, &tags, &vf.path).await?
            }
            Classified::Photo(c) => self.plan_photo_from(c).await?,
        };
        let work_id = target.work_id;
        let edition_id = target.edition_id;
        let part_index = target.part_index;
        if unchanged
            .is_some_and(|prev| prev.edition_id == edition_id && prev.part_index == part_index)
        {
            return Ok(None);
        }

        let id = existing.map(|m| m.id).unwrap_or_default();
        // Keep the probe on the media row too (not just overlaid
        // onto the edition) so the stream session path can decide
        // direct-play vs. transcode without re-running ffprobe.
        let probe_json = probe
            .as_ref()
            .and_then(|p| serde_json::to_value(p).ok())
            .unwrap_or_else(|| serde_json::json!({}));
        let media = MediaFile {
            id,
            edition_id,
            path: path_str.to_string(),
            part_index,
            size_bytes,
            mtime,
            container: container_from_ext(&vf.path),
            probe: probe_json.into(),
            subtitle_tracks: if matches!(
                self.library.kind,
                LibraryKind::Movies | LibraryKind::Shows | LibraryKind::Mixed
            ) {
                let mut tracks = probe
                    .as_ref()
                    .map(crate::subtitles::embedded_tracks)
                    .unwrap_or_default();
                tracks.extend(crate::subtitles::discover_sidecars(&vf.path));
                tracks
            } else {
                Vec::new()
            },
        };
        // The work + edition rows are already in `plan_target.writes`; the
        // media file row is the only thing we always write per file.
        let mut writes = target.writes;
        if let Some(p) = probe {
            // Only populate the newly created edition's typed fields;
            // existing editions are re-probed on a future full rescan.
            for op in &mut writes {
                if let WriteOp::Edition(e) = op
                    && e.id == edition_id
                {
                    *e = populate_edition_from_probe(e.clone(), &p);
                }
            }
        }
        writes.push(WriteOp::MediaFile(media));
        Ok(Some(TargetPlan { work_id, writes }))
    }

    /// Decide what kind of item `path` is. Pure: no IO.
    fn classify(&self, path: &Path) -> anyhow::Result<Classified> {
        let roots = &self.library_roots;
        let episode = |path: &Path| {
            classify_episode(path, roots)
                .map(Classified::Episode)
                .ok_or_else(|| anyhow::anyhow!("can't classify episode: {path:?}"))
        };
        match self.library.kind {
            LibraryKind::Movies => classify_movie(path, roots)
                .map(Classified::Movie)
                .ok_or_else(|| anyhow::anyhow!("can't classify movie: {path:?}")),
            LibraryKind::Shows => episode(path),
            // A file the path says nothing of is still a track: its tags
            // name what it is.
            LibraryKind::Music => classify_music(path, roots)
                .or_else(|| loose_music(path))
                .map(Classified::Music)
                .ok_or_else(|| anyhow::anyhow!("can't classify music track: {path:?}")),
            LibraryKind::Photos => classify_photo(path, roots)
                .map(Classified::Photo)
                .ok_or_else(|| anyhow::anyhow!("can't classify photo: {path:?}")),
            LibraryKind::Mixed => {
                if !in_season_folder(path, roots)
                    && let Some(c) = classify_movie(path, roots)
                    && (c.parsed.year.is_some() || !c.parsed.title.is_empty())
                    && classify_episode(path, roots).is_none()
                {
                    return Ok(Classified::Movie(c));
                }
                episode(path)
            }
            other => Err(anyhow::anyhow!("unsupported library kind: {other:?}")),
        }
    }

    /// Record which directories may hold local artwork for `path`'s works.
    fn claim_artwork(&mut self, path: &Path, classified: &Classified) {
        let Some(parent) = path.parent() else {
            return;
        };
        let roots = &self.library_roots;
        let is_root = |dir: &Path| roots.iter().any(|r| r == dir);
        match classified {
            Classified::Movie(c) => {
                let key = movie_scan_key(self.library.id, &c.identity, roots);
                // A collection folder's own poster is the franchise's, not
                // any one movie's.
                let in_folder = matches!(c.identity, MovieIdentity::InFolder(_));
                if let Some(role) = ArtRole::movie(path, in_folder) {
                    self.art.add(parent, role, &key);
                }
            }
            Classified::Episode(c) => {
                let keys = EpisodeKeys::new(self.library.id, c);
                if let Some(role) = ArtRole::episode(path) {
                    self.art.add(parent, role, &keys.episode);
                }
                // Without a real season folder the classifier synthesises
                // one from the file's parent, which is then the show folder.
                // A special filed among a season's episodes takes none of
                // that season's artwork.
                let folder_season = c
                    .season_folder
                    .file_name()
                    .and_then(|n| n.to_str())
                    .and_then(parse_season_folder)
                    .map(|f| f.number);
                let show_dir = match folder_season {
                    Some(number) => {
                        if number == c.parsed.season {
                            self.art
                                .add(&c.season_folder, ArtRole::SeasonFolder, &keys.season);
                        }
                        c.season_folder.parent()
                    }
                    None => Some(c.season_folder.as_path()),
                };
                if let Some(show_dir) = show_dir.filter(|d| !is_root(d)) {
                    self.art.add(show_dir, ArtRole::ShowFolder, &keys.series);
                    self.art.add(
                        show_dir,
                        ArtRole::ShowFolderSeason {
                            number: c.parsed.season,
                        },
                        &keys.season,
                    );
                }
            }
            // Claimed with its tags, in `claim_music_artwork`.
            Classified::Music(_) => {}
            Classified::Photo(_) => {}
        }
    }

    /// Bring the `Local`-source `images` rows of every work seen this
    /// scan in line with the artwork on disk. A local row is only deleted
    /// when it points under a library root and no local candidate
    /// remains. Provider and generated rows are never touched; which
    /// source readers see is the library's artwork preference.
    async fn reconcile_artwork(&self) -> anyhow::Result<()> {
        if self.art.is_empty() {
            return Ok(());
        }
        let dirs = self.art.dirs();
        let listings =
            tokio::task::spawn_blocking(move || crate::artwork::list_art_dirs(dirs)).await?;
        let chosen = self.art.resolve(&listings);
        let ids = self.work_ids_by_key(&self.art.work_keys()).await?;
        let seen: HashSet<WorkId> = ids.values().copied().collect();

        let mut wanted: HashMap<(WorkId, ImageKind), String> = HashMap::new();
        for ((key, kind), path) in chosen {
            if let (Some(work), Some(path)) = (ids.get(&key), path.to_str()) {
                wanted.insert((*work, kind), path.to_string());
            }
        }

        let (mut written, mut removed) = (0u32, 0u32);
        let existing = self
            .storage
            .list_work_images_for_library(self.library.id)
            .await?;
        for image in existing {
            let ImageTarget::Work(work) = image.target else {
                continue;
            };
            if image.source != ImageSource::Local || !seen.contains(&work) {
                continue;
            }
            match wanted.remove(&(work, image.kind)) {
                Some(path) if path == image.path => {}
                Some(path) => written += u32::from(self.put_image(work, image.kind, path).await),
                None if self.under_library_root(&image.path) => {
                    match self
                        .storage
                        .delete_image(image.target, image.kind, ImageSource::Local)
                        .await
                    {
                        Ok(_) => removed += 1,
                        Err(err) => {
                            tracing::warn!(path = %image.path, %err, "scan: stale artwork not removed");
                        }
                    }
                }
                None => {}
            }
        }
        for ((work, kind), path) in wanted {
            written += u32::from(self.put_image(work, kind, path).await);
        }
        if written > 0 || removed > 0 {
            tracing::debug!(written, removed, "scan: local artwork reconciled");
        }
        Ok(())
    }

    /// Returns whether the row was written; failures are logged.
    async fn put_image(&self, work: WorkId, kind: ImageKind, path: String) -> bool {
        let image = Image {
            target: ImageTarget::Work(work),
            kind,
            source: ImageSource::Local,
            path,
            width: None,
            height: None,
            language: None,
            provider: None,
        };
        match self.storage.upsert_image(&image).await {
            Ok(()) => true,
            Err(err) => {
                tracing::warn!(path = %image.path, %err, "scan: artwork not recorded");
                false
            }
        }
    }

    fn under_library_root(&self, path: &str) -> bool {
        let path = Path::new(path);
        self.library_roots.iter().any(|r| path.starts_with(r))
    }

    /// Ids of this library's works carrying one of `keys` as their scan
    /// key, read in pages rather than one lookup per key.
    async fn work_ids_by_key(
        &self,
        keys: &HashSet<&str>,
    ) -> anyhow::Result<HashMap<String, WorkId>> {
        let mut out = HashMap::new();
        let mut cursor = None;
        loop {
            let page = self
                .storage
                .list_works(&ListWorksQuery {
                    library: Some(self.library.id),
                    recursive: true,
                    sort: SortOrder::DateAddedAsc,
                    limit: 500,
                    cursor,
                    ..Default::default()
                })
                .await?;
            for work in &page.items {
                if let Some(key) = work.scan_key.as_deref()
                    && keys.contains(key)
                {
                    out.insert(key.to_string(), work.id);
                }
            }
            cursor = page.next_cursor();
            if cursor.is_none() {
                return Ok(out);
            }
        }
    }

    async fn plan_movie_from(
        &mut self,
        classification: MovieClassification,
    ) -> anyhow::Result<PlannedTarget> {
        let scan_key = movie_scan_key(
            self.library.id,
            &classification.identity,
            &self.library_roots,
        );
        let (work_id, work_writes) = self
            .plan_work_node(
                &scan_key,
                WorkKind::Movie,
                title_or_fallback(&classification.parsed.title, "Unknown"),
                slugify(&classification.parsed.title),
                None,
                classification.parsed.year,
                None,
                None,
                None,
            )
            .await?;

        let edition_name = classification
            .parsed
            .edition
            .clone()
            .unwrap_or_else(|| "Default".to_string());
        let (edition_id, edition_write) = self.plan_edition(work_id, &edition_name).await?;

        let mut writes = work_writes;
        if let Some(edition) = edition_write {
            writes.push(WriteOp::Edition(edition));
        }
        Ok(PlannedTarget {
            work_id,
            edition_id,
            part_index: classification.parsed.part.unwrap_or(0),
            writes,
        })
    }

    async fn plan_photo_from(&mut self, c: PhotoClassification) -> anyhow::Result<PlannedTarget> {
        let key = format!(
            "fs:photo:{}:{}",
            self.library.id.into_uuid(),
            relative_slug(&c.path, &self.library_roots)
        );
        let (work_id, mut writes) = self
            .plan_work_node(
                &key,
                WorkKind::Photo,
                c.title.clone(),
                slugify(&c.title),
                None,
                c.year,
                None,
                None,
                None,
            )
            .await?;
        if let Some(release_date) = c.release_date {
            for write in &mut writes {
                if let WriteOp::Work(work) = write {
                    work.release_date = Some(release_date.clone());
                }
            }
        }
        let (edition_id, edition_write) = self.plan_edition(work_id, "Default").await?;
        if let Some(edition) = edition_write {
            writes.push(WriteOp::Edition(edition));
        }
        Ok(PlannedTarget {
            work_id,
            edition_id,
            part_index: 0,
            writes,
        })
    }

    async fn plan_episode_from(
        &mut self,
        c: EpisodeClassification,
    ) -> anyhow::Result<PlannedTarget> {
        let keys = EpisodeKeys::new(self.library.id, &c);
        let (series_id, series_writes) = self
            .plan_work_node(
                &keys.series,
                WorkKind::Series,
                c.parsed.show.clone(),
                slugify(&c.parsed.show),
                None,
                c.parsed.show_year,
                None,
                None,
                None,
            )
            .await?;

        let season_title = format!("Season {}", c.parsed.season);
        let season_sort = slugify(&season_title);
        let (season_id, season_writes) = self
            .plan_work_node(
                &keys.season,
                WorkKind::Season,
                season_title,
                season_sort,
                Some(series_id),
                None,
                Some(c.parsed.season as i32),
                None,
                None,
            )
            .await?;

        let episode_title = match (&c.parsed.title, c.parsed.episode_end) {
            (Some(t), _) => t.clone(),
            (None, Some(end)) => format!("Episodes {}–{end}", c.parsed.episode),
            (None, None) => format!("Episode {}", c.parsed.episode),
        };
        let episode_sort = slugify(&episode_title);
        let (episode_id, episode_writes) = self
            .plan_work_node(
                &keys.episode,
                WorkKind::Episode,
                episode_title,
                episode_sort,
                Some(season_id),
                None,
                Some(c.parsed.episode as i32),
                c.parsed.episode_end.map(|e| e as i32),
                Some(c.parsed.season as i32),
            )
            .await?;

        let (edition_id, edition_write) = self.plan_edition(episode_id, "Default").await?;

        let mut writes = Vec::new();
        writes.extend(series_writes);
        writes.extend(season_writes);
        writes.extend(episode_writes);
        if let Some(e) = edition_write {
            writes.push(WriteOp::Edition(e));
        }
        Ok(PlannedTarget {
            work_id: episode_id,
            edition_id,
            part_index: 0,
            writes,
        })
    }

    /// Returns `(work_id, writes)`. `writes` is empty when the work already
    /// exists and no write is needed.
    #[allow(clippy::too_many_arguments)]
    async fn plan_work_node(
        &self,
        key: &str,
        kind: WorkKind,
        title: String,
        sort_title: String,
        parent: Option<WorkId>,
        year: Option<i32>,
        index_number: Option<i32>,
        index_end: Option<i32>,
        parent_index: Option<i32>,
    ) -> anyhow::Result<(WorkId, Vec<WriteOp>)> {
        if let Some(existing) = self.find_work_by_key(key).await? {
            // Reuse an existing Work as-is. The scanner deliberately does NOT
            // touch its metadata_status — once a provider or a user has
            // escalated it past Unconfirmed, a rescan must not silently
            // downgrade it back to filesystem heuristics.
            return Ok((existing.id, Vec::new()));
        }
        let now = OffsetDateTime::now_utc();
        let work = Work {
            id: WorkId::new(),
            kind,
            parent_id: parent,
            library_id: self.library.id,
            title,
            sort_title,
            year,
            release_date: None,
            overview: None,
            external_ids: Vec::new(),
            index_number,
            index_end,
            parent_index,
            // Filesystem-derived. A provider or a user has to escalate this.
            metadata_status: MetadataStatus::Unconfirmed,
            tagline: None,
            original_title: None,
            community_rating: None,
            locked_fields: vec![],
            metadata_provider: None,
            scan_key: Some(key.to_string()),
            added_at: now,
            updated_at: now,
        };
        let id = work.id;
        Ok((id, vec![WriteOp::Work(work)]))
    }

    async fn find_work_by_key(&self, key: &str) -> anyhow::Result<Option<Work>> {
        Ok(self.storage.work_by_scan_key(key).await?)
    }

    /// Returns `(edition_id, write)`. `write` is `None` when the edition
    /// already exists and no write is needed.
    async fn plan_edition(
        &mut self,
        work_id: WorkId,
        name: &str,
    ) -> anyhow::Result<(EditionId, Option<Edition>)> {
        let cache_key = (work_id, name.to_string());
        if let Some(id) = self.edition_cache.get(&cache_key) {
            return Ok((*id, None));
        }
        let editions = self.storage.editions_for_work(work_id).await?;
        if let Some(found) = editions.iter().find(|e| e.name == name) {
            self.edition_cache.insert(cache_key, found.id);
            return Ok((found.id, None));
        }
        let edition = Edition {
            chapters_source: Default::default(),
            id: EditionId::new(),
            work_id,
            name: name.to_string(),
            runtime_ms: None,
            chapters: vec![],
        };
        let id = edition.id;
        self.edition_cache.insert(cache_key, id);
        Ok((id, Some(edition)))
    }
}

/// Keep `edition_cache` pointing at rows that exist: after a commit,
/// replace planned IDs with the IDs `upsert_edition` actually used (a
/// concurrent writer may own the `(work, name)` row); after a rollback,
/// forget the plan's never-written editions.
fn reconcile_edition_cache(
    cache: &mut HashMap<(WorkId, String), EditionId>,
    planned: &[EditionId],
    committed: Option<&HashMap<EditionId, EditionId>>,
) {
    match committed {
        Some(aliases) => {
            for id in cache.values_mut() {
                if let Some(actual) = aliases.get(id) {
                    *id = *actual;
                }
            }
        }
        None => cache.retain(|_, id| !planned.contains(id)),
    }
}

struct PlannedTarget {
    /// The work the file lands under (the movie, or the episode for
    /// shows). The scan's `updated_works` event list is built from it.
    work_id: WorkId,
    edition_id: EditionId,
    part_index: u32,
    writes: Vec<WriteOp>,
}

struct TargetPlan {
    work_id: WorkId,
    writes: Vec<WriteOp>,
}

enum Classified {
    Movie(MovieClassification),
    Episode(EpisodeClassification),
    Music(MusicClassification),
    Photo(PhotoClassification),
}

enum WriteOp {
    /// A work new to the library.
    Work(Work),
    /// A work already stored, changed.
    UpdateWork(Work),
    Edition(Edition),
    MediaFile(MediaFile),
    MusicAlbum(WorkId, noflex_storage::music::MusicAlbum),
    MusicTrack(
        noflex_storage::music::MusicTrack,
        Vec<noflex_storage::music::TrackArtist>,
    ),
    /// The file's own tags for a work, replacing what the file said before.
    FileTags(
        noflex_core::TagTarget,
        Vec<noflex_storage::domain::ProviderTag>,
    ),
    /// A work that may have been left empty.
    PruneWork(WorkId),
}

/// What a probed file says about its whole edition: how long it runs and its
/// chapters, for an edition without them. The rest is true of that file alone,
/// and stays on it.
fn populate_edition_from_probe(mut edition: Edition, probe: &ProbeReport) -> Edition {
    if edition.runtime_ms.is_none() {
        edition.runtime_ms = probe.duration_ms.and_then(|ms| i64::try_from(ms).ok());
    }
    if edition.chapters.is_empty() {
        edition.chapters = probe
            .chapters
            .iter()
            .map(|c| Chapter {
                position_ms: c.start_ms,
                title: c.title.clone(),
            })
            .collect();
    }
    edition
}

fn container_from_ext(path: &std::path::Path) -> Option<String> {
    path.extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
}

/// Slugified relative path from the deepest library root that contains the
/// target. Falls back to the raw target if no root matches (shouldn't
/// happen in practice, but it keeps the function total).
fn relative_slug(target: &std::path::Path, roots: &[PathBuf]) -> String {
    let rel = roots
        .iter()
        .filter(|r| target.starts_with(r))
        .max_by_key(|r| r.as_os_str().len())
        .and_then(|r| target.strip_prefix(r).ok())
        .unwrap_or(target);
    slugify(&rel.to_string_lossy())
}

fn movie_scan_key(library_id: LibraryId, identity: &MovieIdentity, roots: &[PathBuf]) -> String {
    let lib_uuid = library_id.into_uuid();
    match identity {
        MovieIdentity::InFolder(p) => {
            format!("fs:movie:{lib_uuid}:folder:{}", relative_slug(p, roots))
        }
        MovieIdentity::InCollection { folder, movie } => format!(
            "fs:movie:{lib_uuid}:collection:{}:{}",
            relative_slug(folder, roots),
            slugify(movie)
        ),
        MovieIdentity::Bare { movie } => format!("fs:movie:{lib_uuid}:bare:{}", slugify(movie)),
    }
}

/// Scan keys of the series / season / episode works an episode file
/// lands under. None depends on the season folder, so every file of an
/// episode is a version of one work wherever it sits; a multi-episode
/// file keys its range and stays apart from the single episodes.
struct EpisodeKeys {
    series: String,
    season: String,
    episode: String,
}

impl EpisodeKeys {
    fn new(library_id: LibraryId, c: &EpisodeClassification) -> Self {
        let lib_uuid = library_id.into_uuid();
        let show_slug = slugify(&c.parsed.show);
        let season = c.parsed.season;
        let episode_range_slug = match c.parsed.episode_end {
            Some(end) => format!("{}-{end}", c.parsed.episode),
            None => format!("{}", c.parsed.episode),
        };
        Self {
            series: format!("fs:series:{lib_uuid}:{show_slug}"),
            season: format!("fs:season:{lib_uuid}:{show_slug}:{season}"),
            episode: format!("fs:episode:{lib_uuid}:{show_slug}:{season}:{episode_range_slug}"),
        }
    }
}

/// Scan keys of the artist / album / track works a music file lands under.
/// A track whose path follows no layout: just its own name, under the
/// folder it sits in, for its tags to file properly.
fn loose_music(path: &Path) -> Option<MusicClassification> {
    let stem = path.file_stem()?.to_str()?;
    let dir = path.parent()?.to_path_buf();
    Some(MusicClassification {
        artist: String::new(),
        album: String::new(),
        track: stem.trim().to_string(),
        track_number: None,
        artist_path: dir.clone(),
        album_path: dir,
        track_path: path.with_extension(""),
    })
}

fn title_or_fallback(title: &str, fallback: &str) -> String {
    if title.is_empty() {
        fallback.to_string()
    } else {
        title.to_string()
    }
}

/// Drain a work-id set into a sorted vec so the `ScanCompleted` wire
/// shape is deterministic (UUIDv7 sorts by creation time).
fn sorted_ids(ids: &HashSet<WorkId>) -> Vec<WorkId> {
    let mut v: Vec<WorkId> = ids.iter().copied().collect();
    v.sort_by_key(|id| id.into_uuid());
    v
}

pub(crate) async fn run(
    storage: &dyn Storage,
    library: LibraryId,
    events: Option<&DomainEventBus>,
    image_dir: Option<&Path>,
    stop: &CancellationToken,
) -> anyhow::Result<ScanSummary> {
    let lock = {
        let mut locks = SCAN_LOCKS.lock().await;
        locks
            .entry(library)
            .or_insert_with(|| Arc::new(Mutex::new(())))
            .clone()
    };
    // Stopped while queued behind another scan of the library, it never
    // starts.
    let _scan_guard = tokio::select! {
        guard = lock.lock_owned() => guard,
        () = stop.cancelled() => return Ok(ScanSummary::default()),
    };
    let run = ScanRun::new(storage, library, events, image_dir).await?;
    run.run(stop).await
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use noflex_core::{DomainEventBus, EditionId, UserId, UserRole, WorkId};
    use noflex_storage::{
        Storage,
        domain::{DurableTopic, Edition, Library, LibraryKind, User},
        photos::PhotoLibrary,
    };
    use noflex_storage_turso::TursoStore;
    use noflex_transcoder::probe::{ChapterProbe, ProbeReport};
    use time::OffsetDateTime;
    use tokio_util::sync::CancellationToken;

    use super::{ScanRun, populate_edition_from_probe, reconcile_edition_cache};

    #[tokio::test]
    async fn scan_notifications_use_current_library_scope() {
        let store = TursoStore::open_temp().await.unwrap();
        store.migrate().await.unwrap();
        let owner = UserId::new();
        let now = OffsetDateTime::now_utc();
        store
            .upsert_user(&User {
                id: owner,
                username: "photo-scan-owner".into(),
                display_name: None,
                password_hash: String::new(),
                is_admin: false,
                role: UserRole::User,
                created_at: now,
                avatar_updated_at: None,
                has_pin: false,
                browses_people: false,
            })
            .await
            .unwrap();

        for managed in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            std::fs::write(dir.path().join("Test Movie.mkv"), b"test file").unwrap();
            let mut library = Library {
                kind: LibraryKind::Movies,
                paths: vec![dir.path().to_str().unwrap().into()],
                ..Default::default()
            };
            store.upsert_library(&library).await.unwrap();
            let bus = DomainEventBus::default();
            let mut rx = bus.subscribe();
            let run = ScanRun::new(&store, library.id, Some(&bus), None)
                .await
                .unwrap();
            if managed {
                store
                    .create_photo_library(
                        &library,
                        &PhotoLibrary {
                            library_id: library.id,
                            owner_id: owner,
                            default_fidelity: Default::default(),
                            original_grace_days: None,
                            pregenerate_previews: false,
                            encrypted: false,
                            created_at: now,
                            saver_format: Default::default(),
                            saver_max_megapixels: None,
                            video_encoding: None,
                            video_effort: Default::default(),
                        },
                    )
                    .await
                    .unwrap();
            } else {
                library.kind = LibraryKind::Photos;
                store.upsert_library(&library).await.unwrap();
            }
            let summary = run.run(&CancellationToken::new()).await.unwrap();
            assert_eq!(
                summary.added, 1,
                "the stale scan still writes its catalog rows"
            );
            assert!(matches!(
                rx.try_recv(),
                Err(tokio::sync::broadcast::error::TryRecvError::Empty)
            ));
            for topic in DurableTopic::ALL {
                assert!(
                    store
                        .claim_plugin_event("scan-privacy", topic, now)
                        .await
                        .unwrap()
                        .is_none()
                );
            }
        }
    }

    #[test]
    fn a_probe_gives_a_new_edition_its_runtime_and_chapters() {
        let edition = Edition {
            chapters_source: Default::default(),
            id: EditionId::new(),
            work_id: WorkId::new(),
            name: "Default".into(),
            runtime_ms: None,
            chapters: vec![],
        };
        let chapter = |start_ms, title: &str| ChapterProbe {
            start_ms,
            title: Some(title.into()),
        };
        let probe = ProbeReport {
            duration_ms: Some(1_400_000),
            chapters: vec![
                chapter(0, "Opening"),
                chapter(85_000, "Episode"),
                chapter(1_300_000, "End Credits"),
            ],
            ..Default::default()
        };
        let edition = populate_edition_from_probe(edition, &probe);
        assert_eq!(edition.runtime_ms, Some(1_400_000));
        let chapters: Vec<_> = edition
            .chapters
            .iter()
            .map(|c| (c.position_ms, c.title.as_deref()))
            .collect();
        assert_eq!(
            chapters,
            [
                (0, Some("Opening")),
                (85_000, Some("Episode")),
                (1_300_000, Some("End Credits"))
            ]
        );
    }

    #[test]
    fn committed_aliases_replace_planned_edition_ids() {
        let work = WorkId::new();
        let (planned, actual, other) = (EditionId::new(), EditionId::new(), EditionId::new());
        let mut cache = HashMap::from([
            ((work, "Theatrical".to_owned()), planned),
            ((work, "Director's Cut".to_owned()), other),
        ]);
        let aliases = HashMap::from([(planned, actual)]);
        reconcile_edition_cache(&mut cache, &[planned], Some(&aliases));
        assert_eq!(cache[&(work, "Theatrical".to_owned())], actual);
        assert_eq!(cache[&(work, "Director's Cut".to_owned())], other);
    }

    #[test]
    fn rollback_evicts_only_the_failed_plan() {
        let work = WorkId::new();
        let (planned, kept) = (EditionId::new(), EditionId::new());
        let mut cache = HashMap::from([
            ((work, "Theatrical".to_owned()), planned),
            ((work, "Extended".to_owned()), kept),
        ]);
        reconcile_edition_cache(&mut cache, &[planned], None);
        assert!(!cache.contains_key(&(work, "Theatrical".to_owned())));
        assert_eq!(cache[&(work, "Extended".to_owned())], kept);
    }
}
