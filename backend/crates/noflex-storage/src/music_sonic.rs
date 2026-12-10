// SPDX-License-Identifier: AGPL-3.0-only

//! What music's sonic analysis keeps: each track's place in a sound model's
//! space, its albums' and artists' (their tracks' and albums' averaged), and
//! the moods and styles the model hears.

use noflex_core::{LibraryId, MediaFileId, WorkId};
use time::OffsetDateTime;

use crate::domain::MediaFile;

/// The `embeddings` target kind of every sonic vector: a track's, an
/// album's or an artist's, by work id. The text embedder's model changes
/// leave it be.
pub const SONIC_EMBEDDING_TARGET: &str = "sonic";
/// The `source` of every tag the sonic analysis assigns, which it replaces
/// alone: a file's or a provider's tags on the same work stay.
pub const SONIC_TAG_SOURCE: &str = "provider:sonic";
/// Moods: what a track feels like, such as `calm` or `energetic`.
pub const MOOD_TAG_NAMESPACE: &str = "mood";
/// Styles: what a track sounds like it is, such as `jazz` or `techno`.
pub const STYLE_TAG_NAMESPACE: &str = "style";

/// A track whose sound is still to be analysed with a model, and its file
/// as it is now.
#[derive(Debug, Clone)]
pub struct SonicCandidate {
    pub library: LibraryId,
    pub work: WorkId,
    pub file: MediaFile,
}

/// A mood or style heard in a track.
#[derive(Debug, Clone, PartialEq)]
pub struct SonicTag {
    /// [`MOOD_TAG_NAMESPACE`] or [`STYLE_TAG_NAMESPACE`].
    pub namespace: String,
    pub slug: String,
    pub display: String,
    /// How sure the model is, 0 to 1.
    pub weight: f32,
}

/// What the analysis made of one track's file.
#[derive(Debug, Clone, PartialEq)]
pub struct SonicRecord {
    pub work: WorkId,
    pub file: MediaFileId,
    /// The file's size and modification time when it was read, so a record
    /// counts only for those bytes.
    pub size_bytes: u64,
    pub mtime: OffsetDateTime,
    /// The model's name: the namespace its vector is kept under.
    pub model: String,
    /// The track's vector, unit length; `None` when there was nothing to
    /// hear (no audio track, an unreadable file, or silence), which is tried
    /// again only once the model, the file, or a week has passed.
    pub vector: Option<Vec<f32>>,
    /// What it heard, replacing what it heard before.
    pub tags: Vec<SonicTag>,
    /// The version of the captions and thresholds `tags` came from.
    pub tagged_with: String,
    pub analysed_at: OffsetDateTime,
}

/// A track heard by the current model whose tags came from other captions
/// or thresholds, with the vector to tag it from again.
#[derive(Debug, Clone, PartialEq)]
pub struct SonicRetag {
    pub work: WorkId,
    pub vector: Vec<f32>,
}

/// The unit-length mean of `vectors`, each made unit length first so none
/// counts for more by its length; `None` when there are none, their widths
/// differ, or they cancel out.
pub fn mean_direction<'a>(vectors: impl IntoIterator<Item = &'a [f32]>) -> Option<Vec<f32>> {
    let mut sum: Option<Vec<f32>> = None;
    for vector in vectors {
        let norm = vector.iter().map(|v| v * v).sum::<f32>().sqrt();
        if norm == 0.0 || !norm.is_finite() {
            continue;
        }
        let sum = sum.get_or_insert_with(|| vec![0.0; vector.len()]);
        if sum.len() != vector.len() {
            return None;
        }
        for (total, v) in sum.iter_mut().zip(vector) {
            *total += v / norm;
        }
    }
    let mut sum = sum?;
    let norm = sum.iter().map(|v| v * v).sum::<f32>().sqrt();
    if norm < 1e-6 || !norm.is_finite() {
        return None;
    }
    sum.iter_mut().for_each(|v| *v /= norm);
    Some(sum)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mean_direction_weighs_each_vector_alike() {
        let long = [10.0, 0.0];
        let short = [0.0, 0.5];
        let mean = mean_direction([&long[..], &short[..]]).expect("a mean");
        let half = std::f32::consts::FRAC_1_SQRT_2;
        assert!((mean[0] - half).abs() < 1e-6 && (mean[1] - half).abs() < 1e-6);
        assert!((mean.iter().map(|v| v * v).sum::<f32>() - 1.0).abs() < 1e-6);
    }

    #[test]
    fn no_mean_without_a_direction() {
        assert_eq!(mean_direction([]), None);
        assert_eq!(mean_direction([&[1.0, 0.0][..], &[-1.0, 0.0][..]]), None);
        assert_eq!(mean_direction([&[0.0, 0.0][..]]), None);
        assert_eq!(
            mean_direction([&[1.0, 0.0][..], &[1.0, 0.0, 0.0][..]]),
            None
        );
    }
}
