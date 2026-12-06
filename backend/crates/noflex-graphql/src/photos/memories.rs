// SPDX-License-Identifier: AGPL-3.0-only

//! Memories: groups of a library's photos worth looking back at, picked on
//! the fly each time they're asked for.
//!
//! - **On this day**: earlier years' photos taken within three days of
//!   today's date.
//! - **N years ago this week**: one earlier year's week, Monday to Sunday,
//!   around today's date, when it has a few photos.
//! - **Recent highlights**: the last month's best, favourites first, then
//!   larger and newer, with at most two from any half hour.
//!
//! Dates are where each photo was taken (its own offset, else UTC) against
//! the viewer's today, which the client says. A memory's id names its day or
//! week, so hiding one hides it only while it would show.

use std::collections::{BTreeMap, HashSet};

use async_graphql::{Context, Enum, Object, SimpleObject};
use noflex_storage::{PhotoAsset, PhotoMedia, PhotoScope};
use time::{Date, Duration, Month, OffsetDateTime, UtcOffset};

use super::{own_library, storage};
use crate::{access, error::gql_err};

/// How far either side of today's date "on this day" reaches.
const DAY_WINDOW: i64 = 3;
/// How far back recent highlights look, in days.
const RECENT_DAYS: i64 = 30;
/// A photo's local date can be this far from its UTC one.
const ZONE_SLACK: Duration = Duration::hours(14);
const ON_THIS_DAY_MOST: usize = 24;
const YEARS_AGO_MOST: usize = 20;
const YEARS_AGO_LEAST: usize = 3;
const YEARS_AGO_CARDS: usize = 3;
const RECENT_MOST: usize = 12;
const RECENT_LEAST: usize = 4;
/// At most [`PER_SPELL`] photos taken within this of each other.
const SPELL: Duration = Duration::minutes(30);
const PER_SPELL: usize = 2;
/// How long a hidden memory is remembered: past it, its day has gone.
const FORGET_HIDDEN_AFTER: Duration = Duration::days(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Enum)]
pub enum PhotoMemoryKind {
    OnThisDay,
    YearsAgo,
    RecentHighlights,
}

/// Photos worth looking back at, together.
#[derive(Debug, Clone, SimpleObject)]
pub struct PhotoMemory {
    /// Names the memory and the day or week it's for; hide it by this.
    pub id: String,
    pub kind: PhotoMemoryKind,
    /// In English, for clients that don't build their own from `kind`,
    /// `yearsAgo`, `from` and `to`.
    pub title: String,
    /// For `YEARS_AGO`, how many.
    pub years_ago: Option<i32>,
    /// The first and last day its photos were taken, `YYYY-MM-DD`.
    pub from: String,
    pub to: String,
    /// The one to show for it.
    pub cover: PhotoAsset,
    /// In the order they were taken.
    pub assets: Vec<PhotoAsset>,
}

/// Where a photo was taken's own date.
fn local_date(asset: &PhotoAsset) -> Date {
    let offset = asset
        .taken_offset_minutes
        .and_then(|m| UtcOffset::from_whole_seconds(m * 60).ok())
        .unwrap_or(UtcOffset::UTC);
    asset.taken_at.to_offset(offset).date()
}

/// Today's month and day in `year`; the 29th of February is the 28th in a
/// year without one.
fn anchor(today: Date, year: i32) -> Option<Date> {
    Date::from_calendar_date(year, today.month(), today.day())
        .or_else(|_| Date::from_calendar_date(year, Month::February, 28))
        .ok()
}

/// The Monday starting the week `date` is in.
fn monday(date: Date) -> Date {
    date - Duration::days(i64::from(date.weekday().number_days_from_monday()))
}

/// The earlier year whose "this day" `date` is within [`DAY_WINDOW`] of, if
/// any; near New Year that can be the year after `date`'s own.
fn on_this_day_year(today: Date, date: Date) -> Option<i32> {
    (date.year() - 1..=date.year() + 1)
        .filter(|year| *year < today.year())
        .find(|year| {
            anchor(today, *year).is_some_and(|a| (date - a).whole_days().abs() <= DAY_WINDOW)
        })
}

/// UTC spans covering every photo [`pick`] could want, for years from
/// `first_year`: each earlier year's window around today's date, wide enough
/// for its week and for any zone, and the recent month.
pub(crate) fn wanted_ranges(today: Date, first_year: i32) -> Vec<(OffsetDateTime, OffsetDateTime)> {
    let span = |from: Date, to: Date| {
        (
            from.midnight().assume_utc() - ZONE_SLACK,
            (to + Duration::days(1)).midnight().assume_utc() + ZONE_SLACK,
        )
    };
    let mut ranges: Vec<_> = (first_year.min(today.year())..today.year())
        .filter_map(|year| anchor(today, year))
        .map(|a| span(a - Duration::days(7), a + Duration::days(7)))
        .collect();
    ranges.push(span(today - Duration::days(RECENT_DAYS), today));
    ranges
}

/// How much a photo is worth showing: favourites first, then the larger,
/// and a little for one that was edited, as someone cared enough to.
fn worth(asset: &PhotoAsset) -> f64 {
    let pixels = f64::from(asset.width.unwrap_or(0)) * f64::from(asset.height.unwrap_or(0));
    let mut worth = (1.0 + pixels / 1e6).log2();
    if asset.favorite {
        worth += 4.0;
    }
    if asset.edit.is_some() {
        worth += 0.5;
    }
    if asset.media == PhotoMedia::Video {
        worth -= 0.5;
    }
    worth
}

/// Up to `most` of `assets`, best first by `worth`, no more than
/// [`PER_SPELL`] taken within [`SPELL`] of each other; returned in the order
/// they were taken, with the best of them.
fn best<'a>(
    assets: &[&'a PhotoAsset],
    most: usize,
    worth: impl Fn(&PhotoAsset) -> f64,
) -> Option<(Vec<&'a PhotoAsset>, &'a PhotoAsset)> {
    let mut ranked: Vec<_> = assets.iter().map(|a| (worth(a), *a)).collect();
    ranked.sort_by(|a, b| {
        b.0.total_cmp(&a.0)
            .then(b.1.taken_at.cmp(&a.1.taken_at))
            .then(a.1.work_id.into_uuid().cmp(&b.1.work_id.into_uuid()))
    });
    let mut kept: Vec<&PhotoAsset> = Vec::new();
    for (_, asset) in ranked {
        if kept.len() == most {
            break;
        }
        let near = kept
            .iter()
            .filter(|k| (k.taken_at - asset.taken_at).abs() < SPELL)
            .count();
        if near < PER_SPELL {
            kept.push(asset);
        }
    }
    let cover = *kept.first()?;
    kept.sort_by_key(|a| a.taken_at);
    Some((kept, cover))
}

fn memory(
    id: String,
    kind: PhotoMemoryKind,
    title: String,
    years_ago: Option<i32>,
    (kept, cover): (Vec<&PhotoAsset>, &PhotoAsset),
) -> PhotoMemory {
    let dates: Vec<Date> = kept.iter().map(|a| local_date(a)).collect();
    let from = dates.iter().min().copied().unwrap_or(local_date(cover));
    let to = dates.iter().max().copied().unwrap_or(from);
    PhotoMemory {
        id,
        kind,
        title,
        years_ago,
        from: from.to_string(),
        to: to.to_string(),
        cover: cover.clone(),
        assets: kept.into_iter().cloned().collect(),
    }
}

/// The year the earliest of `dated` was taken in.
fn first_year(dated: &[(Date, &PhotoAsset)]) -> i32 {
    dated
        .iter()
        .map(|(date, _)| date.year())
        .min()
        .unwrap_or(i32::MAX)
}

/// The memories `assets` make on the viewer's `today`, leaving out those
/// whose id is `hidden`.
pub(crate) fn pick(
    today: Date,
    assets: &[PhotoAsset],
    hidden: &HashSet<String>,
) -> Vec<PhotoMemory> {
    let dated: Vec<(Date, &PhotoAsset)> = assets.iter().map(|a| (local_date(a), a)).collect();
    let mut out = Vec::new();

    let mut by_year: BTreeMap<i32, Vec<&PhotoAsset>> = BTreeMap::new();
    for (date, asset) in &dated {
        if let Some(year) = on_this_day_year(today, *date) {
            by_year.entry(year).or_default().push(asset);
        }
    }
    // Years first, so a single year with only a few photos isn't outranked.
    let on_this_day: Vec<&PhotoAsset> = {
        let mut lists: Vec<Vec<&PhotoAsset>> = by_year
            .values()
            .map(|list| {
                best(list, ON_THIS_DAY_MOST, worth)
                    .map(|(kept, _)| {
                        let mut kept = kept;
                        kept.sort_by(|a, b| worth(b).total_cmp(&worth(a)));
                        kept
                    })
                    .unwrap_or_default()
            })
            .collect();
        let mut merged = Vec::new();
        while merged.len() < ON_THIS_DAY_MOST && lists.iter().any(|l| !l.is_empty()) {
            for list in &mut lists {
                if !list.is_empty() && merged.len() < ON_THIS_DAY_MOST {
                    merged.push(list.remove(0));
                }
            }
        }
        merged
    };
    let years_ago: Vec<(i32, Vec<&PhotoAsset>)> = (first_year(&dated)..today.year())
        .rev()
        .filter_map(|year| {
            let start = monday(anchor(today, year)?);
            let end = start + Duration::days(6);
            let week: Vec<&PhotoAsset> = dated
                .iter()
                .filter(|(date, _)| (start..=end).contains(date))
                .map(|(_, asset)| *asset)
                .collect();
            (week.len() >= YEARS_AGO_LEAST).then_some((year, week))
        })
        .take(YEARS_AGO_CARDS)
        .collect();

    let id = format!("on-this-day:{today}");
    // One year alone is told better as its own "years ago" card.
    let lone_year = by_year.len() == 1 && years_ago.iter().any(|(y, _)| by_year.contains_key(y));
    if !lone_year
        && !hidden.contains(&id)
        && let Some(picked) = best(&on_this_day, ON_THIS_DAY_MOST, worth)
    {
        out.push(memory(
            id,
            PhotoMemoryKind::OnThisDay,
            "On this day".to_string(),
            None,
            picked,
        ));
    }
    for (year, week) in &years_ago {
        let id = format!("years-ago:{today}:{year}");
        let n = today.year() - year;
        if hidden.contains(&id) {
            continue;
        }
        if let Some(picked) = best(week, YEARS_AGO_MOST, worth) {
            let title = if n == 1 {
                "1 year ago this week".to_string()
            } else {
                format!("{n} years ago this week")
            };
            out.push(memory(
                id,
                PhotoMemoryKind::YearsAgo,
                title,
                Some(n),
                picked,
            ));
        }
    }

    let (iso_year, week, _) = today.to_iso_week_date();
    let id = format!("recent:{iso_year}-W{week:02}");
    let since = today - Duration::days(RECENT_DAYS);
    let recent: Vec<&PhotoAsset> = dated
        .iter()
        .filter(|(date, _)| (since..=today).contains(date))
        .map(|(_, asset)| *asset)
        .collect();
    if recent.len() >= RECENT_LEAST && !hidden.contains(&id) {
        let newer = |asset: &PhotoAsset| {
            let age = (today - local_date(asset)).whole_days() as f64;
            worth(asset) + 1.0 - age / RECENT_DAYS as f64
        };
        if let Some(picked) = best(&recent, RECENT_MOST, newer) {
            out.push(memory(
                id,
                PhotoMemoryKind::RecentHighlights,
                "Recent highlights".to_string(),
                None,
                picked,
            ));
        }
    }
    out
}

fn parse_date(text: &str) -> Option<Date> {
    let mut parts = text.splitn(3, '-');
    let year = parts.next()?.parse().ok()?;
    let month = Month::try_from(parts.next()?.parse::<u8>().ok()?).ok()?;
    let day = parts.next()?.parse().ok()?;
    (text.len() == 10)
        .then(|| Date::from_calendar_date(year, month, day).ok())
        .flatten()
}

#[derive(Default)]
pub struct PhotoMemoriesQuery;

#[Object]
impl PhotoMemoriesQuery {
    /// Memories from the caller's library for `today` (`YYYY-MM-DD`, the
    /// caller's own date; the server's UTC date without it): on this day in
    /// earlier years, a week some years ago, and recent highlights. Never
    /// archived or trashed photos, and none the caller hid. Empty without a
    /// library.
    async fn photo_memories(
        &self,
        ctx: &Context<'_>,
        today: Option<String>,
    ) -> async_graphql::Result<Vec<PhotoMemory>> {
        let today = match today {
            Some(text) => parse_date(&text)
                .ok_or_else(|| async_graphql::Error::new("a date is written YYYY-MM-DD"))?,
            None => OffsetDateTime::now_utc().date(),
        };
        let storage = storage(ctx)?;
        let Some(library) = storage
            .photo_library_of(access::user(ctx)?)
            .await
            .map_err(gql_err)?
        else {
            return Ok(Vec::new());
        };
        let months = storage
            .photo_months(library.owner_id, PhotoScope::Timeline)
            .await
            .map_err(gql_err)?;
        let Some(first_year) = months
            .iter()
            .filter_map(|m| m.month.get(..4)?.parse::<i32>().ok())
            .min()
        else {
            return Ok(Vec::new());
        };
        let assets = storage
            .photo_timeline_between(library.library_id, &wanted_ranges(today, first_year))
            .await
            .map_err(gql_err)?;
        let hidden: HashSet<String> = storage
            .dismissed_photo_memories(library.library_id)
            .await
            .map_err(gql_err)?
            .into_iter()
            .collect();
        Ok(pick(today, &assets, &hidden))
    }
}

#[derive(Default)]
pub struct PhotoMemoriesMutation;

#[Object]
impl PhotoMemoriesMutation {
    /// Hide one of the caller's memories, by its `id`, for as long as it
    /// would show. Returns the id hidden.
    async fn dismiss_photo_memory(
        &self,
        ctx: &Context<'_>,
        id: String,
    ) -> async_graphql::Result<String> {
        if id.is_empty() || id.len() > 100 {
            return Err(async_graphql::Error::new("a memory's id is 1 to 100 bytes"));
        }
        let storage = storage(ctx)?;
        let library = own_library(storage, access::user(ctx)?).await?;
        let now = OffsetDateTime::now_utc();
        storage
            .dismiss_photo_memory(library.library_id, &id, now, now - FORGET_HIDDEN_AFTER)
            .await
            .map_err(gql_err)?;
        Ok(id)
    }
}

#[cfg(test)]
mod tests {
    use noflex_core::{LibraryId, UserId, WorkId};
    use noflex_storage::PhotoFidelity;
    use time::macros::{date, datetime};

    use super::*;

    fn asset(taken_at: OffsetDateTime, offset_minutes: Option<i32>) -> PhotoAsset {
        PhotoAsset {
            work_id: WorkId::new(),
            library_id: LibraryId::new(),
            owner_id: UserId::new(),
            media: PhotoMedia::Still,
            taken_at,
            taken_offset_minutes: offset_minutes,
            location: None,
            width: Some(4000),
            height: Some(3000),
            orientation: 1,
            camera_make: None,
            camera_model: None,
            lens: None,
            has_motion: false,
            has_gain_map: false,
            is_panorama: false,
            fidelity: PhotoFidelity::Original,
            fidelity_override: None,
            fidelity_hint: None,
            original_discard_at: None,
            has_original: true,
            checksum: String::new(),
            device_asset_id: None,
            favorite: false,
            archived: false,
            trashed_at: None,
            taken_month: String::new(),
            thumbhash: None,
            locked: false,
            content_id: None,
            burst_id: None,
            burst_pick: false,
            file_stem: None,
            burst_count: 0,
            is_animated: false,
            parts_unread: false,
            edit: None,
        }
    }

    fn kinds(memories: &[PhotoMemory]) -> Vec<(PhotoMemoryKind, Option<i32>, usize)> {
        memories
            .iter()
            .map(|m| (m.kind, m.years_ago, m.assets.len()))
            .collect()
    }

    #[test]
    fn on_this_day_reaches_three_days_either_side_in_earlier_years() {
        let today = date!(2026 - 12 - 05);
        let photos = vec![
            asset(datetime!(2025-12-02 12:00 UTC), None),
            asset(datetime!(2025-12-08 12:00 UTC), None),
            asset(datetime!(2025-12-09 12:00 UTC), None), // four days on
            asset(datetime!(2020-12-05 09:00 UTC), None),
            asset(datetime!(2026-12-05 09:00 UTC), None), // today isn't a memory of itself
        ];
        let memories = pick(today, &photos, &HashSet::new());
        let on_this_day = memories
            .iter()
            .find(|m| m.kind == PhotoMemoryKind::OnThisDay)
            .expect("on this day");
        assert_eq!(on_this_day.assets.len(), 3);
        assert_eq!(on_this_day.id, "on-this-day:2026-12-05");
        assert_eq!(
            (on_this_day.from.as_str(), on_this_day.to.as_str()),
            ("2020-12-05", "2025-12-08")
        );
        assert!(
            on_this_day
                .assets
                .windows(2)
                .all(|w| w[0].taken_at <= w[1].taken_at)
        );
    }

    #[test]
    fn a_window_crosses_new_year() {
        // Early January reaches back into the last days of December, which
        // count toward the year whose New Year they're near.
        let today = date!(2026 - 01 - 01);
        let photos = vec![
            asset(datetime!(2023-12-30 12:00 UTC), None),
            asset(datetime!(2024-01-03 12:00 UTC), None),
            asset(datetime!(2021-12-29 12:00 UTC), None),
        ];
        let memories = pick(today, &photos, &HashSet::new());
        let on_this_day = &memories[0];
        assert_eq!(on_this_day.kind, PhotoMemoryKind::OnThisDay);
        assert_eq!(on_this_day.assets.len(), 3);
        assert_eq!(on_this_day_year(today, date!(2023 - 12 - 30)), Some(2024));
        assert_eq!(on_this_day_year(today, date!(2021 - 12 - 29)), Some(2022));
        assert_eq!(
            on_this_day_year(today, date!(2025 - 12 - 29)),
            None,
            "this year"
        );
        // And the ranges asked of storage cover them.
        let ranges = wanted_ranges(today, 2021);
        for photo in &photos {
            assert!(
                ranges
                    .iter()
                    .any(|(from, to)| (*from..*to).contains(&photo.taken_at))
            );
        }
    }

    #[test]
    fn the_twenty_ninth_of_february_falls_on_the_twenty_eighth() {
        assert_eq!(
            anchor(date!(2028 - 02 - 29), 2027),
            Some(date!(2027 - 02 - 28))
        );
        assert_eq!(
            anchor(date!(2028 - 02 - 29), 2024),
            Some(date!(2024 - 02 - 29))
        );
        let today = date!(2028 - 02 - 29);
        let photos = vec![
            asset(datetime!(2027-03-03 12:00 UTC), None), // 3 days after the 28th
            asset(datetime!(2024-02-29 12:00 UTC), None),
            asset(datetime!(2025-03-04 12:00 UTC), None), // 4 days after
        ];
        let memories = pick(today, &photos, &HashSet::new());
        assert_eq!(memories[0].assets.len(), 2);
    }

    #[test]
    fn a_photo_is_dated_where_it_was_taken() {
        // 23:30 in Los Angeles on the 2nd is the 3rd in UTC; it's the 2nd's
        // photo, three days before the 5th.
        let today = date!(2026 - 12 - 05);
        let la = asset(datetime!(2025-12-03 07:30 UTC), Some(-8 * 60));
        assert_eq!(local_date(&la), date!(2025 - 12 - 02));
        // 01:00 on the 9th in Tokyo is still the 8th in UTC: four days on.
        let tokyo = asset(datetime!(2025-12-08 16:00 UTC), Some(9 * 60));
        assert_eq!(local_date(&tokyo), date!(2025 - 12 - 09));
        let memories = pick(today, &[la.clone(), tokyo], &HashSet::new());
        assert_eq!(
            memories[0]
                .assets
                .iter()
                .map(|a| a.work_id)
                .collect::<Vec<_>>(),
            vec![la.work_id]
        );
    }

    #[test]
    fn years_ago_takes_a_whole_week_and_needs_a_few() {
        // Saturday the 5th: the week of the 5th in 2023 is Monday the 4th to
        // Sunday the 10th; in 2022, the 5th itself is a Monday.
        let today = date!(2026 - 12 - 05);
        assert_eq!(monday(date!(2023 - 12 - 05)), date!(2023 - 12 - 04));
        let mut photos: Vec<_> = (4..=10)
            .map(|day| {
                asset(
                    datetime!(2023-12-01 12:00 UTC) + Duration::days(day - 1),
                    None,
                )
            })
            .collect();
        photos.push(asset(datetime!(2022-12-05 12:00 UTC), None));
        photos.push(asset(datetime!(2023-12-03 12:00 UTC), None)); // the Sunday before
        let memories = pick(today, &photos, &HashSet::new());
        assert_eq!(
            kinds(&memories),
            vec![
                (PhotoMemoryKind::OnThisDay, None, 7),
                (PhotoMemoryKind::YearsAgo, Some(3), 7),
            ]
        );
        assert_eq!(memories[1].title, "3 years ago this week");
        assert_eq!(
            (memories[1].from.as_str(), memories[1].to.as_str()),
            ("2023-12-04", "2023-12-10")
        );

        // One year alone is its "years ago" card, not "on this day" as well.
        let lone: Vec<_> = photos[..7].to_vec();
        assert_eq!(
            kinds(&pick(today, &lone, &HashSet::new())),
            vec![(PhotoMemoryKind::YearsAgo, Some(3), 7)]
        );
    }

    #[test]
    fn recent_highlights_favour_favourites_and_spread_out() {
        let today = date!(2026 - 12 - 05);
        let base = datetime!(2026-11-20 10:00 UTC);
        // A burst of six in a minute, and three days apart.
        let mut photos: Vec<_> = (0..6)
            .map(|i| asset(base + Duration::seconds(i * 10), None))
            .collect();
        photos.extend((1..=3).map(|d| asset(base + Duration::days(d), None)));
        photos[4].favorite = true;
        let small = {
            let mut a = asset(base + Duration::days(5), None);
            a.width = Some(640);
            a.height = Some(480);
            a
        };
        photos.push(small.clone());
        photos.push(asset(datetime!(2026-10-01 10:00 UTC), None)); // too long ago
        let memories = pick(today, &photos, &HashSet::new());
        let recent = memories
            .iter()
            .find(|m| m.kind == PhotoMemoryKind::RecentHighlights)
            .expect("recent");
        assert_eq!(
            recent.cover.work_id, photos[4].work_id,
            "the favourite leads"
        );
        let from_burst = recent
            .assets
            .iter()
            .filter(|a| a.taken_at < base + Duration::hours(1))
            .count();
        assert_eq!(from_burst, PER_SPELL);
        assert_eq!(recent.assets.len(), PER_SPELL + 3 + 1);
        assert_eq!(recent.id, "recent:2026-W49");
    }

    #[test]
    fn hidden_memories_stay_hidden() {
        let today = date!(2026 - 12 - 05);
        let photos = vec![
            asset(datetime!(2025-12-05 12:00 UTC), None),
            asset(datetime!(2024-12-05 12:00 UTC), None),
        ];
        let hidden = HashSet::from(["on-this-day:2026-12-05".to_string()]);
        assert!(pick(today, &photos, &hidden).is_empty());
        assert!(!pick(today, &photos, &HashSet::new()).is_empty());
        assert_eq!(parse_date("2026-02-29"), None);
        assert_eq!(parse_date("2028-02-29"), Some(date!(2028 - 02 - 29)));
        assert_eq!(parse_date("2028-2-9"), None);
    }
}
