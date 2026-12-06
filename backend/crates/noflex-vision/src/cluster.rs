// SPDX-License-Identifier: AGPL-3.0-only

//! Grouping faces, or pets, into who they are.
//!
//! Two passes share one rule: an owner's word stands. A detection its owner
//! placed never moves, a cluster they confirmed (named, merged, split,
//! hidden) is never dissolved, and a detection never goes to a cluster its
//! owner took it out of.
//!
//! - [`incremental`] runs as photos are analysed: each new detection joins
//!   the cluster whose centroid it's nearest, if it's near enough, and those
//!   left over found groups among themselves and the earlier detections no
//!   group took that are near them.
//! - [`recluster`] runs now and then: DBSCAN over everything not confirmed
//!   finds groups, which join a confirmed cluster they match, keep the id of
//!   the cluster most of them were in, or start a new one. Past
//!   [`EXACT_UP_TO`] detections DBSCAN's neighbours come from an HNSW graph
//!   ([`dbscan_approx`]), as comparing every pair is quadratic.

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

/// Places detections that are new since the last pass: each joins the
/// nearest of `centroids` (unit length) it may, and those left found groups
/// with each other and with `noise`, earlier detections in no cluster that
/// are near them. A group that matches an existing cluster joins it.
///
/// With DBSCAN's rule, two old detections near each other would have
/// founded a group when the later came, so any new group has a new
/// detection in it and `noise` need hold only those near one.
pub fn incremental<D: Copy + Eq + Hash, C: Copy + Eq + Hash>(
    new: &[Member<D, C>],
    noise: &[Member<D, C>],
    centroids: &HashMap<C, Vec<f32>>,
    settings: &Settings,
) -> Plan<D, C> {
    let mut plan = Plan::default();
    let mut left = Vec::new();
    for member in new
        .iter()
        .filter(|member| member.cluster.is_none() && !member.by_user)
    {
        match nearest(member, &member.vector, centroids, settings) {
            Some(cluster) => plan.assign.push((member.id, cluster)),
            None if member.quality >= settings.min_quality => left.push(member),
            None => {}
        }
    }
    let fresh = left.len();
    left.extend(noise.iter().filter(|member| {
        member.cluster.is_none() && !member.by_user && member.quality >= settings.min_quality
    }));
    let vectors: Vec<&[f32]> = left.iter().map(|m| m.vector.as_slice()).collect();
    for group in dbscan(&vectors, settings) {
        if group.iter().all(|&i| i >= fresh) {
            continue;
        }
        let group: Vec<&Member<D, C>> = group.iter().map(|&i| left[i]).collect();
        let centroid = mean(group.iter().map(|m| m.vector.as_slice()));
        let probe = Member {
            rejected: Vec::new(),
            ..group[0].clone()
        };
        match nearest(&probe, &centroid, centroids, settings) {
            Some(cluster) => plan.assign.extend(
                group
                    .iter()
                    .filter(|member| !member.rejected.contains(&cluster))
                    .map(|member| (member.id, cluster)),
            ),
            None => plan.create.push(group.iter().map(|m| m.id).collect()),
        }
    }
    plan
}

/// The unit-length mean of `vectors`.
fn mean<'a>(mut vectors: impl Iterator<Item = &'a [f32]>) -> Vec<f32> {
    let Some(first) = vectors.next() else {
        return Vec::new();
    };
    let mut sum = first.to_vec();
    for vector in vectors {
        for (total, value) in sum.iter_mut().zip(vector) {
            *total += value;
        }
    }
    normalize(sum)
}

/// Past this many detections [`recluster`] finds neighbours approximately.
/// Comparing every pair takes about a minute at 20,000.
pub const EXACT_UP_TO: usize = 5_000;

/// How many of its nearest a detection's neighbours are looked for among in
/// [`dbscan_approx`].
const APPROX_NEIGHBOURS: usize = 24;

/// DBSCAN's groups among `points`, by index; whatever is left is noise.
pub fn dbscan(points: &[&[f32]], settings: &Settings) -> Vec<Vec<usize>> {
    // Found as each point is looked at rather than kept for all of them: one
    // person in a fifth of a library's faces is that many squared entries.
    expand(points.len(), settings.min_points, |i| {
        (0..points.len())
            .filter(|&j| dot(points[i], points[j]) >= settings.neighbour)
            .collect()
    })
}

/// A unit vector as the HNSW graph measures it.
#[derive(Clone, Copy)]
struct Unit<'a>(&'a [f32]);

impl instant_distance::Point for Unit<'_> {
    fn distance(&self, other: &Self) -> f32 {
        1.0 - dot(self.0, other.0)
    }
}

/// [`dbscan`] for many points: a point's neighbours are those among its
/// [`APPROX_NEIGHBOURS`] nearest in an HNSW graph within reach, both ways
/// round, so a dense group's points each count fewer than all of theirs and
/// are joined through each other. Groups whose means are as alike as a
/// detection and the cluster it joins are then one, as a person
/// photographed at many events otherwise comes out once per event.
///
/// Runs on `threads` threads.
pub fn dbscan_approx(points: &[&[f32]], settings: &Settings, threads: usize) -> Vec<Vec<usize>> {
    use rayon::prelude::*;

    let Ok(pool) = rayon::ThreadPoolBuilder::new()
        .num_threads(threads.max(1))
        .build()
    else {
        return dbscan(points, settings);
    };
    let near: Vec<Vec<usize>> = pool.install(|| {
        let units: Vec<Unit<'_>> = points.iter().map(|p| Unit(p)).collect();
        let indices: Vec<usize> = (0..points.len()).collect();
        let graph = instant_distance::Builder::default()
            .seed(0x5EED)
            .build(units.clone(), indices);
        units
            .par_iter()
            .enumerate()
            .map_init(instant_distance::Search::default, |search, (i, unit)| {
                graph
                    .search(unit, search)
                    .take(APPROX_NEIGHBOURS + 1)
                    .map(|item| *item.value)
                    .filter(|&j| j != i && dot(points[i], points[j]) >= settings.neighbour)
                    .collect()
            })
            .collect()
    });
    let mut both: Vec<Vec<usize>> = near.clone();
    for (i, out) in near.iter().enumerate() {
        for &j in out {
            both[j].push(i);
        }
    }
    for list in &mut both {
        list.sort_unstable();
        list.dedup();
    }
    let groups = expand(points.len(), settings.min_points, |i| {
        let mut around = both[i].clone();
        around.push(i);
        around
    });
    merge_alike(points, groups, settings.join)
}

/// Joins `groups` whose means are at least `join` alike.
fn merge_alike(points: &[&[f32]], groups: Vec<Vec<usize>>, join: f32) -> Vec<Vec<usize>> {
    let means: Vec<Vec<f32>> = groups
        .iter()
        .map(|group| mean(group.iter().map(|&i| points[i])))
        .collect();
    let mut parent: Vec<usize> = (0..groups.len()).collect();
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    for a in 0..groups.len() {
        for b in a + 1..groups.len() {
            if dot(&means[a], &means[b]) >= join {
                let (ra, rb) = (root(&mut parent, a), root(&mut parent, b));
                parent[ra.max(rb)] = ra.min(rb);
            }
        }
    }
    let mut merged: HashMap<usize, Vec<usize>> = HashMap::new();
    for (index, group) in groups.into_iter().enumerate() {
        merged
            .entry(root(&mut parent, index))
            .or_default()
            .extend(group);
    }
    let mut out: Vec<Vec<usize>> = merged
        .into_values()
        .map(|mut group| {
            group.sort_unstable();
            group
        })
        .collect();
    out.sort_unstable_by_key(|group| group[0]);
    out
}

/// DBSCAN's expansion over `len` points, given each point's neighbours, the
/// point itself included.
fn expand(
    len: usize,
    min_points: usize,
    neighbours: impl Fn(usize) -> Vec<usize>,
) -> Vec<Vec<usize>> {
    let points = 0..len;
    let mut group_of: Vec<Option<usize>> = vec![None; len];
    let mut groups = Vec::new();
    for start in points {
        if group_of[start].is_some() {
            continue;
        }
        let around = neighbours(start);
        if around.len() < min_points {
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
            if around.len() < min_points {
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

/// Regroups everything not confirmed, on up to `threads` threads. See the
/// module docs.
pub fn recluster<D: Copy + Eq + Hash, C: Copy + Eq + Hash>(
    members: &[Member<D, C>],
    confirmed: &HashSet<C>,
    settings: &Settings,
    threads: usize,
) -> Plan<D, C> {
    let candidates: Vec<&Member<D, C>> = members
        .iter()
        .filter(|member| free(member, confirmed) && member.quality >= settings.min_quality)
        .collect();
    let vectors: Vec<&[f32]> = candidates.iter().map(|m| m.vector.as_slice()).collect();
    let groups = if vectors.len() <= EXACT_UP_TO {
        dbscan(&vectors, settings)
    } else {
        dbscan_approx(&vectors, settings, threads)
    };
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
        let centroid = mean(group.iter().map(|m| m.vector.as_slice()));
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
        let centroids = HashMap::from([(10, at(0.0)), (20, at(90.0))]);
        let new = [member(3, 85.0, None), stranger, member(5, 45.0, None)];
        let plan = incremental(&new, &[], &centroids, &SETTINGS);
        assert_eq!(plan.assign, [(3, 20)]);
        assert!(plan.create.is_empty());
    }

    #[test]
    fn what_no_cluster_takes_founds_a_group_with_noise_near_it() {
        let centroids = HashMap::from([(10, at(0.0))]);
        let new = [member(1, 200.0, None), member(2, 300.0, None)];
        // Two old strays near each other found nothing new; one near a new
        // detection does.
        let noise = [
            member(3, 203.0, None),
            member(4, 120.0, None),
            member(5, 123.0, None),
        ];
        let plan = incremental(&new, &noise, &centroids, &SETTINGS);
        assert!(plan.assign.is_empty());
        assert_eq!(plan.create, [vec![1, 3]]);
    }

    /// Unit vectors `wide` dimensions across: `people` directions, each
    /// seen `each` times at a few events, and as many strangers.
    fn faces(people: usize, each: usize, wide: usize) -> (Vec<Vec<f32>>, Vec<Option<usize>>) {
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut gauss = move || {
            let mut next = || {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                ((seed >> 40) as f32 / (1u64 << 24) as f32).max(1e-9)
            };
            let (u, v) = (next(), next());
            (-2.0 * u.ln()).sqrt() * (std::f32::consts::TAU * v).cos()
        };
        let mut direction = || normalize((0..wide).map(|_| gauss()).collect::<Vec<f32>>());
        let mix = |a: &[f32], b: &[f32], wa: f32| {
            let wb = (1.0 - wa * wa).sqrt();
            normalize(a.iter().zip(b).map(|(x, y)| wa * x + wb * y).collect())
        };
        let (mut points, mut truth) = (Vec::new(), Vec::new());
        for person in 0..people {
            let face = direction();
            let events: Vec<Vec<f32>> = (0..4).map(|_| mix(&face, &direction(), 0.9)).collect();
            for n in 0..each {
                points.push(mix(&events[n % 4], &direction(), 0.85));
                truth.push(Some(person));
            }
        }
        for _ in 0..people * each / 4 {
            points.push(direction());
            truth.push(None);
        }
        (points, truth)
    }

    #[test]
    fn approximate_neighbours_find_each_person_once() {
        let (points, truth) = faces(12, 150, 128);
        let refs: Vec<&[f32]> = points.iter().map(Vec::as_slice).collect();
        let settings = Settings {
            join: 0.40,
            neighbour: 0.45,
            min_points: 2,
            min_quality: 0.3,
        };
        let groups = dbscan_approx(&refs, &settings, 2);
        let mut found = HashSet::new();
        for group in &groups {
            let people: HashSet<Option<usize>> = group.iter().map(|&i| truth[i]).collect();
            assert_eq!(people.len(), 1, "a group is one person: {people:?}");
            let person = people.into_iter().next().flatten().expect("not strangers");
            assert!(found.insert(person), "{person} found twice");
            assert!(
                group.len() >= 140,
                "most of {person}'s faces: {}",
                group.len()
            );
        }
        assert_eq!(found.len(), 12);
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
        let plan = recluster(&members, &HashSet::new(), &SETTINGS, 1);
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
        let plan = recluster(&members, &confirmed, &SETTINGS, 1);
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
        let plan = recluster(&members, &HashSet::from([10]), &SETTINGS, 1);
        assert!(plan.assign.iter().all(|(id, _)| *id != 3), "{plan:?}");
    }
}
