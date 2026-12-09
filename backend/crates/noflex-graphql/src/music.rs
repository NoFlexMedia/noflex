// SPDX-License-Identifier: AGPL-3.0-only

//! Music beyond what a [`Work`](noflex_storage::Work) carries: lyrics.

use std::{path::Path, sync::Arc};

use async_graphql::{Context, Enum, Object, SimpleObject};
use noflex_core::{WorkId, WorkKind};
use noflex_storage::Storage;
use noflex_transcoder::probe::ProbeReport;
use serde::Deserialize;

use crate::{access, error::internal};

/// Where a track's lyrics came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Enum)]
pub enum LyricsSource {
    /// A `.lrc` or `.txt` file beside the track.
    Sidecar,
    /// A lyrics tag inside the file.
    Embedded,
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

#[derive(Default)]
pub(crate) struct MusicQuery;

#[Object]
impl MusicQuery {
    /// A track's lyrics: a `.lrc` or `.txt` beside its file first, else
    /// what the file embeds. Null when it has none, or the caller can't see
    /// it.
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
        let Some(work) = storage.get_work(id).await.map_err(internal)? else {
            return Ok(None);
        };
        if work.kind != WorkKind::Track {
            return Ok(None);
        }
        for edition in storage.editions_for_work(id).await.map_err(internal)? {
            for file in storage
                .media_files_for_edition(edition.id)
                .await
                .map_err(internal)?
            {
                if let Some(lyrics) = sidecar(Path::new(&file.path))
                    .await
                    .and_then(|text| lyrics_from(&text, LyricsSource::Sidecar))
                {
                    return Ok(Some(lyrics));
                }
                if let Some(lyrics) = embedded(&file.probe.0)
                    .and_then(|text| lyrics_from(&text, LyricsSource::Embedded))
                {
                    return Ok(Some(lyrics));
                }
            }
        }
        Ok(None)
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

    #[test]
    fn blank_lyrics_are_none() {
        assert!(lyrics_from("\n  \n", LyricsSource::Sidecar).is_none());
    }
}
