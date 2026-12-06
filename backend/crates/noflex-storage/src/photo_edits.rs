// SPDX-License-Identifier: AGPL-3.0-only

//! Storage-shape types for photo edits: the recipe a photo's Edited edition
//! is rendered from, and what rendering it made.
//!
//! The recipe's math (what each field does to the pixels) is defined once,
//! in `noflex-server/src/photos/edit.rs`; the web editor's shader follows it.

use async_graphql::{Enum, InputObject, SimpleObject};
use noflex_core::{MediaFileId, WorkId};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

/// The recipe format [`PhotoEditRecipe::version`] names.
pub const RECIPE_VERSION: u32 = 1;

/// The most a straighten turns, either way, in degrees.
pub const MAX_STRAIGHTEN: f64 = 45.0;

/// The smallest share of a side a crop keeps.
pub const MIN_CROP: f64 = 0.01;

/// The area of the picture an edit keeps, as shares of the straightened
/// frame, from its top-left corner.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, SimpleObject, InputObject)]
#[graphql(input_name = "PhotoCropInput")]
pub struct PhotoCrop {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl PhotoCrop {
    /// The whole frame.
    pub const FULL: Self = Self {
        x: 0.0,
        y: 0.0,
        width: 1.0,
        height: 1.0,
    };
}

/// Tone and colour, each from -1 to 1 with 0 leaving the picture as it was.
#[derive(
    Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize, SimpleObject, InputObject,
)]
#[graphql(input_name = "PhotoAdjustmentsInput")]
#[serde(default)]
pub struct PhotoAdjustments {
    /// Brighter or darker, two stops at the ends.
    #[graphql(default)]
    pub exposure: f64,
    #[graphql(default)]
    pub contrast: f64,
    /// Lifts or recovers the brightest tones.
    #[graphql(default)]
    pub highlights: f64,
    /// Lifts or deepens the darkest tones.
    #[graphql(default)]
    pub shadows: f64,
    /// At -1, black and white.
    #[graphql(default)]
    pub saturation: f64,
    /// Toward amber, or toward blue.
    #[graphql(default)]
    pub warmth: f64,
    /// Toward magenta, or toward green.
    #[graphql(default)]
    pub tint: f64,
    /// Darkens the corners, or lightens them below 0.
    #[graphql(default)]
    pub vignette: f64,
}

impl PhotoAdjustments {
    fn values(&self) -> [f64; 8] {
        [
            self.exposure,
            self.contrast,
            self.highlights,
            self.shadows,
            self.saturation,
            self.warmth,
            self.tint,
            self.vignette,
        ]
    }

    /// Whether every adjustment is at 0.
    pub fn is_neutral(&self) -> bool {
        self.values().iter().all(|v| *v == 0.0)
    }
}

/// The part of a video an edit keeps, in milliseconds from its start.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, SimpleObject, InputObject)]
#[graphql(input_name = "PhotoTrimInput")]
pub struct PhotoTrim {
    pub start_ms: u64,
    /// Null runs to the end.
    pub end_ms: Option<u64>,
}

/// How a photo is edited, applied to its original in this order: turned a
/// quarter at a time, flipped, straightened, cropped, then adjusted. A
/// video's edit is a trim alone.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, SimpleObject, InputObject)]
#[graphql(input_name = "PhotoEditRecipeInput")]
#[serde(default)]
pub struct PhotoEditRecipe {
    /// The recipe's format; 1.
    #[graphql(default = 1)]
    pub version: u32,
    /// Quarter turns clockwise, 0 to 3, after the camera's own orientation.
    #[graphql(default)]
    pub rotate: u8,
    /// Mirrored left to right, after turning.
    #[graphql(default)]
    pub flip_horizontal: bool,
    /// Mirrored top to bottom, after turning.
    #[graphql(default)]
    pub flip_vertical: bool,
    /// Degrees clockwise about the centre, -45 to 45.
    #[graphql(default)]
    pub straighten: f64,
    /// Null keeps the whole frame.
    #[graphql(default)]
    pub crop: Option<PhotoCrop>,
    #[graphql(default)]
    pub adjustments: PhotoAdjustments,
    /// The preset the adjustments started from, for showing which; the
    /// adjustments alone say what's done.
    #[graphql(default)]
    pub filter: Option<String>,
    /// A video's kept span.
    #[graphql(default)]
    pub trim: Option<PhotoTrim>,
}

impl Default for PhotoEditRecipe {
    fn default() -> Self {
        Self {
            version: RECIPE_VERSION,
            rotate: 0,
            flip_horizontal: false,
            flip_vertical: false,
            straighten: 0.0,
            crop: None,
            adjustments: PhotoAdjustments::default(),
            filter: None,
            trim: None,
        }
    }
}

impl PhotoEditRecipe {
    /// Check the recipe is one this server renders, for a video when
    /// `video`. The message is for the person editing.
    pub fn validate(&self, video: bool) -> Result<(), String> {
        if self.version != RECIPE_VERSION {
            return Err(format!(
                "this server edits with recipe version {RECIPE_VERSION}"
            ));
        }
        if let Some(filter) = &self.filter
            && (filter.is_empty() || filter.len() > 40)
        {
            return Err("a filter's name is 1 to 40 bytes".into());
        }
        if video {
            if self.changes_pixels() {
                return Err("a video's edit is a trim".into());
            }
            if let Some(trim) = self.trim
                && trim.end_ms.is_some_and(|end| end <= trim.start_ms)
            {
                return Err("a trim ends after it starts".into());
            }
            return Ok(());
        }
        if self.trim.is_some() {
            return Err("only a video can be trimmed".into());
        }
        if self.rotate > 3 {
            return Err("turn a quarter at a time, 0 to 3".into());
        }
        if !self.straighten.is_finite() || self.straighten.abs() > MAX_STRAIGHTEN {
            return Err(format!(
                "straighten by at most {MAX_STRAIGHTEN} degrees either way"
            ));
        }
        if !self
            .adjustments
            .values()
            .iter()
            .all(|v| v.is_finite() && (-1.0..=1.0).contains(v))
        {
            return Err("an adjustment is from -1 to 1".into());
        }
        if let Some(crop) = self.crop {
            let PhotoCrop {
                x,
                y,
                width,
                height,
            } = crop;
            let sides = [x, y, width, height];
            // A hair of slack for clients rounding in floating point.
            let inside = |start: f64, size: f64| start >= 0.0 && start + size <= 1.0 + 1e-6;
            if !sides.iter().all(|v| v.is_finite())
                || width < MIN_CROP
                || height < MIN_CROP
                || !inside(x, width)
                || !inside(y, height)
            {
                return Err("a crop is a share of the picture, inside it".into());
            }
        }
        Ok(())
    }

    /// Whether it changes a still's pixels at all.
    pub fn changes_pixels(&self) -> bool {
        self.rotate != 0
            || self.flip_horizontal
            || self.flip_vertical
            || self.straighten != 0.0
            || self.crop.is_some_and(|crop| crop != PhotoCrop::FULL)
            || !self.adjustments.is_neutral()
    }
}

/// Where an edit stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
pub enum PhotoEditState {
    /// Saved, and its Edited picture is being made. Until then the last one
    /// made, if any, shows.
    Pending,
    /// Its Edited picture is made, or for a video, it applies as it plays.
    Ready,
    /// The original couldn't be read to make it.
    Failed,
}

/// The picture an edit made: the Edited edition's file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhotoRendition {
    pub media_file_id: MediaFileId,
    /// Upright pixels.
    pub width: u32,
    pub height: u32,
    pub thumbhash: Vec<u8>,
}

/// A photo or video's edit: what's saved, and what it has made.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, SimpleObject)]
#[graphql(complex)]
pub struct PhotoEdit {
    #[graphql(skip)]
    pub work_id: WorkId,
    pub recipe: PhotoEditRecipe,
    pub saved_at: OffsetDateTime,
    pub state: PhotoEditState,
    /// Counts saves, so a picture made from one that's since been replaced
    /// isn't recorded over it.
    #[graphql(skip)]
    pub revision: i64,
    /// The last picture made, which may be from an earlier save while this
    /// one is pending.
    #[graphql(skip)]
    pub rendition: Option<PhotoRendition>,
}

#[async_graphql::ComplexObject]
impl PhotoEdit {
    /// The edited picture full size, a JPEG, for downloading; null until
    /// it's made, and for a video.
    async fn edited_url(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Option<String>> {
        match &self.rendition {
            Some(rendition) => crate::photos::signed_photo_url(
                ctx,
                self.work_id,
                &rendition_file(rendition.media_file_id, "full"),
                None,
            )
            .map(Some),
            None => Ok(None),
        }
    }

    /// A video's trimmed span as one file, cut at keyframes; null for a
    /// still or an edit that keeps it whole.
    async fn trimmed_url(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Option<String>> {
        if self.recipe.trim.is_none() {
            return Ok(None);
        }
        crate::photos::signed_photo_url(
            ctx,
            self.work_id,
            &format!("trimmed/{}", self.revision),
            None,
        )
        .map(Some)
    }
}

/// The file name under `/photos/assets/{work}/` for one of a rendition's
/// pictures: `full`, `thumb` or `preview`. The rendition's id is in it, so a
/// new one is a new URL.
pub fn rendition_file(rendition: MediaFileId, picture: &str) -> String {
    format!("edited/{rendition}/{picture}")
}

/// What rendering an edit came to.
// Made once a render and only ever borrowed, so its size costs nothing.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone)]
pub enum EditRender {
    /// Its picture, as the Edited edition's one file, and the pictures made
    /// from that, of the [`edited`](crate::PhotoDerivativeKind::edited)
    /// kinds.
    Made {
        edition: crate::Edition,
        media_file: crate::MediaFile,
        derivatives: Vec<crate::PhotoDerivative>,
        width: u32,
        height: u32,
        thumbhash: Vec<u8>,
    },
    /// The original couldn't be read.
    Unreadable,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_what_a_recipe_asks_for() {
        let mut recipe = PhotoEditRecipe::default();
        assert_eq!(recipe.validate(false), Ok(()));
        assert!(!recipe.changes_pixels());
        recipe.crop = Some(PhotoCrop::FULL);
        assert!(!recipe.changes_pixels(), "a full crop keeps everything");
        recipe.crop = Some(PhotoCrop {
            x: 0.5,
            y: 0.0,
            width: 0.6,
            height: 1.0,
        });
        assert!(recipe.validate(false).is_err(), "runs off the right");
        recipe.crop = Some(PhotoCrop {
            x: 0.25,
            y: 0.25,
            width: 0.5,
            height: 0.5,
        });
        recipe.adjustments.contrast = 0.4;
        recipe.straighten = -12.5;
        assert_eq!(recipe.validate(false), Ok(()));
        assert!(recipe.validate(true).is_err(), "a video's edit is a trim");
        recipe.adjustments.exposure = f64::NAN;
        assert!(recipe.validate(false).is_err());
        recipe.adjustments.exposure = 1.5;
        assert!(recipe.validate(false).is_err());

        let trim = PhotoEditRecipe {
            trim: Some(PhotoTrim {
                start_ms: 2000,
                end_ms: Some(1000),
            }),
            ..PhotoEditRecipe::default()
        };
        assert!(trim.validate(true).is_err(), "ends before it starts");
        assert!(trim.validate(false).is_err(), "a still can't be trimmed");
    }

    #[test]
    fn reads_a_recipe_missing_fields_as_untouched() {
        let recipe: PhotoEditRecipe =
            serde_json::from_str(r#"{"version":1,"rotate":1,"adjustments":{"warmth":0.2}}"#)
                .expect("parses");
        assert_eq!(recipe.rotate, 1);
        assert_eq!(recipe.adjustments.warmth, 0.2);
        assert_eq!(recipe.adjustments.exposure, 0.0);
        assert!(recipe.crop.is_none());
    }
}
