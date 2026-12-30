use crate::{MAX_RESULT_BYTES, Record, Status};
use narrative_context::{TaskPacket, TaskProfile};
use narrative_core::{ContentHash, SCHEMA_VERSION};
use narrative_project::{Error, PatchEdit, PatchError, PatchProposal, Project, Result};
use narrative_providers::EvidenceRole;
use serde::Deserialize;
use std::collections::HashSet;

pub(super) enum Verdict {
    Finalized,
    Unchanged,
    Invalid,
    Stale,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Proofread {
    replacements: Vec<Replacement>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Replacement {
    selection_index: usize,
    text: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rewrite {
    text: String,
}

pub(super) fn propose(
    project: &Project,
    packet: &TaskPacket,
    record: &Record,
    expected: &ContentHash,
    text: &str,
) -> Result<Verdict> {
    if text.len() > MAX_RESULT_BYTES {
        return Ok(Verdict::Invalid);
    }
    let operations = match packet.task {
        TaskProfile::Proofread => proofread_edits(packet, text),
        TaskProfile::RewriteScene => rewrite_edit(packet, text),
        TaskProfile::LiteraryReview => None,
    };
    let Some(operations) = operations else {
        return Ok(Verdict::Invalid);
    };
    if operations.is_empty() {
        return Ok(Verdict::Unchanged);
    }

    let selection = &packet.selection;
    let proposal = PatchProposal {
        schema_version: SCHEMA_VERSION,
        base_revision_id: selection.revision_id,
        base_revision: selection.revision_sha256.clone(),
        operations,
    };
    let result = project.workflow_storage().complete_scene_patch(
        record.id,
        expected,
        selection.document_id,
        selection.scene_id,
        proposal,
        |review_hash| {
            let mut completed = record.clone();
            completed.status = Status::NeedsReview;
            completed.result_sha256 = Some(review_hash);
            serde_json::to_vec(&completed)
        },
    );
    match result {
        Ok(_) => Ok(Verdict::Finalized),
        Err(Error::Patch(PatchError::NoChanges)) => Ok(Verdict::Unchanged),
        Err(
            Error::Patch(
                PatchError::Stale(_) | PatchError::UnknownDocument(_) | PatchError::LockDrift(_),
            )
            | Error::UnindexedChapter(_)
            | Error::UnresolvedSceneLayout(_),
        ) => Ok(Verdict::Stale),
        Err(
            Error::Patch(
                PatchError::OutsideScope(_)
                | PatchError::UnknownBlock(_)
                | PatchError::InvalidOperationScope
                | PatchError::InvalidScope(_)
                | PatchError::BeforeHash(_)
                | PatchError::SceneBeforeHash(_)
                | PatchError::Overlap(_)
                | PatchError::Locked(_)
                | PatchError::ChangesStructure
                | PatchError::UnresolvedManualStart,
            )
            | Error::TooLarge { .. },
        ) => Ok(Verdict::Invalid),
        Err(error) => Err(error),
    }
}

fn selection_text(packet: &TaskPacket) -> impl Iterator<Item = &str> {
    packet
        .request
        .evidence
        .iter()
        .filter(|item| matches!(item.role, EvidenceRole::Selection))
        .map(|item| item.text.as_str())
}

fn proofread_edits(packet: &TaskPacket, response: &str) -> Option<Vec<PatchEdit>> {
    let Proofread { replacements } = serde_json::from_str(response).ok()?;
    let texts: Vec<_> = selection_text(packet).collect();
    let mut seen = HashSet::new();
    let mut edits = Vec::new();
    for Replacement {
        selection_index,
        text,
    } in replacements
    {
        let index = selection_index.checked_sub(1)?;
        let original = *texts.get(index)?;
        let block_id = *packet.selection.block_ids.get(index)?;
        if !seen.insert(index) || text.trim().is_empty() {
            return None;
        }
        if original != text {
            edits.push(PatchEdit::ReplaceBlock {
                block_id,
                expected_before_hash: ContentHash::of(original.as_bytes()),
                text,
            });
        }
    }
    Some(edits)
}

fn rewrite_edit(packet: &TaskPacket, response: &str) -> Option<Vec<PatchEdit>> {
    let Rewrite { text } = serde_json::from_str(response).ok()?;
    if text.trim().is_empty() {
        return None;
    }
    let original = selection_text(packet).next()?;
    if original == text {
        return Some(Vec::new());
    }
    Some(vec![PatchEdit::ReplaceScene {
        scene_id: packet.selection.scene_id,
        expected_before_hash: ContentHash::of(original.as_bytes()),
        text,
    }])
}
