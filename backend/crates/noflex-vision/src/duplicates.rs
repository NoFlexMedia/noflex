// SPDX-License-Identifier: AGPL-3.0-only

//! Finding the same picture twice, and pictures nearly alike.
//!
//! Perceptual hashes a few bits apart are the same picture, resized or
//! recompressed, wherever they sit in the library. Semantic vectors nearly
//! parallel are the same moment shot twice, and are only compared with
//! photos taken close in time, which is where such pairs are and keeps the
//! pass linear.

use std::{collections::HashSet, hash::Hash};

use crate::{dot, phash};

/// Hashes this many bits apart or fewer are one picture.
pub const SAME_BITS: u32 = 6;
/// Semantic vectors this alike are one shot taken twice. Two official
/// portraits of one person years apart, same pose and backdrop, measure 0.95.
pub const NEAR_COSINE: f32 = 0.97;

/// A set of photos that look alike.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group<K> {
    /// Whether every photo is the same picture, rather than nearly alike.
    pub exact: bool,
    /// In the order they came.
    pub members: Vec<K>,
}

struct Sets {
    parent: Vec<usize>,
}

impl Sets {
    fn find(&mut self, mut i: usize) -> usize {
        while self.parent[i] != i {
            self.parent[i] = self.parent[self.parent[i]];
            i = self.parent[i];
        }
        i
    }

    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        if a != b {
            self.parent[b.max(a)] = a.min(b);
        }
    }
}

/// The lowest byte `a` and `b` have alike.
fn first_shared_byte(a: u64, b: u64) -> Option<usize> {
    (0..8).find(|byte| (a ^ b) >> (byte * 8) & 0xFF == 0)
}

/// Groups of two or more. `hashes` and `timeline` (in the order taken, each
/// with the seconds it was taken at) may name different photos; a pair in
/// `dismissed`, either way round, is never joined directly. `window` is how
/// far apart in seconds two shots of one moment can be.
pub fn group<K: Copy + Eq + Hash>(
    hashes: &[(K, u64)],
    timeline: &[(K, i64, Vec<f32>)],
    dismissed: &HashSet<(K, K)>,
    window: i64,
) -> Vec<Group<K>> {
    let mut keys: Vec<K> = Vec::new();
    let mut index = std::collections::HashMap::new();
    let mut id = |key: K, keys: &mut Vec<K>| {
        *index.entry(key).or_insert_with(|| {
            keys.push(key);
            keys.len() - 1
        })
    };
    let hashed: Vec<(usize, u64)> = hashes
        .iter()
        .map(|(k, h)| (id(*k, &mut keys), *h))
        .collect();
    let timed: Vec<(usize, i64, &[f32])> = timeline
        .iter()
        .map(|(k, at, v)| (id(*k, &mut keys), *at, v.as_slice()))
        .collect();
    let allowed = |a: usize, b: usize, keys: &[K]| {
        !dismissed.contains(&(keys[a], keys[b])) && !dismissed.contains(&(keys[b], keys[a]))
    };
    let mut exact = Sets {
        parent: (0..keys.len()).collect(),
    };
    // Only hashes sharing a byte are compared: two at most SAME_BITS apart
    // differ in at most six of their eight bytes, so they share one.
    let mut by_byte: std::collections::HashMap<(usize, u8), Vec<usize>> =
        std::collections::HashMap::new();
    for (i, (_, hash)) in hashed.iter().enumerate() {
        for byte in 0..8 {
            by_byte
                .entry((byte, (hash >> (byte * 8)) as u8))
                .or_default()
                .push(i);
        }
    }
    for (&(byte, _), bucket) in &by_byte {
        for (n, &i) in bucket.iter().enumerate() {
            for &j in &bucket[n + 1..] {
                let ((a, ha), (b, hb)) = (hashed[i], hashed[j]);
                // A pair is compared in the bucket of the first byte they
                // share only, rather than remembering every pair compared,
                // which in a large library is billions.
                if first_shared_byte(ha, hb) != Some(byte) {
                    continue;
                }
                if a != b && phash::distance(ha, hb) <= SAME_BITS && allowed(a, b, &keys) {
                    exact.join(a, b);
                }
            }
        }
    }
    let mut near = Sets {
        parent: exact.parent.clone(),
    };
    for (n, (a, at, va)) in timed.iter().enumerate() {
        for (b, bt, vb) in &timed[n + 1..] {
            if bt - at > window {
                break;
            }
            if a != b && dot(va, vb) >= NEAR_COSINE && allowed(*a, *b, &keys) {
                near.join(*a, *b);
            }
        }
    }
    let mut groups: std::collections::BTreeMap<usize, Vec<usize>> = Default::default();
    for i in 0..keys.len() {
        groups.entry(near.find(i)).or_default().push(i);
    }
    groups
        .into_values()
        .filter(|members| members.len() > 1)
        .map(|members| {
            let root = exact.find(members[0]);
            Group {
                exact: members.iter().all(|&m| exact.find(m) == root),
                members: members.into_iter().map(|m| keys[m]).collect(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_a_few_bits_apart_are_one_picture() {
        let hashes = [
            (1, 0xFFFF_0000_FFFF_0000u64),
            (2, 0xFFFF_0000_FFFF_0003),
            (3, 0x1234_5678_9ABC_DEF0),
        ];
        let groups = group(&hashes, &[], &HashSet::new(), 600);
        assert_eq!(
            groups,
            [Group {
                exact: true,
                members: vec![1, 2]
            }]
        );
    }

    #[test]
    fn alike_shots_close_in_time_are_near_duplicates() {
        let v = |x: f32| {
            let y = (1.0 - x * x).sqrt();
            vec![x, y]
        };
        let timeline = [
            (1, 0, v(1.0)),
            (2, 30, v(0.99)),
            (3, 5000, v(0.99)),
            (4, 5010, v(0.5)),
        ];
        let groups = group(&[], &timeline, &HashSet::new(), 600);
        assert_eq!(
            groups,
            [Group {
                exact: false,
                members: vec![1, 2]
            }]
        );
    }

    #[test]
    fn dismissed_pairs_stay_apart() {
        let hashes = [(1, 7u64), (2, 7)];
        assert!(group(&hashes, &[], &HashSet::from([(2, 1)]), 600).is_empty());
    }
}
