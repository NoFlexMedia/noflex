// SPDX-License-Identifier: AGPL-3.0-only
//
// A music file's works, from its tags. The album and its artist are who and
// what the tags name, wherever the files sit, so an album split across
// `CD1`/`CD2` folders or filed under a compilation folder is still one
// album; the path only fills in what a file doesn't tag. A track is its file,
// keyed by path like every other scanned item.

use std::{
    path::{Path, PathBuf},
    sync::LazyLock,
};

use noflex_core::{ExternalId, LibraryId, MetadataStatus, TagTarget, WorkField, WorkId, WorkKind};
use noflex_storage::{
    domain::{ProviderTag, Work},
    music::{AlbumType, CreditRole, MusicAlbum, MusicTrack, TrackArtist},
};
use noflex_transcoder::probe::ProbeReport;
use regex::Regex;
use serde::Deserialize;

use super::{PlannedTarget, ScanRun, WriteOp, books::EmbeddedCover, relative_slug};
use crate::{
    artwork::ArtRole,
    music_tags::{MusicTags, VARIOUS_ARTISTS},
    parser::{MusicClassification, slugify},
};

/// Who an untagged file outside any artist folder is filed under.
pub(super) const UNKNOWN_ARTIST: &str = "Unknown Artist";
const UNKNOWN_ALBUM: &str = "Unknown Album";

/// `CD1`, `Disc 2`, `Disk 03`, `Part 1`: a folder holding one disc of an album.
static DISC_FOLDER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:cd|disc|disk|part)\s*[-_.]?\s*(\d{1,2})\b").expect("static regex")
});

/// The disc a folder named like `CD 2` holds.
fn disc_folder(dir: &Path) -> Option<u32> {
    let name = dir.file_name()?.to_str()?;
    DISC_FOLDER
        .captures(name.trim())?
        .get(1)?
        .as_str()
        .parse()
        .ok()
        .filter(|n| *n > 0)
}

/// The album's folder: the file's own, or the one above a disc folder.
/// `None` when that is a library root, whose art is no one album's.
fn album_dir(file: &Path, roots: &[PathBuf]) -> Option<PathBuf> {
    let mut dir = file.parent()?;
    if disc_folder(dir).is_some() {
        dir = dir.parent()?;
    }
    (!roots.iter().any(|r| r == dir)).then(|| dir.to_path_buf())
}

/// What a file's works are found by.
pub(super) struct MusicKeys {
    pub(super) artist: String,
    pub(super) album: String,
    pub(super) track: String,
}

/// Who and what a file is filed under.
struct Identity {
    artist: String,
    album: String,
}

impl Identity {
    fn of(c: &MusicClassification, tags: &MusicTags) -> Self {
        let artist = tags
            .filing_artist()
            .or_else(|| (!c.artist.is_empty()).then(|| c.artist.clone()))
            .unwrap_or_else(|| UNKNOWN_ARTIST.to_string());
        let album = tags
            .album
            .clone()
            .or_else(|| (!c.album.is_empty()).then(|| c.album.clone()))
            .unwrap_or_else(|| UNKNOWN_ALBUM.to_string());
        Self { artist, album }
    }
}

/// The key the scanner files the artist named `name` in `library` under
/// ([`Work::scan_key`]): an artist made by hand under it is the one the
/// tags naming them find.
pub fn artist_key(library: LibraryId, name: &str) -> String {
    format!("music:artist:{}:{}", library.into_uuid(), slugify(name))
}

impl MusicKeys {
    pub(super) fn new(
        library: LibraryId,
        c: &MusicClassification,
        tags: &MusicTags,
        roots: &[PathBuf],
    ) -> Self {
        let identity = Identity::of(c, tags);
        // Two releases of one title (an original and its remaster) stay apart
        // where the tags tell them apart.
        let release = tags
            .mb_release
            .as_deref()
            .map(|id| format!("@{}", slugify(id)))
            .unwrap_or_default();
        Self {
            artist: artist_key(library, &identity.artist),
            album: format!(
                "music:album:{}:{}/{}{release}",
                library.into_uuid(),
                slugify(&identity.artist),
                slugify(&identity.album)
            ),
            track: format!(
                "fs:track:{}:{}",
                library.into_uuid(),
                relative_slug(&c.track_path, roots)
            ),
        }
    }
}

/// `work` with what `tags` say laid over it: the place in the catalog
/// always (its parent and numbers are the tags'), the rest only while no
/// provider or person has taken the work over, and never a locked field.
/// `None` when nothing changes.
fn refreshed(existing: &Work, desired: &Work) -> Option<Work> {
    let mut work = existing.clone();
    // An album moved to another artist by hand stays there.
    if !existing.locked_fields.contains(&WorkField::AlbumArtist) {
        work.parent_id = desired.parent_id;
    }
    work.index_number = desired.index_number;
    work.parent_index = desired.parent_index;
    if existing.metadata_status == MetadataStatus::Unconfirmed {
        let open = |field| !existing.locked_fields.contains(&field);
        if open(WorkField::Title) {
            work.title.clone_from(&desired.title);
        }
        if open(WorkField::SortTitle) {
            work.sort_title.clone_from(&desired.sort_title);
        }
        if open(WorkField::Year) {
            work.year = desired.year;
        }
        if open(WorkField::ReleaseDate) {
            work.release_date.clone_from(&desired.release_date);
        }
    }
    for id in &desired.external_ids {
        if !work
            .external_ids
            .iter()
            .any(|e| e.namespace == id.namespace)
        {
            work.external_ids.push(id.clone());
        }
    }
    let same = work.parent_id == existing.parent_id
        && work.index_number == existing.index_number
        && work.parent_index == existing.parent_index
        && work.title == existing.title
        && work.sort_title == existing.sort_title
        && work.year == existing.year
        && work.release_date == existing.release_date
        && work.external_ids == existing.external_ids;
    (!same).then(|| {
        work.updated_at = time::OffsetDateTime::now_utc();
        work
    })
}

/// `tagged` with what was edited by hand kept from `stored`: the fields
/// `locked` names.
fn kept_album(tagged: MusicAlbum, stored: Option<MusicAlbum>, locked: &[WorkField]) -> MusicAlbum {
    let Some(stored) = stored else {
        return tagged;
    };
    let keep = |field| locked.contains(&field);
    MusicAlbum {
        artist_credit: if keep(WorkField::AlbumArtist) {
            stored.artist_credit
        } else {
            tagged.artist_credit
        },
        album_type: if keep(WorkField::AlbumType) {
            stored.album_type
        } else {
            tagged.album_type
        },
        album_type_tagged: if keep(WorkField::AlbumType) {
            stored.album_type_tagged
        } else {
            tagged.album_type_tagged
        },
        label: if keep(WorkField::Label) {
            stored.label
        } else {
            tagged.label
        },
        catalog_number: if keep(WorkField::CatalogNumber) {
            stored.catalog_number
        } else {
            tagged.catalog_number
        },
        ..tagged
    }
}

/// The music fields an edit locks on an album.
const ALBUM_LOCKS: [WorkField; 4] = [
    WorkField::AlbumType,
    WorkField::Label,
    WorkField::CatalogNumber,
    WorkField::AlbumArtist,
];

/// What the tags would make a work, to plan or refresh one from. Only the
/// fields [`refreshed`] reads matter.
fn desired_work(library: LibraryId, kind: WorkKind, title: &str, parent: WorkId) -> Work {
    let now = time::OffsetDateTime::now_utc();
    Work {
        id: WorkId::new(),
        kind,
        parent_id: Some(parent),
        library_id: library,
        title: title.to_string(),
        sort_title: slugify(title),
        year: None,
        release_date: None,
        overview: None,
        external_ids: Vec::new(),
        index_number: None,
        index_end: None,
        parent_index: None,
        metadata_status: MetadataStatus::Unconfirmed,
        tagline: None,
        original_title: None,
        community_rating: None,
        locked_fields: Vec::new(),
        metadata_provider: None,
        scan_key: None,
        added_at: now,
        updated_at: now,
    }
}

fn external(namespace: &str, value: Option<&str>) -> Option<ExternalId> {
    ExternalId::new(namespace, value?.to_string()).normalized()
}

fn file_tag(namespace: &str, display: &str) -> ProviderTag {
    ProviderTag {
        namespace: namespace.to_string(),
        slug: slugify(display),
        display: display.to_string(),
        metadata: serde_json::json!({}),
        assignment: serde_json::json!({}),
    }
}

/// How many of a file's genres and moods are kept: taggers sometimes write
/// dozens of folksonomy tags.
const MAX_GENRES: usize = 8;

fn genre_tags(tags: &MusicTags, locked: &[WorkField]) -> Vec<ProviderTag> {
    let mut out = Vec::new();
    if !locked.contains(&WorkField::Genres) {
        out.extend(
            tags.genres
                .iter()
                .take(MAX_GENRES)
                .map(|g| file_tag("genre", g)),
        );
    }
    out.extend(
        tags.moods
            .iter()
            .take(MAX_GENRES)
            .map(|m| file_tag("mood", m)),
    );
    out
}

/// Whether lyrics sit beside `file` as `<stem>.lrc` or `<stem>.txt`.
async fn sidecar_lyrics(file: &Path) -> bool {
    for ext in ["lrc", "txt"] {
        if tokio::fs::try_exists(file.with_extension(ext))
            .await
            .unwrap_or(false)
        {
            return true;
        }
    }
    false
}

impl ScanRun<'_> {
    /// What `path`'s tags say: from `probe` when it was just probed, else
    /// from the probe stored with the file. Untagged reads as empty.
    pub(super) fn music_tags(&self, path: &Path, probe: Option<&ProbeReport>) -> MusicTags {
        if let Some(probe) = probe {
            return MusicTags::read(&probe.tags);
        }
        path.to_str()
            .and_then(|p| self.existing.get(p))
            .and_then(|stored| ProbeReport::deserialize(&stored.probe.0).ok())
            .map(|probe| MusicTags::read(&probe.tags))
            .unwrap_or_default()
    }

    /// Claim the album's and artist's folder art for the works `tags` file
    /// `path` under.
    pub(super) fn claim_music_artwork(
        &mut self,
        path: &Path,
        c: &MusicClassification,
        tags: &MusicTags,
    ) {
        let keys = MusicKeys::new(self.library.id, c, tags, &self.library_roots);
        let Some(album) = album_dir(path, &self.library_roots) else {
            return;
        };
        self.art.add(&album, ArtRole::AlbumFolder, &keys.album);
        if let Some(artist) = album
            .parent()
            .filter(|dir| !self.library_roots.iter().any(|r| r == dir))
        {
            self.art.add(artist, ArtRole::ArtistFolder, &keys.artist);
        }
    }

    /// The artist work named `name`, planned if new. A MusicBrainz id or a
    /// sort name the tags give is added to it. `planned` holds the artists
    /// this file's plan already has: one named twice (album artist and
    /// performer) must be one work, though neither is stored yet.
    async fn plan_artist(
        &mut self,
        planned: &mut std::collections::HashMap<String, WorkId>,
        name: &str,
        sort: Option<&str>,
        mbid: Option<&str>,
    ) -> anyhow::Result<(WorkId, Vec<WriteOp>)> {
        let key = artist_key(self.library.id, name);
        if let Some(id) = planned.get(&key) {
            return Ok((*id, Vec::new()));
        }
        let sort_title = slugify(sort.unwrap_or(name));
        let (id, mut writes) = self
            .plan_work_node(
                &key,
                WorkKind::Artist,
                name.to_string(),
                sort_title.clone(),
                None,
                None,
                None,
                None,
                None,
            )
            .await?;
        let ids: Vec<_> = external("musicbrainz-artist", mbid).into_iter().collect();
        match writes.first_mut() {
            Some(WriteOp::Work(new)) => new.external_ids = ids,
            _ => {
                if let Some(existing) = self.find_work_by_key(&key).await? {
                    let mut desired = existing.clone();
                    desired.external_ids = ids;
                    if sort.is_some() {
                        desired.sort_title = sort_title;
                    }
                    if let Some(work) = refreshed(&existing, &desired) {
                        writes.push(WriteOp::UpdateWork(work));
                    }
                }
            }
        }
        planned.insert(key, id);
        Ok((id, writes))
    }

    /// The work at `key`, planned new from `desired` or refreshed from it.
    /// Returns its id, the writes, the parent it leaves when it moves, and
    /// the fields locked on it.
    async fn plan_tagged_work(
        &mut self,
        key: &str,
        desired: Work,
    ) -> anyhow::Result<(WorkId, Vec<WriteOp>, Option<WorkId>, Vec<WorkField>)> {
        if let Some(existing) = self.find_work_by_key(key).await? {
            let writes: Vec<WriteOp> = refreshed(&existing, &desired)
                .map(WriteOp::UpdateWork)
                .into_iter()
                .collect();
            let parent = match writes.first() {
                Some(WriteOp::UpdateWork(work)) => work.parent_id,
                _ => existing.parent_id,
            };
            let left = existing.parent_id.filter(|p| Some(*p) != parent);
            return Ok((existing.id, writes, left, existing.locked_fields));
        }
        let (id, mut writes) = self
            .plan_work_node(
                key,
                desired.kind,
                desired.title.clone(),
                desired.sort_title.clone(),
                desired.parent_id,
                desired.year,
                desired.index_number,
                None,
                desired.parent_index,
            )
            .await?;
        if let Some(WriteOp::Work(new)) = writes.first_mut() {
            new.release_date = desired.release_date;
            new.external_ids = desired.external_ids;
        }
        Ok((id, writes, None, Vec::new()))
    }

    /// Plan `path`'s artist, album and track works and what its tags record.
    pub(super) async fn plan_music_from(
        &mut self,
        c: MusicClassification,
        tags: &MusicTags,
        path: &Path,
    ) -> anyhow::Result<PlannedTarget> {
        let keys = MusicKeys::new(self.library.id, &c, tags, &self.library_roots);
        let identity = Identity::of(&c, tags);
        let mut writes = Vec::new();
        let mut planned = std::collections::HashMap::new();

        // The album artist.
        let album_artist_sort = tags
            .album_artist_sort
            .as_deref()
            .filter(|_| identity.artist != VARIOUS_ARTISTS);
        let (artist_id, artist_writes) = self
            .plan_artist(
                &mut planned,
                &identity.artist,
                album_artist_sort,
                tags.album_artist_mbid.as_deref(),
            )
            .await?;
        writes.extend(artist_writes);

        // The album.
        let library = self.library.id;
        let template = |kind, title: &str, parent| desired_work(library, kind, title, parent);
        let mut album = template(WorkKind::Album, &identity.album, artist_id);
        album.year = tags.original_year.or(tags.year);
        album.release_date.clone_from(&tags.date);
        album.external_ids = [
            external(
                "musicbrainz-release-group",
                tags.mb_release_group.as_deref(),
            ),
            external("musicbrainz-release", tags.mb_release.as_deref()),
        ]
        .into_iter()
        .flatten()
        .collect();
        let (album_id, album_writes, _, album_locks) =
            self.plan_tagged_work(&keys.album, album).await?;
        let new_album = matches!(album_writes.first(), Some(WriteOp::Work(_)));
        writes.extend(album_writes);

        // The track.
        let disc = tags
            .disc
            .or_else(|| path.parent().and_then(disc_folder))
            .unwrap_or(1);
        let track_number = tags.track.or(c.track_number);
        let title = tags.title.clone().unwrap_or_else(|| c.track.clone());
        let mut track = template(WorkKind::Track, &title, album_id);
        track.index_number = track_number.and_then(|n| i32::try_from(n).ok());
        track.parent_index = i32::try_from(disc).ok();
        track.year = tags.year;
        track.release_date.clone_from(&tags.date);
        track.external_ids = external("musicbrainz-recording", tags.mb_recording.as_deref())
            .into_iter()
            .collect();
        let (track_id, track_writes, left, track_locks) =
            self.plan_tagged_work(&keys.track, track).await?;
        writes.extend(track_writes);
        let (edition_id, edition_write) = self.plan_edition(track_id, "Default").await?;
        writes.extend(edition_write.map(WriteOp::Edition));

        // Who performs it: each performer an artist of their own, the album
        // artist where the tags name nobody.
        let mut credits = Vec::new();
        let single = tags.performers.len() == 1;
        for performer in &tags.performers {
            let sort = tags.artist_sort.as_deref().filter(|_| single);
            let (id, artist_writes) = self
                .plan_artist(
                    &mut planned,
                    &performer.name,
                    sort,
                    performer.mbid.as_deref(),
                )
                .await?;
            writes.extend(artist_writes);
            credits.push(TrackArtist {
                artist: id,
                role: if performer.featured {
                    CreditRole::Featured
                } else {
                    CreditRole::Main
                },
            });
        }
        if credits.is_empty() {
            credits.push(TrackArtist {
                artist: artist_id,
                role: CreditRole::Main,
            });
        }
        let mut artist_credit = tags
            .artist_credit
            .clone()
            .unwrap_or_else(|| identity.artist.clone());
        // Credits edited by hand stand until they're unlocked.
        if track_locks.contains(&WorkField::Artists) {
            let stored = self.storage.track_artists(&[track_id]).await?;
            if let Some(kept) = stored.get(&track_id).filter(|kept| !kept.is_empty()) {
                credits.clone_from(kept);
                if let Some(row) = self
                    .storage
                    .music_tracks(&[track_id])
                    .await?
                    .remove(&track_id)
                {
                    artist_credit = row.artist_credit;
                }
            }
        }

        // What the album's first track says stands for the album: its
        // release fields, genres and embedded cover.
        let leads = new_album || (track_number.unwrap_or(1) <= 1 && disc <= 1);
        if leads {
            let stored = if ALBUM_LOCKS.iter().any(|field| album_locks.contains(field)) {
                self.storage
                    .music_albums(&[album_id])
                    .await?
                    .remove(&album_id)
            } else {
                None
            };
            let tagged = MusicAlbum {
                artist_credit: tags
                    .album_artist
                    .clone()
                    .unwrap_or_else(|| identity.artist.clone()),
                album_type: tags.album_type.unwrap_or(if tags.compilation {
                    AlbumType::Compilation
                } else {
                    AlbumType::Album
                }),
                album_type_tagged: tags.album_type.is_some() || tags.compilation,
                compilation: identity.artist == VARIOUS_ARTISTS,
                original_year: tags.original_year,
                label: tags.label.clone(),
                catalog_number: tags.catalog_number.clone(),
                ..Default::default()
            };
            writes.push(WriteOp::MusicAlbum(
                album_id,
                kept_album(tagged, stored, &album_locks),
            ));
            let album_tags = genre_tags(tags, &[]);
            if !album_tags.is_empty() {
                writes.push(WriteOp::FileTags(TagTarget::Work(album_id), album_tags));
            }
            self.book_covers.push((
                album_id,
                EmbeddedCover::Audio {
                    path: path.to_path_buf(),
                },
            ));
        }
        writes.push(WriteOp::MusicTrack(
            MusicTrack {
                work_id: track_id,
                artist_credit,
                disc_total: tags.disc_total,
                track_total: tags.track_total,
                composer: tags.composer.clone(),
                isrc: tags.isrc.clone(),
                bpm: tags.bpm,
                musical_key: tags.musical_key.clone(),
                replay_gain: tags.replay_gain,
                has_lyrics: tags.embedded_lyrics || sidecar_lyrics(path).await,
            },
            credits,
        ));
        writes.push(WriteOp::FileTags(
            TagTarget::Work(track_id),
            genre_tags(tags, &[]),
        ));
        // A retagged track that moved albums leaves the old one, which goes
        // if that emptied it.
        if let Some(previous) = left {
            writes.push(WriteOp::PruneWork(previous));
        }
        Ok(PlannedTarget {
            work_id: track_id,
            edition_id,
            part_index: 0,
            writes,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disc_folders_are_recognised() {
        assert_eq!(disc_folder(Path::new("/m/A/Album/CD1")), Some(1));
        assert_eq!(disc_folder(Path::new("/m/A/Album/Disc 2")), Some(2));
        assert_eq!(disc_folder(Path::new("/m/A/Album/disk_03")), Some(3));
        assert_eq!(disc_folder(Path::new("/m/A/Discovery")), None);
    }

    #[test]
    fn the_album_folder_skips_a_disc_folder_and_stops_at_a_root() {
        let roots = [PathBuf::from("/m")];
        assert_eq!(
            album_dir(Path::new("/m/A/Album/CD2/01.flac"), &roots),
            Some(PathBuf::from("/m/A/Album"))
        );
        assert_eq!(album_dir(Path::new("/m/01.flac"), &roots), None);
    }
}
