// SPDX-License-Identifier: AGPL-3.0-only

//! The viewer's playback preferences: one typed record every client reads
//! and writes, kept in `user_preferences` under [`KEY`], which the generic
//! preference API refuses so nothing else writes it in another shape.

use std::sync::Arc;

use async_graphql::{Context, Enum, InputObject, Json, Object, SimpleObject};
use noflex_core::UserId;
use noflex_storage::{Storage, domain::UserPreference};
use noflex_transcoder::ClientCapabilities;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::{error::gql_err, users::authed_principal};

/// The `user_preferences` key the record lives under.
pub(crate) const KEY: &str = "playback";

/// How a viewer's streams start, and the tallest picture they may have.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, Enum)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum StreamingQuality {
    /// Start on the original and leave it for the transcode ladder when the
    /// connection can't hold it.
    #[default]
    Auto,
    /// Start on the original and stay there until the viewer picks another.
    Original,
    #[graphql(name = "UP_TO_2160P")]
    #[serde(rename = "UP_TO_2160P")]
    UpTo2160p,
    #[graphql(name = "UP_TO_1080P")]
    #[serde(rename = "UP_TO_1080P")]
    UpTo1080p,
    #[graphql(name = "UP_TO_720P")]
    #[serde(rename = "UP_TO_720P")]
    UpTo720p,
    #[graphql(name = "UP_TO_480P")]
    #[serde(rename = "UP_TO_480P")]
    UpTo480p,
}

impl StreamingQuality {
    /// The tallest picture the server sends, whatever the client can show.
    pub fn max_height(self) -> Option<u32> {
        match self {
            Self::Auto | Self::Original => None,
            Self::UpTo2160p => Some(2160),
            Self::UpTo1080p => Some(1080),
            Self::UpTo720p => Some(720),
            Self::UpTo480p => Some(480),
        }
    }
}

/// What a player does when a recap, intro, credits or preview starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, Enum)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SkipMode {
    /// Offer a button to skip it.
    #[default]
    Ask,
    /// Skip it unasked, once per playthrough: seeking back into it plays it.
    Auto,
    /// Neither: play it through.
    Never,
}

/// What a player does with each kind of segment.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, SimpleObject, InputObject,
)]
#[serde(default, rename_all = "camelCase")]
#[graphql(input_name = "SegmentSkipInput")]
pub struct SegmentSkip {
    pub recap: SkipMode,
    pub intro: SkipMode,
    /// Credits that run to the end lead to Up Next rather than skipping.
    pub credits: SkipMode,
    pub preview: SkipMode,
}

/// The slowest and fastest a title plays.
const SPEED_RANGE: std::ops::RangeInclusive<f64> = 0.5..=4.0;

/// `speed` on the 0.05 grid players step along, or an error outside 0.5 to 4.
pub(crate) fn speed_on_grid(speed: f64) -> async_graphql::Result<f64> {
    if !SPEED_RANGE.contains(&speed) {
        return Err(async_graphql::Error::new("a speed is from 0.5 to 4"));
    }
    Ok((speed * 20.0).round() / 20.0)
}

/// What the viewer asked of playback, on every device they use.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, SimpleObject)]
#[serde(default, rename_all = "camelCase")]
pub struct PlaybackPreferences {
    /// The quality a device starts at until the viewer picks one there.
    /// A ceiling holds on every device, whatever is picked.
    pub quality: StreamingQuality,
    /// Count down into the next episode or track when one ends.
    pub autoplay_next: bool,
    /// Audio languages to start on, most preferred first, before the
    /// device's own.
    pub audio_languages: Vec<String>,
    /// Start with subtitles on.
    pub subtitles: bool,
    /// Subtitle languages to start on, most preferred first.
    pub subtitle_languages: Vec<String>,
    /// What to do as each kind of segment starts.
    pub skip: SegmentSkip,
    /// The speed an audiobook starts at until the viewer sets one for it,
    /// from 0.5 to 4.
    pub audiobook_speed: f64,
    /// Lift speech above music and effects and even out loud scenes. A
    /// device that can't shape the sound itself asks `startPlaybackSession`
    /// for `dialogueBoost`.
    pub dialogue_boost: bool,
}

impl Default for PlaybackPreferences {
    fn default() -> Self {
        Self {
            quality: StreamingQuality::default(),
            autoplay_next: true,
            audio_languages: Vec::new(),
            subtitles: false,
            subtitle_languages: Vec::new(),
            skip: SegmentSkip::default(),
            audiobook_speed: 1.0,
            dialogue_boost: false,
        }
    }
}

/// A change to the viewer's playback preferences: fields left out keep their
/// value.
#[derive(Debug, Default, InputObject)]
pub struct PlaybackPreferencesInput {
    pub quality: Option<StreamingQuality>,
    pub autoplay_next: Option<bool>,
    pub audio_languages: Option<Vec<String>>,
    pub subtitles: Option<bool>,
    pub subtitle_languages: Option<Vec<String>>,
    pub skip: Option<SegmentSkip>,
    pub audiobook_speed: Option<f64>,
    pub dialogue_boost: Option<bool>,
}

impl PlaybackPreferences {
    fn apply(&mut self, change: PlaybackPreferencesInput) -> async_graphql::Result<()> {
        let PlaybackPreferencesInput {
            quality,
            autoplay_next,
            audio_languages,
            subtitles,
            subtitle_languages,
            skip,
            audiobook_speed,
            dialogue_boost,
        } = change;
        if let Some(speed) = audiobook_speed {
            self.audiobook_speed = speed_on_grid(speed)?;
        }
        if let Some(skip) = skip {
            self.skip = skip;
        }
        if let Some(quality) = quality {
            self.quality = quality;
        }
        if let Some(autoplay_next) = autoplay_next {
            self.autoplay_next = autoplay_next;
        }
        if let Some(languages) = audio_languages {
            self.audio_languages = languages_of(languages);
        }
        if let Some(subtitles) = subtitles {
            self.subtitles = subtitles;
        }
        if let Some(languages) = subtitle_languages {
            self.subtitle_languages = languages_of(languages);
        }
        if let Some(dialogue_boost) = dialogue_boost {
            self.dialogue_boost = dialogue_boost;
        }
        Ok(())
    }

    /// Hold `capabilities` to the viewer's ceiling.
    pub fn limit(&self, capabilities: &mut ClientCapabilities) {
        if let Some(ceiling) = self.quality.max_height() {
            capabilities.max_height = Some(
                capabilities
                    .max_height
                    .map_or(ceiling, |height| height.min(ceiling)),
            );
        }
    }
}

fn languages_of(languages: Vec<String>) -> Vec<String> {
    let mut kept: Vec<String> = Vec::with_capacity(languages.len());
    for language in languages {
        let language = language.trim();
        if !language.is_empty() && !kept.iter().any(|seen| seen == language) {
            kept.push(language.to_string());
        }
    }
    kept
}

/// The user's playback preferences, or the defaults when they've set none.
/// A read that fails is logged and reads as the defaults, so a preference
/// never stops playback.
pub(crate) async fn playback_preferences(
    storage: &Arc<dyn Storage>,
    user: UserId,
) -> PlaybackPreferences {
    match storage.list_user_preferences(user).await {
        Ok(preferences) => preferences
            .into_iter()
            .find(|preference| preference.key == KEY)
            .and_then(|preference| serde_json::from_value(preference.value.0).ok())
            .unwrap_or_default(),
        Err(error) => {
            tracing::warn!(%user, %error, "playback preferences unreadable");
            PlaybackPreferences::default()
        }
    }
}

fn storage<'a>(ctx: &'a Context<'a>) -> async_graphql::Result<&'a Arc<dyn Storage>> {
    ctx.data::<Arc<dyn Storage>>()
        .map_err(|_| async_graphql::Error::new("storage not configured"))
}

#[derive(Default)]
pub struct PlaybackPreferencesQuery;

#[Object]
impl PlaybackPreferencesQuery {
    /// The caller's playback preferences.
    async fn playback_preferences(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<PlaybackPreferences> {
        let principal = authed_principal(ctx)?;
        Ok(playback_preferences(storage(ctx)?, principal.user_id).await)
    }
}

#[derive(Default)]
pub struct PlaybackPreferencesMutation;

#[Object]
impl PlaybackPreferencesMutation {
    /// Change the caller's playback preferences. Fields left out keep their
    /// value. Returns the whole record.
    async fn set_playback_preferences(
        &self,
        ctx: &Context<'_>,
        input: PlaybackPreferencesInput,
    ) -> async_graphql::Result<PlaybackPreferences> {
        let principal = authed_principal(ctx)?;
        let storage = storage(ctx)?;
        let mut preferences = playback_preferences(storage, principal.user_id).await;
        preferences.apply(input)?;
        let value = serde_json::to_value(&preferences).map_err(gql_err)?;
        storage
            .set_user_preference(&UserPreference {
                user_id: principal.user_id,
                key: KEY.to_string(),
                value: Json(value),
                updated_at: OffsetDateTime::now_utc(),
            })
            .await
            .map_err(gql_err)?;
        Ok(preferences)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_keeps_what_it_leaves_out() {
        let mut preferences = PlaybackPreferences {
            subtitle_languages: vec!["ja".into()],
            ..Default::default()
        };
        preferences
            .apply(PlaybackPreferencesInput {
                autoplay_next: Some(false),
                audio_languages: Some(vec![" en ".into(), "".into(), "en".into(), "fr".into()]),
                audiobook_speed: Some(1.33),
                dialogue_boost: Some(true),
                ..Default::default()
            })
            .expect("a valid change");
        assert_eq!(preferences.audiobook_speed, 1.35);
        assert!(preferences.dialogue_boost);
        assert!(!preferences.autoplay_next);
        assert_eq!(preferences.audio_languages, ["en", "fr"]);
        assert_eq!(preferences.subtitle_languages, ["ja"]);
        assert_eq!(preferences.quality, StreamingQuality::Auto);

        let refused = preferences.apply(PlaybackPreferencesInput {
            audiobook_speed: Some(4.5),
            ..Default::default()
        });
        assert!(refused.is_err());
        assert_eq!(preferences.audiobook_speed, 1.35);
    }

    #[test]
    fn a_ceiling_lowers_but_never_raises_the_client_s_own() {
        let mut caps = ClientCapabilities::web();
        let capped = PlaybackPreferences {
            quality: StreamingQuality::UpTo1080p,
            ..Default::default()
        };
        caps.max_height = None;
        capped.limit(&mut caps);
        assert_eq!(caps.max_height, Some(1080));
        caps.max_height = Some(720);
        capped.limit(&mut caps);
        assert_eq!(caps.max_height, Some(720));

        caps.max_height = Some(2160);
        PlaybackPreferences::default().limit(&mut caps);
        assert_eq!(caps.max_height, Some(2160));
    }
}
