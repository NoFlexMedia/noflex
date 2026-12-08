// SPDX-License-Identifier: AGPL-3.0-only
//
// How a request moves: what one title's requests share, what an acquisition
// service's state means for a request, and how much of it the library plays.
// Pure, so the rules are tested without a service or a database.

use std::collections::{BTreeMap, BTreeSet};

use noflex_core::{ExternalId, Vocabulary};
use noflex_storage::requests::{EpisodeNumber, MediaRequest, RequestStatus};

use crate::{catalog::CatalogSeason, integration_hooks::acq::AcquisitionState};

/// The ids a request for a title is matched by: every id it carries that
/// identifies the title itself, normalized, in whatever namespace. Requests
/// and watchlist items of one kind sharing any of them are for the same
/// title. Empty when nothing identifies it, as such a title can't be
/// acquired either.
pub fn identity(vocabulary: Option<&dyn Vocabulary>, ids: &[ExternalId]) -> Vec<ExternalId> {
    let ids = ExternalId::normalize_all(ids.iter().cloned());
    noflex_core::external_id::work_scoped(vocabulary, &ids)
        .cloned()
        .collect()
}

/// Whether `existing` already asks for everything `seasons` and
/// `episodes` name: a film or whole series covers any part of it, but no
/// part covers the whole.
pub fn covers(existing: &MediaRequest, seasons: &[u32], episodes: &[EpisodeNumber]) -> bool {
    if existing.seasons.is_empty() && existing.episodes.is_empty() {
        return true;
    }
    if seasons.is_empty() && episodes.is_empty() {
        return false;
    }
    seasons.iter().all(|s| existing.seasons.contains(s))
        && episodes
            .iter()
            .all(|e| existing.seasons.contains(&e.season) || existing.episodes.contains(e))
}

/// What a request for a series asks for: its seasons and episodes (both
/// empty for the whole series) and whether seasons still to come are
/// fetched too.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ask {
    pub seasons: Vec<u32>,
    pub episodes: Vec<EpisodeNumber>,
    pub monitor_future: bool,
}

/// Whether `existing` already asks for everything `ask` does, seasons
/// still to come included.
pub fn has_all(existing: &MediaRequest, ask: &Ask) -> bool {
    covers(existing, &ask.seasons, &ask.episodes)
        && (existing.monitor_future || !ask.monitor_future)
}

/// What `existing` and `ask` come to together, so one request can fetch
/// what both want: the whole series if either asks for it, otherwise every
/// season either names and the episodes of the seasons not now wanted
/// whole; seasons still to come if either wants them. Never less than
/// either side, so widening a request loses nothing.
pub fn union(existing: &MediaRequest, ask: &Ask) -> Ask {
    let monitor_future = existing.monitor_future || ask.monitor_future;
    let whole =
        |seasons: &[u32], episodes: &[EpisodeNumber]| seasons.is_empty() && episodes.is_empty();
    if whole(&existing.seasons, &existing.episodes) || whole(&ask.seasons, &ask.episodes) {
        return Ask {
            seasons: Vec::new(),
            episodes: Vec::new(),
            monitor_future,
        };
    }
    let mut seasons: Vec<u32> = existing
        .seasons
        .iter()
        .chain(&ask.seasons)
        .copied()
        .collect();
    seasons.sort_unstable();
    seasons.dedup();
    let mut episodes: Vec<EpisodeNumber> = existing
        .episodes
        .iter()
        .chain(&ask.episodes)
        .filter(|e| !seasons.contains(&e.season))
        .copied()
        .collect();
    episodes.sort_unstable_by_key(|e| (e.season, e.episode));
    episodes.dedup();
    Ask {
        seasons,
        episodes,
        monitor_future,
    }
}

/// How much of a request the library plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Availability {
    None,
    Partial,
    Full,
}

/// How many episodes a season must hold to be complete: those that have
/// aired, as the provider counts them (`aired`) or else as a request last
/// stored them (`stored`); failing both, every episode it lists
/// (`listed`), as holding all of them is whole whatever has aired. `None`
/// when nothing counts it.
pub fn season_target(aired: Option<u32>, stored: Option<u32>, listed: u32) -> Option<u32> {
    aired.or(stored).or((listed > 0).then_some(listed))
}

/// [`season_target`] for each of a series' `seasons` that has one, with a
/// request's `stored` aired counts to fall back on.
pub fn season_targets(
    seasons: &[CatalogSeason],
    stored: &BTreeMap<u32, u32>,
) -> BTreeMap<u32, u32> {
    seasons
        .iter()
        .filter_map(|s| {
            season_target(s.aired, stored.get(&s.number).copied(), s.episode_count)
                .map(|target| (s.number, target))
        })
        .collect()
}

/// How much of one season the library holds: `have` episodes against its
/// [`season_target`]. Complete means every aired episode, so a season part
/// aired is whole once those are here. A season nothing counts is never
/// whole, and neither is one counted as none with episodes here: that
/// count is one nobody knows.
pub fn season_availability(have: usize, target: Option<u32>) -> Availability {
    match (have, target) {
        (0, _) => Availability::None,
        (n, Some(target)) if target > 0 && n >= target as usize => Availability::Full,
        _ => Availability::Partial,
    }
}

/// How much of the seasons `wanted` (every season in `targets` or `local`
/// but specials when empty) the library holds: `local` maps a season to
/// the episode numbers it has, `targets` to its [`season_target`]. Each
/// season is judged by [`season_availability`], except that one with
/// nothing aired and nothing here can't be had yet, so it doesn't hold the
/// rest back.
pub fn series_availability(
    wanted: &[u32],
    local: &BTreeMap<u32, BTreeSet<u32>>,
    targets: &BTreeMap<u32, u32>,
) -> Availability {
    let seasons: Vec<u32> = if wanted.is_empty() {
        let mut all: Vec<u32> = targets
            .keys()
            .chain(local.keys())
            .copied()
            .filter(|s| *s != 0)
            .collect();
        all.sort_unstable();
        all.dedup();
        all
    } else {
        wanted.to_vec()
    };
    if seasons.is_empty() {
        return Availability::None;
    }
    let mut whole = 0;
    let mut some = 0;
    for season in &seasons {
        let have = local.get(season).map_or(0, BTreeSet::len);
        let target = targets.get(season).copied();
        match (have, target) {
            (0, Some(0)) => whole += 1,
            _ => match season_availability(have, target) {
                Availability::Full => whole += 1,
                Availability::Partial => some += 1,
                Availability::None => {}
            },
        }
    }
    if whole == seasons.len() {
        Availability::Full
    } else if whole + some > 0 {
        Availability::Partial
    } else {
        Availability::None
    }
}

/// What an acquisition service's state means for a request that isn't
/// yet playable. The service's own "available" means it has files, not
/// that NoFlex has scanned them: that waits as importing until the
/// library says otherwise.
pub fn status_for(state: AcquisitionState, current: RequestStatus) -> RequestStatus {
    use AcquisitionState as S;
    match state {
        S::Submitted => RequestStatus::Submitted,
        S::Searching => RequestStatus::Searching,
        S::Queued => RequestStatus::Queued,
        S::Downloading => RequestStatus::Downloading,
        S::Importing | S::PartiallyAvailable | S::Available => RequestStatus::Importing,
        S::AwaitingRelease => RequestStatus::AwaitingRelease,
        S::PendingUpstream => RequestStatus::Submitted,
        S::DeclinedUpstream | S::Failed | S::Missing => RequestStatus::Failed,
        S::Unknown => current,
    }
}

/// The library's say over a service's: playable is playable, whatever the
/// service reports.
pub fn with_library(status: RequestStatus, availability: Availability) -> RequestStatus {
    match availability {
        Availability::Full => RequestStatus::Available,
        Availability::Partial if !matches!(status, RequestStatus::Downloading) => {
            RequestStatus::PartiallyAvailable
        }
        _ => status,
    }
}

/// How long until an in-flight request is synced again: soon while bytes
/// move, less often while it waits on a search or a release.
pub fn sync_interval(status: RequestStatus) -> time::Duration {
    match status {
        RequestStatus::Downloading | RequestStatus::Queued | RequestStatus::Importing => {
            time::Duration::minutes(2)
        }
        RequestStatus::Approved => time::Duration::seconds(0),
        RequestStatus::AwaitingRelease => time::Duration::hours(6),
        RequestStatus::PartiallyAvailable => time::Duration::hours(1),
        _ => time::Duration::minutes(15),
    }
}

#[cfg(test)]
mod tests {
    use noflex_core::WorkKind;

    use super::*;

    #[test]
    fn a_title_is_identified_by_its_own_ids_in_any_namespace() {
        let ids = [
            ExternalId::new("examplecat", "show/7"),
            ExternalId::new("IMDb", "TT0944947"),
            ExternalId::new("isbn", "9780765316882"),
            ExternalId::new("examplecat", "show/7"),
            ExternalId::new("not one", "x"),
        ];
        assert_eq!(
            identity(None, &ids),
            [
                ExternalId::new("examplecat", "show/7"),
                ExternalId::new("imdb", "tt0944947"),
            ],
            "an edition's id doesn't name the title, and repeats go"
        );
        assert!(identity(None, &[]).is_empty());
    }

    #[test]
    fn two_asks_come_to_everything_either_wants() {
        let ep = |season, episode| EpisodeNumber { season, episode };
        let ask = |seasons: &[u32], episodes: &[EpisodeNumber], monitor_future| Ask {
            seasons: seasons.to_vec(),
            episodes: episodes.to_vec(),
            monitor_future,
        };
        let existing = MediaRequest {
            seasons: vec![1, 2, 3],
            ..crate::requests::blank(WorkKind::Series)
        };
        assert_eq!(
            union(&existing, &ask(&[], &[], true)),
            ask(&[], &[], true),
            "all seasons and those to come widen seasons 1 to 3 to the whole"
        );
        assert_eq!(
            union(&existing, &ask(&[5, 2, 4], &[ep(6, 1), ep(3, 2)], false)),
            ask(&[1, 2, 3, 4, 5], &[ep(6, 1)], false),
            "an episode of a season now wanted whole goes"
        );
        let whole = MediaRequest {
            monitor_future: true,
            ..crate::requests::blank(WorkKind::Series)
        };
        assert_eq!(
            union(&whole, &ask(&[2], &[], false)),
            ask(&[], &[], true),
            "a part never narrows the whole"
        );
        let episodes = MediaRequest {
            episodes: vec![ep(2, 3)],
            ..crate::requests::blank(WorkKind::Series)
        };
        assert_eq!(
            union(&episodes, &ask(&[], &[ep(2, 1), ep(2, 3)], false)),
            ask(&[], &[ep(2, 1), ep(2, 3)], false),
            "episodes alone aren't the whole series"
        );

        assert!(has_all(&existing, &ask(&[2], &[], false)));
        assert!(
            !has_all(&existing, &ask(&[2], &[], true)),
            "seasons to come are more"
        );
        assert!(has_all(&whole, &ask(&[], &[], true)));
    }

    #[test]
    fn only_a_whole_request_covers_the_whole() {
        let mut existing = MediaRequest {
            seasons: vec![1, 2],
            ..crate::requests::blank(WorkKind::Series)
        };
        let episode = EpisodeNumber {
            season: 2,
            episode: 3,
        };
        assert!(covers(&existing, &[1], &[]));
        assert!(covers(&existing, &[], &[episode]));
        assert!(!covers(&existing, &[1, 3], &[]));
        assert!(
            !covers(&existing, &[], &[]),
            "a part never covers the whole"
        );
        existing.seasons.clear();
        assert!(covers(&existing, &[], &[]));
        assert!(covers(&existing, &[4], &[]));
        existing.episodes = vec![episode];
        assert!(!covers(&existing, &[2], &[]), "an episode isn't its season");
    }

    #[test]
    fn a_series_is_whole_when_every_wanted_season_has_aired_episodes() {
        let local = BTreeMap::from([(1, BTreeSet::from([1, 2, 3])), (2, BTreeSet::from([1]))]);
        let expected = BTreeMap::from([(0, 4), (1, 3), (2, 3), (3, 0)]);
        assert_eq!(
            series_availability(&[1], &local, &expected),
            Availability::Full
        );
        assert_eq!(
            series_availability(&[1, 2], &local, &expected),
            Availability::Partial
        );
        // Whole series: specials aside, season 3 hasn't aired.
        assert_eq!(
            series_availability(&[], &local, &expected),
            Availability::Partial
        );
        assert_eq!(
            series_availability(&[4], &local, &expected),
            Availability::None
        );
        let complete = BTreeMap::from([(2, BTreeSet::from([1, 2, 3]))]);
        let local_all: BTreeMap<_, _> = local.into_iter().chain(complete).collect();
        assert_eq!(
            series_availability(&[], &local_all, &expected),
            Availability::Full
        );
    }

    #[test]
    fn a_series_without_aired_counts_is_only_ever_part_available() {
        let local = BTreeMap::from([(1, BTreeSet::from([1])), (2, BTreeSet::from([1, 2]))]);
        let unknown = BTreeMap::new();
        assert_eq!(
            series_availability(&[], &local, &unknown),
            Availability::Partial
        );
        assert_eq!(
            series_availability(&[1], &local, &unknown),
            Availability::Partial
        );
        assert_eq!(
            series_availability(&[3], &local, &unknown),
            Availability::None
        );
        // Counted as nothing, yet here: the count is what's unknown.
        let none_counted = BTreeMap::from([(1, 1), (2, 0)]);
        assert_eq!(
            series_availability(&[], &local, &none_counted),
            Availability::Partial
        );
    }

    #[test]
    fn a_season_is_whole_once_every_aired_episode_is_here() {
        assert_eq!(season_availability(0, Some(7)), Availability::None);
        assert_eq!(season_availability(2, Some(7)), Availability::Partial);
        assert_eq!(season_availability(7, Some(7)), Availability::Full);
        assert_eq!(season_availability(0, Some(0)), Availability::None);
        assert_eq!(
            season_availability(2, Some(0)),
            Availability::Partial,
            "a count of none with episodes here is unknown"
        );
        assert_eq!(season_availability(2, None), Availability::Partial);

        // Aired counts lead, then a request's, then what's listed.
        assert_eq!(season_target(Some(4), Some(3), 10), Some(4));
        assert_eq!(season_target(None, Some(3), 10), Some(3));
        assert_eq!(season_target(None, None, 10), Some(10));
        assert_eq!(season_target(None, None, 0), None);
        assert_eq!(season_target(Some(0), None, 10), Some(0));
        // Four of ten aired, all four here: whole.
        assert_eq!(
            season_availability(4, season_target(Some(4), None, 10)),
            Availability::Full
        );
    }

    #[test]
    fn the_service_never_says_playable() {
        assert_eq!(
            status_for(AcquisitionState::Available, RequestStatus::Downloading),
            RequestStatus::Importing
        );
        assert_eq!(
            with_library(RequestStatus::Importing, Availability::Full),
            RequestStatus::Available
        );
        assert_eq!(
            with_library(RequestStatus::Downloading, Availability::Partial),
            RequestStatus::Downloading
        );
        assert_eq!(
            status_for(AcquisitionState::Unknown, RequestStatus::Queued),
            RequestStatus::Queued
        );
        assert_eq!(
            status_for(AcquisitionState::Missing, RequestStatus::Queued),
            RequestStatus::Failed
        );
    }
}
