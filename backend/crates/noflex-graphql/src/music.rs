// SPDX-License-Identifier: AGPL-3.0-only

//! Music beyond what a [`Work`](noflex_storage::Work) carries: lyrics, and
//! searching tracks by a description of their sound.

use std::{path::Path, sync::Arc};

use async_graphql::{Context, Enum, Object, SimpleObject};
use noflex_core::{LibraryId, MediaFileId, WorkId, WorkKind};
use noflex_plugin_host::{PluginRegistry, embed_music_texts, lyrics_providers::LyricsProviders};
use noflex_storage::{
    Storage, Work,
    domain::LibraryKind,
    loudness::MusicLoudness,
    music::OnlineLyrics,
    sweet_fade::{self, TransitionPlan},
};
use noflex_transcoder::probe::ProbeReport;
use serde::Deserialize;

use crate::{access, error::internal};

/// The longest description `sonicSearch` takes, in characters: CLAP reads
/// at most 77 tokens.
const MAX_DESCRIPTION_CHARS: usize = 300;

/// Where a track's lyrics came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Enum)]
pub enum LyricsSource {
    /// A `.lrc` or `.txt` file beside the track.
    Sidecar,
    /// A lyrics tag inside the file.
    Embedded,
    /// Found online by a lyrics provider; `Lyrics.credit` says whose.
    Online,
}

/// One line of lyrics.
#[derive(Debug, Clone, PartialEq, Eq, SimpleObject)]
pub struct LyricLine {
    /// When the line is sung, from the start of the track; null for
    /// lyrics without timing.
    pub start_ms: Option<i64>,
    pub text: String,
}

/// A track's lyrics, as lines in the order they're sung.
#[derive(Debug, Clone, PartialEq, Eq, SimpleObject)]
pub struct Lyrics {
    /// Every line has a time, so a player can follow along.
    pub synced: bool,
    pub lines: Vec<LyricLine>,
    pub source: LyricsSource,
    /// Whom to credit wherever they show, for lyrics found online ("Lyrics
    /// from LRCLIB"): shown under them, linking its page. Null for the
    /// files' own.
    pub credit: Option<noflex_core::providers::TextSource>,
}

/// The largest lyrics file read: a song's lyrics run to a few kilobytes,
/// so anything past this isn't lyrics.
const MAX_LYRICS_BYTES: u64 = 256 * 1024;

/// `[mm:ss]`, `[mm:ss.xx]` or `[mm:ss.xxx]` as milliseconds.
fn timestamp(tag: &str) -> Option<i64> {
    let (minutes, rest) = tag.split_once(':')?;
    let minutes: i64 = minutes.trim().parse().ok()?;
    let (seconds, fraction) = rest.split_once(['.', ':']).unwrap_or((rest, "0"));
    let seconds: i64 = seconds.trim().parse().ok()?;
    let fraction = fraction.trim();
    let digits = fraction.len().min(3);
    let fraction: i64 = fraction.get(..digits)?.parse().ok()?;
    let millis = fraction * 10_i64.pow(3 - u32::try_from(digits).ok()?);
    (seconds < 60).then_some(minutes * 60_000 + seconds * 1000 + millis)
}

/// Lines of `text`, timed where it's LRC. A line may carry several
/// timestamps (a repeated chorus); `[offset:±ms]` shifts them all, and other
/// `[tag:value]` headers are left out.
fn parse_lyrics(text: &str) -> Vec<LyricLine> {
    let mut offset = 0_i64;
    let mut lines = Vec::new();
    for raw in text.lines() {
        let mut rest = raw.trim();
        let mut times = Vec::new();
        let mut header = false;
        while let Some(body) = rest.strip_prefix('[') {
            let Some((tag, after)) = body.split_once(']') else {
                break;
            };
            match timestamp(tag) {
                Some(ms) => times.push(ms),
                None => {
                    if let Some(value) = tag.strip_prefix("offset:") {
                        offset = value.trim().parse().unwrap_or(0);
                    }
                    header = true;
                }
            }
            rest = after.trim_start();
        }
        if header && times.is_empty() {
            continue;
        }
        let text = rest.trim().to_string();
        if times.is_empty() {
            lines.push(LyricLine {
                start_ms: None,
                text,
            });
        } else {
            // LRC's offset is how much earlier the lyrics should show.
            lines.extend(times.into_iter().map(|ms| LyricLine {
                start_ms: Some((ms - offset).max(0)),
                text: text.clone(),
            }));
        }
    }
    if lines.iter().any(|l| l.start_ms.is_some()) {
        lines.retain(|l| l.start_ms.is_some());
        lines.sort_by_key(|l| l.start_ms);
    } else {
        // Untimed lyrics keep their stanza breaks but not a ragged edge.
        while lines.last().is_some_and(|l| l.text.is_empty()) {
            lines.pop();
        }
    }
    lines
}

fn lyrics_from(text: &str, source: LyricsSource) -> Option<Lyrics> {
    let lines = parse_lyrics(text);
    if lines.iter().all(|l| l.text.is_empty()) {
        return None;
    }
    Some(Lyrics {
        synced: lines.iter().all(|l| l.start_ms.is_some()),
        lines,
        source,
        credit: None,
    })
}

async fn sidecar(file: &Path) -> Option<String> {
    for ext in ["lrc", "txt"] {
        let path = file.with_extension(ext);
        let Ok(meta) = tokio::fs::metadata(&path).await else {
            continue;
        };
        if meta.len() > MAX_LYRICS_BYTES {
            continue;
        }
        if let Ok(bytes) = tokio::fs::read(&path).await {
            return Some(String::from_utf8_lossy(&bytes).into_owned());
        }
    }
    None
}

fn embedded(probe: &serde_json::Value) -> Option<String> {
    let report = ProbeReport::deserialize(probe).ok()?;
    report
        .tags
        .iter()
        .find(|(key, _)| key.starts_with("lyrics") || key.starts_with("unsyncedlyrics"))
        .map(|(_, value)| value.clone())
}

/// Track `id`'s own lyrics: a `.lrc` or `.txt` beside its file first, else
/// what the file embeds, else what was found online for it before. `None`
/// for anything but a track, and for a track with none. Asks no provider;
/// the caller checks who may see it.
pub(crate) async fn lyrics_of(
    storage: &dyn Storage,
    id: WorkId,
) -> Result<Option<Lyrics>, noflex_storage::StorageError> {
    let Some(work) = storage.get_work(id).await? else {
        return Ok(None);
    };
    if work.kind != WorkKind::Track {
        return Ok(None);
    }
    for edition in storage.editions_for_work(id).await? {
        for file in storage.media_files_for_edition(edition.id).await? {
            if let Some(lyrics) = sidecar(Path::new(&file.path))
                .await
                .and_then(|text| lyrics_from(&text, LyricsSource::Sidecar))
            {
                return Ok(Some(lyrics));
            }
            if let Some(lyrics) =
                embedded(&file.probe.0).and_then(|text| lyrics_from(&text, LyricsSource::Embedded))
            {
                return Ok(Some(lyrics));
            }
        }
    }
    Ok(storage.online_lyrics(id).await?.as_ref().and_then(online))
}

/// What was found online, as lyrics; `None` for a miss or an instrumental.
fn online(found: &OnlineLyrics) -> Option<Lyrics> {
    let mut lyrics = lyrics_from(found.text.as_deref()?, LyricsSource::Online)?;
    lyrics.credit = found.source.clone();
    Some(lyrics)
}

/// The longest `trackLyrics` waits for a provider before answering without
/// it; the provider's answer is kept when it comes, for the next ask.
const ONLINE_WAIT: std::time::Duration = std::time::Duration::from_secs(6);

/// Tracks being asked about online now, so concurrent readers ask once.
static ASKING: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<WorkId>>> =
    std::sync::LazyLock::new(Default::default);

/// Track `id`'s lyrics from the online providers, asked now when they
/// haven't been, or when it's time to ask again. Waits [`ONLINE_WAIT`] at
/// most; a slower answer is kept for the next ask.
async fn ask_online(
    ctx: &Context<'_>,
    storage: &Arc<dyn Storage>,
    id: WorkId,
) -> async_graphql::Result<Option<Lyrics>> {
    let kept = storage.online_lyrics(id).await.map_err(internal)?;
    let now = time::OffsetDateTime::now_utc();
    if let Some(kept) = &kept
        && kept.retry_at.is_none_or(|at| at > now)
    {
        return Ok(online(kept));
    }
    let Some(metadata) = ctx.data_opt::<Arc<noflex_plugin_host::MetadataService>>() else {
        return Ok(kept.as_ref().and_then(online));
    };
    let providers = LyricsProviders::new(storage.clone(), metadata.clone());
    if !providers.any() {
        return Ok(kept.as_ref().and_then(online));
    }
    let first = ASKING
        .lock()
        .map(|mut asking| asking.insert(id))
        .unwrap_or(false);
    if !first {
        return Ok(kept.as_ref().and_then(online));
    }
    let asked = tokio::spawn(async move {
        let found = providers.fetch(id).await;
        if let Ok(mut asking) = ASKING.lock() {
            asking.remove(&id);
        }
        found
    });
    match tokio::time::timeout(ONLINE_WAIT, asked).await {
        Ok(Ok(Ok(found))) => Ok(online(&found)),
        Ok(Ok(Err(error))) => {
            tracing::warn!(track = %id, %error, "online lyrics not kept");
            Ok(kept.as_ref().and_then(online))
        }
        Ok(Err(_)) | Err(_) => Ok(kept.as_ref().and_then(online)),
    }
}

/// A file's track, if the caller can see it, and its loudness where
/// measured.
async fn measured(
    storage: &dyn Storage,
    user: noflex_storage::RequestUser,
    file: MediaFileId,
) -> async_graphql::Result<Option<(Work, Option<MusicLoudness>)>> {
    let Some(work) = storage.work_for_media_file(file).await.map_err(internal)? else {
        return Ok(None);
    };
    if work.kind != WorkKind::Track
        || !storage
            .user_can_access_work(user.user_id, work.id)
            .await
            .map_err(internal)?
    {
        return Ok(None);
    }
    let loudness = match storage.media_loudness(file).await.map_err(internal)? {
        Some(measured) => match measured.value {
            Some(track) => {
                let album = storage.album_loudness(file).await.map_err(internal)?;
                Some(MusicLoudness::new(&track, album.as_ref()))
            }
            None => None,
        },
        None => None,
    };
    Ok(Some((work, loudness)))
}

/// Whether `next` follows `track` on the same album: the next number on its
/// disc, or the first of the next disc.
fn follows(track: &Work, next: &Work) -> bool {
    if track.parent_id.is_none() || track.parent_id != next.parent_id {
        return false;
    }
    let (Some(number), Some(next_number)) = (track.index_number, next.index_number) else {
        return false;
    };
    let disc = track.parent_index.unwrap_or(1);
    let next_disc = next.parent_index.unwrap_or(1);
    (next_disc == disc && next_number == number + 1) || (next_disc == disc + 1 && next_number == 1)
}

#[derive(Default)]
pub(crate) struct MusicQuery;

#[Object]
impl MusicQuery {
    /// The caller's own listening over `period`, from their listen log:
    /// time listened, their top artists, albums, tracks and genres (`top`
    /// of each, default 10, at most 50) and a per-day series.
    /// `utcOffsetMinutes` sets where their days start and aligns the window
    /// to them, as `playHistoryChart` does.
    async fn my_listening_stats(
        &self,
        ctx: &Context<'_>,
        period: crate::stats::StatsRange,
        utc_offset_minutes: Option<i32>,
        top: Option<u32>,
    ) -> async_graphql::Result<crate::listening::ListeningStats> {
        crate::listening::my_listening_stats(ctx, period, utc_offset_minutes, top).await
    }

    /// How the track in file `from` should hand over to the one in file `to`
    /// (sweet fades): gapless for the next track on an album, planned from
    /// both tracks' measured loudness otherwise, overlapping at most
    /// `maxOverlapMs` (default 10 s), and plain when either is unmeasured.
    /// Null when the caller can't see either.
    async fn music_transition(
        &self,
        ctx: &Context<'_>,
        from: MediaFileId,
        to: MediaFileId,
        #[graphql(default = 10_000)] max_overlap_ms: u32,
    ) -> async_graphql::Result<Option<TransitionPlan>> {
        let user = access::request_user(ctx)?;
        let storage = ctx
            .data::<Arc<dyn Storage>>()
            .map_err(|_| async_graphql::Error::new("storage not configured"))?;
        let (Some((track, outgoing)), Some((next, incoming))) = (
            measured(storage.as_ref(), user, from).await?,
            measured(storage.as_ref(), user, to).await?,
        ) else {
            return Ok(None);
        };
        let duration_ms = match &outgoing {
            Some(loudness) => loudness.duration_ms,
            None => storage
                .editions_for_work(track.id)
                .await
                .map_err(internal)?
                .iter()
                .find_map(|e| e.runtime_ms)
                .and_then(|ms| u64::try_from(ms).ok())
                .unwrap_or(0),
        };
        Ok(Some(sweet_fade::plan(
            outgoing.as_ref(),
            duration_ms,
            incoming.as_ref(),
            follows(&track, &next),
            max_overlap_ms.min(30_000),
        )))
    }

    /// A track's lyrics: a `.lrc` or `.txt` beside its file first, else
    /// what the file embeds, else what an online lyrics provider has, asked
    /// the first time (waiting a few seconds at most) and again after a
    /// miss only once some days have passed. Null when it has none, or the
    /// caller can't see it.
    async fn track_lyrics(
        &self,
        ctx: &Context<'_>,
        id: WorkId,
    ) -> async_graphql::Result<Option<Lyrics>> {
        let user = access::request_user(ctx)?;
        let storage = ctx
            .data::<Arc<dyn Storage>>()
            .map_err(|_| async_graphql::Error::new("storage not configured"))?;
        if !storage
            .user_can_access_work(user.user_id, id)
            .await
            .map_err(internal)?
        {
            return Ok(None);
        }
        if let Some(lyrics) = lyrics_of(storage.as_ref(), id).await.map_err(internal)? {
            return Ok(Some(lyrics));
        }
        let is_track = storage
            .get_work(id)
            .await
            .map_err(internal)?
            .is_some_and(|w| w.kind == WorkKind::Track);
        if !is_track {
            return Ok(None);
        }
        ask_online(ctx, storage, id).await
    }

    /// Tracks that sound as `text` describes them ("dreamy synth pop with a
    /// slow beat"), nearest first, from `libraryId` or every music library
    /// the caller can see, as music's sonic analysis hears them. Empty
    /// until it has heard tracks. `first` defaults to 50, max 200.
    #[graphql(complexity = "5 + first.unwrap_or(50).clamp(1, 200) as usize * child_complexity")]
    async fn sonic_search(
        &self,
        ctx: &Context<'_>,
        text: String,
        library_id: Option<LibraryId>,
        first: Option<i32>,
    ) -> async_graphql::Result<Vec<Work>> {
        let user = access::request_user(ctx)?;
        let text = text.trim();
        if text.is_empty() {
            return Ok(Vec::new());
        }
        if text.chars().count() > MAX_DESCRIPTION_CHARS {
            return Err(async_graphql::Error::new(format!(
                "a description is at most {MAX_DESCRIPTION_CHARS} characters"
            )));
        }
        let storage = ctx
            .data::<Arc<dyn Storage>>()
            .map_err(|_| async_graphql::Error::new("storage not configured"))?;
        let visible = storage
            .visible_library_ids(user.user_id)
            .await
            .map_err(internal)?;
        let libraries: Vec<LibraryId> = storage
            .list_libraries()
            .await
            .map_err(internal)?
            .into_iter()
            .filter(|library| {
                library.kind == LibraryKind::Music
                    && visible.contains(&library.id)
                    && library_id.is_none_or(|wanted| wanted == library.id)
            })
            .map(|library| library.id)
            .collect();
        if libraries.is_empty() {
            return Ok(Vec::new());
        }
        let Some(registry) = ctx.data_opt::<Arc<PluginRegistry>>() else {
            return Ok(Vec::new());
        };
        let (namespace, vector) = match embed_music_texts(registry, vec![text.to_string()]).await {
            Ok(Some(mut outcome)) if !outcome.vectors.is_empty() => {
                (outcome.namespace, outcome.vectors.remove(0))
            }
            Ok(_) => return Ok(Vec::new()),
            Err(error) => {
                tracing::warn!(%error, "sonic search: embedding the description failed");
                return Err(async_graphql::Error::new(
                    "searching music by its sound isn't available right now",
                ));
            }
        };
        let limit = first.unwrap_or(50).clamp(1, 200) as u32;
        Ok(storage
            .sonic_search(&libraries, &namespace, &vector, user.user_id, limit)
            .await
            .map_err(internal)?
            .into_iter()
            .map(|(work, _)| work)
            .collect())
    }

    /// The tracks the caller hid ("Don't play this"), the latest first, for
    /// putting back. Only those they can still see.
    async fn hidden_tracks(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<Work>> {
        let user = access::request_user(ctx)?;
        let storage = ctx
            .data::<Arc<dyn Storage>>()
            .map_err(|_| async_graphql::Error::new("storage not configured"))?;
        let ids = storage
            .hidden_tracks(user.user_id)
            .await
            .map_err(internal)?;
        let visible: std::collections::HashSet<WorkId> = storage
            .accessible_work_ids(user.user_id, &ids)
            .await
            .map_err(internal)?
            .into_iter()
            .collect();
        let ids: Vec<WorkId> = ids.into_iter().filter(|id| visible.contains(id)).collect();
        let mut works: std::collections::HashMap<WorkId, Work> = storage
            .get_works(&ids)
            .await
            .map_err(internal)?
            .into_iter()
            .map(|w| (w.id, w))
            .collect();
        Ok(ids.iter().filter_map(|id| works.remove(id)).collect())
    }
}

#[derive(Default)]
pub(crate) struct MusicMutation;

#[Object]
impl MusicMutation {
    /// Hide a track from everything picked for the caller ("Don't play
    /// this"): radios, shuffles, mixes, the guest DJ, Sonic Adventure and
    /// Sage, autoplay, and a straight play-through of its album or playlist
    /// unless it's the track they started on. It still lists where it is,
    /// and plays when picked. `hidden: false` lets it play again.
    async fn set_track_hidden(
        &self,
        ctx: &Context<'_>,
        id: WorkId,
        hidden: bool,
    ) -> async_graphql::Result<noflex_storage::UserData> {
        let user = access::request_user(ctx)?;
        let storage = ctx
            .data::<Arc<dyn Storage>>()
            .map_err(|_| async_graphql::Error::new("storage not configured"))?;
        let track = storage
            .get_work(id)
            .await
            .map_err(internal)?
            .filter(|w| w.kind == WorkKind::Track);
        let visible = match track {
            Some(track) => access::visible_work(storage, user, track).await?,
            None => None,
        };
        if visible.is_none() {
            return Err(async_graphql::Error::new("track not found"));
        }
        storage
            .set_track_hidden(user.user_id, id, hidden)
            .await
            .map_err(internal)?;
        storage
            .user_data(user.user_id, noflex_core::PlayTarget::Work(id))
            .await
            .map_err(internal)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(start_ms: Option<i64>, text: &str) -> LyricLine {
        LyricLine {
            start_ms,
            text: text.into(),
        }
    }

    #[test]
    fn lrc_lines_are_timed_and_sorted() {
        let lyrics = parse_lyrics(
            "[ar:Band]\n[offset:+500]\n[00:12.30]First\n[01:02.5][00:20.00]Chorus\n\n",
        );
        assert_eq!(
            lyrics,
            [
                line(Some(11_800), "First"),
                line(Some(19_500), "Chorus"),
                line(Some(62_000), "Chorus"),
            ]
        );
    }

    #[test]
    fn plain_lyrics_keep_their_stanzas() {
        let lyrics = lyrics_from("One\nTwo\n\nThree\n\n", LyricsSource::Embedded).unwrap();
        assert!(!lyrics.synced);
        assert_eq!(
            lyrics.lines,
            [
                line(None, "One"),
                line(None, "Two"),
                line(None, ""),
                line(None, "Three")
            ]
        );
    }

    #[test]
    fn three_digit_fractions_are_milliseconds() {
        assert_eq!(timestamp("00:01.234"), Some(1_234));
        assert_eq!(timestamp("02:03"), Some(123_000));
        assert_eq!(timestamp("ar:Band"), None);
    }

    fn track(album: Option<WorkId>, disc: i32, number: i32) -> Work {
        let now = time::OffsetDateTime::now_utc();
        Work {
            id: WorkId::new(),
            kind: WorkKind::Track,
            parent_id: album,
            library_id: noflex_core::LibraryId::new(),
            title: String::new(),
            sort_title: String::new(),
            year: None,
            release_date: None,
            overview: None,
            external_ids: vec![],
            index_number: Some(number),
            index_end: None,
            parent_index: Some(disc),
            metadata_status: noflex_core::MetadataStatus::Unconfirmed,
            tagline: None,
            original_title: None,
            community_rating: None,
            locked_fields: vec![],
            metadata_provider: None,
            scan_key: None,
            added_at: now,
            updated_at: now,
        }
    }

    #[test]
    fn the_next_track_or_next_disc_on_an_album_follows() {
        let album = Some(WorkId::new());
        assert!(follows(&track(album, 1, 3), &track(album, 1, 4)));
        assert!(follows(&track(album, 1, 12), &track(album, 2, 1)));
        assert!(!follows(&track(album, 1, 3), &track(album, 1, 5)));
        assert!(!follows(&track(album, 1, 4), &track(album, 1, 3)));
        assert!(!follows(
            &track(album, 1, 3),
            &track(Some(WorkId::new()), 1, 4)
        ));
        assert!(!follows(&track(None, 1, 3), &track(None, 1, 4)));
    }

    #[test]
    fn blank_lyrics_are_none() {
        assert!(lyrics_from("\n  \n", LyricsSource::Sidecar).is_none());
    }
}
