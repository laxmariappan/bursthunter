//! Turns the stored measurements into groups (PRD F5 to F7), keeping what the user decided where it still holds.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;

use bursthunter_engine::group::{Candidate, group};
use laravel::model::{create, update};

use crate::models::{Decision, Group, GroupKind, Library, Photo};

/// Call inside a transaction.
///
/// - A group with the same photos as before keeps its decisions. Any other group starts from the automatic pick.
/// - Moved photos are not grouped again: they and their group stay as they were.
pub async fn regroup(library: &Library) -> laravel::Result<()> {
    let (moved, mut photos): (Vec<Photo>, Vec<Photo>) = library
        .photos()
        .order_by(Photo::id)
        .get()
        .await?
        .into_iter()
        .partition(|photo| photo.moved_batch_id.is_some());
    let analyses = photos
        .iter()
        .map(Photo::analysis)
        .collect::<laravel::Result<Vec<_>>>()?;
    let candidates: Vec<Candidate> = photos
        .iter()
        .zip(&analyses)
        .map(|(photo, analysis)| Candidate::new(Path::new(&photo.rel_path), analysis))
        .collect();
    let found = group(&candidates, &library.grouping_settings());
    drop(candidates);

    let holding_moved: HashSet<i64> = moved.iter().filter_map(|photo| photo.group_id).collect();
    let mut before: HashMap<i64, BTreeSet<i64>> = HashMap::new();
    for photo in &photos {
        if let Some(group_id) = photo.group_id {
            before.entry(group_id).or_default().insert(photo.id);
        }
    }
    let mut old: HashMap<i64, Group> = library
        .groups()
        .get()
        .await?
        .into_iter()
        .map(|group| (group.id, group))
        .collect();

    let mut grouped = HashSet::new();
    for found in &found {
        let members: BTreeSet<i64> = found.members.iter().map(|member| photos[member.index].id).collect();
        let same = photos[found.best]
            .group_id
            // The stored size tells of a photo whose row is gone by now.
            .filter(|id| {
                let moved_out = moved.iter().filter(|photo| photo.group_id == Some(*id)).count();
                before.get(id) == Some(&members)
                    && old
                        .get(id)
                        .is_some_and(|group| group.size as usize == members.len() + moved_out)
            });
        let kind = GroupKind::from(found.kind);
        let best_photo_id = photos[found.best].id;
        let kept = same.and_then(|id| old.remove(&id));
        let is_kept = kept.is_some();
        let group_id = match kept {
            Some(mut group) => {
                update!(group {
                    kind: kind,
                    best_photo_id: best_photo_id
                })
                .await?;
                group.id
            }
            None => {
                create!(Group {
                    library: library,
                    kind: kind,
                    best_photo_id: best_photo_id,
                    size: 0_u32,
                })
                .await?
                .id
            }
        };
        for member in &found.members {
            let photo = &mut photos[member.index];
            let decision = if is_kept {
                photo.decision
            } else {
                Decision::from(member.decision)
            };
            update!(photo {
                group_id: group_id,
                score: member.score,
                decision: decision
            })
            .await?;
            grouped.insert(photo.id);
        }
    }

    for photo in photos.iter_mut().filter(|photo| !grouped.contains(&photo.id)) {
        // What is left of a group that had photos moved out of it stays with that group, for undo.
        if photo
            .group_id
            .is_some_and(|id| holding_moved.contains(&id) && old.contains_key(&id))
        {
            continue;
        }
        update!(photo {
            group_id: None::<i64>,
            score: None::<f64>,
            decision: Decision::None
        })
        .await?;
    }

    for mut group in library.groups().get().await? {
        let size = group.photos().count().await?;
        if size == 0 {
            group.delete().await?;
        } else {
            update!(group {
                size: u32::try_from(size)?
            })
            .await?;
        }
    }
    Ok(())
}
