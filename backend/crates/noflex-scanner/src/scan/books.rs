// SPDX-License-Identifier: AGPL-3.0-only
//
// The book pass of a scan. A book is written whole, in one transaction, as
// its parts' order, its runtime and its chapters depend on every file of it:
// the files are grouped first (`book_layout`), probed ahead in that order,
// and each book that changed is planned from all of them at once.
//
// What the files say (an ebook's own metadata, the container tags, the
// sidecars) fills a work only while no provider has matched it: after
// that, the provider's word stands and the files only add identifiers and
// fill gaps in the edition.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use noflex_core::{
    DomainEvent, EditionId, ExternalId, ImageKind, MetadataStatus, TagTarget, WorkField, WorkId,
    WorkKind,
};
use noflex_storage::{
    domain::{
        Chapter, ChaptersSource, Edition, EditionBook, Image, ImageSource, ImageTarget, MediaFile,
        PUBLISHER_TAG_NAMESPACE, PluginEventId, ProviderTag, SERIES_TAG_NAMESPACE, Work,
    },
    store::atomic,
};
use noflex_transcoder::probe::{ChapterProbe, ProbeReport};
use serde::Deserialize;
use time::OffsetDateTime;
use tokio_util::sync::CancellationToken;

use super::{ScanRun, container_from_ext};
use crate::{
    artwork::ArtRole,
    book_layout::{AUDIOBOOK_EXTS, BookGroup, EBOOK_EXTS, disc_folder, group_books, has_ext},
    books::{self, BookInfo, Role},
    parser::slugify,
    prefetch::Prefetch,
    walker::MediaFileCandidate,
};

/// Where a book's files are credited from, beside providers' own: the
/// store replaces every `provider:*` assignment in the namespaces a
/// provider's answer names, so a match takes over from the files there.
pub(crate) const FILE_TAG_SOURCE: &str = "provider:file";
/// The most subjects a book's files may make genres of: Calibre libraries
/// carry dozens of shelf names.
const MAX_GENRES: usize = 8;
/// The ebook formats whose own metadata is read, in the order a book's
/// formats are trusted.
const EMBEDDED_ORDER: [&str; 5] = ["epub", "azw3", "mobi", "cbz", "pdf"];
/// The most of an attached picture ffmpeg may hand over.
const MAX_ATTACHED_PICTURE: usize = 20 * 1024 * 1024;

/// One file of a book, read.
struct Part {
    candidate: MediaFileCandidate,
    path: String,
    mtime: OffsetDateTime,
    existing: Option<MediaFile>,
    changed: bool,
    probe: Option<ProbeReport>,
}

impl Part {
    fn tag(&self, keys: &[&str]) -> Option<&str> {
        let tags = &self.probe.as_ref()?.tags;
        keys.iter()
            .find_map(|key| tags.get(*key))
            .map(String::as_str)
    }

    /// The leading number of a `3/12` tag.
    fn number(&self, keys: &[&str]) -> Option<u32> {
        self.tag(keys)?.split('/').next()?.trim().parse().ok()
    }

    fn disc(&self) -> u32 {
        self.number(&["disc", "discnumber", "disk"])
            .or_else(|| {
                let folder = self.candidate.path.parent()?.file_name()?.to_str()?;
                disc_folder(folder)
            })
            .unwrap_or(0)
    }

    fn narrators(&self) -> String {
        self.probe
            .as_ref()
            .map(|p| books::from_tags(&p.tags))
            .map(|info| info.names(Role::Narrator).collect::<Vec<_>>().join(", "))
            .unwrap_or_default()
    }
}

/// Where a book's cover sits inside its files.
pub(super) enum EmbeddedCover {
    Epub { path: PathBuf, entry: String },
    Audio { path: PathBuf },
}

impl ScanRun<'_> {
    /// Scan `files`, one root's books in walk order. Returns whether `stop`
    /// ended it before every book was seen.
    pub(super) async fn scan_books(
        &mut self,
        files: Vec<MediaFileCandidate>,
        stop: &CancellationToken,
    ) -> anyhow::Result<bool> {
        let paths: Vec<PathBuf> = files.iter().map(|f| f.path.clone()).collect();
        let groups = group_books(&paths, &self.library_roots, self.library.id);
        let mut candidates: HashMap<PathBuf, MediaFileCandidate> =
            files.into_iter().map(|f| (f.path.clone(), f)).collect();
        let probes = groups
            .iter()
            .flat_map(|g| &g.files)
            .filter(|path| {
                has_ext(path, AUDIOBOOK_EXTS)
                    && candidates.get(*path).is_some_and(|f| !self.is_unchanged(f))
            })
            .cloned()
            .collect();
        let mut probes = Prefetch::new(probes);
        for group in groups {
            if stop.is_cancelled() {
                return Ok(true);
            }
            self.claim_book_artwork(&group);
            let mut parts = Vec::with_capacity(group.files.len());
            for path in &group.files {
                let Some(candidate) = candidates.remove(path) else {
                    continue;
                };
                let probe = probes.take(path).await;
                match self.read_part(candidate, probe).await {
                    Ok(part) => parts.push(part),
                    Err(err) => {
                        tracing::warn!(?path, %err, "scan: book file errored");
                        self.summary.errored += 1;
                    }
                }
            }
            if let Err(err) = self.write_book(&group, parts).await {
                tracing::warn!(book = %group.key, %err, "scan: book errored");
                self.summary.errored += 1;
            }
        }
        Ok(false)
    }

    fn claim_book_artwork(&mut self, group: &BookGroup) {
        match &group.dir {
            Some(dir) => self.art.add(dir, ArtRole::BookFolder, &group.key),
            None => {
                for file in &group.files {
                    if let Some(stem) = file.file_stem().and_then(|s| s.to_str()) {
                        let role = ArtRole::BookFile {
                            stem: stem.to_lowercase(),
                        };
                        self.art.add(&group.parent, role, &group.key);
                    }
                }
            }
        }
    }

    /// `candidate` with its stored row and, for audio, its probe: the one
    /// stored while the file is unchanged, else `probe` or a fresh one.
    async fn read_part(
        &mut self,
        candidate: MediaFileCandidate,
        probe: Option<crate::prefetch::ProbeResult>,
    ) -> anyhow::Result<Part> {
        let path = candidate
            .path
            .to_str()
            .ok_or_else(|| anyhow::anyhow!("path is not valid UTF-8: {:?}", candidate.path))?
            .to_string();
        let mtime: OffsetDateTime = candidate.meta.modified()?.into();
        let changed = !self.is_unchanged(&candidate);
        let existing = self.existing.remove(&path);
        let probe = if !has_ext(&candidate.path, AUDIOBOOK_EXTS) {
            None
        } else if let Some(prev) = existing.as_ref().filter(|_| !changed) {
            ProbeReport::deserialize(&prev.probe.0).ok()
        } else {
            match probe {
                Some(probe) => probe,
                None => crate::ffprobe::probe_media_file(&candidate.path, None).await,
            }
            .inspect_err(|err| tracing::warn!(path = %path, %err, "scan: ffprobe failed"))
            .ok()
        };
        Ok(Part {
            candidate,
            path,
            mtime,
            existing,
            changed,
            probe,
        })
    }

    /// Whether `parts` are stored just as they are: none new or changed, and
    /// no other file left in their editions.
    fn book_unchanged(&self, parts: &[Part]) -> bool {
        if parts.iter().any(|p| p.changed || p.existing.is_none()) {
            return false;
        }
        let mut seen: HashMap<EditionId, usize> = HashMap::new();
        for part in parts {
            if let Some(existing) = &part.existing {
                *seen.entry(existing.edition_id).or_default() += 1;
            }
        }
        seen.iter()
            .all(|(edition, count)| self.stored_per_edition.get(edition) == Some(count))
    }

    /// Plan and write `group`'s work, editions and files in one transaction.
    async fn write_book(&mut self, group: &BookGroup, mut parts: Vec<Part>) -> anyhow::Result<()> {
        if parts.is_empty() || self.book_unchanged(&parts) {
            return Ok(());
        }
        let info = self.read_book_info(group, &parts).await;

        // The work.
        let existing_work = self.find_work_by_key(&group.key).await?;
        let new_work = existing_work.is_none();
        let mut work = match existing_work {
            Some(work) => work,
            None => {
                let (_, writes) = self
                    .plan_work_node(
                        &group.key,
                        group.kind,
                        group.title.clone(),
                        slugify(&group.title),
                        None,
                        group.year,
                        None,
                        None,
                        None,
                    )
                    .await?;
                writes
                    .into_iter()
                    .find_map(|op| match op {
                        super::WriteOp::Work(work) => Some(work),
                        _ => None,
                    })
                    .ok_or_else(|| anyhow::anyhow!("no work planned for {}", group.key))?
            }
        };
        let from_files = work.metadata_status == MetadataStatus::Unconfirmed;
        if from_files {
            fill_work(&mut work, &info);
        }
        // What the files say identifies them: the standards, and a Project
        // Gutenberg number from the ebook's own source URL, in the namespace
        // a Gutenberg provider reads.
        for (namespace, value) in [
            (noflex_core::external_id::ISBN, &info.isbn),
            (noflex_core::external_id::ASIN, &info.asin),
            ("gutenberg", &info.gutenberg),
        ] {
            if let Some(id) = value
                .as_ref()
                .and_then(|value| ExternalId::new(namespace, value.clone()).normalized())
                && !work.external_ids.contains(&id)
            {
                work.external_ids.push(id);
            }
        }
        work.updated_at = OffsetDateTime::now_utc();

        // The editions: a recording per narrator where several sit together.
        let narrators: Vec<String> = parts.iter().map(Part::narrators).collect();
        let mut distinct = narrators.clone();
        distinct.sort();
        distinct.dedup();
        let by_narrator = group.kind == WorkKind::AudioBook
            && distinct.len() > 1
            && distinct.iter().all(|n| !n.is_empty());
        let stored_editions = if new_work {
            Vec::new()
        } else {
            self.storage.editions_for_work(work.id).await?
        };
        let mut editions: Vec<(Edition, Vec<Part>)> = Vec::new();
        for (part, narrator) in parts.drain(..).zip(narrators) {
            let name = if by_narrator {
                narrator
            } else {
                "Default".to_string()
            };
            if let Some((_, members)) = editions.iter_mut().find(|(e, _)| e.name == name) {
                members.push(part);
                continue;
            }
            let edition = match stored_editions.iter().find(|e| e.name == name) {
                Some(edition) => edition.clone(),
                None => {
                    let (id, planned) = self.plan_edition(work.id, &name).await?;
                    match planned {
                        Some(edition) => edition,
                        None => self
                            .storage
                            .get_edition(id)
                            .await?
                            .ok_or_else(|| anyhow::anyhow!("edition {id} vanished"))?,
                    }
                }
            };
            editions.push((edition, vec![part]));
        }

        let mut books = Vec::with_capacity(editions.len());
        for (edition, members) in &mut editions {
            order_parts(members);
            edition.work_id = work.id;
            if group.kind == WorkKind::AudioBook {
                let durations: Option<Vec<u64>> = members
                    .iter()
                    .map(|p| p.probe.as_ref().and_then(|p| p.duration_ms))
                    .collect();
                edition.runtime_ms = durations
                    .map(|d| d.iter().sum::<u64>())
                    .and_then(|ms| i64::try_from(ms).ok());
                if edition.chapters_source == ChaptersSource::File {
                    edition.chapters = book_chapters(members);
                }
            }
            let mut book = EditionBook {
                subtitle: info.subtitle.clone(),
                publisher: info.publisher.clone(),
                language: info.language.clone(),
                release_date: info.date.clone(),
                abridged: info.abridged,
                isbn: info.isbn.clone(),
                asin: info.asin.clone(),
                format: book_format(group.kind, members),
                ..Default::default()
            };
            if !from_files && let Some(stored) = self.storage.edition_book(edition.id).await? {
                book = book.overlaid(&stored);
            }
            books.push(book);
        }

        let tags = if from_files {
            file_tags(&info, &work.locked_fields)
        } else {
            Vec::new()
        };
        let cover = embedded_cover(group, &info, &editions);

        // One transaction for all of it.
        let library = self.library.id;
        let mut files = Vec::new();
        let mut priors = Vec::new();
        let mut planned_editions = Vec::new();
        let mut added = 0;
        let mut updated = 0;
        for (edition, members) in &editions {
            planned_editions.push(edition.id);
            for (index, part) in members.iter().enumerate() {
                let part_index = u32::try_from(index).unwrap_or(u32::MAX);
                let moved = part
                    .existing
                    .as_ref()
                    .is_none_or(|e| e.edition_id != edition.id || e.part_index != part_index);
                if !part.changed && !moved {
                    continue;
                }
                match &part.existing {
                    None => added += 1,
                    Some(existing) => {
                        updated += 1;
                        if existing.edition_id != edition.id {
                            priors.push(existing.edition_id);
                        }
                    }
                }
                files.push(MediaFile {
                    id: part.existing.as_ref().map(|e| e.id).unwrap_or_default(),
                    edition_id: edition.id,
                    path: part.path.clone(),
                    part_index,
                    size_bytes: part.candidate.meta.len(),
                    mtime: part.mtime,
                    container: container_from_ext(&part.candidate.path),
                    probe: part
                        .probe
                        .as_ref()
                        .and_then(|p| serde_json::to_value(p).ok())
                        .unwrap_or_else(|| serde_json::json!({}))
                        .into(),
                    subtitle_tracks: Vec::new(),
                });
            }
        }
        let editions_to_write: Vec<(Edition, EditionBook)> =
            editions.iter().map(|(e, _)| e.clone()).zip(books).collect();
        let work_to_write = work.clone();
        let committed = atomic(self.storage, |tx| {
            Box::pin(async move {
                tx.upsert_work(&work_to_write).await?;
                let mut aliases = HashMap::new();
                for (edition, book) in &editions_to_write {
                    let actual = tx.upsert_edition(edition).await?;
                    aliases.insert(edition.id, actual);
                    tx.set_edition_book(actual, book).await?;
                }
                let mut changes = Vec::new();
                for mut file in files {
                    if let Some(actual) = aliases.get(&file.edition_id) {
                        file.edition_id = *actual;
                    }
                    // Each file's occurrence is an event of its own.
                    let id = PluginEventId::default();
                    if let Some(change) = tx.upsert_scanned_media_file(library, &file, id).await? {
                        changes.push((id, change));
                    }
                }
                let mut pruned = Vec::new();
                for prior in priors {
                    if !aliases.values().any(|actual| *actual == prior) {
                        pruned.extend(tx.prune_edition(prior).await?.removed_works);
                    }
                }
                if !tags.is_empty() {
                    tx.replace_provider_tags(
                        TagTarget::Work(work_to_write.id),
                        FILE_TAG_SOURCE,
                        &tags,
                        |_, _| None,
                    )
                    .await?;
                }
                Ok((aliases, pruned, changes))
            })
        })
        .await;
        super::reconcile_edition_cache(
            &mut self.edition_cache,
            &planned_editions,
            committed.as_ref().ok().map(|(aliases, _, _)| aliases),
        );
        let (_, pruned, changes) = committed?;
        if !pruned.is_empty() {
            self.edition_cache
                .retain(|(work, _), _| !pruned.contains(work));
            self.removed_works.extend(pruned);
        }
        self.summary.added += added;
        self.summary.updated += updated;
        if new_work {
            self.added_works.insert(work.id);
        } else {
            self.updated_works.insert(work.id);
        }
        if let Some(bus) = &self.events {
            if new_work && !changes.is_empty() {
                bus.emit(DomainEvent::WorkAdded {
                    work: work.id,
                    library,
                    title: work.title.clone(),
                });
            }
            for (id, change) in changes {
                bus.emit(change.event(id, library));
            }
        }
        if let Some(cover) = cover {
            self.book_covers.push((work.id, cover));
        }
        tracing::debug!(book = %group.key, added, updated, "scan: book written");
        Ok(())
    }

    /// What `group`'s files say, best source first: the sidecars in its own
    /// folder, then what's inside its files, then where they sit.
    async fn read_book_info(&self, group: &BookGroup, parts: &[Part]) -> BookInfo {
        let sidecars = match &group.dir {
            Some(dir) => {
                let dir = dir.clone();
                tokio::task::spawn_blocking(move || books::read_sidecars(&dir))
                    .await
                    .unwrap_or_default()
            }
            None => BookInfo::default(),
        };
        let embedded = if group.kind == WorkKind::Book {
            // One format of a book read at a time, best described first: an
            // EPUB's package document is the fullest and most often curated,
            // a Kindle file's EXTH next, then a comic's ComicInfo; a PDF's
            // metadata is the most often a tool's leftover, so it only
            // fills what the others leave out.
            let mut embedded = BookInfo::default();
            for ext in EMBEDDED_ORDER {
                let Some(part) = parts.iter().find(|p| has_ext(&p.candidate.path, &[ext])) else {
                    continue;
                };
                let path = part.candidate.path.clone();
                let read = tokio::task::spawn_blocking(move || match ext {
                    "epub" => books::read_epub(&path),
                    "azw3" | "mobi" => books::read_mobi(&path),
                    "cbz" => books::read_cbz(&path),
                    _ => books::read_pdf(&path),
                })
                .await
                .map_err(std::io::Error::other)
                .and_then(|read| read)
                .inspect_err(
                    |err| tracing::debug!(path = %part.path, %err, "scan: book metadata unreadable"),
                )
                .unwrap_or_default();
                embedded = embedded.or(read);
            }
            embedded
        } else {
            let mut tags = parts
                .iter()
                .find_map(|p| p.probe.as_ref())
                .map(|p| books::from_tags(&p.tags))
                .unwrap_or_default();
            // A part's `title` is the part's, unless the book is one file.
            let album = parts.iter().any(|p| p.tag(&["album"]).is_some());
            if parts.len() > 1 && !album {
                tags.title = None;
            }
            tags
        };
        let mut path = BookInfo {
            title: Some(group.title.clone()),
            series: group.series.clone(),
            series_position: group.series_position.clone(),
            date: group.year.map(|y| y.to_string()),
            ..Default::default()
        };
        if let Some(author) = &group.author {
            path = path.or(BookInfo {
                contributors: vec![books::Contributor {
                    name: author.clone(),
                    role: Role::Author,
                }],
                ..Default::default()
            });
        }
        if let Some(narrator) = &group.narrator {
            path = path.or(BookInfo {
                contributors: vec![books::Contributor {
                    name: narrator.clone(),
                    role: Role::Narrator,
                }],
                ..Default::default()
            });
        }
        sidecars.or(embedded).or(path)
    }

    /// Keep the cover inside each book written this scan that has no cover
    /// beside it, under the image cache. Covers are cosmetic: a failure is
    /// logged and the book goes without.
    pub(super) async fn extract_book_covers(&mut self) -> anyhow::Result<()> {
        let covers = std::mem::take(&mut self.book_covers);
        let Some(image_dir) = self.image_dir.clone() else {
            return Ok(());
        };
        if covers.is_empty() {
            return Ok(());
        }
        let dir = image_dir.join(super::BOOK_COVER_DIR);
        // A cover beside the book wins; one kept from inside it is
        // replaced as the book changes.
        let beside: std::collections::HashSet<WorkId> = self
            .storage
            .list_work_images_for_library(self.library.id)
            .await?
            .into_iter()
            .filter(|i| i.source == ImageSource::Local && i.kind == ImageKind::Primary)
            .filter(|i| !Path::new(&i.path).starts_with(&dir))
            .filter_map(|i| match i.target {
                ImageTarget::Work(work) => Some(work),
                _ => None,
            })
            .collect();
        tokio::fs::create_dir_all(&dir).await?;
        for (work, cover) in covers {
            if beside.contains(&work) {
                continue;
            }
            let kept = dir.join(work.into_uuid().to_string());
            let bytes = match cover_bytes(&cover).await {
                Ok(Some(bytes)) => bytes,
                Ok(None) => continue,
                Err(err) => {
                    tracing::debug!(%work, %err, "scan: book cover unreadable");
                    continue;
                }
            };
            let Some(ext) = image_ext(&bytes) else {
                continue;
            };
            let path = kept.with_extension(ext);
            let partial = kept.with_extension(format!("{ext}.part"));
            if let Err(err) = async {
                tokio::fs::write(&partial, &bytes).await?;
                tokio::fs::rename(&partial, &path).await
            }
            .await
            {
                tracing::warn!(%work, %err, "scan: book cover not kept");
                continue;
            }
            let Some(path) = path.to_str() else {
                continue;
            };
            let image = Image {
                target: ImageTarget::Work(work),
                kind: ImageKind::Primary,
                source: ImageSource::Local,
                path: path.to_string(),
                width: None,
                height: None,
                language: None,
                provider: None,
            };
            if let Err(err) = self.storage.upsert_image(&image).await {
                tracing::warn!(%work, %err, "scan: book cover not recorded");
            }
        }
        Ok(())
    }
}

/// A new or unmatched work's fields, from its files. Locked fields stay.
fn fill_work(work: &mut Work, info: &BookInfo) {
    let locked = |field| work.locked_fields.contains(&field);
    if !locked(WorkField::Title)
        && let Some(title) = info.title.as_ref().filter(|t| !t.trim().is_empty())
    {
        work.title = title.trim().to_string();
        if !locked(WorkField::SortTitle) {
            work.sort_title = slugify(&work.title);
        }
    }
    if !locked(WorkField::Overview)
        && let Some(description) = &info.description
    {
        work.overview = Some(description.clone());
    }
}

/// Put `parts` in the order they play: by disc and track where every part
/// is numbered, else as their paths sort, which they arrive in.
fn order_parts(parts: &mut [Part]) {
    if parts
        .iter()
        .all(|p| p.number(&["track", "tracknumber"]).is_some())
    {
        // Stable, so parts numbered alike keep their paths' order.
        parts.sort_by_key(|p| (p.disc(), p.number(&["track", "tracknumber"])));
    }
}

/// An audiobook recording's chapters across its parts in order: each
/// part's own, moved along by the parts before it, or one per part named
/// after it where a part has none. A one-file book without any has none.
/// Chapters stop at the first part whose length isn't known, as nothing
/// after it can be placed.
fn book_chapters(parts: &[Part]) -> Vec<Chapter> {
    let shares: Vec<PartChapters<'_>> = parts
        .iter()
        .map(|part| PartChapters {
            duration_ms: part.probe.as_ref().and_then(|p| p.duration_ms),
            chapters: part
                .probe
                .as_ref()
                .map(|p| p.chapters.as_slice())
                .unwrap_or_default(),
            title: part
                .tag(&["title"])
                .filter(|title| Some(*title) != part.tag(&["album"])),
            stem: part
                .candidate
                .path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or_default(),
        })
        .collect();
    chapters_across(&shares)
}

/// One part's share of a recording's chapters.
struct PartChapters<'a> {
    duration_ms: Option<u64>,
    chapters: &'a [ChapterProbe],
    /// The part's own title tag, when it isn't the book's.
    title: Option<&'a str>,
    stem: &'a str,
}

fn chapters_across(parts: &[PartChapters<'_>]) -> Vec<Chapter> {
    let mut out = Vec::new();
    let mut offset: i64 = 0;
    for part in parts {
        if !part.chapters.is_empty() {
            out.extend(part.chapters.iter().map(|c| Chapter {
                position_ms: offset + c.start_ms,
                title: c.title.clone(),
            }));
        } else if parts.len() > 1 {
            out.push(Chapter {
                position_ms: offset,
                title: Some(part.title.unwrap_or(part.stem).to_string()),
            });
        }
        match part.duration_ms.and_then(|ms| i64::try_from(ms).ok()) {
            Some(ms) => offset += ms,
            None => break,
        }
    }
    out
}

/// The edition's format: an ebook's best, an audiobook's first part's.
fn book_format(kind: WorkKind, parts: &[Part]) -> Option<String> {
    let exts: Vec<String> = parts
        .iter()
        .map(|p| crate::book_layout::extension(&p.candidate.path))
        .collect();
    if kind == WorkKind::Book {
        EBOOK_EXTS
            .iter()
            .find(|ext| exts.iter().any(|e| e == *ext))
            .map(|ext| (*ext).to_string())
    } else {
        exts.into_iter().next()
    }
}

/// The tags a book's files credit, in the store's shape: people with their
/// roles in billing order, the series with the book's place in it, its
/// genres and its publisher. Locked fields' namespaces are left out.
fn file_tags(info: &BookInfo, locked: &[WorkField]) -> Vec<ProviderTag> {
    let tag = |namespace: &str, display: &str, assignment: serde_json::Value| ProviderTag {
        namespace: namespace.to_string(),
        slug: slugify(display),
        display: display.to_string(),
        metadata: serde_json::json!({}),
        assignment,
    };
    let mut tags: Vec<ProviderTag> = Vec::new();
    if !locked.contains(&WorkField::People) {
        let mut people: Vec<(String, Vec<&'static str>)> = Vec::new();
        for contributor in &info.contributors {
            match people
                .iter_mut()
                .find(|(name, _)| *name == contributor.name)
            {
                Some((_, roles)) => roles.push(contributor.role.credit()),
                None => people.push((contributor.name.clone(), vec![contributor.role.credit()])),
            }
        }
        for (order, (name, roles)) in people.iter().enumerate() {
            let credits: Vec<_> = roles
                .iter()
                .map(|role| serde_json::json!({ "role": role }))
                .collect();
            tags.push(tag(
                "person",
                name,
                serde_json::json!({ "order": order, "credits": credits }),
            ));
        }
    }
    if !locked.contains(&WorkField::Genres) {
        for subject in info.subjects.iter().take(MAX_GENRES) {
            tags.push(tag("genre", subject, serde_json::json!({})));
        }
    }
    if let Some(series) = &info.series {
        let assignment = match &info.series_position {
            Some(position) => serde_json::json!({ "position": position }),
            None => serde_json::json!({}),
        };
        tags.push(tag(SERIES_TAG_NAMESPACE, series, assignment));
    }
    if !locked.contains(&WorkField::Studios)
        && let Some(publisher) = &info.publisher
    {
        tags.push(tag(
            PUBLISHER_TAG_NAMESPACE,
            publisher,
            serde_json::json!({}),
        ));
    }
    tags.retain(|t| !t.slug.is_empty());
    let mut seen = std::collections::HashSet::new();
    tags.retain(|t| seen.insert((t.namespace.clone(), t.slug.clone())));
    tags
}

/// Where `editions`' cover sits inside their files: the EPUB's named
/// cover, or the first audio part, which may carry an attached picture.
fn embedded_cover(
    group: &BookGroup,
    info: &BookInfo,
    editions: &[(Edition, Vec<Part>)],
) -> Option<EmbeddedCover> {
    let parts = editions.iter().flat_map(|(_, parts)| parts);
    if group.kind == WorkKind::Book {
        let entry = info.cover.clone()?;
        let path = parts
            .map(|p| &p.candidate.path)
            .find(|p| has_ext(p, &["epub"]))?
            .clone();
        Some(EmbeddedCover::Epub { path, entry })
    } else {
        let path = parts.map(|p| p.candidate.path.clone()).next()?;
        Some(EmbeddedCover::Audio { path })
    }
}

/// The cover's bytes; `None` when there's none to read.
async fn cover_bytes(cover: &EmbeddedCover) -> std::io::Result<Option<Vec<u8>>> {
    match cover {
        EmbeddedCover::Epub { path, entry } => {
            let (path, entry) = (path.clone(), entry.clone());
            tokio::task::spawn_blocking(move || books::read_epub_entry(&path, &entry))
                .await
                .map_err(std::io::Error::other)?
                .map(Some)
        }
        EmbeddedCover::Audio { path } => attached_picture(path).await,
    }
}

/// The attached picture of the audio at `path`, as stored: ffmpeg copies
/// its first picture stream out, and a file with none has none.
async fn attached_picture(path: &Path) -> std::io::Result<Option<Vec<u8>>> {
    let ffmpeg = noflex_core::bundle::ffmpeg_tool("ffmpeg", "FFMPEG_BIN");
    let mut cmd = tokio::process::Command::new(ffmpeg);
    cmd.args(["-nostdin", "-hide_banner", "-loglevel", "error"])
        .args(["-protocol_whitelist", "file", "-i"])
        .arg(format!("file:{}", path.display()))
        .args(["-map", "0:v:0", "-c", "copy", "-frames:v", "1"])
        .args(["-f", "image2pipe", "pipe:1"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    let output = tokio::time::timeout(std::time::Duration::from_secs(30), cmd.output())
        .await
        .map_err(|_| std::io::Error::from(std::io::ErrorKind::TimedOut))??;
    if !output.status.success()
        || output.stdout.is_empty()
        || output.stdout.len() > MAX_ATTACHED_PICTURE
    {
        return Ok(None);
    }
    Ok(Some(output.stdout))
}

/// The extension `bytes` are an image of, by their first bytes.
fn image_ext(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("jpg")
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if bytes.len() > 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("webp")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chapter(start_ms: i64, title: &str) -> ChapterProbe {
        ChapterProbe {
            start_ms,
            title: Some(title.into()),
        }
    }

    #[test]
    fn parts_chapters_follow_on_from_the_parts_before() {
        let first = [chapter(0, "Prologue"), chapter(60_000, "One")];
        let third = [chapter(0, "Three"), chapter(30_000, "Four")];
        let parts = [
            PartChapters {
                duration_ms: Some(120_000),
                chapters: &first,
                title: None,
                stem: "01",
            },
            PartChapters {
                duration_ms: Some(90_000),
                chapters: &[],
                title: Some("Two"),
                stem: "02",
            },
            PartChapters {
                duration_ms: Some(80_000),
                chapters: &third,
                title: None,
                stem: "03",
            },
            PartChapters {
                duration_ms: Some(10_000),
                chapters: &[],
                title: None,
                stem: "04 - Credits",
            },
        ];
        let chapters: Vec<_> = chapters_across(&parts)
            .into_iter()
            .map(|c| (c.position_ms, c.title.unwrap_or_default()))
            .collect();
        assert_eq!(
            chapters,
            [
                (0, "Prologue".to_string()),
                (60_000, "One".into()),
                (120_000, "Two".into()),
                (210_000, "Three".into()),
                (240_000, "Four".into()),
                (290_000, "04 - Credits".into()),
            ]
        );
    }

    #[test]
    fn chapters_stop_where_a_parts_length_is_unknown() {
        let parts = [
            PartChapters {
                duration_ms: None,
                chapters: &[],
                title: None,
                stem: "01",
            },
            PartChapters {
                duration_ms: Some(1_000),
                chapters: &[],
                title: None,
                stem: "02",
            },
        ];
        assert_eq!(chapters_across(&parts).len(), 1);
        let single = [PartChapters {
            duration_ms: Some(1_000),
            chapters: &[],
            title: Some("Whole"),
            stem: "book",
        }];
        assert!(
            chapters_across(&single).is_empty(),
            "one file without chapters has none"
        );
    }

    #[test]
    fn file_tags_credit_people_once_with_every_role() {
        let info = BookInfo {
            contributors: vec![
                books::Contributor {
                    name: "Trevor Noah".into(),
                    role: Role::Author,
                },
                books::Contributor {
                    name: "Trevor Noah".into(),
                    role: Role::Narrator,
                },
            ],
            series: Some("Memoirs".into()),
            series_position: Some("1".into()),
            publisher: Some("Audible Studios".into()),
            subjects: vec!["Biography".into()],
            ..Default::default()
        };
        let tags = file_tags(&info, &[]);
        let person = tags.iter().find(|t| t.namespace == "person").unwrap();
        assert_eq!(
            person.assignment,
            serde_json::json!({ "order": 0, "credits": [{"role": "Author"}, {"role": "Narrator"}] })
        );
        let series = tags
            .iter()
            .find(|t| t.namespace == SERIES_TAG_NAMESPACE)
            .unwrap();
        assert_eq!(series.assignment, serde_json::json!({ "position": "1" }));
        assert!(tags.iter().any(|t| t.namespace == PUBLISHER_TAG_NAMESPACE));

        let locked = file_tags(&info, &[WorkField::People, WorkField::Studios]);
        assert!(!locked.iter().any(|t| t.namespace == "person"));
        assert!(
            !locked
                .iter()
                .any(|t| t.namespace == PUBLISHER_TAG_NAMESPACE)
        );
        assert!(locked.iter().any(|t| t.namespace == "genre"));
    }
}
