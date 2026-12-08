// SPDX-License-Identifier: AGPL-3.0-only

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::{
    error::PluginResult,
    external_id::{ExternalId, RatingFormat, RatingSourceInfo, Vocabulary},
    model::WorkKind,
    providers::metadata::Attribution,
};

/// Longest source slug accepted.
const MAX_SOURCE_LEN: usize = 64;

/// One source's rating of a work, on that source's own scale.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rating {
    /// Whose rating it is, as a stable slug: `imdb`, `tmdb`, `tvdb`,
    /// `rotten-tomatoes`, `metacritic`, ... Not the plugin that reported it.
    pub source: String,
    pub value: f32,
    /// The best `value` can be: 10 for "7.8/10", 100 for "87%".
    pub scale: f32,
    /// How many ratings `value` summarises, when the source says.
    pub votes: Option<u64>,
}

impl Rating {
    /// Whether this can be kept: a source of lowercase ASCII letters, digits
    /// and inner hyphens, a positive finite scale, and a value within it.
    pub fn is_valid(&self) -> bool {
        is_source_slug(&self.source)
            && self.scale.is_finite()
            && self.scale > 0.0
            && self.value.is_finite()
            && (0.0..=self.scale).contains(&self.value)
    }

    /// `value` on a 0–10 scale, so sources can be compared and sorted on.
    pub fn normalized(&self) -> f32 {
        self.value * 10.0 / self.scale
    }
}

/// `value` written as its source writes it, and the scale written after
/// it: `("7.8", Some("/10"))`, `("74", Some("/100"))`, or `("87%", None)` for
/// a [`RatingFormat::Percent`] source out of 100. A scale of 10 or less gets
/// one decimal.
pub fn rating_display(format: RatingFormat, value: f32, scale: f32) -> (String, Option<String>) {
    let decimals = if scale <= 10.0 { 1 } else { 0 };
    let number = |n: f32, decimals: usize| format!("{n:.decimals$}");
    if format == RatingFormat::Percent && scale == 100.0 {
        return (format!("{}%", number(value, 0)), None);
    }
    let scale_text = if scale.fract() == 0.0 {
        number(scale, 0)
    } else {
        number(scale, 1)
    };
    (number(value, decimals), Some(format!("/{scale_text}")))
}

/// Whether `source` is a slug a [`Rating`] may name.
pub fn is_source_slug(source: &str) -> bool {
    !source.is_empty()
        && source.len() <= MAX_SOURCE_LEN
        && !source.starts_with('-')
        && !source.ends_with('-')
        && source
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// How `source` is shown: as a loaded plugin's manifest describes it, else
/// spelled out from its slug's words ("anime-planet" is "Anime Planet").
pub fn rating_source_info(vocabulary: Option<&dyn Vocabulary>, source: &str) -> RatingSourceInfo {
    if let Some(info) = vocabulary.and_then(|v| v.rating_source(source)) {
        return info;
    }
    let label = source
        .split('-')
        .filter(|word| !word.is_empty())
        .map(|word| {
            let mut chars = word.chars();
            chars
                .next()
                .map(|first| first.to_ascii_uppercase().to_string() + chars.as_str())
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ");
    RatingSourceInfo {
        label,
        format: RatingFormat::Score,
    }
}

/// A provider that only adds ratings to works another provider described
/// (OMDb, ...). The host asks every one after applying a work's metadata,
/// with the ids that metadata gave, and keeps each provider's answer apart.
#[async_trait]
pub trait RatingsProvider: Send + Sync {
    fn id(&self) -> &str;

    /// How to credit this provider. Default asks for no credit.
    fn attribution(&self) -> Option<Attribution> {
        None
    }

    /// The ratings this provider has for the `kind` work `ids` name. Empty
    /// when it has none, or none of `ids` is one it can look up.
    async fn fetch(&self, ids: &[ExternalId], kind: WorkKind) -> PluginResult<Vec<Rating>>;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rating(source: &str, value: f32, scale: f32) -> Rating {
        Rating {
            source: source.into(),
            value,
            scale,
            votes: None,
        }
    }

    #[test]
    fn only_sensible_ratings_are_valid() {
        assert!(rating("imdb", 7.8, 10.0).is_valid());
        assert!(rating("rotten-tomatoes", 0.0, 100.0).is_valid());
        assert!(rating("metacritic", 100.0, 100.0).is_valid());
        assert!(!rating("imdb", 10.5, 10.0).is_valid(), "above its scale");
        assert!(!rating("imdb", -1.0, 10.0).is_valid());
        assert!(!rating("imdb", 5.0, 0.0).is_valid());
        assert!(!rating("imdb", f32::NAN, 10.0).is_valid());
        assert!(!rating("imdb", 5.0, f32::INFINITY).is_valid());
        for source in ["", "IMDb", "rotten tomatoes", "-imdb", "imdb-", "imdb/x"] {
            assert!(!rating(source, 5.0, 10.0).is_valid(), "{source:?}");
        }
    }

    #[test]
    fn normalizing_puts_every_scale_out_of_ten() {
        assert_eq!(rating("rotten-tomatoes", 87.0, 100.0).normalized(), 8.7);
        assert_eq!(rating("musicbrainz", 4.0, 5.0).normalized(), 8.0);
        assert_eq!(rating("imdb", 7.5, 10.0).normalized(), 7.5);
    }

    #[test]
    fn each_source_is_written_as_it_writes_itself() {
        let shown = |format, value, scale| {
            let (value, out_of) = rating_display(format, value, scale);
            (value, out_of.unwrap_or_default())
        };
        assert_eq!(
            shown(RatingFormat::Score, 7.8, 10.0),
            ("7.8".into(), "/10".into())
        );
        assert_eq!(
            shown(RatingFormat::Score, 8.0, 10.0),
            ("8.0".into(), "/10".into())
        );
        assert_eq!(
            shown(RatingFormat::Percent, 87.0, 100.0),
            ("87%".into(), "".into())
        );
        assert_eq!(
            shown(RatingFormat::Score, 74.0, 100.0),
            ("74".into(), "/100".into())
        );
        assert_eq!(
            shown(RatingFormat::Score, 4.4, 5.0),
            ("4.4".into(), "/5".into())
        );
    }

    #[test]
    fn undescribed_sources_are_named_from_their_slug() {
        let name = |s| rating_source_info(None, s).label;
        assert_eq!(name("rotten-tomatoes"), "Rotten Tomatoes");
        assert_eq!(name("anime-planet"), "Anime Planet");
        assert_eq!(name("kinopoisk"), "Kinopoisk");
    }
}
