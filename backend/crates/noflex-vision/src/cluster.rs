// SPDX-License-Identifier: AGPL-3.0-only

//! Grouping faces, or pets, into who they are.
//!
//! Two passes share one rule: an owner's word stands. A detection its owner
//! placed never moves, a cluster they confirmed (named, merged, split,
//! hidden) is never dissolved, and a detection never goes to a cluster its
//! owner took it out of.
//!
//! - [`assign_new`] runs as photos are analysed: each new detection joins
//!   the cluster whose centroid it's nearest, if it's near enough.
//! - [`recluster`] runs now and then: DBSCAN over everything not confirmed
//!   finds groups, which join a confirmed cluster they match, keep the id of
//!   the cluster most of them were in, or start a new one.

use std::{
    collections::{HashMap, HashSet},
    hash::Hash,
};

use crate::{dot, normalize};

/// A detection as clustering sees it.
#[derive(Debug, Clone, PartialEq)]
pub struct Member<D, C> {
    pub id: D,
    /// Unit length.
    pub vector: Vec<f32>,
    pub quality: f32,
    pub cluster: Option<C>,
    /// Placed by its owner: it stays where it is.
    pub by_user: bool,
    /// Clusters its owner said it isn't.
    pub rejected: Vec<C>,
}

/// How close is close enough, per model.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Settings {
    /// Least cosine to a cluster's centroid to join it.
    pub join: f32,
    /// Least cosine between two detections for DBSCAN to call them
    /// neighbours.
    pub neighbour: f32,
    /// Neighbours, itself included, a detection needs to found a group.
    pub min_points: usize,
    /// Least quality to found or grow a group; poorer detections only ever
    /// join one.
    pub min_quality: f32,
}

/// What a pass decided.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan<D, C> {
    /// New clusters, each by its members.
    pub create: Vec<Vec<D>>,
    /// Detections to move into existing clusters.
    pub assign: Vec<(D, C)>,
}

impl<D, C> Default for Plan<D, C> {
    fn default() -> Self {
        Self {
            create: Vec::new(),
            assign: Vec::new(),
        }
    }
}

impl<D, C> Plan<D, C> {
    pub fn is_empty(&self) -> bool {
        self.create.is_empty() && self.assign.is_empty()
    }
}

/// Each cluster's mean direction, from its members' vectors.
fn centroids<'a, C: Copy + Eq + Hash>(
    members: impl Iterator<Item = (C, &'a [f32])>,
) -> HashMap<C, Vec<f32>> {
    let mut sums: HashMap<C, Vec<f32>> = HashMap::new();
    for (cluster, vector) in members {
        let sum = sums
            .entry(cluster)
            .or_insert_with(|| vec![0.0; vector.len()]);
        for (total, value) in sum.iter_mut().zip(vector) {
            *total += value;
        }
    }
    sums.into_iter()
        .map(|(cluster, sum)| (cluster, normalize(sum)))
        .collect()
}

/// The nearest of `centroids` that `member` may join, if any is near enough.
fn nearest<D, C: Copy + Eq + Hash>(
    member: &Member<D, C>,
    vector: &[f32],
    centroids: &HashMap<C, Vec<f32>>,
    settings: &Settings,
) -> Option<C> {
    centroids
        .iter()
        .filter(|(cluster, _)| !member.rejected.contains(cluster))
        .map(|(cluster, centroid)| (*cluster, dot(vector, centroid)))
        .filter(|(_, similarity)| *similarity >= settings.join)
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(cluster, _)| cluster)
}

fn free<D, C: Eq + Hash>(member: &Member<D, C>, confirmed: &HashSet<C>) -> bool {
    !member.by_user
        && member
            .cluster
            .as_ref()
            .is_none_or(|c| !confirmed.contains(c))
}

/// Joins each detection in no cluster to its nearest cluster.
pub fn assign_new<D: Copy, C: Copy + Eq + Hash>(
    members: &[Member<D, C>],
    settings: &Settings,
) -> Plan<D, C> {
    let centroids = centroids(
        members
            .iter()
            .filter_map(|m| m.cluster.map(|c| (c, m.vector.as_slice()))),
    );
    Plan {
        create: Vec::new(),
        assign: members
            .iter()
            .filter(|member| member.cluster.is_none() && !member.by_user)
            .filter_map(|member| {
                nearest(member, &member.vector, &centroids, settings).map(|c| (member.id, c))
            })
            .collect(),
    }
}

/// DBSCAN's groups among `points`, by index; whatever is left is noise.
pub fn dbscan(points: &[&[f32]], settings: &Settings) -> Vec<Vec<usize>> {
    // Found as each point is looked at rather than kept for all of them: one
    // person in a fifth of a library's faces is that many squared entries.
    let neighbours = |i: usize| -> Vec<usize> {
        (0..points.len())
            .filter(|&j| dot(points[i], points[j]) >= settings.neighbour)
            .collect()
    };
    let mut group_of: Vec<Option<usize>> = vec![None; points.len()];
    let mut groups = Vec::new();
    for start in 0..points.len() {
        if group_of[start].is_some() {
            continue;
        }
        let around = neighbours(start);
        if around.len() < settings.min_points {
            continue;
        }
        let group = groups.len();
        let mut members = Vec::new();
        let mut queue = vec![(start, Some(around))];
        group_of[start] = Some(group);
        while let Some((point, around)) = queue.pop() {
            members.push(point);
            let around = around.unwrap_or_else(|| neighbours(point));
            // Only a core point spreads the group; a border point joins it.
            if around.len() < settings.min_points {
                continue;
            }
            for next in around {
                if group_of[next].is_none() {
                    group_of[next] = Some(group);
                    queue.push((next, None));
                }
            }
        }
        members.sort_unstable();
        groups.push(members);
    }
    groups
}

/// Regroups everything not confirmed. See the module docs.
pub fn recluster<D: Copy + Eq + Hash, C: Copy + Eq + Hash>(
    members: &[Member<D, C>],
    confirmed: &HashSet<C>,
    settings: &Settings,
) -> Plan<D, C> {
    let candidates: Vec<&Member<D, C>> = members
        .iter()
        .filter(|member| free(member, confirmed) && member.quality >= settings.min_quality)
        .collect();
    let vectors: Vec<&[f32]> = candidates.iter().map(|m| m.vector.as_slice()).collect();
    let groups = dbscan(&vectors, settings);
    let confirmed_centroids = centroids(
        members
            .iter()
            .filter(|member| !free(member, confirmed))
            .filter_map(|m| m.cluster.map(|c| (c, m.vector.as_slice()))),
    );
    let mut plan = Plan::default();
    let mut placed: HashMap<D, C> = HashMap::new();
    let mut claimed: HashSet<C> = HashSet::new();
    for group in &groups {
        let group: Vec<&Member<D, C>> = group.iter().map(|&i| candidates[i]).collect();
        let mut sum = vec![0.0; group[0].vector.len()];
        for member in &group {
            for (total, value) in sum.iter_mut().zip(&member.vector) {
                *total += value;
            }
        }
        let centroid = normalize(sum);
        let probe = Member {
            rejected: Vec::new(),
            ..group[0].clone()
        };
        let target = nearest(&probe, &centroid, &confirmed_centroids, settings).or_else(|| {
            // The id most of the group already had, so a person keeps theirs
            // through a recluster.
            let mut votes: HashMap<C, usize> = HashMap::new();
            for member in &group {
                if let Some(cluster) = member.cluster.filter(|c| !confirmed.contains(c)) {
                    *votes.entry(cluster).or_default() += 1;
                }
            }
            votes
                .into_iter()
                .filter(|(cluster, _)| !claimed.contains(cluster))
                .max_by_key(|(_, count)| *count)
                .map(|(cluster, _)| cluster)
        });
        match target {
            Some(cluster) => {
                claimed.insert(cluster);
                for member in group {
                    if member.rejected.contains(&cluster) {
                        continue;
                    }
                    placed.insert(member.id, cluster);
                    if member.cluster != Some(cluster) {
                        plan.assign.push((member.id, cluster));
                    }
                }
            }
            None => plan
                .create
                .push(group.iter().map(|member| member.id).collect()),
        }
    }
    // Everything else free joins its nearest cluster as it now stands, or
    // stays where it is.
    let grouped: HashSet<D> = plan.create.iter().flatten().copied().collect();
    let settled = || {
        members
            .iter()
            .filter(|member| !grouped.contains(&member.id))
    };
    let all_centroids = centroids(settled().filter_map(|m| {
        placed
            .get(&m.id)
            .copied()
            .or(m.cluster)
            .map(|c| (c, m.vector.as_slice()))
    }));
    for member in settled() {
        if !free(member, confirmed) || placed.contains_key(&member.id) {
            continue;
        }
        if let Some(cluster) = nearest(member, &member.vector, &all_centroids, settings)
            && member.cluster.is_none()
        {
            plan.assign.push((member.id, cluster));
        }
    }
    plan
}

#[cfg(test)]
mod tests {
    use super::*;

    const SETTINGS: Settings = Settings {
        join: 0.8,
        neighbour: 0.85,
        min_points: 2,
        min_quality: 0.3,
    };

    /// A unit vector at `degrees` in the plane, so nearness is easy to read.
    fn at(degrees: f32) -> Vec<f32> {
        let radians = degrees.to_radians();
        vec![radians.cos(), radians.sin()]
    }

    fn member(id: u32, degrees: f32, cluster: Option<u32>) -> Member<u32, u32> {
        Member {
            id,
            vector: at(degrees),
            quality: 1.0,
            cluster,
            by_user: false,
            rejected: Vec::new(),
        }
    }

    #[test]
    fn dbscan_finds_dense_groups_and_leaves_noise() {
        let points = [at(0.0), at(5.0), at(10.0), at(90.0), at(95.0), at(200.0)];
        let refs: Vec<&[f32]> = points.iter().map(Vec::as_slice).collect();
        assert_eq!(dbscan(&refs, &SETTINGS), [vec![0, 1, 2], vec![3, 4]]);
    }

    #[test]
    fn new_detections_join_the_nearest_cluster_they_may() {
        let mut stranger = member(4, 3.0, None);
        stranger.rejected = vec![10];
        let members = [
            member(1, 0.0, Some(10)),
            member(2, 90.0, Some(20)),
            member(3, 85.0, None),
            stranger,
            member(5, 45.0, None),
        ];
        let plan = assign_new(&members, &SETTINGS);
        assert_eq!(plan.assign, [(3, 20)]);
    }

    #[test]
    fn recluster_founds_groups_and_keeps_their_ids() {
        let members = [
            member(1, 0.0, Some(10)),
            member(2, 4.0, Some(10)),
            member(3, 8.0, None),
            member(4, 120.0, None),
            member(5, 124.0, None),
        ];
        let plan = recluster(&members, &HashSet::new(), &SETTINGS);
        assert_eq!(plan.assign, [(3, 10)]);
        assert_eq!(plan.create, [vec![4, 5]]);
    }

    #[test]
    fn confirmed_clusters_and_owners_placements_stand() {
        let mut placed = member(3, 60.0, Some(10));
        placed.by_user = true;
        let members = [
            member(1, 0.0, Some(10)),
            member(2, 4.0, Some(10)),
            placed,
            // Two unconfirmed detections that look like person 10.
            member(4, 2.0, Some(30)),
            member(5, 6.0, Some(30)),
        ];
        let confirmed = HashSet::from([10]);
        let plan = recluster(&members, &confirmed, &SETTINGS);
        // They're merged into the confirmed person; nothing confirmed moves.
        assert_eq!(plan.assign, [(4, 10), (5, 10)]);
        assert!(plan.create.is_empty());
    }

    #[test]
    fn a_rejection_keeps_a_detection_out_through_a_recluster() {
        let mut said_no = member(3, 2.0, None);
        said_no.by_user = false;
        said_no.rejected = vec![10];
        let members = [member(1, 0.0, Some(10)), member(2, 4.0, Some(10)), said_no];
        let plan = recluster(&members, &HashSet::from([10]), &SETTINGS);
        assert!(plan.assign.iter().all(|(id, _)| *id != 3), "{plan:?}");
    }
}
