// SPDX-License-Identifier: AGPL-3.0-only

//! What a shared playlist's edits keep that the editor can't see.

use std::{collections::HashSet, hash::Hash};

/// `edited` (deduplicated, first kept) with every entry of `original` that
/// isn't in `seen` put back after the entry it followed in `original`,
/// or after the nearest one before that still in the list, or first.
/// An editor's whole-list replace sends only what they can see; this keeps
/// what's hidden from them where it was.
pub fn keep_unseen<T: Copy + Eq + Hash>(original: &[T], seen: &HashSet<T>, edited: &[T]) -> Vec<T> {
    let mut placed = HashSet::new();
    let edited: Vec<T> = edited
        .iter()
        .copied()
        .filter(|t| placed.insert(*t))
        .collect();
    // Each unseen entry hangs off the nearest visible entry before it in the
    // original order that the edit kept; `None` hangs it off the start.
    let kept: HashSet<T> = edited.iter().copied().collect();
    let mut anchor: Option<T> = None;
    let mut hanging: Vec<(Option<T>, T)> = Vec::new();
    for entry in original {
        if seen.contains(entry) {
            if kept.contains(entry) {
                anchor = Some(*entry);
            }
        } else if placed.insert(*entry) {
            hanging.push((anchor, *entry));
        }
    }
    let mut out: Vec<T> = hanging
        .iter()
        .filter(|(a, _)| a.is_none())
        .map(|(_, t)| *t)
        .collect();
    for entry in edited {
        out.push(entry);
        out.extend(
            hanging
                .iter()
                .filter(|(a, _)| *a == Some(entry))
                .map(|(_, t)| *t),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_editor_cannot_see_stays_where_it_was() {
        // a b [X] c [Y] d, with X and Y hidden from the editor, who moved d
        // first and took b out.
        let seen: HashSet<char> = "abcd".chars().collect();
        let out = keep_unseen(&['a', 'b', 'X', 'c', 'Y', 'd'], &seen, &['d', 'a', 'c']);
        assert_eq!(out, ['d', 'a', 'X', 'c', 'Y']);
    }

    #[test]
    fn hidden_entries_at_the_start_stay_first() {
        let seen: HashSet<char> = "ab".chars().collect();
        assert_eq!(
            keep_unseen(&['X', 'a', 'b'], &seen, &['b', 'a']),
            ['X', 'b', 'a']
        );
        assert_eq!(keep_unseen(&['X'], &seen, &[]), ['X']);
    }

    #[test]
    fn an_editor_seeing_everything_replaces_it_all() {
        let seen: HashSet<char> = "abc".chars().collect();
        assert_eq!(
            keep_unseen(&['a', 'b', 'c'], &seen, &['c', 'c', 'a']),
            ['c', 'a']
        );
    }
}
