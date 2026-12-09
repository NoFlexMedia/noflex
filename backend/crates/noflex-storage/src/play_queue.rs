// SPDX-License-Identifier: AGPL-3.0-only

//! A listener's play queue: the tracks a player works through, kept on the
//! server so another device can pick it up or steer it. The order the
//! tracks play in is the list's; each item also remembers its place in the
//! unshuffled order, so turning shuffle off puts the rest back as it was.

use async_graphql::Enum;
use noflex_core::{PlayQueueId, UserId, WorkId};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

/// The most tracks one queue holds: past this, an artist's whole catalog or
/// a library radio is extended as it plays rather than listed up front.
pub const MAX_QUEUE_ITEMS: usize = 5000;

/// How many queues a listener keeps: enough to go back to the last few
/// things they played on each device.
pub const KEPT_QUEUES: u32 = 20;

/// How a queue repeats when it reaches its end.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum RepeatMode {
    #[default]
    Off,
    /// From the first track again.
    All,
    /// The current track, over and over.
    One,
}

impl RepeatMode {
    /// The stored spelling.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::All => "all",
            Self::One => "one",
        }
    }

    /// The mode a stored spelling names; anything unknown is [`Self::Off`].
    #[must_use]
    pub fn parse(text: &str) -> Self {
        match text {
            "all" => Self::All,
            "one" => Self::One,
            _ => Self::Off,
        }
    }
}

/// How an item came to be in the queue.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum QueueOrigin {
    /// From what the queue was made from.
    #[default]
    Source,
    /// Added by the listener: "play next" or "add to queue".
    Added,
    /// Added by the server to keep the music going once the rest ran out.
    Autoplay,
    /// Slipped in by the queue's guest DJ.
    Dj,
}

impl QueueOrigin {
    /// The stored spelling.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Source => "source",
            Self::Added => "added",
            Self::Autoplay => "autoplay",
            Self::Dj => "dj",
        }
    }

    /// The origin a stored spelling names; anything unknown is
    /// [`Self::Source`].
    #[must_use]
    pub fn parse(text: &str) -> Self {
        match text {
            "added" => Self::Added,
            "autoplay" => Self::Autoplay,
            "dj" => Self::Dj,
            _ => Self::Source,
        }
    }
}

/// One track in a queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueItem {
    /// Stable within its queue across moves, shuffles and removals, so a
    /// client can key its rows and name an item to act on.
    pub id: u32,
    pub track: WorkId,
    pub origin: QueueOrigin,
    /// Place in the unshuffled order.
    pub original: u32,
}

/// A queue's state apart from its items.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlayQueue {
    pub id: PlayQueueId,
    pub owner: UserId,
    /// What the queue was made from, as the client named it: opaque to the
    /// store, read by the service that extends the queue.
    pub source: serde_json::Value,
    /// What a player shows as "playing from", like an album's title.
    pub title: String,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    /// Once the queue runs out, the server adds similar tracks.
    pub autoplay: bool,
    /// Who, if anyone, slips their own picks in between tracks.
    pub dj: Option<GuestDj>,
    /// The item playing or about to; `None` for an empty queue.
    pub current: Option<u32>,
    /// How far into `current` the listener is.
    pub position_ms: i64,
    /// Bumped by every change, so a client can tell it has the latest and a
    /// write made against an old one can be refused.
    pub version: i64,
    /// The id the next added item gets.
    pub next_item_id: u32,
    pub length: u32,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

/// A guest DJ's taste: what they slip in between the listener's tracks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum GuestDj {
    /// Crowd-pleasers like what's playing.
    Friendly,
    /// The rarely played: album tracks and B-sides of the same artists and
    /// their kind.
    DeepCuts,
    /// Anything from the library, for a change of direction.
    Eclectic,
    /// Music from the same few years as what's playing.
    TimeMachine,
}

impl GuestDj {
    /// The stored spelling.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Friendly => "friendly",
            Self::DeepCuts => "deep_cuts",
            Self::Eclectic => "eclectic",
            Self::TimeMachine => "time_machine",
        }
    }

    /// The DJ a stored spelling names.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "friendly" => Self::Friendly,
            "deep_cuts" => Self::DeepCuts,
            "eclectic" => Self::Eclectic,
            "time_machine" => Self::TimeMachine,
            _ => return None,
        })
    }
}

/// Where added tracks go.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
pub enum QueuePlacement {
    /// After the current track and anything already added to play next.
    Next,
    /// At the end.
    Last,
}

/// SplitMix64: enough randomness to shuffle a queue, from a seed the caller
/// draws, so the operations stay deterministic under test.
struct Shuffler(u64);

impl Shuffler {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Fisher–Yates over `items`.
    fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            let j = (self.next() % (i as u64 + 1)) as usize;
            items.swap(i, j);
        }
    }
}

/// A queue's items in play order with the one playing, and every change a
/// listener can make to them. Pure: the caller loads and stores it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueItems {
    pub items: Vec<QueueItem>,
    pub current: Option<u32>,
    pub next_item_id: u32,
}

impl QueueItems {
    /// A queue of `tracks` in their order, starting at `start` (an index into
    /// `tracks`). Shuffled, the starting track plays first and the rest
    /// follow in random order. At most [`MAX_QUEUE_ITEMS`] are kept, counted
    /// from the start.
    #[must_use]
    pub fn build(tracks: &[WorkId], start: usize, shuffle: bool, seed: u64) -> Self {
        let start = start.min(tracks.len().saturating_sub(1));
        // A window around the start, slid back from the end so it stays full.
        let skip = start
            .saturating_sub(MAX_QUEUE_ITEMS / 2)
            .min(tracks.len().saturating_sub(MAX_QUEUE_ITEMS));
        let tracks: Vec<WorkId> = tracks
            .iter()
            .skip(skip)
            .take(MAX_QUEUE_ITEMS)
            .copied()
            .collect();
        let start = start - skip;
        let mut items: Vec<QueueItem> = tracks
            .iter()
            .enumerate()
            .map(|(i, track)| QueueItem {
                id: i as u32,
                track: *track,
                origin: QueueOrigin::Source,
                original: i as u32,
            })
            .collect();
        let current = items.get(start).map(|item| item.id);
        let mut queue = Self {
            next_item_id: items.len() as u32,
            items: std::mem::take(&mut items),
            current,
        };
        if shuffle && let Some(first) = current {
            // The chosen track leads, then everything else at random.
            let at = queue.index_of(first).unwrap_or(0);
            let chosen = queue.items.remove(at);
            Shuffler(seed).shuffle(&mut queue.items);
            queue.items.insert(0, chosen);
        }
        queue
    }

    fn index_of(&self, id: u32) -> Option<usize> {
        self.items.iter().position(|item| item.id == id)
    }

    fn current_index(&self) -> Option<usize> {
        self.current.and_then(|id| self.index_of(id))
    }

    /// Renumber `original` in its own order, after an insertion made room.
    fn renumber(&mut self) {
        let mut order: Vec<usize> = (0..self.items.len()).collect();
        order.sort_by_key(|&i| (self.items[i].original, self.items[i].id));
        for (rank, i) in order.into_iter().enumerate() {
            self.items[i].original = rank as u32;
        }
    }

    /// Add `tracks` at `placement`. "Play next" goes after the current
    /// track and the tracks already added to play next, so several play in
    /// the order they were added; in the unshuffled order they follow the
    /// current track too. Returns how many were added: the queue stops
    /// growing at [`MAX_QUEUE_ITEMS`].
    pub fn add(
        &mut self,
        tracks: &[WorkId],
        placement: QueuePlacement,
        origin: QueueOrigin,
    ) -> usize {
        let room = MAX_QUEUE_ITEMS.saturating_sub(self.items.len());
        let tracks = &tracks[..tracks.len().min(room)];
        if tracks.is_empty() {
            return 0;
        }
        let (at, original_after) = match (placement, self.current_index()) {
            (QueuePlacement::Next, Some(current)) => {
                let mut at = current + 1;
                while self
                    .items
                    .get(at)
                    .is_some_and(|item| item.origin == QueueOrigin::Added)
                {
                    at += 1;
                }
                let original = self.items[at - 1].original;
                (at, Some(original))
            }
            _ => (self.items.len(), None),
        };
        // Odd slots between the existing (doubled) places, so a renumber
        // settles them right after `original_after`.
        for item in &mut self.items {
            item.original *= 2;
        }
        let slot = original_after.map_or(u32::MAX - 1, |o| o * 2 + 1);
        let added: Vec<QueueItem> = tracks
            .iter()
            .map(|track| {
                let id = self.next_item_id;
                self.next_item_id += 1;
                QueueItem {
                    id,
                    track: *track,
                    origin,
                    original: slot,
                }
            })
            .collect();
        let count = added.len();
        self.items.splice(at..at, added);
        if self.current.is_none() {
            self.current = self.items.first().map(|item| item.id);
        }
        self.renumber();
        count
    }

    /// Remove the items named, wherever they are. When the current one goes,
    /// the one after it becomes current (the one before, at the end).
    pub fn remove(&mut self, ids: &[u32]) {
        if let Some(current) = self.current
            && ids.contains(&current)
        {
            let at = self.current_index().unwrap_or(0);
            let after = self.items[at..].iter().find(|i| !ids.contains(&i.id));
            let before = self.items[..at].iter().rev().find(|i| !ids.contains(&i.id));
            self.current = after.or(before).map(|item| item.id);
        }
        self.items.retain(|item| !ids.contains(&item.id));
        self.renumber();
    }

    /// Everything after the current track goes.
    pub fn clear_upcoming(&mut self) {
        if let Some(at) = self.current_index() {
            self.items.truncate(at + 1);
        } else {
            self.items.clear();
        }
        self.renumber();
    }

    /// Move item `id` to just after `after`, or to the front when `None`.
    /// It keeps its place in the unshuffled order unless shuffle is off, where
    /// the two orders are one. Returns whether both items exist.
    pub fn move_item(&mut self, id: u32, after: Option<u32>, shuffle: bool) -> bool {
        if after == Some(id) {
            return self.index_of(id).is_some();
        }
        let Some(from) = self.index_of(id) else {
            return false;
        };
        let item = self.items.remove(from);
        let at = match after {
            None => 0,
            Some(after) => match self.index_of(after) {
                Some(i) => i + 1,
                None => {
                    self.items.insert(from, item);
                    return false;
                }
            },
        };
        self.items.insert(at, item);
        if !shuffle {
            for (rank, item) in self.items.iter_mut().enumerate() {
                item.original = rank as u32;
            }
        }
        true
    }

    /// Turn shuffle on or off. On, what's after the current track is put in
    /// random order and what's played stays; off, the whole queue goes back
    /// to the unshuffled order, so what follows the current track there
    /// plays next.
    pub fn set_shuffle(&mut self, on: bool, seed: u64) {
        if on {
            let start = self.current_index().map_or(0, |i| i + 1);
            Shuffler(seed).shuffle(&mut self.items[start..]);
        } else {
            self.items.sort_by_key(|item| item.original);
        }
    }

    /// The item after the current one under `repeat`, as a player advances
    /// on its own: none at the end unless repeating.
    #[must_use]
    pub fn following(&self, repeat: RepeatMode) -> Option<u32> {
        let at = self.current_index()?;
        match repeat {
            RepeatMode::One => self.current,
            RepeatMode::All => self
                .items
                .get(at + 1)
                .or_else(|| self.items.first())
                .map(|item| item.id),
            RepeatMode::Off => self.items.get(at + 1).map(|item| item.id),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tracks(n: usize) -> Vec<WorkId> {
        (0..n).map(|_| WorkId::new()).collect()
    }

    fn order(q: &QueueItems) -> Vec<u32> {
        q.items.iter().map(|i| i.id).collect()
    }

    #[test]
    fn a_shuffled_queue_starts_with_the_chosen_track() {
        let t = tracks(20);
        let q = QueueItems::build(&t, 7, true, 42);
        assert_eq!(q.current, Some(7));
        assert_eq!(q.items[0].id, 7);
        let mut ids = order(&q);
        ids.sort_unstable();
        assert_eq!(ids, (0..20).collect::<Vec<_>>());
        assert_ne!(
            order(&q)[1..],
            (0..20).filter(|i| *i != 7).collect::<Vec<_>>()[..]
        );
    }

    #[test]
    fn play_next_keeps_the_order_things_were_added_in() {
        let t = tracks(4);
        let mut q = QueueItems::build(&t, 1, false, 0);
        q.add(&tracks(1), QueuePlacement::Next, QueueOrigin::Added);
        q.add(&tracks(2), QueuePlacement::Next, QueueOrigin::Added);
        q.add(&tracks(1), QueuePlacement::Last, QueueOrigin::Added);
        assert_eq!(order(&q), [0, 1, 4, 5, 6, 2, 3, 7]);
        let originals: Vec<_> = q.items.iter().map(|i| i.original).collect();
        assert_eq!(originals, [0, 1, 2, 3, 4, 5, 6, 7]);
    }

    #[test]
    fn unshuffling_returns_to_the_original_order_from_the_current_track() {
        let t = tracks(10);
        let mut q = QueueItems::build(&t, 0, false, 0);
        q.set_shuffle(true, 9);
        assert_eq!(q.items[0].id, 0, "what's playing stays");
        q.current = Some(q.items[3].id);
        let playing = q.current;
        q.set_shuffle(false, 0);
        assert_eq!(order(&q), (0..10).collect::<Vec<_>>());
        assert_eq!(q.current, playing);
    }

    #[test]
    fn removing_the_current_track_moves_on_to_the_next() {
        let t = tracks(4);
        let mut q = QueueItems::build(&t, 1, false, 0);
        q.remove(&[1, 2]);
        assert_eq!(q.current, Some(3));
        q.remove(&[3]);
        assert_eq!(q.current, Some(0), "at the end, the one before");
        q.remove(&[0]);
        assert_eq!(q.current, None);
        assert!(q.items.is_empty());
    }

    #[test]
    fn moves_go_after_the_named_item_or_to_the_front() {
        let t = tracks(4);
        let mut q = QueueItems::build(&t, 0, false, 0);
        assert!(q.move_item(3, Some(0), false));
        assert_eq!(order(&q), [0, 3, 1, 2]);
        assert!(q.move_item(2, None, false));
        assert_eq!(order(&q), [2, 0, 3, 1]);
        assert!(!q.move_item(9, None, false));
        assert!(!q.move_item(1, Some(9), false));
        assert_eq!(order(&q), [2, 0, 3, 1]);
    }

    #[test]
    fn repeat_decides_what_follows() {
        let t = tracks(2);
        let mut q = QueueItems::build(&t, 1, false, 0);
        assert_eq!(q.following(RepeatMode::Off), None);
        assert_eq!(q.following(RepeatMode::All), Some(0));
        assert_eq!(q.following(RepeatMode::One), Some(1));
        q.clear_upcoming();
        assert_eq!(order(&q), [0, 1]);
    }

    #[test]
    fn a_huge_source_keeps_a_window_around_the_start() {
        let t = tracks(MAX_QUEUE_ITEMS + 1000);
        let q = QueueItems::build(&t, MAX_QUEUE_ITEMS, false, 0);
        assert_eq!(q.items.len(), MAX_QUEUE_ITEMS);
        let current = q.current.unwrap();
        assert_eq!(q.items[current as usize].track, t[MAX_QUEUE_ITEMS]);
    }
}
