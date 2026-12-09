// SPDX-License-Identifier: AGPL-3.0-only
//
// What music's sonic analysis makes possible beyond "sounds like": a journey
// from one track to another through the music between them (Sonic
// Adventure), and a queue from a description (Sonic Sage). Both walk the
// sound space the analysis keeps.

use std::{
    collections::HashSet,
    sync::{Arc, LazyLock},
};

use async_graphql::InputObject;
use noflex_core::{LibraryId, WorkId};
use noflex_plugin_host::{PluginRegistry, embed_music_texts};
use noflex_storage::{RequestUser, Storage, domain::LibraryKind};
use regex::Regex;

use crate::{
    error::internal,
    radio::{self, Dice},
};

/// A journey from one track to another.
#[derive(Debug, Clone, InputObject)]
pub struct AdventureInput {
    pub from: WorkId,
    pub to: WorkId,
    /// How many tracks it takes, both ends included: 3 to 50, 12 unless
    /// said.
    pub steps: Option<u32>,
}

fn unit(mut v: Vec<f32>) -> Vec<f32> {
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm > 0.0 {
        v.iter_mut().for_each(|x| *x /= norm);
    }
    v
}

/// The point `t` of the way along the great circle from `a` to `b`, both
/// unit length: a straight line would cut through quieter middle ground
/// nearer the origin, where nothing sits.
fn slerp(a: &[f32], b: &[f32], t: f32) -> Vec<f32> {
    let dot: f32 = a
        .iter()
        .zip(b)
        .map(|(x, y)| x * y)
        .sum::<f32>()
        .clamp(-1.0, 1.0);
    let omega = dot.acos();
    if omega.abs() < 1e-4 {
        return unit(a.iter().zip(b).map(|(x, y)| x + (y - x) * t).collect());
    }
    let (sa, sb) = (((1.0 - t) * omega).sin(), (t * omega).sin());
    let s = omega.sin();
    unit(
        a.iter()
            .zip(b)
            .map(|(x, y)| (x * sa + y * sb) / s)
            .collect(),
    )
}

/// The tracks of a journey from `from` to `to`, both included: at each step,
/// the best-loved of the tracks nearest that point between their sounds,
/// none twice and no performer back to back.
pub(crate) async fn adventure(
    storage: &dyn Storage,
    user: RequestUser,
    input: &AdventureInput,
) -> async_graphql::Result<Vec<WorkId>> {
    let steps = input.steps.unwrap_or(12).clamp(3, 50) as usize;
    let unheard = || async_graphql::Error::new("those tracks haven't been heard yet");
    let (Some((library, namespace, start)), Some((_, end_namespace, end))) = (
        storage.sonic_vector(input.from).await.map_err(internal)?,
        storage.sonic_vector(input.to).await.map_err(internal)?,
    ) else {
        return Err(unheard());
    };
    if namespace != end_namespace {
        return Err(unheard());
    }
    let (start, end) = (unit(start), unit(end));
    let mut path = vec![input.from];
    let mut used: HashSet<WorkId> = [input.from, input.to].into();
    let mut recent = Vec::new();
    let mut dice = Dice::new(1);
    for i in 1..steps - 1 {
        let point = slerp(&start, &end, i as f32 / (steps - 1) as f32);
        let candidates = radio::near(storage, user, library, &namespace, &point).await?;
        // Nearest first, then the most loved of those: the walk mustn't
        // wander off the line for a favourite.
        let mut close: Vec<_> = candidates;
        close.sort_by(|a, b| b.weight.total_cmp(&a.weight));
        close.truncate(8);
        if let Some(step) = radio::pick(close, 1, &used, &recent, &mut dice).pop() {
            used.insert(step);
            let credits = storage.track_artists(&[step]).await.map_err(internal)?;
            recent.extend(credits.get(&step).and_then(|c| c.first()).map(|c| c.artist));
            path.push(step);
        }
    }
    path.push(input.to);
    Ok(path)
}

/// A decade a description names: "90s", "1990s", "the '80s".
static DECADE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(?:(19|20)?(\d)0)'?s\b|'(\d)0s\b").expect("static regex"));

/// "like Radiohead", "sounds like Björk": an artist to steer by.
static LIKE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\blike\s+(.+?)(?:[,.;]|$)").expect("static regex"));

/// The decade's first year a description names, if one.
fn decade_of(prompt: &str) -> Option<i32> {
    let captures = DECADE.captures(prompt)?;
    let digit: i32 = captures
        .get(2)
        .or_else(|| captures.get(3))?
        .as_str()
        .parse()
        .ok()?;
    let century = match captures.get(1).map(|c| c.as_str()) {
        Some("20") => 2000,
        Some(_) => 1900,
        // A bare "20s" is the 2020s; other bare decades are last century's.
        None if digit <= 2 => 2000,
        None => 1900,
    };
    Some(century + digit * 10)
}

/// The music libraries `user` can see, `only` alone when given.
async fn music_libraries(
    storage: &dyn Storage,
    user: RequestUser,
    only: Option<LibraryId>,
) -> async_graphql::Result<Vec<LibraryId>> {
    let visible = storage
        .visible_library_ids(user.user_id)
        .await
        .map_err(internal)?;
    Ok(storage
        .list_libraries()
        .await
        .map_err(internal)?
        .into_iter()
        .filter(|l| {
            l.kind == LibraryKind::Music
                && visible.contains(&l.id)
                && only.is_none_or(|wanted| wanted == l.id)
        })
        .map(|l| l.id)
        .collect())
}

/// How many tracks a description's queue starts with.
const SAGE_TRACKS: usize = 30;

/// Tracks for a description, like "late-night 90s trip hop" or "upbeat
/// summer songs like Vampire Weekend": what the words sound like through
/// the text tower, blended with any artist it names after "like", and held
/// to any decade it names.
pub(crate) async fn sage(
    storage: &dyn Storage,
    registry: Option<&Arc<PluginRegistry>>,
    user: RequestUser,
    prompt: &str,
) -> async_graphql::Result<Vec<WorkId>> {
    let unavailable =
        || async_graphql::Error::new("playlists from a description aren't available right now");
    let registry = registry.ok_or_else(unavailable)?;
    let libraries = music_libraries(storage, user, None).await?;
    let Some(&library) = libraries.first() else {
        return Ok(Vec::new());
    };
    let (namespace, text) = match embed_music_texts(registry, vec![prompt.to_string()]).await {
        Ok(Some(mut outcome)) if !outcome.vectors.is_empty() => {
            (outcome.namespace, outcome.vectors.remove(0))
        }
        Ok(_) => return Err(unavailable()),
        Err(error) => {
            tracing::warn!(%error, "sonic sage: embedding the description failed");
            return Err(unavailable());
        }
    };
    let mut direction = unit(text);
    // An artist the description names pulls the sound toward theirs.
    if let Some(name) = LIKE.captures(prompt).and_then(|c| c.get(1)) {
        let name = name.as_str().trim().to_lowercase();
        let artists = storage
            .list_works(&noflex_storage::query::ListWorksQuery {
                access_user_id: Some(user.user_id),
                library: Some(library),
                kinds: vec![noflex_core::WorkKind::Artist],
                rules: Some(noflex_storage::query::WorkRules {
                    mode: noflex_storage::query::MatchMode::All,
                    rules: vec![noflex_storage::query::WorkRule {
                        facet: noflex_storage::query::WorkFacet::Title,
                        values: vec![name.clone()],
                        mode: noflex_storage::query::MatchMode::Any,
                    }],
                    groups: vec![],
                }),
                recursive: true,
                limit: 5,
                ..Default::default()
            })
            .await
            .map_err(internal)?
            .items;
        let exact = artists.iter().find(|a| a.title.to_lowercase() == name);
        if let Some(artist) = exact.or(artists.first())
            && let Some((_, ns, vector)) =
                storage.sonic_vector(artist.id).await.map_err(internal)?
            && ns == namespace
        {
            direction = unit(
                direction
                    .iter()
                    .zip(unit(vector))
                    .map(|(t, a)| t + a)
                    .collect(),
            );
        }
    }
    let mut candidates = radio::near(storage, user, library, &namespace, &direction).await?;
    if let Some(decade) = decade_of(prompt) {
        candidates.retain(|c| {
            c.track
                .year
                .is_some_and(|y| (decade..decade + 10).contains(&y))
        });
    }
    Ok(radio::pick(
        candidates,
        SAGE_TRACKS,
        &HashSet::new(),
        &[],
        &mut Dice::new(uuid::Uuid::now_v7().as_u128() as u64),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_journey_bends_from_one_sound_to_the_other() {
        let a = unit(vec![1.0, 0.0, 0.0]);
        let b = unit(vec![0.0, 1.0, 0.0]);
        let mid = slerp(&a, &b, 0.5);
        let expected = std::f32::consts::FRAC_1_SQRT_2;
        assert!((mid[0] - expected).abs() < 1e-5 && (mid[1] - expected).abs() < 1e-5);
        assert_eq!(slerp(&a, &b, 0.0), a);
        let near_b = slerp(&a, &b, 1.0);
        assert!((near_b[1] - 1.0).abs() < 1e-5);
    }

    #[test]
    fn decades_are_read_however_they_are_written() {
        assert_eq!(decade_of("90s trip hop"), Some(1990));
        assert_eq!(decade_of("songs from the 1970s"), Some(1970));
        assert_eq!(decade_of("the '80s"), Some(1980));
        assert_eq!(decade_of("2000s indie"), Some(2000));
        assert_eq!(decade_of("20s pop"), Some(2020));
        assert_eq!(decade_of("chill beats"), None);
    }
}
