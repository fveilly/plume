//! Private, revision-bound staging and joint validation of selected manuscript repairs.

mod authority;
mod transaction;

pub(crate) use authority::AuthorityPins;

pub use crate::{
    canon::CanonRepairBinding,
    catalog::{EntityRepairBinding, ReviewedEntityCandidate},
    chronology::{Certainty, Conflict},
    decision::DecisionRepairBinding,
};
pub use transaction::{Transaction, TransactionChapter, TransactionKind, TransactionView};

use super::{Assessment, Mutation, Node, ROOT, Report, Review, ReviewStatus};
use crate::{
    Error, PatchEdit, PatchHunk, PatchProposal, Project, ReferenceState, Result, RevisionBinding,
    canon::{Relation, ScenePositions, Visibility},
    check_version,
    evidence::Evidence,
    json_bytes,
    knowledge::{Provenance, SupportState},
    manuscript::latest,
    storage, utf8,
};
use narrative_core::{ContentHash, SCHEMA_VERSION};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};
use uuid::Uuid;

const MAX_GROUPS: usize = 32;
const MAX_OPERATIONS: usize = 256;
const DIRECTORY: &str = ".narrative/change-impact/repairs";

pub(crate) fn no_rebounds(count: &usize) -> bool {
    *count == 0
}

#[derive(Debug, thiserror::Error)]
pub enum RepairError {
    #[error("the impact preview is stale; run a fresh preview before staging repairs")]
    StaleImpact,
    #[error("a repair request needs 1 to 32 unique groups and at most 256 scene patch operations")]
    InvalidSize,
    #[error("repair group {0} needs a title, a rationale and at least one patch")]
    EmptyGroup(Uuid),
    #[error("repair group {group} has an unknown, repeated, or self prerequisite {requires}")]
    InvalidPrerequisite { group: Uuid, requires: Uuid },
    #[error("repair group {0} needs scene-scoped block edits or a scene replacement")]
    Unsupported(Uuid),
    #[error("the staged repair artifact does not match the project or supplied checksum")]
    CorruptStage,
    #[error("a grouped repair transaction is pending; run plume recover before continuing")]
    PendingTransaction,
    #[error(
        "grouped repair transaction {0} conflicts with the working files or manifest; preserve the journal and resolve the conflicting bytes"
    )]
    RecoveryConflict(Uuid),
    #[error(
        "repair commit requires a current, validated stage, the author's name and explicit acceptance of open issues"
    )]
    CommitRefused,
    #[error("the exact commit receipt is required to revert staged repairs")]
    ReceiptMismatch,
    #[error("chapter {0} changed since the grouped repair commit")]
    RevertConflict(Uuid),
    #[error(
        "this stage contains an unsupported activation type or a dependency that requires separate review"
    )]
    DecisionActivationScope,
    #[error(
        "evidence for block {0} cannot be rebound exactly; review new evidence before activation"
    )]
    EvidenceRebind(Uuid),
    #[error(
        "disclosure scene {0} cannot be rebound exactly; review its current scene before activation"
    )]
    SceneRebind(Uuid),
    #[error("the reviewed dependency on {0:?} does not match the batch's exact base revision")]
    DependencyRebind(Node),
    #[error(
        "selected authority revisions form a dependency cycle; revise the candidate links before activation"
    )]
    DependencyCycle,
    #[error("the stage has already been committed with a different activation scope")]
    ActivationMismatch,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub schema_version: u32,
    pub change_sha256: ContentHash,
    pub groups: Vec<Group>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Group {
    pub id: Uuid,
    pub title: String,
    pub rationale: String,
    pub disposition: Disposition,
    #[serde(default)]
    pub requires: Vec<Uuid>,
    pub patches: Vec<ScenePatch>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Disposition {
    Selected,
    Rejected,
    Deferred,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ScenePatch {
    pub document_id: Uuid,
    pub scene_id: Uuid,
    pub proposal: PatchProposal,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Stage {
    pub schema_version: u32,
    pub project_id: Uuid,
    pub stage_id: Uuid,
    pub request: Request,
    pub batches: Vec<Vec<Uuid>>,
    pub chapters: Vec<ChapterDraft>,
    pub issues: Vec<Issue>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct ChapterDraft {
    pub file_name: String,
    pub base: RevisionBinding,
    pub result_sha256: ContentHash,
    pub hunks: Vec<PatchHunk>,
}

#[derive(Default)]
struct CombinedRepairs {
    chapters: Vec<ChapterDraft>,
    changed_blocks: BTreeSet<(Uuid, Uuid)>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Issue {
    NoSelectedRepairs,
    PrerequisiteNotSelected {
        group: Uuid,
        requires: Uuid,
        disposition: Disposition,
    },
    GroupHasNoEffect {
        group: Uuid,
    },
    InvalidChapterPatch {
        document_id: Uuid,
        reason: String,
    },
    Continuity {
        declaring: Node,
        target: Node,
        relation: Relation,
        assessment: Assessment,
    },
    CandidateEvidenceNeedsRebinding {
        candidate: Node,
        document_id: Uuid,
    },
    CandidateEvidenceUnresolved {
        candidate: Node,
        document_id: Uuid,
    },
    PartialCoverage {
        untouched_mentions: usize,
        mentions_in_edited_blocks: usize,
        ambiguous_mentions: usize,
    },
    /// Dates and delays that cannot all hold once the change is made.
    Chronology {
        conflict: Conflict,
    },
    /// The recorded passages of the facts in the set, by support or usage ID.
    FactLinks {
        edited: Vec<Uuid>,
        untouched: Vec<Uuid>,
        /// Untouched links the author has not reviewed.
        uncertain: Vec<Uuid>,
    },
}

impl Issue {
    fn blocking(&self) -> bool {
        matches!(
            self,
            Self::NoSelectedRepairs
                | Self::PrerequisiteNotSelected { .. }
                | Self::GroupHasNoEffect { .. }
                | Self::InvalidChapterPatch { .. }
                | Self::Continuity {
                    assessment: Assessment::ConfirmedConflict,
                    ..
                }
                | Self::Chronology {
                    conflict: Conflict {
                        certainty: Certainty::Confirmed,
                        ..
                    },
                }
                | Self::CandidateEvidenceUnresolved { .. }
        )
    }
}

#[derive(Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StageStatus {
    ValidatedWithOpenIssues,
    Blocked,
    Stale,
    Cancelled,
    CommittedWithOpenIssues,
    Reverted,
}

#[derive(Debug, Serialize)]
pub struct ReviewStage {
    pub stage_sha256: ContentHash,
    pub status: StageStatus,
    pub stage: Stage,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit: Option<TransactionView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revert: Option<TransactionView>,
}

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct Cancellation {
    schema_version: u32,
    project_id: Uuid,
    stage_sha256: ContentHash,
}

impl Project {
    pub fn stage_repair_file(&self, path: &Path) -> Result<ReviewStage> {
        let bytes = storage::read(path, storage::MAX_SOURCE_BYTES)?;
        self.stage_repairs(serde_json::from_str(
            utf8(path, &bytes)?.trim_start_matches('\u{feff}'),
        )?)
    }

    pub fn stage_repairs(&self, request: Request) -> Result<ReviewStage> {
        let graph = prerequisites(&request)?;
        let _lock = self.lock()?;
        let project = self.reopen()?;
        let Review { status, report } =
            project.review_change_impact_locked(&request.change_sha256)?;
        if status != ReviewStatus::NeedsReview {
            return Err(RepairError::StaleImpact.into());
        }
        let mut issues = prerequisite_issues(&request.groups, &graph);
        let selected: Vec<_> = request
            .groups
            .iter()
            .filter(|group| group.disposition == Disposition::Selected)
            .collect();
        if selected.is_empty() {
            issues.push(Issue::NoSelectedRepairs);
        }
        let CombinedRepairs {
            chapters,
            changed_blocks,
        } = project.combine_repair_chapters(&report, &selected, &mut issues)?;
        if !issues
            .iter()
            .any(|issue| matches!(issue, Issue::InvalidChapterPatch { .. }))
        {
            for group in selected {
                if !group
                    .patches
                    .iter()
                    .flat_map(|patch| &patch.proposal.operations)
                    .any(has_repair_effect)
                {
                    issues.push(Issue::GroupHasNoEffect { group: group.id });
                }
            }
        }
        let edited = report
            .mentions
            .iter()
            .filter(|mention| {
                changed_blocks.contains(&(mention.source.document_id, mention.source.block_id))
            })
            .count();
        issues.push(Issue::PartialCoverage {
            untouched_mentions: report.mentions.len() - edited,
            mentions_in_edited_blocks: edited,
            ambiguous_mentions: report.coverage.manuscript.ambiguous_mentions,
        });
        if let Some(facts) = report.facts.as_ref().filter(|facts| !facts.uses.is_empty()) {
            let (mut edited, mut untouched, mut uncertain) = (Vec::new(), Vec::new(), Vec::new());
            for item in &facts.uses {
                let touched = item.current.as_ref().is_some_and(|source| {
                    changed_blocks.contains(&(source.document_id, source.block_id))
                });
                if touched {
                    edited.push(item.id);
                } else if item.uncertain() {
                    uncertain.push(item.id);
                } else {
                    untouched.push(item.id);
                }
            }
            issues.push(Issue::FactLinks {
                edited,
                untouched,
                uncertain,
            });
        }
        if let Some(continuity) = &report.continuity {
            issues.extend(
                continuity
                    .links
                    .iter()
                    .filter(|link| link.after != Assessment::Consistent)
                    .map(|link| Issue::Continuity {
                        declaring: link.declaring.node,
                        target: link.target.node,
                        relation: link.relation,
                        assessment: link.after,
                    }),
            );
            issues.extend(
                continuity
                    .chronology
                    .iter()
                    .flat_map(|shift| &shift.introduced)
                    .map(|conflict| Issue::Chronology {
                        conflict: conflict.clone(),
                    }),
            );
        }
        project.check_repair_evidence(&report, &chapters, &mut issues)?;
        if project
            .review_change_impact_locked(&request.change_sha256)?
            .status
            != ReviewStatus::NeedsReview
        {
            return Err(RepairError::StaleImpact.into());
        }
        let batches = ordered_components(&request.groups, &graph);
        let stage = Stage {
            schema_version: SCHEMA_VERSION,
            project_id: report.project_id,
            stage_id: Uuid::new_v4(),
            request,
            batches,
            chapters,
            issues,
        };
        let bytes = json_bytes(&stage)?;
        let hash = ContentHash::of(&bytes);
        storage::mkdir(&project.path(ROOT)?)?;
        let directory = project.path(DIRECTORY)?;
        storage::mkdir(&directory)?;
        storage::sync_parent(&directory)?;
        project.store_impact_artifact(&project.repair_path(&hash, ".json")?, &bytes)?;
        Ok(ReviewStage {
            stage_sha256: hash,
            status: validated_status(&stage),
            stage,
            commit: None,
            revert: None,
        })
    }

    pub fn review_repairs(&self, hash: &ContentHash) -> Result<ReviewStage> {
        let _lock = self.lock()?;
        let project = self.reopen()?;
        let stage = project.read_repair_stage(hash)?;
        let (commit, revert) = project.repair_receipts(hash)?;
        let status = if revert.is_some() {
            StageStatus::Reverted
        } else if commit.is_some() {
            StageStatus::CommittedWithOpenIssues
        } else if project.cancelled_repairs(hash)? {
            StageStatus::Cancelled
        } else if project
            .review_change_impact_locked(&stage.request.change_sha256)?
            .status
            == ReviewStatus::Stale
        {
            StageStatus::Stale
        } else {
            validated_status(&stage)
        };
        Ok(ReviewStage {
            stage_sha256: hash.clone(),
            status,
            stage,
            commit,
            revert,
        })
    }

    pub fn cancel_repairs(&self, hash: &ContentHash) -> Result<ReviewStage> {
        let _lock = self.lock()?;
        let project = self.reopen()?;
        let stage = project.read_repair_stage(hash)?;
        if project.repair_receipts(hash)?.0.is_some() {
            return Err(RepairError::CommitRefused.into());
        }
        if !project.cancelled_repairs(hash)? {
            let path = project.repair_path(hash, ".cancelled.json")?;
            let bytes = json_bytes(&project.cancellation(hash))?;
            project.store_impact_artifact(&path, &bytes)?;
        }
        Ok(ReviewStage {
            stage_sha256: hash.clone(),
            status: StageStatus::Cancelled,
            stage,
            commit: None,
            revert: None,
        })
    }

    fn repair_path(&self, hash: &ContentHash, suffix: &str) -> Result<PathBuf> {
        self.checked_file_path(&format!("{DIRECTORY}/{hash}{suffix}"))
    }

    fn read_repair_stage(&self, hash: &ContentHash) -> Result<Stage> {
        let bytes = storage::read(
            &self.repair_path(hash, ".json")?,
            storage::MAX_METADATA_BYTES,
        )?;
        if ContentHash::of(&bytes) != *hash {
            return Err(RepairError::CorruptStage.into());
        }
        let stage: Stage = serde_json::from_slice(&bytes)?;
        check_version("staged repairs", stage.schema_version)?;
        if stage.project_id != self.config().project_id {
            return Err(RepairError::CorruptStage.into());
        }
        Ok(stage)
    }

    fn cancellation(&self, hash: &ContentHash) -> Cancellation {
        Cancellation {
            schema_version: SCHEMA_VERSION,
            project_id: self.config().project_id,
            stage_sha256: hash.clone(),
        }
    }

    fn cancelled_repairs(&self, hash: &ContentHash) -> Result<bool> {
        let path = self.repair_path(hash, ".cancelled.json")?;
        if storage::metadata(&path)?.is_none() {
            return Ok(false);
        }
        let record: Cancellation =
            serde_json::from_slice(&storage::read(&path, storage::MAX_METADATA_BYTES)?)?;
        if record != self.cancellation(hash) {
            return Err(RepairError::CorruptStage.into());
        }
        Ok(true)
    }

    fn combine_repair_chapters(
        &self,
        report: &Report,
        selected: &[&Group],
        issues: &mut Vec<Issue>,
    ) -> Result<CombinedRepairs> {
        let manifest = self.manifest()?;
        let mut patches = selected_patches(selected.iter().copied());
        let mut combined = CombinedRepairs::default();
        for chapter in &manifest.chapters {
            let Some(patches) = patches.remove(&chapter.document_id) else {
                continue;
            };
            let revision = latest(chapter)?;
            let base = RevisionBinding::new(chapter.document_id, revision);
            if !report
                .base
                .chapters
                .iter()
                .any(|entry| entry.indexed == base)
            {
                return Err(RepairError::StaleImpact.into());
            }
            match self.render_repair_draft(chapter, revision, &patches) {
                Ok(draft) => {
                    let retained: BTreeMap<_, _> = draft
                        .scenes
                        .iter()
                        .flat_map(|scene| &scene.blocks)
                        .map(|block| (block.id, &block.sha256))
                        .collect();
                    combined.changed_blocks.extend(
                        revision
                            .scenes
                            .iter()
                            .flat_map(|scene| &scene.blocks)
                            .filter(|block| retained.get(&block.id).copied() != Some(&block.sha256))
                            .map(|block| (chapter.document_id, block.id)),
                    );
                    combined.chapters.push(ChapterDraft {
                        file_name: chapter.file_name.clone(),
                        base,
                        result_sha256: ContentHash::of(draft.text.as_bytes()),
                        hunks: draft.hunks,
                    });
                }
                Err(
                    error @ (Error::Patch(_)
                    | Error::UnindexedChapter(_)
                    | Error::UnresolvedSceneLayout(_)
                    | Error::UnsupportedVersion { .. }
                    | Error::TooLarge { .. }),
                ) => issues.push(Issue::InvalidChapterPatch {
                    document_id: chapter.document_id,
                    reason: error.to_string(),
                }),
                Err(error) => return Err(error),
            }
        }
        issues.extend(
            patches
                .keys()
                .map(|&document_id| Issue::InvalidChapterPatch {
                    document_id,
                    reason: "Document is outside the frozen project.".into(),
                }),
        );
        Ok(combined)
    }

    fn check_repair_evidence(
        &self,
        report: &Report,
        chapters: &[ChapterDraft],
        issues: &mut Vec<Issue>,
    ) -> Result<()> {
        let edited: BTreeSet<_> = chapters
            .iter()
            .map(|chapter| chapter.base.document_id)
            .collect();
        let mut evidence = Evidence::new(self)?;
        let mut positions = ScenePositions::new(self)?;
        for overlay in &report.overlay {
            let candidate = overlay.active.node;
            let mut scenes = BTreeSet::new();
            let mut unresolved = BTreeSet::new();
            let (evidence_refs, visibility) = match &overlay.candidate {
                Mutation::Entity {
                    candidate_id,
                    revision,
                } => {
                    let candidate = self.catalog_candidate(*candidate_id, Some(revision.id))?;
                    (candidate.metadata.evidence, None)
                }
                Mutation::Decision {
                    decision_id,
                    revision,
                } => {
                    let candidate = self.decision(*decision_id, Some(revision.id))?;
                    (candidate.definition.evidence, None)
                }
                Mutation::Canon {
                    record_id,
                    revision,
                } => {
                    let definition = self.canon_record(*record_id, Some(revision.id))?.definition;
                    let evidence = definition
                        .evidence
                        .into_iter()
                        .chain(
                            definition
                                .dependencies
                                .into_iter()
                                .map(|edge| edge.evidence),
                        )
                        .collect();
                    (evidence, Some(definition.visibility))
                }
                Mutation::Fact { revision, .. } => {
                    let approved = self.approved_facts()?;
                    let record = approved
                        .revision(revision.id)
                        .ok_or(RepairError::StaleImpact)?;
                    let evidence = record
                        .supports
                        .iter()
                        .filter(|support| support.state == SupportState::Active)
                        .filter_map(|support| match &support.provenance {
                            Provenance::Text { anchor } => Some(anchor.source.clone()),
                            Provenance::Manual { .. } => None,
                        })
                        .collect();
                    (evidence, Some(record.visibility.clone()))
                }
            };
            if let Some(Visibility::Disclosed {
                reader_from,
                narrator_from,
                characters,
            }) = visibility
            {
                for anchor in reader_from
                    .into_iter()
                    .chain(narrator_from)
                    .chain(characters.into_iter().map(|character| character.from))
                {
                    scenes.insert(anchor.source.document_id);
                    if positions.scene(&anchor)?.is_none() {
                        unresolved.insert(anchor.source.document_id);
                    }
                }
            }
            for reference in evidence_refs {
                scenes.insert(reference.document_id);
                if evidence.state(&reference)? != ReferenceState::Current {
                    unresolved.insert(reference.document_id);
                }
            }
            issues.extend(unresolved.iter().map(|&document_id| {
                Issue::CandidateEvidenceUnresolved {
                    candidate,
                    document_id,
                }
            }));
            issues.extend(
                scenes
                    .intersection(&edited)
                    .filter(|id| !unresolved.contains(id))
                    .map(|&document_id| Issue::CandidateEvidenceNeedsRebinding {
                        candidate,
                        document_id,
                    }),
            );
        }
        Ok(())
    }
}

fn validated_status(stage: &Stage) -> StageStatus {
    if stage.issues.iter().any(Issue::blocking) {
        StageStatus::Blocked
    } else {
        StageStatus::ValidatedWithOpenIssues
    }
}

fn selected_patches<'a>(
    groups: impl Iterator<Item = &'a Group>,
) -> BTreeMap<Uuid, Vec<(Uuid, &'a PatchProposal)>> {
    let mut patches = BTreeMap::<_, Vec<_>>::new();
    for patch in groups
        .filter(|group| group.disposition == Disposition::Selected)
        .flat_map(|group| &group.patches)
    {
        patches
            .entry(patch.document_id)
            .or_default()
            .push((patch.scene_id, &patch.proposal));
    }
    patches
}

fn has_repair_effect(operation: &PatchEdit) -> bool {
    match operation {
        PatchEdit::ReplaceBlock {
            expected_before_hash,
            text,
            ..
        }
        | PatchEdit::ReplaceScene {
            expected_before_hash,
            text,
            ..
        } => ContentHash::of(text.as_bytes()) != *expected_before_hash,
        PatchEdit::InsertBefore { text, .. } | PatchEdit::InsertAfter { text, .. } => {
            !text.is_empty()
        }
        PatchEdit::DeleteBlock { .. } => true,
        PatchEdit::ReplaceDocument { .. } => false,
    }
}

fn prerequisites(request: &Request) -> Result<Vec<BTreeSet<usize>>> {
    check_version("repair plan", request.schema_version)?;
    let groups = &request.groups;
    let ids: BTreeMap<_, _> = groups
        .iter()
        .enumerate()
        .map(|(index, group)| (group.id, index))
        .collect();
    if !(1..=MAX_GROUPS).contains(&groups.len())
        || groups.len() != ids.len()
        || groups
            .iter()
            .flat_map(|group| &group.patches)
            .map(|patch| patch.proposal.operations.len())
            .sum::<usize>()
            > MAX_OPERATIONS
    {
        return Err(RepairError::InvalidSize.into());
    }
    let mut reach = vec![BTreeSet::new(); groups.len()];
    for (index, group) in groups.iter().enumerate() {
        if group.title.trim().is_empty()
            || group.rationale.trim().is_empty()
            || group.patches.is_empty()
        {
            return Err(RepairError::EmptyGroup(group.id).into());
        }
        for patch in &group.patches {
            if patch.proposal.operations.is_empty()
                || patch
                    .proposal
                    .operations
                    .iter()
                    .any(|op| !op.allowed_in_scene_repair())
            {
                return Err(RepairError::Unsupported(group.id).into());
            }
        }
        for &requires in &group.requires {
            let known = ids.get(&requires).filter(|&&other| other != index);
            if !known.is_some_and(|&other| reach[index].insert(other)) {
                return Err(RepairError::InvalidPrerequisite {
                    group: group.id,
                    requires,
                }
                .into());
            }
        }
    }
    for through in 0..reach.len() {
        let extra = reach[through].clone();
        for reachable in &mut reach {
            if reachable.contains(&through) {
                reachable.extend(&extra);
            }
        }
    }
    Ok(reach)
}

fn prerequisite_issues(groups: &[Group], graph: &[BTreeSet<usize>]) -> Vec<Issue> {
    groups
        .iter()
        .zip(graph)
        .filter(|(group, _)| group.disposition == Disposition::Selected)
        .flat_map(|(group, reachable)| {
            reachable
                .iter()
                .map(|&index| &groups[index])
                .filter(|item| item.disposition != Disposition::Selected)
                .map(|required| Issue::PrerequisiteNotSelected {
                    group: group.id,
                    requires: required.id,
                    disposition: required.disposition,
                })
        })
        .collect()
}

fn ordered_components(groups: &[Group], graph: &[BTreeSet<usize>]) -> Vec<Vec<Uuid>> {
    let mut remaining: BTreeSet<_> = (0..groups.len()).collect();
    let mut batches = Vec::new();
    while let Some(&next) = remaining.iter().find(|&&candidate| {
        graph[candidate]
            .intersection(&remaining)
            .all(|&dependency| graph[dependency].contains(&candidate))
    }) {
        let component: Vec<_> = remaining
            .iter()
            .copied()
            .filter(|&item| {
                item == next || (graph[next].contains(&item) && graph[item].contains(&next))
            })
            .collect();
        for item in &component {
            remaining.remove(item);
        }
        batches.push(
            component
                .into_iter()
                .map(|index| groups[index].id)
                .collect(),
        );
    }
    debug_assert!(
        remaining.is_empty(),
        "the condensed repair graph is acyclic"
    );
    batches
}
