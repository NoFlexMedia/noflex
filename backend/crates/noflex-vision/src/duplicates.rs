// SPDX-License-Identifier: AGPL-3.0-only

//! Gathering look-alike pairs into groups of duplicates.
//!
//! The pairs are found as photos are analysed (the store keeps them): two
//! photos whose perceptual hashes are a few bits apart are the same
//! picture, resized or recompressed; two taken close in time whose semantic
//! vectors are nearly parallel are one moment shot twice. A group is every
//! photo joined by a chain of pairs, and it's exact when hash pairs alone
//! join it.

use std::{
    collections::{BTreeMap, HashMap},
    hash::Hash,
};

/// A set of photos that look alike.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group<K> {
    /// Whether every photo is the same picture, rather than nearly alike.
    pub exact: bool,
    /// In the order they first appear in the pairs.
    pub members: Vec<K>,
}

struct Sets {
    parent: Vec<usize>,
}

impl Sets {
    fn new(len: usize) -> Self {
        Self {
            parent: (0..len).collect(),
        }
    }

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

/// Groups of two or more from `pairs`, each `(a, b, same_picture)`, in the
/// order their first member appears. A pair the owner dismissed must be
/// left out of `pairs`: it's never joined directly, though a chain through
/// a third photo still joins it.
pub fn group<K: Copy + Eq + Hash>(pairs: &[(K, K, bool)]) -> Vec<Group<K>> {
    let mut keys: Vec<K> = Vec::new();
    let mut index: HashMap<K, usize> = HashMap::new();
    let mut id = |key: K| {
        *index.entry(key).or_insert_with(|| {
            keys.push(key);
            keys.len() - 1
        })
    };
    let edges: Vec<(usize, usize, bool)> = pairs
        .iter()
        .map(|&(a, b, same)| (id(a), id(b), same))
        .collect();
    let mut exact = Sets::new(keys.len());
    let mut near = Sets::new(keys.len());
    for &(a, b, same) in &edges {
        if same {
            exact.join(a, b);
        }
        near.join(a, b);
    }
    let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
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
    fn hash_pairs_alone_make_an_exact_group() {
        assert_eq!(
            group(&[(1, 2, true), (2, 3, true), (4, 5, false)]),
            [
                Group {
                    exact: true,
                    members: vec![1, 2, 3]
                },
                Group {
                    exact: false,
                    members: vec![4, 5]
                }
            ]
        );
    }

    #[test]
    fn a_moment_pair_makes_its_group_near() {
        assert_eq!(
            group(&[(1, 2, true), (2, 3, false)]),
            [Group {
                exact: false,
                members: vec![1, 2, 3]
            }]
        );
    }
}
