mod edited;

use narrative_core::ContentHash;
use std::{collections::HashMap, hash::Hash};
use uuid::Uuid;

use crate::{Block, BlockKind, IdentityDiagnostic, Scene};

pub(crate) fn reconcile(old: &[Scene], new: &mut [Scene]) -> Vec<IdentityDiagnostic> {
    let mut diagnostics = Vec::new();
    reconcile_blocks(old, new, None, &mut diagnostics);
    reconcile_scenes(old, new, &mut diagnostics);
    diagnostics
}

type BlockKey<'a> = (BlockKind, &'a ContentHash);

fn block_key(block: &Block) -> BlockKey<'_> {
    (block.kind, &block.sha256)
}

pub(crate) fn reconcile_blocks(
    old: &[Scene],
    new: &mut [Scene],
    sources: Option<(&str, &str)>,
    diagnostics: &mut Vec<IdentityDiagnostic>,
) {
    let old: Vec<_> = old.iter().flat_map(|scene| &scene.blocks).collect();
    let mut new: Vec<_> = new.iter_mut().flat_map(|scene| &mut scene.blocks).collect();
    let old_exact = positions(old.iter().map(|block| block_key(block)));
    let new_exact = positions(new.iter().map(|block| block_key(block)));
    let mut links = vec![None; new.len()];
    let mut old_anchors = vec![None; old.len()];
    let mut new_anchors = vec![None; new.len()];

    for (key, old_indices) in &old_exact {
        if let ([previous], Some([current])) = (
            old_indices.as_slice(),
            new_exact.get(key).map(Vec::as_slice),
        ) {
            links[*current] = Some(old[*previous].id);
            old_anchors[*previous] = links[*current];
            new_anchors[*current] = links[*current];
        }
    }

    let old_local = anchored_positions(old.iter().copied(), &old_anchors);
    let new_local = anchored_positions(new.iter().map(|block| &**block), &new_anchors);
    for (key, old_indices) in old_local {
        if let ([previous], Some([current])) = (
            old_indices.as_slice(),
            new_local.get(&key).map(Vec::as_slice),
        ) {
            links[*current] = Some(old[*previous].id);
        }
    }

    let mut ambiguous_edits = sources.map_or_else(HashMap::new, |(before, after)| {
        let current: Vec<_> = new.iter().map(|block| &**block).collect();
        edited::reconcile(
            edited::Edition {
                text: before,
                blocks: &old,
                anchors: &old_anchors,
                exact: &old_exact,
            },
            edited::Edition {
                text: after,
                blocks: &current,
                anchors: &new_anchors,
                exact: &new_exact,
            },
            &mut links,
        )
    });

    for (index, (block, link)) in new.iter_mut().zip(links).enumerate() {
        if let Some(id) = link {
            block.id = id;
        } else if old_exact.contains_key(&block_key(block)) {
            diagnostics.push(IdentityDiagnostic::AmbiguousBlock {
                new_block_id: block.id,
                byte_range: block.byte_range,
            });
        } else if let Some(candidate_block_ids) = ambiguous_edits.remove(&index) {
            diagnostics.push(IdentityDiagnostic::AmbiguousEditedBlock {
                new_block_id: block.id,
                byte_range: block.byte_range,
                candidate_block_ids,
            });
        }
    }
}

type Neighbors = (Option<Uuid>, Option<Uuid>);

fn anchored_positions<'a>(
    blocks: impl Iterator<Item = &'a Block>,
    anchors: &[Option<Uuid>],
) -> HashMap<(BlockKey<'a>, Neighbors), Vec<usize>> {
    let mut next = None;
    let mut following = vec![None; anchors.len()];
    for (index, anchor) in anchors.iter().enumerate().rev() {
        following[index] = next;
        next = anchor.or(next);
    }

    let mut previous = None;
    let mut result = HashMap::<_, Vec<usize>>::new();
    for (index, block) in blocks.enumerate() {
        if let Some(anchor) = anchors[index] {
            previous = Some(anchor);
        } else if previous.is_some() || following[index].is_some() {
            result
                .entry((block_key(block), (previous, following[index])))
                .or_default()
                .push(index);
        }
    }
    result
}

pub(crate) fn reconcile_scenes(
    old: &[Scene],
    new: &mut [Scene],
    diagnostics: &mut Vec<IdentityDiagnostic>,
) {
    let old_exact = positions(old.iter().map(|scene| &scene.sha256));
    let new_exact = positions(new.iter().map(|scene| &scene.sha256));
    let mut matched_old = vec![false; old.len()];
    let mut links = vec![None; new.len()];
    for (hash, old_indices) in &old_exact {
        if let ([previous], Some([current])) = (
            old_indices.as_slice(),
            new_exact.get(hash).map(Vec::as_slice),
        ) {
            matched_old[*previous] = true;
            links[*current] = Some(old[*previous].id);
        }
    }

    let old_membership: HashMap<_, _> = old
        .iter()
        .enumerate()
        .flat_map(|(index, scene)| scene.blocks.iter().map(move |block| (block.id, index)))
        .collect();
    let mut previous_for_current = vec![Vec::new(); new.len()];
    let mut current_for_previous = vec![Vec::new(); old.len()];
    for (current, scene) in new.iter().enumerate() {
        let matches = &mut previous_for_current[current];
        matches.extend(
            scene
                .blocks
                .iter()
                .filter_map(|block| old_membership.get(&block.id).copied()),
        );
        matches.sort_unstable();
        matches.dedup();
        for &previous in matches.iter() {
            current_for_previous[previous].push(current);
        }
    }

    for (current, scene) in new.iter_mut().enumerate() {
        if let Some(id) = links[current] {
            scene.id = id;
        } else if let [previous] = previous_for_current[current].as_slice()
            && !matched_old[*previous]
            && current_for_previous[*previous] == [current]
        {
            scene.id = old[*previous].id;
        } else if !previous_for_current[current].is_empty() || old_exact.contains_key(&scene.sha256)
        {
            diagnostics.push(IdentityDiagnostic::AmbiguousScene {
                new_scene_id: scene.id,
                byte_range: scene.byte_range,
            });
        }
    }
}

fn positions<K: Eq + Hash>(keys: impl Iterator<Item = K>) -> HashMap<K, Vec<usize>> {
    let mut result = HashMap::<_, Vec<usize>>::new();
    for (index, key) in keys.enumerate() {
        result.entry(key).or_default().push(index);
    }
    result
}
