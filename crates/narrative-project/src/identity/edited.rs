use super::{BlockKey, Neighbors, block_key};
use crate::Block;
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
};
use uuid::Uuid;

const MAX_GAP_BLOCKS: usize = 8;
const MAX_BLOCK_BYTES: usize = 8192;
const MIN_BLOCK_CHARS: usize = 16;
const MAX_EDITS: usize = 24;

pub(super) struct Edition<'a, 'b> {
    pub text: &'a str,
    pub blocks: &'b [&'a Block],
    pub anchors: &'b [Option<Uuid>],
    pub exact: &'b HashMap<BlockKey<'a>, Vec<usize>>,
}

pub(super) fn reconcile(
    old: Edition<'_, '_>,
    new: Edition<'_, '_>,
    links: &mut [Option<Uuid>],
) -> HashMap<usize, Vec<Uuid>> {
    let old_gaps: HashMap<_, _> = gaps(old.anchors).into_iter().collect();
    let linked: HashSet<_> = links.iter().flatten().copied().collect();
    let mut ambiguous = HashMap::new();

    for (neighbors, current) in gaps(new.anchors) {
        let Some(previous) = old_gaps.get(&neighbors) else {
            continue;
        };
        if current.len() > MAX_GAP_BLOCKS || previous.len() > MAX_GAP_BLOCKS {
            continue;
        }

        let mut candidates = vec![Vec::new(); current.len()];
        let mut contenders = vec![0; previous.len()];
        for (offset, index) in current.clone().enumerate() {
            let block = new.blocks[index];
            if links[index].is_some() || old.exact.contains_key(&block_key(block)) {
                continue;
            }
            let Some(after) = block.byte_range.slice(new.text) else {
                continue;
            };
            for (prior_offset, prior_index) in previous.clone().enumerate() {
                let prior = old.blocks[prior_index];
                if prior.kind == block.kind
                    && !linked.contains(&prior.id)
                    && prior
                        .byte_range
                        .slice(old.text)
                        .is_some_and(|before| near(before, after))
                {
                    candidates[offset].push(prior_offset);
                    contenders[prior_offset] += 1;
                }
            }
        }

        if (current.len() == 1) != (previous.len() == 1)
            && current.clone().all(|index| {
                links[index].is_none() && !old.exact.contains_key(&block_key(new.blocks[index]))
            })
            && previous
                .clone()
                .all(|index| !linked.contains(&old.blocks[index].id))
            && resembles_split_or_merge(&old, previous.clone(), &new, current.clone())
        {
            for possible in &mut candidates {
                *possible = (0..previous.len()).collect();
            }
        }

        // A similar fragment in a split or merge is evidence for review.
        // Only a one-for-one sequence between the same exact anchors can link.
        let anchored = neighbors != (None, None) && current.len() == previous.len();
        for (offset, possible) in candidates.into_iter().enumerate() {
            let index = current.start + offset;
            if let [prior_offset] = possible.as_slice()
                && anchored
                && *prior_offset == offset
                && contenders[*prior_offset] == 1
                && !new
                    .exact
                    .contains_key(&block_key(old.blocks[previous.start + offset]))
            {
                links[index] = Some(old.blocks[previous.start + offset].id);
            } else if !possible.is_empty() {
                ambiguous.insert(
                    index,
                    possible
                        .into_iter()
                        .map(|prior_offset| old.blocks[previous.start + prior_offset].id)
                        .collect(),
                );
            }
        }
    }
    ambiguous
}

fn resembles_split_or_merge(
    old: &Edition<'_, '_>,
    previous: Range<usize>,
    new: &Edition<'_, '_>,
    current: Range<usize>,
) -> bool {
    let kind = old.blocks[previous.start].kind;
    if previous.clone().any(|index| old.blocks[index].kind != kind)
        || current.clone().any(|index| new.blocks[index].kind != kind)
    {
        return false;
    }

    match (joined(old, previous), joined(new, current)) {
        (Some(before), Some(after)) => near(&before, &after),
        _ => false,
    }
}

fn joined(edition: &Edition<'_, '_>, range: Range<usize>) -> Option<String> {
    let mut result = String::new();
    for index in range {
        let text = edition.blocks[index].byte_range.slice(edition.text)?.trim();
        if result.len() + text.len() + 1 > MAX_BLOCK_BYTES {
            return None;
        }
        if !result.is_empty() {
            result.push(' ');
        }
        result.push_str(text);
    }
    Some(result)
}

fn gaps(anchors: &[Option<Uuid>]) -> Vec<(Neighbors, Range<usize>)> {
    let mut gaps = Vec::new();
    let mut left = None;
    let mut start = 0;
    for (index, right) in anchors.iter().enumerate() {
        if right.is_some() {
            if start < index {
                gaps.push(((left, *right), start..index));
            }
            start = index + 1;
            left = *right;
        }
    }
    if start < anchors.len() {
        gaps.push(((left, None), start..anchors.len()));
    }
    gaps
}

fn near(before: &str, after: &str) -> bool {
    if before.len() > MAX_BLOCK_BYTES || after.len() > MAX_BLOCK_BYTES {
        return false;
    }
    let before: Vec<_> = before.trim_end_matches(['\n', '\r']).chars().collect();
    let after: Vec<_> = after.trim_end_matches(['\n', '\r']).chars().collect();
    let shorter = before.len().min(after.len());
    let limit = (shorter / 6).min(MAX_EDITS);
    if shorter < MIN_BLOCK_CHARS || before.len().abs_diff(after.len()) > limit {
        return false;
    }

    let prefix = before
        .iter()
        .zip(&after)
        .take_while(|(a, b)| a == b)
        .count();
    let before = &before[prefix..];
    let after = &after[prefix..];
    let suffix = before
        .iter()
        .rev()
        .zip(after.iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    within_distance(
        &before[..before.len() - suffix],
        &after[..after.len() - suffix],
        limit,
    )
}

fn within_distance(before: &[char], after: &[char], limit: usize) -> bool {
    if before.is_empty() || after.is_empty() {
        return before.len().max(after.len()) <= limit;
    }

    let mut previous: Vec<_> = (0..=after.len()).collect();
    let mut row = vec![limit + 1; after.len() + 1];
    for (index, character) in before.iter().enumerate() {
        let i = index + 1;
        let first = i.saturating_sub(limit).max(1);
        let last = (i + limit).min(after.len());
        row[first - 1] = if first == 1 { i } else { limit + 1 };
        if last < after.len() {
            row[last + 1] = limit + 1;
        }
        // Every path with cost within the bound stays inside this band.
        for j in first..=last {
            let replace = previous[j - 1] + usize::from(*character != after[j - 1]);
            row[j] = replace.min(previous[j] + 1).min(row[j - 1] + 1);
        }
        if row[first - 1..=last]
            .iter()
            .all(|distance| *distance > limit)
        {
            return false;
        }
        std::mem::swap(&mut previous, &mut row);
    }
    previous[after.len()] <= limit
}
