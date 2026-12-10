// SPDX-License-Identifier: AGPL-3.0-only
//
// The music library behind plugins' `host-music`: what a music app's
// protocol asks of it, read and written through the same storage, helpers
// and events GraphQL uses, and filtered for the listener the call acts for.
// Ratings here are a protocol's 1–5 stars, stored as GraphQL's 0–10.

use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

use async_trait::async_trait;
use noflex_core::{
    DomainEvent, LibraryId, PlayQueueId, PlayTarget, PlaylistId, TagTarget, UserId, WorkId,
    WorkKind,
};
use noflex_plugin_host::music::{
    AlbumQuery, Listener, MusicError, MusicResult, MusicService, PlaylistChange, QueueSave,
    RandomQuery, SearchQuery, wit,
};
use noflex_storage::{
    RequestUser, Storage, StorageError,
    domain::{
        ContentCategory, LibraryKind, MediaFile, Playlist, PlaylistAccess, SMART_PLAYLIST_MAX, Work,
    },
    play_queue::{MAX_QUEUE_ITEMS, PlayQueue as StoredQueue, QueueItems, RepeatMode},
    query::{
        ListWorksQuery, MatchMode, PageCursor, SearchFilters, SortOrder, WorkFacet,
        WorkFacetsQuery, WorkRule, WorkRules,
    },
};
use noflex_transcoder::{AudioContainer, probe::ProbeReport};
use serde::Deserialize as _;
use time::OffsetDateTime;

use crate::play_queue::PlayQueueHub;

/// How long a player's word that it started a track counts as playing now,
/// past the track's length.
const PLAYING_GRACE: Duration = Duration::from_secs(60);
/// The most works a listing reads to sort or count in memory.
const MAX_SCAN: usize = 20_000;
/// The most artists `artists` lists.
const MAX_ARTISTS: usize = 50_000;
/// The most tracks a playlist lists.
const MAX_PLAYLIST: usize = 5_000;
/// The most play history read for "recent" and "frequent".
const MAX_HISTORY: usize = 2_000;
const PAGE: u32 = 500;

/// [`MusicService`] over the server's storage.
pub struct MusicApi {
    storage: Arc<dyn Storage>,
    events: Option<noflex_core::DomainEventBus>,
    hub: Arc<PlayQueueHub>,
    /// What each listener's players last said they started, never written
    /// down: it's only "now".
    playing: Mutex<HashMap<UserId, Vec<Playing>>>,
    /// The scanner, given once it exists, which is after the plugins that
    /// read through this load.
    scans: std::sync::OnceLock<Arc<noflex_scanner::ScanRegistry>>,
}

#[derive(Clone)]
struct Playing {
    track: WorkId,
    player: String,
    at: OffsetDateTime,
    until: OffsetDateTime,
}

/// What a queue saved through a protocol is made from, so the next save
/// from one updates it in place rather than adding a queue each time.
#[derive(serde::Serialize, serde::Deserialize)]
struct ApiSource {
    api: String,
    player: String,
}

impl MusicApi {
    /// `hub` must be the schema's, so a queue saved here tells its GraphQL
    /// subscribers.
    pub fn new(
        storage: Arc<dyn Storage>,
        events: Option<noflex_core::DomainEventBus>,
        hub: Arc<PlayQueueHub>,
    ) -> Self {
        Self {
            storage,
            events,
            hub,
            playing: Mutex::default(),
            scans: std::sync::OnceLock::new(),
        }
    }

    /// Let `scan-status` and `start-scan` see and start scans. A second call
    /// changes nothing.
    pub fn with_scans(&self, scans: Arc<noflex_scanner::ScanRegistry>) {
        let _ = self.scans.set(scans);
    }

    /// Whether a scan of any of `libraries` is running.
    async fn scanning(&self, libraries: &[LibraryId]) -> bool {
        let Some(scans) = self.scans.get() else {
            return false;
        };
        for library in libraries {
            if matches!(
                scans.status(*library).await,
                noflex_scanner::ScanStatus::Running { .. }
            ) {
                return true;
            }
        }
        false
    }

    fn emit(&self, event: DomainEvent) {
        if let Some(events) = &self.events {
            events.emit(event);
        }
    }
}

fn internal(error: StorageError) -> MusicError {
    tracing::error!(%error, "music api: storage failed");
    MusicError::Internal
}

fn gql(error: async_graphql::Error) -> MusicError {
    tracing::error!(error = %error.message, "music api: lookup failed");
    MusicError::Internal
}

fn request_user(listener: &Listener) -> RequestUser {
    RequestUser {
        user_id: listener.user,
        is_admin: false,
    }
}

fn millis(at: OffsetDateTime) -> i64 {
    i64::try_from(at.unix_timestamp_nanos() / 1_000_000).unwrap_or(i64::MAX)
}

fn external_ids(work: &Work) -> Vec<wit::ExternalId> {
    work.external_ids
        .iter()
        .map(|id| wit::ExternalId {
            namespace: id.namespace.clone(),
            value: id.value.clone(),
        })
        .collect()
}

/// A protocol's stars from a 0–10 rating, rounded; none for no rating.
fn stars(rating: Option<f32>) -> Option<u8> {
    rating
        .map(|r| (r / 2.0).round().clamp(0.0, 5.0) as u8)
        .filter(|stars| *stars > 0)
}

fn state(data: Option<&noflex_storage::domain::UserData>, work: &Work) -> wit::ListenerState {
    match data {
        Some(data) => wit::ListenerState {
            play_count: data.play_count,
            played_at: data.played_at.or(data.last_played).map(millis),
            // An import's star has no time of its own: it reads as the
            // work's arrival.
            starred_at: data
                .favorite
                .then(|| millis(data.favorited_at.unwrap_or(work.added_at))),
            rating: stars(data.rating),
        },
        None => wit::ListenerState {
            play_count: 0,
            played_at: None,
            starred_at: None,
            rating: None,
        },
    }
}

fn genre_rule(slug: &str) -> WorkRules {
    WorkRules {
        mode: MatchMode::All,
        rules: vec![WorkRule {
            facet: WorkFacet::Genre,
            values: vec![slug.to_string()],
            mode: MatchMode::Any,
        }],
        groups: vec![],
    }
}

/// The parts of a file a protocol describes.
fn audio_file(file: &MediaFile) -> wit::AudioFile {
    let probe = ProbeReport::deserialize(&file.probe.0).ok();
    let stream = probe.as_ref().and_then(|p| p.audio.first());
    let suffix = Path::new(&file.path)
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let content_type = probe
        .as_ref()
        .and_then(|p| p.container.as_deref())
        .and_then(AudioContainer::of_source)
        .map(AudioContainer::mime_type)
        .unwrap_or(match suffix.as_str() {
            "flac" => "audio/flac",
            "mp3" => "audio/mpeg",
            "m4a" | "mp4" | "m4b" | "alac" => "audio/mp4",
            "ogg" | "opus" | "oga" => "audio/ogg",
            "wav" => "audio/wav",
            "aif" | "aiff" => "audio/aiff",
            _ => "application/octet-stream",
        });
    let bitrate = stream
        .and_then(|s| s.bit_rate)
        .or(probe.as_ref().and_then(|p| p.format_bit_rate));
    wit::AudioFile {
        suffix,
        content_type: content_type.to_string(),
        size_bytes: file.size_bytes,
        codec: stream.map(|s| s.codec.clone()),
        bitrate_kbps: bitrate.and_then(|bps| u32::try_from(bps / 1000).ok()),
        sample_rate: stream.and_then(|s| s.sample_rate),
        bit_depth: stream.and_then(|s| s.bit_depth),
        channels: stream.map(|s| s.channels),
    }
}

/// Every work `query` lists, page after page, up to `most`.
async fn all_works(
    storage: &dyn Storage,
    mut query: ListWorksQuery,
    most: usize,
) -> MusicResult<Vec<Work>> {
    let mut out = Vec::new();
    query.limit = PAGE;
    loop {
        let page = storage.list_works(&query).await.map_err(internal)?;
        out.extend(page.items);
        if !page.has_next || out.len() >= most || query.sort == SortOrder::Random {
            break;
        }
        query.cursor = page.end_cursor;
    }
    out.truncate(most);
    Ok(out)
}

/// `count` works of `query` after skipping `offset`.
async fn window(
    storage: &dyn Storage,
    query: ListWorksQuery,
    offset: u32,
    count: u32,
) -> MusicResult<Vec<Work>> {
    if count == 0 {
        return Ok(Vec::new());
    }
    let wanted = offset as usize + count as usize;
    let mut works = all_works(storage, query, wanted.min(MAX_SCAN)).await?;
    Ok(works.drain(..).skip(offset as usize).collect())
}

impl MusicApi {
    /// The music libraries the listener can see, by name.
    async fn libraries(&self, listener: &Listener) -> MusicResult<Vec<(LibraryId, String)>> {
        let visible = self
            .storage
            .visible_library_ids(listener.user)
            .await
            .map_err(internal)?;
        let mut libraries: Vec<(LibraryId, String)> = self
            .storage
            .list_libraries()
            .await
            .map_err(internal)?
            .into_iter()
            .filter(|library| library.kind == LibraryKind::Music && visible.contains(&library.id))
            .map(|library| (library.id, library.name))
            .collect();
        libraries.sort_by(|a, b| a.1.cmp(&b.1));
        Ok(libraries)
    }

    /// A listing of `kinds` in `folder`, or in every music library, as the
    /// listener may see it.
    async fn scope(
        &self,
        listener: &Listener,
        folder: Option<LibraryId>,
        kinds: Vec<WorkKind>,
        sort: SortOrder,
    ) -> MusicResult<ListWorksQuery> {
        if let Some(folder) = folder
            && !self
                .libraries(listener)
                .await?
                .iter()
                .any(|(id, _)| *id == folder)
        {
            return Err(MusicError::NotFound);
        }
        Ok(ListWorksQuery {
            access_user_id: Some(listener.user),
            library: folder,
            category: folder.is_none().then_some(ContentCategory::Music),
            kinds,
            viewer: Some(listener.user),
            recursive: true,
            sort,
            limit: PAGE,
            ..Default::default()
        })
    }

    /// Work `id` of `kind`, if the listener can see it.
    async fn visible(&self, listener: &Listener, id: WorkId, kind: WorkKind) -> MusicResult<Work> {
        if !self
            .storage
            .user_can_access_work(listener.user, id)
            .await
            .map_err(internal)?
        {
            return Err(MusicError::NotFound);
        }
        match self.storage.get_work(id).await.map_err(internal)? {
            Some(work) if work.kind == kind => Ok(work),
            _ => Err(MusicError::NotFound),
        }
    }

    /// `ids` the listener can see, as works in the same order.
    async fn visible_works(&self, listener: &Listener, ids: &[WorkId]) -> MusicResult<Vec<Work>> {
        let visible = self
            .storage
            .accessible_work_ids(listener.user, ids)
            .await
            .map_err(internal)?;
        self.storage.get_works(&visible).await.map_err(internal)
    }

    /// The genres a work carries, as named.
    async fn genres_of(&self, work: WorkId) -> MusicResult<Vec<String>> {
        Ok(self
            .storage
            .tags_for_target(TagTarget::Work(work))
            .await
            .map_err(internal)?
            .into_iter()
            .filter(|tag| tag.namespace == "genre")
            .map(|tag| tag.display)
            .collect())
    }

    /// The first file of a track's first edition, and its runtime.
    async fn file_of(&self, track: WorkId) -> MusicResult<(Option<MediaFile>, Option<i64>)> {
        let editions = self
            .storage
            .editions_for_work(track)
            .await
            .map_err(internal)?;
        let Some(edition) = editions.first() else {
            return Ok((None, None));
        };
        let files = self
            .storage
            .media_files_for_edition(edition.id)
            .await
            .map_err(internal)?;
        Ok((files.into_iter().next(), edition.runtime_ms))
    }

    /// The GraphQL slug of a genre a protocol names: the facet value whose
    /// name it is, ignoring case, else the name made a slug.
    async fn genre_slug(&self, listener: &Listener, name: &str) -> MusicResult<String> {
        let facets = self
            .storage
            .work_facets(&WorkFacetsQuery {
                access_user_id: Some(listener.user),
                category: Some(ContentCategory::Music),
                kinds: vec![WorkKind::Track],
                ..Default::default()
            })
            .await
            .map_err(internal)?;
        Ok(facets
            .into_iter()
            .filter(|f| f.facet == WorkFacet::Genre)
            .flat_map(|f| f.values)
            .find(|v| v.label.eq_ignore_ascii_case(name) || v.value.eq_ignore_ascii_case(name))
            .map(|v| v.value)
            .unwrap_or_else(|| noflex_core::slugify(name)))
    }

    async fn hydrate_tracks(
        &self,
        listener: &Listener,
        works: Vec<Work>,
    ) -> MusicResult<Vec<wit::Track>> {
        let works: Vec<Work> = works
            .into_iter()
            .filter(|w| w.kind == WorkKind::Track)
            .collect();
        if works.is_empty() {
            return Ok(Vec::new());
        }
        let ids: Vec<WorkId> = works.iter().map(|w| w.id).collect();
        let storage = self.storage.as_ref();
        let music = storage.music_tracks(&ids).await.map_err(internal)?;
        let credits = storage.track_artists(&ids).await.map_err(internal)?;
        let data = storage
            .work_user_data(listener.user, &ids)
            .await
            .map_err(internal)?;
        let mut related: Vec<WorkId> = works.iter().filter_map(|w| w.parent_id).collect();
        related.extend(credits.values().flatten().map(|c| c.artist));
        let mut seen = HashSet::new();
        related.retain(|id| seen.insert(*id));
        let mut names: HashMap<WorkId, Work> = self
            .visible_works(listener, &related)
            .await?
            .into_iter()
            .map(|w| (w.id, w))
            .collect();
        let album_artists: Vec<WorkId> = names.values().filter_map(|w| w.parent_id).collect();
        let missing: Vec<WorkId> = album_artists
            .into_iter()
            .filter(|id| !names.contains_key(id))
            .collect();
        for work in self.visible_works(listener, &missing).await? {
            names.insert(work.id, work);
        }
        let mut out = Vec::with_capacity(works.len());
        for work in works {
            let tags = music.get(&work.id);
            let album = work.parent_id.and_then(|id| names.get(&id));
            let album_artist = album
                .and_then(|a| a.parent_id)
                .and_then(|id| names.get(&id));
            let artists: Vec<wit::ArtistRef> = credits
                .get(&work.id)
                .into_iter()
                .flatten()
                .filter_map(|c| names.get(&c.artist))
                .map(|a| wit::ArtistRef {
                    id: a.id.to_string(),
                    name: a.title.clone(),
                })
                .collect();
            let (file, runtime) = self.file_of(work.id).await?;
            let mut gain = tags.map(|t| t.replay_gain).unwrap_or_default();
            if gain.is_empty()
                && let Some(file) = &file
                && let Some(measured) = storage.media_loudness(file.id).await.map_err(internal)?
                && let Some(track) = measured.value
            {
                let album = storage.album_loudness(file.id).await.map_err(internal)?;
                let loudness = noflex_storage::loudness::MusicLoudness::new(&track, album.as_ref());
                gain.track_gain_db = Some(f64::from(loudness.track_gain_db));
                gain.track_peak = Some(f64::from(loudness.true_peak));
                gain.album_gain_db = loudness.album_gain_db.map(f64::from);
                gain.album_peak = loudness
                    .album_true_peak_db
                    .map(|db| 10f64.powf(f64::from(db) / 20.0));
            }
            let duration_ms = runtime
                .and_then(|ms| u64::try_from(ms).ok())
                .or_else(|| {
                    file.as_ref().and_then(|f| {
                        ProbeReport::deserialize(&f.probe.0)
                            .ok()
                            .and_then(|p| p.duration_ms)
                    })
                })
                .unwrap_or(0);
            out.push(wit::Track {
                id: work.id.to_string(),
                title: work.title.clone(),
                album: album.map(|a| a.title.clone()),
                album_id: album.map(|a| a.id.to_string()),
                artist: tags
                    .map(|t| t.artist_credit.clone())
                    .filter(|credit| !credit.is_empty())
                    .or_else(|| artists.first().map(|a| a.name.clone()))
                    .unwrap_or_default(),
                artists,
                album_artist: album_artist.map(|a| wit::ArtistRef {
                    id: a.id.to_string(),
                    name: a.title.clone(),
                }),
                track_number: work.index_number.and_then(|n| u32::try_from(n).ok()),
                disc_number: work.parent_index.and_then(|n| u32::try_from(n).ok()),
                year: work.year.or(album.and_then(|a| a.year)),
                genres: self.genres_of(work.id).await?,
                duration_ms,
                file: file.as_ref().map(audio_file),
                added_at: millis(work.added_at),
                bpm: tags.and_then(|t| t.bpm),
                composer: tags.and_then(|t| t.composer.clone()),
                isrc: tags.and_then(|t| t.isrc.clone()),
                external_ids: external_ids(&work),
                replay_gain: wit::ReplayGain {
                    track_gain_db: gain.track_gain_db,
                    track_peak: gain.track_peak,
                    album_gain_db: gain.album_gain_db,
                    album_peak: gain.album_peak,
                },
                has_lyrics: tags.is_some_and(|t| t.has_lyrics),
                folder: work.library_id.to_string(),
                state: state(data.get(&work.id), &work),
            });
        }
        Ok(out)
    }

    async fn hydrate_albums(
        &self,
        listener: &Listener,
        works: Vec<Work>,
    ) -> MusicResult<Vec<wit::Album>> {
        let works: Vec<Work> = works
            .into_iter()
            .filter(|w| w.kind == WorkKind::Album)
            .collect();
        if works.is_empty() {
            return Ok(Vec::new());
        }
        let ids: Vec<WorkId> = works.iter().map(|w| w.id).collect();
        let storage = self.storage.as_ref();
        let music = storage.music_albums(&ids).await.map_err(internal)?;
        let data = storage
            .work_user_data(listener.user, &ids)
            .await
            .map_err(internal)?;
        let parents: Vec<WorkId> = works.iter().filter_map(|w| w.parent_id).collect();
        let artists: HashMap<WorkId, Work> = self
            .visible_works(listener, &parents)
            .await?
            .into_iter()
            .map(|w| (w.id, w))
            .collect();
        let mut out = Vec::with_capacity(works.len());
        for work in works {
            let tracks = all_works(
                storage,
                ListWorksQuery {
                    access_user_id: Some(listener.user),
                    parent: Some(work.id),
                    kinds: vec![WorkKind::Track],
                    ..Default::default()
                },
                MAX_SCAN,
            )
            .await?;
            let track_ids: Vec<WorkId> = tracks.iter().map(|t| t.id).collect();
            let runtimes = storage.work_runtimes(&track_ids).await.map_err(internal)?;
            let release = music.get(&work.id);
            let artist = work.parent_id.and_then(|id| artists.get(&id));
            out.push(wit::Album {
                id: work.id.to_string(),
                title: work.title.clone(),
                sort_title: work.sort_title.clone(),
                artist: release
                    .map(|r| r.artist_credit.clone())
                    .filter(|credit| !credit.is_empty())
                    .or_else(|| artist.map(|a| a.title.clone()))
                    .unwrap_or_default(),
                artist_id: artist.map(|a| a.id.to_string()),
                year: work.year,
                original_year: release.and_then(|r| r.original_year),
                genres: self.genres_of(work.id).await?,
                track_count: u32::try_from(tracks.len()).unwrap_or(u32::MAX),
                duration_ms: runtimes
                    .values()
                    .map(|ms| u64::try_from(*ms).unwrap_or(0))
                    .sum(),
                added_at: millis(work.added_at),
                release_type: release
                    .map(|r| r.album_type.as_str())
                    .unwrap_or("album")
                    .to_string(),
                compilation: release.is_some_and(|r| r.compilation),
                label: release.and_then(|r| r.label.clone()),
                external_ids: external_ids(&work),
                folder: work.library_id.to_string(),
                state: state(data.get(&work.id), &work),
            });
        }
        Ok(out)
    }

    /// `works`' artists, with `counts` of their albums where known, else
    /// counted.
    async fn hydrate_artists(
        &self,
        listener: &Listener,
        works: Vec<Work>,
        counts: Option<&HashMap<WorkId, u32>>,
    ) -> MusicResult<Vec<wit::Artist>> {
        let works: Vec<Work> = works
            .into_iter()
            .filter(|w| w.kind == WorkKind::Artist)
            .collect();
        let ids: Vec<WorkId> = works.iter().map(|w| w.id).collect();
        let data = self
            .storage
            .work_user_data(listener.user, &ids)
            .await
            .map_err(internal)?;
        let mut out = Vec::with_capacity(works.len());
        for work in works {
            let album_count = match counts {
                Some(counts) => counts.get(&work.id).copied().unwrap_or(0),
                None => self.albums_of(listener, work.id).await?.len() as u32,
            };
            out.push(wit::Artist {
                id: work.id.to_string(),
                name: work.title.clone(),
                sort_name: work.sort_title.clone(),
                album_count,
                external_ids: external_ids(&work),
                state: state(data.get(&work.id), &work),
            });
        }
        Ok(out)
    }

    /// Artist `id`'s albums the listener can see, oldest first.
    async fn albums_of(&self, listener: &Listener, artist: WorkId) -> MusicResult<Vec<Work>> {
        all_works(
            self.storage.as_ref(),
            ListWorksQuery {
                access_user_id: Some(listener.user),
                parent: Some(artist),
                kinds: vec![WorkKind::Album],
                sort: SortOrder::YearAsc,
                ..Default::default()
            },
            MAX_SCAN,
        )
        .await
    }

    /// An album's tracks the listener can see, disc by disc.
    async fn tracks_of(&self, listener: &Listener, album: WorkId) -> MusicResult<Vec<Work>> {
        all_works(
            self.storage.as_ref(),
            ListWorksQuery {
                access_user_id: Some(listener.user),
                parent: Some(album),
                kinds: vec![WorkKind::Track],
                sort: SortOrder::IndexAsc,
                ..Default::default()
            },
            MAX_SCAN,
        )
        .await
    }

    /// The album each of the listener's recent plays belongs to, with when
    /// they last played it and how often, newest first.
    async fn played_albums(&self, listener: &Listener) -> MusicResult<Vec<(WorkId, i64, u64)>> {
        let mut cursor = None;
        let mut rows = Vec::new();
        while rows.len() < MAX_HISTORY {
            let page = self
                .storage
                .list_play_history(listener.user, cursor, PAGE)
                .await
                .map_err(internal)?;
            rows.extend(page.rows);
            match page.next_cursor {
                Some(next) => cursor = Some(PageCursor(next)),
                None => break,
            }
        }
        let ids: Vec<WorkId> = rows
            .iter()
            .filter(|row| row.target_kind == noflex_core::PlayTargetKind::Work)
            .map(|row| WorkId::from_uuid(row.target_id))
            .collect();
        let works: HashMap<WorkId, Work> = self
            .visible_works(listener, &ids)
            .await?
            .into_iter()
            .map(|w| (w.id, w))
            .collect();
        let mut order: Vec<WorkId> = Vec::new();
        let mut seen: HashMap<WorkId, (i64, u64)> = HashMap::new();
        for row in &rows {
            let Some(work) = works.get(&WorkId::from_uuid(row.target_id)) else {
                continue;
            };
            let album = match work.kind {
                WorkKind::Album => work.id,
                WorkKind::Track => match work.parent_id {
                    Some(album) => album,
                    None => continue,
                },
                _ => continue,
            };
            let at = row.data.last_played.map(millis).unwrap_or(0);
            let entry = seen.entry(album).or_insert_with(|| {
                order.push(album);
                (at, 0)
            });
            entry.0 = entry.0.max(at);
            entry.1 += u64::from(row.data.play_count);
        }
        Ok(order
            .into_iter()
            .filter_map(|album| seen.get(&album).map(|(at, plays)| (album, *at, *plays)))
            .collect())
    }

    /// The playlist `id`, if it's the listener's or shared with them, and
    /// what they may do with it.
    async fn playlist_of(
        &self,
        listener: &Listener,
        id: PlaylistId,
    ) -> MusicResult<(Playlist, PlaylistAccess)> {
        let playlist = self
            .storage
            .get_playlist(id)
            .await
            .map_err(internal)?
            .ok_or(MusicError::NotFound)?;
        let access = self
            .storage
            .playlist_access(id, listener.user)
            .await
            .map_err(internal)?
            .ok_or(MusicError::NotFound)?;
        Ok((playlist, access))
    }

    /// The playlist `id`, if it's the listener's own.
    async fn own_playlist(&self, listener: &Listener, id: PlaylistId) -> MusicResult<Playlist> {
        match self.playlist_of(listener, id).await? {
            (playlist, PlaylistAccess::Owner) => Ok(playlist),
            _ => Err(MusicError::BadInput("only its owner can do that".into())),
        }
    }

    /// A playlist's entries in order, each with the track it lists if it's
    /// one the listener can see.
    async fn playlist_entries(
        &self,
        listener: &Listener,
        playlist: &Playlist,
    ) -> MusicResult<Vec<(PlayTarget, Option<Work>)>> {
        let user = request_user(listener);
        if let Some(smart) = &playlist.smart {
            let page = playlist
                .smart_tracks(
                    self.storage.as_ref(),
                    user,
                    smart,
                    smart.limit.unwrap_or(SMART_PLAYLIST_MAX),
                    None,
                )
                .await
                .map_err(gql)?;
            return Ok(page
                .items
                .into_iter()
                .map(|work| (PlayTarget::Work(work.id), Some(work)))
                .collect());
        }
        let mut targets = Vec::new();
        let mut cursor = None;
        while targets.len() < MAX_PLAYLIST {
            let page = self
                .storage
                .playlist_items(playlist.id, user, PAGE, cursor)
                .await
                .map_err(internal)?;
            targets.extend(page.items);
            if !page.has_next {
                break;
            }
            cursor = page.end_cursor;
        }
        let ids: Vec<WorkId> = targets
            .iter()
            .filter_map(|t| match t {
                PlayTarget::Work(id) => Some(*id),
                PlayTarget::Edition(_) => None,
            })
            .collect();
        let works: HashMap<WorkId, Work> = self
            .visible_works(listener, &ids)
            .await?
            .into_iter()
            .filter(|w| w.kind == WorkKind::Track)
            .map(|w| (w.id, w))
            .collect();
        Ok(targets
            .into_iter()
            .map(|target| {
                let work = match target {
                    PlayTarget::Work(id) => works.get(&id).cloned(),
                    PlayTarget::Edition(_) => None,
                };
                (target, work)
            })
            .collect())
    }

    async fn playlist_record(
        &self,
        listener: &Listener,
        playlist: &Playlist,
        tracks: &[Work],
    ) -> MusicResult<wit::Playlist> {
        // Apps tell their own by the username they signed in with; anyone
        // else's is the name others know them by.
        let owner = self
            .storage
            .get_user(playlist.owner_id)
            .await
            .map_err(internal)?
            .map(|user| {
                if user.id == listener.user {
                    user.username
                } else {
                    user.shown_name().to_string()
                }
            })
            .unwrap_or_default();
        let readonly = playlist.owner_id != listener.user
            && self
                .storage
                .playlist_access(playlist.id, listener.user)
                .await
                .map_err(internal)?
                != Some(PlaylistAccess::Edit);
        let ids: Vec<WorkId> = tracks.iter().map(|t| t.id).collect();
        let runtimes = self.storage.work_runtimes(&ids).await.map_err(internal)?;
        Ok(wit::Playlist {
            id: playlist.id.to_string(),
            name: playlist.title.clone(),
            comment: playlist.overview.clone(),
            owner,
            track_count: u32::try_from(tracks.len()).unwrap_or(u32::MAX),
            duration_ms: runtimes
                .values()
                .map(|ms| u64::try_from(*ms).unwrap_or(0))
                .sum(),
            created_at: millis(playlist.created_at),
            changed_at: millis(playlist.updated_at),
            smart: playlist.smart.is_some(),
            readonly,
        })
    }

    async fn playlist_detail(
        &self,
        listener: &Listener,
        playlist: &Playlist,
    ) -> MusicResult<wit::PlaylistDetail> {
        let tracks: Vec<Work> = self
            .playlist_entries(listener, playlist)
            .await?
            .into_iter()
            .filter_map(|(_, work)| work)
            .collect();
        Ok(wit::PlaylistDetail {
            playlist: self.playlist_record(listener, playlist, &tracks).await?,
            tracks: self.hydrate_tracks(listener, tracks).await?,
        })
    }

    /// `ids` as tracks the listener can see, in order; anything else is
    /// bad input, as a playlist or queue holds only tracks.
    async fn tracks_named(&self, listener: &Listener, ids: &[WorkId]) -> MusicResult<Vec<WorkId>> {
        let works: HashMap<WorkId, Work> = self
            .visible_works(listener, ids)
            .await?
            .into_iter()
            .map(|w| (w.id, w))
            .collect();
        ids.iter()
            .map(|id| match works.get(id) {
                Some(work) if work.kind == WorkKind::Track => Ok(*id),
                _ => Err(MusicError::BadInput(format!("no track `{id}`"))),
            })
            .collect()
    }
}

#[async_trait]
impl MusicService for MusicApi {
    async fn folders(&self, listener: &Listener) -> MusicResult<Vec<wit::Folder>> {
        let libraries = self.libraries(listener).await?;
        let ids: Vec<LibraryId> = libraries.iter().map(|(id, _)| *id).collect();
        let contents = self
            .storage
            .library_contents(&ids)
            .await
            .map_err(internal)?;
        let mut folders = Vec::with_capacity(libraries.len());
        for (id, name) in libraries {
            let works = contents
                .iter()
                .find(|c| c.library == id)
                .and_then(|c| c.changed_at);
            // A scan that removed something changed the library too.
            let scanned = match self.scans.get() {
                Some(scans) => scans.status(id).await.finished_at(),
                None => None,
            };
            folders.push(wit::Folder {
                id: id.to_string(),
                name,
                changed_at: works.max(scanned).map(millis),
            });
        }
        Ok(folders)
    }

    async fn scan_status(&self, listener: &Listener) -> MusicResult<wit::ScanState> {
        let ids: Vec<LibraryId> = self
            .libraries(listener)
            .await?
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        let tracks = self
            .storage
            .library_contents(&ids)
            .await
            .map_err(internal)?
            .iter()
            .map(|c| c.tracks)
            .sum();
        Ok(wit::ScanState {
            scanning: self.scanning(&ids).await,
            tracks,
        })
    }

    async fn start_scan(&self, listener: &Listener) -> MusicResult<wit::ScanState> {
        let admin = self
            .storage
            .get_user(listener.user)
            .await
            .map_err(internal)?
            .is_some_and(|user| user.is_admin);
        if !admin {
            return Err(MusicError::Denied);
        }
        let Some(scans) = self.scans.get() else {
            return Err(MusicError::Unavailable);
        };
        for (library, _) in self.libraries(listener).await? {
            scans.trigger(library).await;
        }
        self.scan_status(listener).await
    }

    async fn artists(
        &self,
        listener: &Listener,
        folder: Option<LibraryId>,
    ) -> MusicResult<Vec<wit::Artist>> {
        let mut query = self
            .scope(
                listener,
                folder,
                vec![WorkKind::Artist],
                SortOrder::TitleAsc,
            )
            .await?;
        query.has_children = Some(true);
        let artists = all_works(self.storage.as_ref(), query, MAX_ARTISTS).await?;
        let albums = all_works(
            self.storage.as_ref(),
            self.scope(listener, folder, vec![WorkKind::Album], SortOrder::TitleAsc)
                .await?,
            MAX_SCAN * 5,
        )
        .await?;
        let mut counts: HashMap<WorkId, u32> = HashMap::new();
        for album in albums {
            if let Some(artist) = album.parent_id {
                *counts.entry(artist).or_default() += 1;
            }
        }
        self.hydrate_artists(listener, artists, Some(&counts)).await
    }

    async fn artist(&self, listener: &Listener, id: WorkId) -> MusicResult<wit::ArtistDetail> {
        let work = self.visible(listener, id, WorkKind::Artist).await?;
        let albums = self.albums_of(listener, id).await?;
        let counts = HashMap::from([(id, u32::try_from(albums.len()).unwrap_or(u32::MAX))]);
        let artist = self
            .hydrate_artists(listener, vec![work], Some(&counts))
            .await?
            .pop()
            .ok_or(MusicError::NotFound)?;
        Ok(wit::ArtistDetail {
            artist,
            albums: self.hydrate_albums(listener, albums).await?,
        })
    }

    async fn album(&self, listener: &Listener, id: WorkId) -> MusicResult<wit::AlbumDetail> {
        let work = self.visible(listener, id, WorkKind::Album).await?;
        let album = self
            .hydrate_albums(listener, vec![work])
            .await?
            .pop()
            .ok_or(MusicError::NotFound)?;
        let tracks = self.tracks_of(listener, id).await?;
        Ok(wit::AlbumDetail {
            album,
            tracks: self.hydrate_tracks(listener, tracks).await?,
        })
    }

    async fn track(&self, listener: &Listener, id: WorkId) -> MusicResult<wit::Track> {
        let work = self.visible(listener, id, WorkKind::Track).await?;
        self.hydrate_tracks(listener, vec![work])
            .await?
            .pop()
            .ok_or(MusicError::NotFound)
    }

    async fn albums(&self, listener: &Listener, query: AlbumQuery) -> MusicResult<Vec<wit::Album>> {
        use wit::AlbumOrder as Order;
        let storage = self.storage.as_ref();
        let listing = |sort| self.scope(listener, query.folder, vec![WorkKind::Album], sort);
        let works = match query.order {
            Order::Random => {
                let mut q = listing(SortOrder::Random).await?;
                q.limit = query.size.max(1);
                storage.list_works(&q).await.map_err(internal)?.items
            }
            Order::Newest => {
                window(
                    storage,
                    listing(SortOrder::DateAddedDesc).await?,
                    query.offset,
                    query.size,
                )
                .await?
            }
            Order::ByName => {
                window(
                    storage,
                    listing(SortOrder::TitleAsc).await?,
                    query.offset,
                    query.size,
                )
                .await?
            }
            Order::Starred => {
                let mut q = listing(SortOrder::DateAddedDesc).await?;
                q.favorite_for = Some(listener.user);
                window(storage, q, query.offset, query.size).await?
            }
            Order::ByYear => {
                let (from, to) = (
                    query.from_year.unwrap_or(0),
                    query.to_year.unwrap_or(i32::MAX),
                );
                let sort = if from > to {
                    SortOrder::YearDesc
                } else {
                    SortOrder::YearAsc
                };
                let mut q = listing(sort).await?;
                q.year_min = Some(from.min(to));
                q.year_max = Some(from.max(to));
                window(storage, q, query.offset, query.size).await?
            }
            Order::ByGenre => {
                let genre = query
                    .genre
                    .as_deref()
                    .ok_or_else(|| MusicError::BadInput("by-genre needs a genre".into()))?;
                let mut q = listing(SortOrder::TitleAsc).await?;
                q.rules = Some(genre_rule(&self.genre_slug(listener, genre).await?));
                window(storage, q, query.offset, query.size).await?
            }
            Order::ByArtist => {
                let all = all_works(storage, listing(SortOrder::YearAsc).await?, MAX_SCAN).await?;
                let ids: Vec<WorkId> = all.iter().map(|w| w.id).collect();
                let mut credits = HashMap::new();
                for chunk in ids.chunks(PAGE as usize) {
                    credits.extend(storage.music_albums(chunk).await.map_err(internal)?);
                }
                let mut all: Vec<(String, Work)> = all
                    .into_iter()
                    .map(|w| {
                        let key = credits
                            .get(&w.id)
                            .map(|c| c.artist_credit.to_lowercase())
                            .unwrap_or_default();
                        (key, w)
                    })
                    .collect();
                all.sort_by(|a, b| a.0.cmp(&b.0));
                all.into_iter()
                    .map(|(_, w)| w)
                    .skip(query.offset as usize)
                    .take(query.size as usize)
                    .collect()
            }
            Order::Highest => {
                let mut q = listing(SortOrder::TitleAsc).await?;
                q.rules = Some(WorkRules {
                    mode: MatchMode::All,
                    rules: vec![WorkRule {
                        facet: WorkFacet::MinUserRating,
                        values: vec!["1".into()],
                        mode: MatchMode::Any,
                    }],
                    groups: vec![],
                });
                let rated = all_works(storage, q, MAX_SCAN).await?;
                let ids: Vec<WorkId> = rated.iter().map(|w| w.id).collect();
                let data = storage
                    .work_user_data(listener.user, &ids)
                    .await
                    .map_err(internal)?;
                let mut rated: Vec<(f32, Work)> = rated
                    .into_iter()
                    .map(|w| (data.get(&w.id).and_then(|d| d.rating).unwrap_or(0.0), w))
                    .collect();
                rated.sort_by(|a, b| b.0.total_cmp(&a.0));
                rated
                    .into_iter()
                    .map(|(_, w)| w)
                    .skip(query.offset as usize)
                    .take(query.size as usize)
                    .collect()
            }
            Order::Recent | Order::Frequent => {
                let mut played = self.played_albums(listener).await?;
                if query.order == Order::Frequent {
                    played.sort_by(|a, b| b.2.cmp(&a.2).then(b.1.cmp(&a.1)));
                }
                let ids: Vec<WorkId> = played
                    .into_iter()
                    .map(|(album, _, _)| album)
                    .skip(query.offset as usize)
                    .take(query.size as usize)
                    .collect();
                let folder = query.folder;
                self.visible_works(listener, &ids)
                    .await?
                    .into_iter()
                    .filter(|w| folder.is_none_or(|f| w.library_id == f))
                    .collect()
            }
        };
        self.hydrate_albums(listener, works).await
    }

    async fn search(
        &self,
        listener: &Listener,
        query: SearchQuery,
    ) -> MusicResult<wit::SearchResult> {
        let text = query.text.trim();
        let storage = self.storage.as_ref();
        let find = |kind: WorkKind, offset: u32, count: u32| async move {
            if count == 0 {
                return Ok(Vec::new());
            }
            if text.is_empty() {
                let mut q = self
                    .scope(listener, query.folder, vec![kind], SortOrder::TitleAsc)
                    .await?;
                if kind == WorkKind::Artist {
                    q.has_children = Some(true);
                }
                return window(storage, q, offset, count).await;
            }
            let hits = storage
                .search_lexical(
                    text,
                    &SearchFilters {
                        kinds: vec![kind],
                        library_id: query.folder,
                        year: None,
                    },
                    Some(listener.user),
                    offset.saturating_add(count),
                )
                .await
                .map_err(internal)?;
            let ids: Vec<WorkId> = hits
                .into_iter()
                .map(|hit| hit.work)
                .skip(offset as usize)
                .collect();
            let works = self.visible_works(listener, &ids).await?;
            // A search spans libraries of every kind; a protocol asks only of music.
            let music: HashSet<LibraryId> = self
                .libraries(listener)
                .await?
                .into_iter()
                .map(|(id, _)| id)
                .collect();
            Ok(works
                .into_iter()
                .filter(|w| w.kind == kind && music.contains(&w.library_id))
                .collect::<Vec<_>>())
        };
        let artists = find(WorkKind::Artist, query.artist_offset, query.artist_count).await?;
        let albums = find(WorkKind::Album, query.album_offset, query.album_count).await?;
        let tracks = find(WorkKind::Track, query.track_offset, query.track_count).await?;
        Ok(wit::SearchResult {
            artists: self.hydrate_artists(listener, artists, None).await?,
            albums: self.hydrate_albums(listener, albums).await?,
            tracks: self.hydrate_tracks(listener, tracks).await?,
        })
    }

    async fn genres(&self, listener: &Listener) -> MusicResult<Vec<wit::Genre>> {
        let count = |kind| WorkFacetsQuery {
            access_user_id: Some(listener.user),
            category: Some(ContentCategory::Music),
            kinds: vec![kind],
            ..Default::default()
        };
        let mut genres: Vec<wit::Genre> = Vec::new();
        for (kind, tracks) in [(WorkKind::Track, true), (WorkKind::Album, false)] {
            let facets = self
                .storage
                .work_facets(&count(kind))
                .await
                .map_err(internal)?;
            for value in facets
                .into_iter()
                .filter(|f| f.facet == WorkFacet::Genre)
                .flat_map(|f| f.values)
            {
                let genre = match genres
                    .iter_mut()
                    .find(|g| g.name.eq_ignore_ascii_case(&value.label))
                {
                    Some(genre) => genre,
                    None => {
                        genres.push(wit::Genre {
                            name: value.label.clone(),
                            album_count: 0,
                            track_count: 0,
                        });
                        genres.last_mut().ok_or(MusicError::Internal)?
                    }
                };
                if tracks {
                    genre.track_count = value.work_count;
                } else {
                    genre.album_count = value.work_count;
                }
            }
        }
        genres.sort_by_key(|g| std::cmp::Reverse(g.track_count));
        Ok(genres)
    }

    async fn random_tracks(
        &self,
        listener: &Listener,
        query: RandomQuery,
    ) -> MusicResult<Vec<wit::Track>> {
        let mut q = self
            .scope(
                listener,
                query.folder,
                vec![WorkKind::Track],
                SortOrder::Random,
            )
            .await?;
        q.limit = query.size.max(1);
        q.year_min = query.from_year;
        q.year_max = query.to_year;
        if let Some(genre) = &query.genre {
            q.rules = Some(genre_rule(&self.genre_slug(listener, genre).await?));
        }
        let mut works = self.storage.list_works(&q).await.map_err(internal)?.items;
        // A shuffle never picks what the listener hid.
        let ids: Vec<WorkId> = works.iter().map(|w| w.id).collect();
        let hidden =
            crate::radio::hidden_among(self.storage.as_ref(), request_user(listener), &ids)
                .await
                .map_err(gql)?;
        works.retain(|w| !hidden.contains(&w.id));
        self.hydrate_tracks(listener, works).await
    }

    async fn tracks_by_genre(
        &self,
        listener: &Listener,
        genre: String,
        count: u32,
        offset: u32,
        folder: Option<LibraryId>,
    ) -> MusicResult<Vec<wit::Track>> {
        let mut q = self
            .scope(listener, folder, vec![WorkKind::Track], SortOrder::TitleAsc)
            .await?;
        q.rules = Some(genre_rule(&self.genre_slug(listener, &genre).await?));
        let works = window(self.storage.as_ref(), q, offset, count).await?;
        self.hydrate_tracks(listener, works).await
    }

    async fn starred(
        &self,
        listener: &Listener,
        folder: Option<LibraryId>,
    ) -> MusicResult<wit::Starred> {
        let mut lists = Vec::new();
        for kind in [WorkKind::Artist, WorkKind::Album, WorkKind::Track] {
            let mut q = self
                .scope(listener, folder, vec![kind], SortOrder::DateAddedDesc)
                .await?;
            q.favorite_for = Some(listener.user);
            lists.push(all_works(self.storage.as_ref(), q, PAGE as usize).await?);
        }
        let tracks = lists.pop().unwrap_or_default();
        let albums = lists.pop().unwrap_or_default();
        let artists = lists.pop().unwrap_or_default();
        let mut starred = wit::Starred {
            artists: self.hydrate_artists(listener, artists, None).await?,
            albums: self.hydrate_albums(listener, albums).await?,
            tracks: self.hydrate_tracks(listener, tracks).await?,
        };
        // Most recently starred first.
        starred
            .artists
            .sort_by_key(|a| std::cmp::Reverse(a.state.starred_at));
        starred
            .albums
            .sort_by_key(|a| std::cmp::Reverse(a.state.starred_at));
        starred
            .tracks
            .sort_by_key(|t| std::cmp::Reverse(t.state.starred_at));
        Ok(starred)
    }

    async fn similar_tracks(
        &self,
        listener: &Listener,
        id: WorkId,
        count: u32,
    ) -> MusicResult<Vec<wit::Track>> {
        let seed = self
            .visible_works(listener, &[id])
            .await?
            .pop()
            .ok_or(MusicError::NotFound)?;
        let candidates =
            crate::radio::similar_tracks(self.storage.as_ref(), request_user(listener), &[seed.id])
                .await
                .map_err(gql)?;
        // Never the seed's own tracks: an album's or artist's are what it is.
        let mut own: HashSet<WorkId> = HashSet::from([seed.id]);
        match seed.kind {
            WorkKind::Album => own.extend(
                self.tracks_of(listener, seed.id)
                    .await?
                    .iter()
                    .map(|t| t.id),
            ),
            WorkKind::Artist => {
                for album in self.albums_of(listener, seed.id).await? {
                    own.extend(
                        self.tracks_of(listener, album.id)
                            .await?
                            .iter()
                            .map(|t| t.id),
                    );
                }
            }
            _ => {}
        }
        let picked = crate::radio::pick(
            candidates,
            count as usize,
            &own,
            &[],
            &mut crate::radio::Dice::new(crate::play_queue::seed()),
        );
        let works = self.visible_works(listener, &picked).await?;
        self.hydrate_tracks(listener, works).await
    }

    async fn top_tracks(
        &self,
        listener: &Listener,
        artist: String,
        count: u32,
    ) -> MusicResult<Vec<wit::Track>> {
        let name = artist.trim();
        if name.is_empty() {
            return Ok(Vec::new());
        }
        let hits = self
            .storage
            .search_lexical(
                name,
                &SearchFilters {
                    kinds: vec![WorkKind::Artist],
                    ..Default::default()
                },
                Some(listener.user),
                20,
            )
            .await
            .map_err(internal)?;
        let ids: Vec<WorkId> = hits.into_iter().map(|hit| hit.work).collect();
        let Some(artist) = self
            .visible_works(listener, &ids)
            .await?
            .into_iter()
            .find(|w| w.kind == WorkKind::Artist && w.title.eq_ignore_ascii_case(name))
        else {
            return Ok(Vec::new());
        };
        let works = self
            .storage
            .artist_top_tracks(artist.id, listener.user, count)
            .await
            .map_err(internal)?;
        self.hydrate_tracks(listener, works).await
    }

    async fn artist_info(
        &self,
        listener: &Listener,
        id: WorkId,
        similar: u32,
    ) -> MusicResult<wit::ArtistInfo> {
        let work = self.visible(listener, id, WorkKind::Artist).await?;
        let alike: Vec<Work> = if similar == 0 {
            Vec::new()
        } else {
            self.storage
                .sonically_similar(id, listener.user, similar)
                .await
                .map_err(internal)?
                .into_iter()
                .filter(|w| w.kind == WorkKind::Artist && w.id != id)
                .collect()
        };
        Ok(wit::ArtistInfo {
            biography: work.overview.clone(),
            external_ids: external_ids(&work),
            similar: self.hydrate_artists(listener, alike, None).await?,
        })
    }

    async fn album_info(&self, listener: &Listener, id: WorkId) -> MusicResult<wit::AlbumInfo> {
        let work = self.visible(listener, id, WorkKind::Album).await?;
        Ok(wit::AlbumInfo {
            notes: work.overview.clone(),
            external_ids: external_ids(&work),
        })
    }

    async fn lyrics(&self, listener: &Listener, track: WorkId) -> MusicResult<Option<wit::Lyrics>> {
        self.visible(listener, track, WorkKind::Track).await?;
        let lyrics = crate::music::lyrics_of(self.storage.as_ref(), track)
            .await
            .map_err(internal)?;
        Ok(lyrics.map(|lyrics| wit::Lyrics {
            synced: lyrics.synced,
            lines: lyrics
                .lines
                .into_iter()
                .map(|line| wit::LyricLine {
                    start_ms: line.start_ms,
                    text: line.text,
                })
                .collect(),
        }))
    }

    async fn playing_now(&self, listener: &Listener) -> MusicResult<Vec<wit::NowPlaying>> {
        let now = OffsetDateTime::now_utc();
        let playing: Vec<Playing> = {
            let mut all = self
                .playing
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            all.retain(|_, entries| {
                entries.retain(|p| p.until > now);
                !entries.is_empty()
            });
            all.get(&listener.user).cloned().unwrap_or_default()
        };
        let username = self
            .storage
            .get_user(listener.user)
            .await
            .map_err(internal)?
            .map(|user| user.username)
            .unwrap_or_default();
        let mut out = Vec::new();
        for entry in playing.into_iter().rev() {
            let Ok(track) = self.track(listener, entry.track).await else {
                continue;
            };
            out.push(wit::NowPlaying {
                track,
                username: username.clone(),
                player: entry.player,
                started_at: millis(entry.at),
            });
        }
        Ok(out)
    }

    async fn playlists(&self, listener: &Listener) -> MusicResult<Vec<wit::Playlist>> {
        let mut playlists = Vec::new();
        let mut cursor = None;
        loop {
            let page = self
                .storage
                .list_playlists(listener.user, 100, cursor)
                .await
                .map_err(internal)?;
            playlists.extend(page.items);
            if !page.has_next {
                break;
            }
            cursor = page.end_cursor;
        }
        let mut cursor = None;
        loop {
            let page = self
                .storage
                .list_shared_playlists(listener.user, 100, cursor)
                .await
                .map_err(internal)?;
            playlists.extend(page.items);
            if !page.has_next {
                break;
            }
            cursor = page.end_cursor;
        }
        let mut out = Vec::with_capacity(playlists.len());
        for playlist in playlists {
            let tracks: Vec<Work> = self
                .playlist_entries(listener, &playlist)
                .await?
                .into_iter()
                .filter_map(|(_, work)| work)
                .collect();
            out.push(self.playlist_record(listener, &playlist, &tracks).await?);
        }
        Ok(out)
    }

    async fn playlist(
        &self,
        listener: &Listener,
        id: PlaylistId,
    ) -> MusicResult<wit::PlaylistDetail> {
        let (playlist, _) = self.playlist_of(listener, id).await?;
        self.playlist_detail(listener, &playlist).await
    }

    async fn star(&self, listener: &Listener, ids: Vec<WorkId>, starred: bool) -> MusicResult<()> {
        for work in self.visible_works(listener, &ids).await? {
            self.storage
                .set_favorite(listener.user, PlayTarget::Work(work.id), starred)
                .await
                .map_err(internal)?;
            self.emit(DomainEvent::Favorite {
                user: listener.user,
                work: work.id,
                title: work.title,
                favorite: starred,
            });
        }
        Ok(())
    }

    async fn set_rating(&self, listener: &Listener, id: WorkId, rating: u8) -> MusicResult<()> {
        self.visible_works(listener, &[id])
            .await?
            .pop()
            .ok_or(MusicError::NotFound)?;
        let rating = (rating > 0).then(|| f32::from(rating.min(5)) * 2.0);
        self.storage
            .set_rating(
                listener.user,
                PlayTarget::Work(id),
                rating,
                OffsetDateTime::now_utc(),
            )
            .await
            .map_err(internal)
    }

    async fn scrobble(
        &self,
        listener: &Listener,
        id: WorkId,
        at: Option<OffsetDateTime>,
        submission: bool,
        player: String,
    ) -> MusicResult<()> {
        let work = self.visible(listener, id, WorkKind::Track).await?;
        if submission {
            let target = PlayTarget::Work(id);
            let heard_at = at.unwrap_or_else(OffsetDateTime::now_utc);
            // A submission says only that it was heard: the whole track.
            let (_, runtime) = self.file_of(id).await?;
            let listened_ms = runtime.unwrap_or(0);
            self.storage
                .record_listen(listener.user, target, heard_at, listened_ms)
                .await
                .map_err(internal)?;
            crate::playback::log_play_activity(
                &self.storage,
                noflex_storage::domain::ActivityKind::PlayCompleted,
                listener.user,
                target,
            )
            .await
            .map_err(gql)?;
            self.emit(DomainEvent::TrackListened {
                user: listener.user,
                track: id,
                title: work.title.clone(),
                listened_at: heard_at,
                listened_ms: u64::try_from(listened_ms).unwrap_or(0),
            });
            self.emit(DomainEvent::WorkPlayed {
                user: listener.user,
                work: id,
                title: work.title,
            });
            return Ok(());
        }
        let started = at.unwrap_or_else(OffsetDateTime::now_utc);
        let (file, runtime) = self.file_of(id).await?;
        let length = runtime
            .and_then(|ms| u64::try_from(ms).ok())
            .map_or(Duration::ZERO, Duration::from_millis);
        let until = started + length + PLAYING_GRACE;
        {
            let mut all = self
                .playing
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let entries = all.entry(listener.user).or_default();
            // A player plays one track at a time.
            entries.retain(|p| p.player != player);
            entries.push(Playing {
                track: id,
                player,
                at: started,
                until,
            });
        }
        if let Some(file) = file {
            self.emit(DomainEvent::PlaybackStarted {
                user: listener.user,
                work: id,
                title: work.title,
                media_file: file.id,
            });
        }
        Ok(())
    }

    async fn create_playlist(
        &self,
        listener: &Listener,
        name: String,
        tracks: Vec<WorkId>,
    ) -> MusicResult<wit::PlaylistDetail> {
        if name.trim().is_empty() {
            return Err(MusicError::BadInput("a playlist needs a name".into()));
        }
        let tracks = self.tracks_named(listener, &tracks).await?;
        let now = OffsetDateTime::now_utc();
        let playlist = Playlist {
            id: PlaylistId::new(),
            owner_id: listener.user,
            title: name,
            overview: None,
            created_at: now,
            updated_at: now,
            smart: None,
            version: 0,
        };
        self.storage
            .create_playlist(&playlist)
            .await
            .map_err(internal)?;
        let targets: Vec<PlayTarget> = tracks.into_iter().map(PlayTarget::Work).collect();
        self.storage
            .set_playlist_items(playlist.id, &targets, None, None)
            .await
            .map_err(internal)?;
        self.playlist_detail(listener, &playlist).await
    }

    async fn update_playlist(
        &self,
        listener: &Listener,
        id: PlaylistId,
        change: PlaylistChange,
    ) -> MusicResult<()> {
        let (mut playlist, access) = self.playlist_of(listener, id).await?;
        // An editor it's shared with changes its tracks; only its owner
        // renames it.
        let renames = change.name.is_some() || change.comment.is_some();
        if access == PlaylistAccess::Listen {
            return Err(MusicError::BadInput(
                "it's shared with you to listen to".into(),
            ));
        }
        if renames && access != PlaylistAccess::Owner {
            return Err(MusicError::BadInput("only its owner can rename it".into()));
        }
        let edits_tracks =
            change.replace.is_some() || !change.add.is_empty() || !change.remove_indexes.is_empty();
        if edits_tracks && playlist.smart.is_some() {
            return Err(MusicError::BadInput(
                "a smart playlist's tracks follow its rules".into(),
            ));
        }
        if let Some(name) = change.name {
            if name.trim().is_empty() {
                return Err(MusicError::BadInput("a playlist needs a name".into()));
            }
            playlist.title = name;
        }
        if let Some(comment) = change.comment {
            playlist.overview = Some(comment).filter(|c| !c.trim().is_empty());
        }
        if edits_tracks {
            let targets: Vec<PlayTarget> = match &change.replace {
                Some(replace) => self
                    .tracks_named(listener, replace)
                    .await?
                    .into_iter()
                    .map(PlayTarget::Work)
                    .collect(),
                None => {
                    let entries = self.playlist_entries(listener, &playlist).await?;
                    // Indexes count the tracks as listed, which leaves out
                    // entries the listener can't see; those stay.
                    let listed: Vec<usize> = entries
                        .iter()
                        .enumerate()
                        .filter(|(_, (_, work))| work.is_some())
                        .map(|(i, _)| i)
                        .collect();
                    let removed: HashSet<usize> = change
                        .remove_indexes
                        .iter()
                        .filter_map(|i| listed.get(*i as usize).copied())
                        .collect();
                    let mut targets: Vec<PlayTarget> = entries
                        .into_iter()
                        .enumerate()
                        .filter(|(i, _)| !removed.contains(i))
                        .map(|(_, (target, _))| target)
                        .collect();
                    targets.extend(
                        self.tracks_named(listener, &change.add)
                            .await?
                            .into_iter()
                            .map(PlayTarget::Work),
                    );
                    targets
                }
            };
            if targets.len() > MAX_PLAYLIST {
                return Err(MusicError::BadInput(format!(
                    "a playlist holds at most {MAX_PLAYLIST} tracks"
                )));
            }
            self.storage
                .set_playlist_items(playlist.id, &targets, None, Some(request_user(listener)))
                .await
                .map_err(internal)?;
        }
        playlist.updated_at = OffsetDateTime::now_utc();
        self.storage
            .update_playlist(&playlist)
            .await
            .map_err(internal)
    }

    async fn delete_playlist(&self, listener: &Listener, id: PlaylistId) -> MusicResult<()> {
        self.own_playlist(listener, id).await?;
        self.storage.delete_playlist(id).await.map_err(internal)
    }

    async fn play_queue(&self, listener: &Listener) -> MusicResult<Option<wit::SavedQueue>> {
        let Some(queue) = self
            .storage
            .list_play_queues(listener.user, 1)
            .await
            .map_err(internal)?
            .into_iter()
            .next()
        else {
            return Ok(None);
        };
        let items = self
            .storage
            .play_queue_items(queue.id, 0, MAX_QUEUE_ITEMS as u32)
            .await
            .map_err(internal)?;
        let current = queue
            .current
            .and_then(|id| items.iter().find(|item| item.id == id))
            .map(|item| item.track);
        let ids: Vec<WorkId> = items.iter().map(|item| item.track).collect();
        let works = self.visible_works(listener, &ids).await?;
        let changed_by = serde_json::from_value::<ApiSource>(queue.source.clone())
            .map(|source| source.player)
            .unwrap_or_else(|_| "NoFlex".into());
        Ok(Some(wit::SavedQueue {
            tracks: self.hydrate_tracks(listener, works).await?,
            current: current.map(|id| id.to_string()),
            position_ms: queue.position_ms,
            changed_at: millis(queue.updated_at),
            changed_by,
        }))
    }

    async fn save_play_queue(&self, listener: &Listener, save: QueueSave) -> MusicResult<()> {
        let tracks = self.tracks_named(listener, &save.tracks).await?;
        let start = save
            .current
            .and_then(|current| tracks.iter().position(|t| *t == current))
            .unwrap_or(0);
        let mut items = QueueItems::build(&tracks, start, false, crate::play_queue::seed());
        if tracks.is_empty() {
            items.current = None;
        }
        let source = serde_json::to_value(ApiSource {
            api: listener.plugin.0.clone(),
            player: save.player.clone(),
        })
        .map_err(|_| MusicError::Internal)?;
        let latest = self
            .storage
            .list_play_queues(listener.user, 1)
            .await
            .map_err(internal)?
            .into_iter()
            .next()
            .filter(|queue| {
                serde_json::from_value::<ApiSource>(queue.source.clone())
                    .is_ok_and(|source| source.api == listener.plugin.0)
            });
        let now = OffsetDateTime::now_utc();
        let title = format!("Saved from {}", save.player);
        let saved = match latest {
            Some(mut queue) => {
                let expected = queue.version;
                queue.source = source;
                queue.title = title;
                queue.shuffle = false;
                queue.current = items.current;
                queue.position_ms = save.position_ms;
                queue.next_item_id = items.next_item_id;
                queue.updated_at = now;
                self.storage
                    .save_play_queue(&queue, Some(&items), Some(expected))
                    .await
                    .map_err(internal)?
            }
            None => {
                let queue = StoredQueue {
                    id: PlayQueueId::new(),
                    owner: listener.user,
                    source,
                    title,
                    shuffle: false,
                    repeat: RepeatMode::default(),
                    autoplay: false,
                    dj: None,
                    current: items.current,
                    position_ms: save.position_ms,
                    version: 0,
                    next_item_id: items.next_item_id,
                    length: 0,
                    created_at: now,
                    updated_at: now,
                };
                self.storage
                    .save_play_queue(&queue, Some(&items), None)
                    .await
                    .map_err(internal)?
            }
        };
        // Another save landing first wins; this one is already stale.
        if let Some(saved) = saved {
            self.hub.changed(saved.id);
        }
        Ok(())
    }
}
