//! Groups bursts and duplicates and picks the photo to keep in each (PRD F5 to F7). A pure function of stored
//! measurements: regrouping with other settings never touches a file.
//!
//! Every photo ends up in at most one group. In order of capture time, then path:
//!
//! 1. **Bursts.** A photo joins a burst if it was taken at most `burst_gap_secs` after the burst's latest shot
//!    and its hash is within `similar_threshold` of the burst's *first* shot, so a slowly changing series cannot
//!    drift into unrelated pictures. With several such bursts, the closest first shot wins.
//! 2. **Burst copies.** Bursts whose first shots are near duplicates (within `duplicate_threshold`) become one.
//!    A photo outside any burst that is a near duplicate of a burst shot joins that burst; it does not then
//!    pull in further photos.
//! 3. **Duplicates.** The remaining photos join the first earlier photo they are near duplicates of, among
//!    those that started a duplicate group. Members are compared with that first photo only: no chains.
//!
//! A hash with fewer than 4 bits set or unset (a blank or evenly graded picture) says too little about the
//! content: outside its burst, such a photo only matches an exact copy of its bytes.

use std::cmp::Ordering;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::analyze::Analysis;
use crate::hash::{ContentHash, PerceptualHash};

/// Scores this close to the group's highest count as equal, and the picture with more pixels is kept.
const EQUAL_WITHIN: f64 = 0.05;
/// Fewest set, and fewest unset, bits for a hash to identify content on its own.
const FEATURE_BITS: u32 = 4;

/// Grouping thresholds. Distances are differing hash bits, out of 64.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    /// Longest pause between two shots of a burst, in seconds.
    pub burst_gap_secs: u32,
    /// Largest hash distance within a burst.
    pub similar_threshold: u32,
    /// Largest hash distance between duplicates taken at any time.
    pub duplicate_threshold: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            burst_gap_secs: 2,
            similar_threshold: 10,
            duplicate_threshold: 4,
        }
    }
}

/// What [`group`] needs to know about a photo. The fields are those of [`Analysis`].
#[derive(Debug, Clone, Copy)]
pub struct Candidate<'a> {
    /// Orders photos taken at the same instant.
    pub rel_path: &'a Path,
    pub captured_at_ms: i64,
    pub width: u32,
    pub height: u32,
    pub phash: PerceptualHash,
    pub content_hash: ContentHash,
    pub sharpness: f64,
    pub exposure_penalty: f64,
}

impl<'a> Candidate<'a> {
    pub fn new(rel_path: &'a Path, analysis: &Analysis) -> Self {
        Self {
            rel_path,
            captured_at_ms: analysis.captured_at_ms,
            width: analysis.width,
            height: analysis.height,
            phash: analysis.phash,
            content_hash: analysis.content_hash,
            sharpness: analysis.sharpness,
            exposure_penalty: analysis.exposure_penalty,
        }
    }

    /// Sharpness reduced by the share of clipped pixels. Unusable measurements count as zero.
    fn quality(&self) -> f64 {
        let quality = self.sharpness * (1.0 - self.exposure_penalty.clamp(0.0, 1.0));
        if quality.is_finite() { quality.max(0.0) } else { 0.0 }
    }

    fn pixels(&self) -> u64 {
        u64::from(self.width) * u64::from(self.height)
    }

    fn chronological(&self, other: &Self) -> Ordering {
        (self.captured_at_ms, self.rel_path).cmp(&(other.captured_at_ms, other.rel_path))
    }

    fn near_duplicate(&self, other: &Self, threshold: u32) -> bool {
        let featured = |hash: PerceptualHash| (FEATURE_BITS..=64 - FEATURE_BITS).contains(&hash.ones());
        self.phash.distance(other.phash) <= threshold
            && (self.content_hash == other.content_hash || (featured(self.phash) && featured(other.phash)))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GroupKind {
    Burst,
    Duplicate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Keep,
    Reject,
}

/// Two or more photos of which one is worth keeping.
#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub kind: GroupKind,
    /// Index, in the input of [`group`], of the photo to keep.
    pub best: usize,
    /// Ordered by capture time, then path.
    pub members: Vec<Member>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Member {
    /// Index in the input of [`group`].
    pub index: usize,
    /// 0 to 100: sharpness less exposure penalty, relative to the kept photo, which scores 100. A smaller
    /// picture that measures as well or slightly better than the kept one scores 100 too.
    pub score: f64,
    /// [`Decision::Keep`] for the best, [`Decision::Reject`] for all others.
    pub decision: Decision,
}

/// Photos sharing a group; `members[0]` is the one the others were compared with.
struct Cluster {
    members: Vec<usize>,
}

struct Run {
    first: usize,
    latest_ms: i64,
    members: Vec<usize>,
}

/// Finds the groups among `photos`. Photos in no group are not mentioned. Groups are ordered by their earliest
/// photo. The result does not depend on the order of the input, provided no two photos share time and path.
pub fn group(photos: &[Candidate<'_>], settings: &Settings) -> Vec<Group> {
    let mut order: Vec<usize> = (0..photos.len()).collect();
    order.sort_by(|&a, &b| photos[a].chronological(&photos[b]));

    let (bursts, loose): (Vec<Run>, Vec<Run>) = runs(photos, &order, settings)
        .into_iter()
        .partition(|run| run.members.len() > 1);
    let near = |a: usize, b: usize| photos[a].near_duplicate(&photos[b], settings.duplicate_threshold);

    let mut merged: Vec<Cluster> = Vec::new();
    // Every burst shot, with the position of its cluster in `merged`.
    let mut targets: Vec<(usize, usize)> = Vec::new();
    for burst in bursts {
        let position = match merged.iter().position(|c| near(c.members[0], burst.first)) {
            Some(position) => position,
            None => {
                merged.push(Cluster { members: Vec::new() });
                merged.len() - 1
            }
        };
        targets.extend(burst.members.iter().map(|&shot| (shot, position)));
        merged[position].members.extend(burst.members);
    }

    let mut duplicates: Vec<Cluster> = Vec::new();
    for photo in loose.into_iter().map(|run| run.first) {
        let burst = targets
            .iter()
            .filter(|&&(shot, _)| near(shot, photo))
            .min_by_key(|&&(shot, _)| photos[shot].phash.distance(photos[photo].phash));
        if let Some(&(_, position)) = burst {
            merged[position].members.push(photo);
        } else if let Some(cluster) = duplicates.iter_mut().find(|c| near(c.members[0], photo)) {
            cluster.members.push(photo);
        } else {
            duplicates.push(Cluster { members: vec![photo] });
        }
    }

    let bursts = merged.into_iter().map(|c| (GroupKind::Burst, c));
    let duplicates = duplicates
        .into_iter()
        .filter(|c| c.members.len() > 1)
        .map(|c| (GroupKind::Duplicate, c));
    let mut groups: Vec<Group> = bursts
        .chain(duplicates)
        .map(|(kind, cluster)| judge(photos, kind, cluster.members))
        .collect();
    groups.sort_by(|a, b| photos[a.members[0].index].chronological(&photos[b.members[0].index]));
    groups
}

/// Splits the photos into bursts and lone shots, ordered by their first photo.
fn runs(photos: &[Candidate<'_>], order: &[usize], settings: &Settings) -> Vec<Run> {
    let gap_ms = i64::from(settings.burst_gap_secs) * 1000;
    let mut runs: Vec<Run> = Vec::new();
    // Runs recent enough to be continued.
    let mut open: Vec<usize> = Vec::new();
    for &index in order {
        let photo = &photos[index];
        open.retain(|&run| photo.captured_at_ms.saturating_sub(runs[run].latest_ms) <= gap_ms);
        let closest = open
            .iter()
            .map(|&run| (photo.phash.distance(photos[runs[run].first].phash), run))
            .filter(|&(distance, _)| distance <= settings.similar_threshold)
            .min();
        match closest {
            Some((_, run)) => {
                runs[run].latest_ms = photo.captured_at_ms;
                runs[run].members.push(index);
            }
            None => {
                open.push(runs.len());
                runs.push(Run {
                    first: index,
                    latest_ms: photo.captured_at_ms,
                    members: vec![index],
                });
            }
        }
    }
    runs
}

/// Scores a group and picks its keeper: the highest quality, except that among those within [`EQUAL_WITHIN`]
/// of it the largest picture wins; then higher quality, earlier capture, smaller path.
fn judge(photos: &[Candidate<'_>], kind: GroupKind, mut members: Vec<usize>) -> Group {
    members.sort_by(|&a, &b| photos[a].chronological(&photos[b]));
    let highest = members.iter().map(|&i| photos[i].quality()).fold(0.0, f64::max);
    let best = members
        .iter()
        .copied()
        .filter(|&i| photos[i].quality() >= highest * (1.0 - EQUAL_WITHIN))
        // The first of equals, so the earliest.
        .min_by(|&a, &b| {
            let (a, b) = (&photos[a], &photos[b]);
            b.pixels()
                .cmp(&a.pixels())
                .then_with(|| b.quality().total_cmp(&a.quality()))
        })
        // Never taken: the photo with the highest quality always passes the filter.
        .unwrap_or(members[0]);
    let reference = photos[best].quality();
    let members = members
        .into_iter()
        .map(|index| Member {
            index,
            score: if reference > 0.0 {
                (photos[index].quality() / reference * 100.0).min(100.0)
            } else {
                100.0
            },
            decision: if index == best {
                Decision::Keep
            } else {
                Decision::Reject
            },
        })
        .collect();
    Group { kind, best, members }
}
