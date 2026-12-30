use super::{Operation, PatchError, PatchHunk, PatchOperation, Proposal, StoredPatch};
use crate::{
    Block, Error, IdentityDiagnostic, Result, Revision, Scene, identity, markdown, scene_layout,
    storage,
};
use narrative_core::{ByteRange, ContentHash};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};
use uuid::Uuid;

pub(crate) struct Draft {
    pub text: String,
    pub scenes: Vec<Scene>,
    pub diagnostics: Vec<IdentityDiagnostic>,
    pub manual_scene_starts: Option<Vec<Uuid>>,
    pub hunks: Vec<PatchHunk>,
}

pub(super) type Blocks<'a> = HashMap<Uuid, (Uuid, &'a Block)>;

struct Edit<'a> {
    scene_id: Option<Uuid>,
    operation: PatchOperation,
    anchor: Option<&'a Block>,
    range: ByteRange,
    text: &'a str,
}

struct AppliedEdit<'a> {
    edit: Edit<'a>,
    result_range: ByteRange,
}

pub(super) fn render(
    path: &Path,
    document_id: Uuid,
    revision: &Revision,
    patch: &StoredPatch,
    source: &str,
    blocks: &Blocks<'_>,
    protected: &HashMap<Uuid, ContentHash>,
) -> Result<Draft> {
    let edits = plan(
        revision,
        patch.scene_id,
        &patch.proposal.operations,
        source.len(),
        blocks,
        protected,
    )?;
    render_edits(
        path,
        document_id,
        revision,
        source,
        edits,
        patch.scene_id.is_some(),
    )
}

pub(super) fn render_group(
    path: &Path,
    document_id: Uuid,
    revision: &Revision,
    patches: &[(Uuid, &Proposal)],
    source: &str,
    blocks: &Blocks<'_>,
    protected: &HashMap<Uuid, ContentHash>,
) -> Result<Draft> {
    let mut edits = Vec::new();
    let mut previous_scopes = HashMap::new();
    for (scene_id, proposal) in patches {
        if proposal.operations.is_empty()
            || proposal
                .operations
                .iter()
                .any(|op| !op.allowed_in_scene_repair())
        {
            return Err(PatchError::InvalidOperationScope.into());
        }
        let replaces_scene = matches!(
            proposal.operations.as_slice(),
            [Operation::ReplaceScene { .. }]
        );
        if let Some(previous_replaced_scene) = previous_scopes.insert(*scene_id, replaces_scene)
            && (replaces_scene || previous_replaced_scene)
        {
            return Err(PatchError::OverlappingSceneRepair(*scene_id).into());
        }
        if let [Operation::ReplaceScene { text, .. }] = proposal.operations.as_slice()
            && !markdown::has_scene_text(text)
        {
            return Err(PatchError::EmptySceneEdit.into());
        }
        edits.extend(plan(
            revision,
            Some(*scene_id),
            &proposal.operations,
            source.len(),
            blocks,
            protected,
        )?);
    }
    render_edits(path, document_id, revision, source, edits, true)
}

pub(crate) fn render_range(
    path: &Path,
    document_id: Uuid,
    revision: &Revision,
    source: &str,
    scene_id: Uuid,
    range: ByteRange,
    replacement: &str,
) -> Result<Draft> {
    render_edits(
        path,
        document_id,
        revision,
        source,
        vec![Edit {
            scene_id: Some(scene_id),
            operation: PatchOperation::ReplaceRange,
            anchor: None,
            range,
            text: replacement,
        }],
        true,
    )
}

fn render_edits(
    path: &Path,
    document_id: Uuid,
    revision: &Revision,
    source: &str,
    mut edits: Vec<Edit<'_>>,
    scoped: bool,
) -> Result<Draft> {
    edits.sort_unstable_by_key(|edit| (edit.range.start, edit.range.end));
    for pair in edits.windows(2) {
        let [left, right] = [&pair[0], &pair[1]];
        if right.range.start < left.range.end || left.range == right.range {
            let block = right.anchor.ok_or(PatchError::InvalidOperationScope)?;
            return Err(PatchError::Overlap(block.id).into());
        }
    }

    edits.retain(|edit| edit.range.slice(source) != Some(edit.text));
    if edits.is_empty() {
        return Err(PatchError::NoChanges.into());
    }
    let removed: usize = edits
        .iter()
        .map(|edit| edit.range.end - edit.range.start)
        .sum();
    let inserted: usize = edits.iter().map(|edit| edit.text.len()).sum();
    let length = source.len() - removed + inserted;
    if length as u64 > storage::MAX_SOURCE_BYTES {
        return Err(Error::TooLarge {
            path: path.to_owned(),
            max_bytes: storage::MAX_SOURCE_BYTES,
        });
    }

    let mut text = String::with_capacity(length);
    let mut hunks = Vec::with_capacity(edits.len());
    let mut applied = Vec::with_capacity(edits.len());
    let mut cursor = 0;
    for edit in edits {
        text.push_str(&source[cursor..edit.range.start]);
        let start = text.len();
        text.push_str(edit.text);
        let result_range = (start..text.len()).into();
        hunks.push(PatchHunk {
            operation: edit.operation,
            byte_range: edit.range,
            source_ref: edit
                .anchor
                .map(|block| revision.source_ref(document_id, block)),
            before: source[edit.range.start..edit.range.end].to_owned(),
            after: edit.text.to_owned(),
        });
        cursor = edit.range.end;
        applied.push(AppliedEdit { edit, result_range });
    }
    text.push_str(&source[cursor..]);
    if text == source {
        return Err(PatchError::NoChanges.into());
    }

    let manual = revision.manual_scene_starts.is_some();
    let (scenes, diagnostics, manual_scene_starts) = if scoped {
        let mut scenes = markdown::parse(&text, &revision.scene_separator);
        if manual {
            let cuts = revision
                .scenes
                .iter()
                .skip(1)
                .map(|scene| scoped_scene_range(revision, scene, &applied).start);
            scenes = scene_layout::partition(&text, scenes, cuts)?;
        }
        let diagnostics = verify_scoped(revision, &text, &applied, &mut scenes)?;
        if manual {
            let (scenes, starts) = scene_layout::refresh_starts(&text, scenes)?;
            (scenes, diagnostics, Some(starts))
        } else {
            (scenes, diagnostics, None)
        }
    } else {
        let (scenes, diagnostics) = scene_layout::reconcile(
            &text,
            &revision.scene_separator,
            Some((revision, source)),
            revision.manual_scene_starts.as_deref(),
        )?;
        if diagnostics
            .iter()
            .any(|entry| matches!(entry, IdentityDiagnostic::UnresolvedSceneStart { .. }))
        {
            return Err(PatchError::UnresolvedManualStart.into());
        }
        (scenes, diagnostics, revision.manual_scene_starts.clone())
    };
    Ok(Draft {
        text,
        scenes,
        diagnostics,
        manual_scene_starts,
        hunks,
    })
}

fn plan<'a>(
    revision: &'a Revision,
    scene_id: Option<Uuid>,
    operations: &'a [Operation],
    source_len: usize,
    blocks: &Blocks<'a>,
    protected: &HashMap<Uuid, ContentHash>,
) -> Result<Vec<Edit<'a>>> {
    let Some(scope_id) = scene_id else {
        let [Operation::ReplaceDocument { text }] = operations else {
            return Err(PatchError::InvalidOperationScope.into());
        };
        return Ok(vec![Edit {
            scene_id: None,
            operation: PatchOperation::ReplaceDocument,
            anchor: None,
            range: (0..source_len).into(),
            text,
        }]);
    };
    let scene = revision
        .scenes
        .iter()
        .find(|scene| scene.id == scope_id)
        .ok_or(PatchError::InvalidScope(scope_id))?;
    if let [
        Operation::ReplaceScene {
            scene_id,
            expected_before_hash,
            text,
        },
    ] = operations
    {
        if *scene_id != scope_id {
            return Err(PatchError::InvalidOperationScope.into());
        }
        if scene.sha256 != *expected_before_hash {
            return Err(PatchError::SceneBeforeHash(scope_id).into());
        }
        return Ok(vec![Edit {
            scene_id: Some(scope_id),
            operation: PatchOperation::ReplaceScene,
            anchor: None,
            range: scene.byte_range,
            text,
        }]);
    }

    operations
        .iter()
        .map(|op| plan_block(op, scope_id, blocks, protected))
        .collect()
}

fn plan_block<'a>(
    operation: &'a Operation,
    scope_id: Uuid,
    blocks: &Blocks<'a>,
    protected: &HashMap<Uuid, ContentHash>,
) -> Result<Edit<'a>> {
    use PatchOperation as Kind;
    let (kind, block_id, hash, text) = match operation {
        Operation::ReplaceBlock {
            block_id,
            expected_before_hash,
            text,
        } => (
            Kind::ReplaceBlock,
            block_id,
            expected_before_hash,
            text.as_str(),
        ),
        Operation::InsertBefore {
            block_id,
            expected_before_hash,
            text,
        } => (
            Kind::InsertBefore,
            block_id,
            expected_before_hash,
            text.as_str(),
        ),
        Operation::InsertAfter {
            block_id,
            expected_before_hash,
            text,
        } => (
            Kind::InsertAfter,
            block_id,
            expected_before_hash,
            text.as_str(),
        ),
        Operation::DeleteBlock {
            block_id,
            expected_before_hash,
        } => (Kind::DeleteBlock, block_id, expected_before_hash, ""),
        Operation::ReplaceScene { .. } | Operation::ReplaceDocument { .. } => {
            return Err(PatchError::InvalidOperationScope.into());
        }
    };
    let (scene_id, block) = blocks
        .get(block_id)
        .ok_or(PatchError::UnknownBlock(*block_id))?;
    if *scene_id != scope_id {
        return Err(PatchError::OutsideScope(*block_id).into());
    }
    if block.sha256 != *hash {
        return Err(PatchError::BeforeHash(*block_id).into());
    }
    let ByteRange { start, end } = block.byte_range;
    let range = match kind {
        Kind::InsertBefore => start..start,
        Kind::InsertAfter => end..end,
        _ if protected.contains_key(block_id) => return Err(PatchError::Locked(*block_id).into()),
        _ => start..end,
    };
    Ok(Edit {
        scene_id: Some(scope_id),
        operation: kind,
        anchor: Some(block),
        range: range.into(),
        text,
    })
}

fn verify_scoped(
    revision: &Revision,
    text: &str,
    edits: &[AppliedEdit<'_>],
    scenes: &mut [Scene],
) -> Result<Vec<IdentityDiagnostic>> {
    let mut result = scenes.iter_mut().peekable();
    let mut diagnostics = Vec::new();
    let mut visible_count = 0;
    let mut scopes = edits
        .chunk_by(|left, right| left.edit.scene_id == right.edit.scene_id)
        .peekable();
    for before in &revision.scenes {
        let local_edits = if scopes
            .peek()
            .is_some_and(|group| group[0].edit.scene_id == Some(before.id))
        {
            scopes.next().expect("peeked a group of scene edits")
        } else {
            &[]
        };
        let range = scoped_scene_range(revision, before, edits);
        let visible = range.slice(text).is_some_and(markdown::has_scene_text);
        if !visible {
            if local_edits.iter().any(|edit| {
                !matches!(
                    edit.edit.operation,
                    PatchOperation::DeleteBlock | PatchOperation::ReplaceScene
                )
            }) {
                return Err(PatchError::ChangesStructure.into());
            }
            // The parser emits one default empty scene if the entire chapter is empty.
            if let Some(scene) = result.peek_mut()
                && scene.byte_range == range
                && scene.blocks.is_empty()
            {
                scene.id = before.id;
            }
            continue;
        }
        visible_count += 1;
        let scene = result
            .next()
            .filter(|scene| scene.byte_range == range)
            .ok_or(PatchError::ChangesStructure)?;
        if let [edit] = local_edits
            && edit.edit.operation == PatchOperation::ReplaceScene
        {
            diagnostics.extend(identity::reconcile(
                std::slice::from_ref(before),
                std::slice::from_mut(scene),
            ));
        } else if let [edit] = local_edits
            && edit.edit.operation == PatchOperation::ReplaceRange
        {
            verify_range_blocks(before, scene, edits, edit.edit.range)?;
        } else {
            verify_blocks(before, scene, text, edits, local_edits)?;
        }
        scene.id = before.id;
    }

    let valid_tail = if visible_count == 0 {
        result.len() == 1
            && result.next().is_some_and(|scene| {
                scene.blocks.is_empty()
                    && scene
                        .byte_range
                        .slice(text)
                        .is_some_and(|source| !markdown::has_scene_text(source))
            })
    } else {
        result.next().is_none()
    };
    if !valid_tail || scopes.next().is_some() {
        return Err(PatchError::ChangesStructure.into());
    }
    Ok(diagnostics)
}

fn verify_range_blocks(
    before: &Scene,
    after: &mut Scene,
    edits: &[AppliedEdit<'_>],
    range: ByteRange,
) -> Result<()> {
    let structural = |block: &Block| {
        matches!(
            block.kind,
            crate::BlockKind::Heading
                | crate::BlockKind::ThematicBreak
                | crate::BlockKind::Code
                | crate::BlockKind::Html
        )
    };
    let mut verified = HashSet::new();
    for previous in &before.blocks {
        let previous_range = previous.byte_range;
        let overlaps = range.start < range.end
            && previous_range.start < range.end
            && range.start < previous_range.end;
        if overlaps {
            if structural(previous) {
                return Err(PatchError::ChangesStructure.into());
            }
            if previous_range.start <= range.start && range.end <= previous_range.end {
                retain_range_block(after, previous, project_range(previous_range, edits, true));
            }
            continue;
        }
        let projected = project_range(previous_range, edits, false);
        let matching = after
            .blocks
            .binary_search_by_key(&projected.start, |block| block.byte_range.start)
            .ok()
            .map(|index| &mut after.blocks[index])
            .filter(|block| {
                block.byte_range == projected
                    && block.kind == previous.kind
                    && block.sha256 == previous.sha256
            });
        if let Some(block) = matching {
            block.id = previous.id;
            verified.insert(block.id);
        } else {
            let caret_touches_block = range.start == range.end
                && previous_range.start <= range.start
                && range.start <= previous_range.end;
            if !caret_touches_block || structural(previous) {
                return Err(PatchError::ChangesStructure.into());
            }
            retain_range_block(after, previous, project_range(previous_range, edits, true));
        }
    }
    if after
        .blocks
        .iter()
        .any(|block| structural(block) && !verified.contains(&block.id))
    {
        return Err(PatchError::ChangesStructure.into());
    }
    Ok(())
}

fn retain_range_block(scene: &mut Scene, previous: &Block, projected: ByteRange) {
    if let Ok(index) = scene
        .blocks
        .binary_search_by_key(&projected.start, |block| block.byte_range.start)
    {
        let block = &mut scene.blocks[index];
        if block.byte_range == projected && block.kind == previous.kind {
            block.id = previous.id;
        }
    }
}

fn scoped_scene_range(revision: &Revision, scene: &Scene, edits: &[AppliedEdit<'_>]) -> ByteRange {
    let range = scene.byte_range;
    if revision.manual_scene_starts.is_none() {
        return project_range(range, edits, true);
    }
    // At a shared manual cut, new bytes belong only to the authorized scene.
    let owns_insertion = |position| {
        edits
            .binary_search_by_key(&(position, position), |entry| {
                (entry.edit.range.start, entry.edit.range.end)
            })
            .is_ok_and(|index| edits[index].edit.scene_id == Some(scene.id))
    };
    ByteRange {
        start: project_position(range.start, edits, !owns_insertion(range.start)),
        end: project_position(range.end, edits, owns_insertion(range.end)),
    }
}

struct ExpectedBlock<'a> {
    range: ByteRange,
    previous: Option<&'a Block>,
    insertion: bool,
}

fn verify_blocks(
    before: &Scene,
    after: &mut Scene,
    text: &str,
    all_edits: &[AppliedEdit<'_>],
    local_edits: &[AppliedEdit<'_>],
) -> Result<()> {
    use PatchOperation as Kind;
    let affected: HashSet<_> = local_edits
        .iter()
        .filter(|edit| matches!(edit.edit.operation, Kind::ReplaceBlock | Kind::DeleteBlock))
        .filter_map(|edit| edit.edit.anchor.map(|block| block.id))
        .collect();
    let mut expected: Vec<_> = before
        .blocks
        .iter()
        .filter(|block| !affected.contains(&block.id))
        .map(|block| ExpectedBlock {
            range: project_range(block.byte_range, all_edits, false),
            previous: Some(block),
            insertion: false,
        })
        .collect();
    expected.extend(
        local_edits
            .iter()
            .filter(|edit| edit.edit.operation != Kind::DeleteBlock)
            .map(|edit| ExpectedBlock {
                range: edit.result_range,
                previous: None,
                insertion: matches!(edit.edit.operation, Kind::InsertAfter | Kind::InsertBefore),
            }),
    );
    expected.sort_unstable_by_key(|block| block.range.start);
    if after.blocks.len() != expected.len() {
        return Err(PatchError::ChangesStructure.into());
    }
    for (block, expected) in after.blocks.iter_mut().zip(expected) {
        let extends_anchor = expected.previous.is_some_and(|previous| {
            accepts_added_line_ending(
                text,
                expected.range,
                block.byte_range,
                previous.id,
                local_edits,
            )
        });
        let valid_range = if expected.insertion {
            isolated_block(text, expected.range, block.byte_range)
        } else {
            block.byte_range == expected.range || extends_anchor
        };
        if !valid_range {
            return Err(PatchError::ChangesStructure.into());
        }
        if let Some(previous) = expected.previous {
            if block.kind != previous.kind || (!extends_anchor && block.sha256 != previous.sha256) {
                return Err(PatchError::ChangesStructure.into());
            }
            if !extends_anchor {
                block.id = previous.id;
            }
        }
    }
    Ok(())
}

fn accepts_added_line_ending(
    text: &str,
    expected: ByteRange,
    actual: ByteRange,
    block_id: Uuid,
    edits: &[AppliedEdit<'_>],
) -> bool {
    // Appending a block to a final paragraph can give the previous paragraph
    // its first terminating newline. Those bytes must come from this insertion.
    actual.start == expected.start
        && matches!(
            text.get(expected.end..actual.end),
            Some("\n" | "\r\n" | "\r")
        )
        && edits.iter().any(|entry| {
            entry.edit.operation == PatchOperation::InsertAfter
                && entry.edit.anchor.is_some_and(|block| block.id == block_id)
                && entry.result_range.start == expected.end
                && entry.result_range.end >= actual.end
        })
}

fn isolated_block(text: &str, inserted: ByteRange, parsed: ByteRange) -> bool {
    let whitespace = |source: &str| {
        source
            .bytes()
            .all(|byte| matches!(byte, b' ' | b'\t' | b'\r' | b'\n'))
    };
    inserted.start <= parsed.start
        && parsed.end <= inserted.end
        && whitespace(&text[inserted.start..parsed.start])
        && whitespace(&text[parsed.end..inserted.end])
}

fn project_range(
    range: ByteRange,
    edits: &[AppliedEdit<'_>],
    include_edge_insertions: bool,
) -> ByteRange {
    // Scene spans include insertions on either edge. Unchanged block spans
    // exclude them, so an insertion cannot become part of the anchor.
    ByteRange {
        start: project_position(range.start, edits, !include_edge_insertions),
        end: project_position(range.end, edits, include_edge_insertions),
    }
}

fn project_position(position: usize, edits: &[AppliedEdit<'_>], after_insertion: bool) -> usize {
    let count = edits.partition_point(|entry| {
        let old = entry.edit.range;
        old.end < position || (old.end == position && (old.start != old.end || after_insertion))
    });
    edits[..count].last().map_or(position, |entry| {
        entry.result_range.end + (position - entry.edit.range.end)
    })
}
