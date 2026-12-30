use narrative_core::{ContentHash, SCHEMA_VERSION, SourceRef};
use narrative_project::{
    BlockKind, Project, Revision, RevisionBinding, TranslationArtifact, TranslationReference,
    TranslationTrack,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
};
use uuid::Uuid;

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AlignmentPlan {
    pub schema_version: u32,
    pub source: RevisionBinding,
    pub target: RevisionBinding,
    pub groups: Vec<AlignmentGroup>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AlignmentGroup {
    pub group_id: Uuid,
    pub source_blocks: Vec<Uuid>,
    pub target_blocks: Vec<Uuid>,
    #[serde(default)]
    pub reordered: bool,
    #[serde(default)]
    pub rationale: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mapping {
    OneToOne,
    OneToMany,
    ManyToOne,
    ManyToMany,
    NonTranslatable,
    TargetAddition,
}

#[derive(Debug, Serialize)]
pub struct AlignmentReview {
    pub review_sha256: ContentHash,
    pub source_current: bool,
    pub target_current: bool,
    pub groups: Vec<GroupMapping>,
    pub issues: Vec<AlignmentIssue>,
    pub additions_requiring_approval: Vec<Uuid>,
}

#[derive(Debug, Serialize)]
pub struct GroupMapping {
    pub group_id: Uuid,
    pub mapping: Option<Mapping>,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Source,
    Target,
}

#[derive(Debug, Serialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum AlignmentIssue {
    InvalidGroupId {
        group_id: Uuid,
    },
    EmptyGroup {
        group_id: Uuid,
    },
    NoBilingualGroups,
    MissingRationale {
        group_id: Uuid,
    },
    UnknownBlock {
        side: Side,
        group_id: Uuid,
        block_id: Uuid,
    },
    DuplicateBlock {
        side: Side,
        group_id: Uuid,
        block_id: Uuid,
    },
    MissingBlock {
        side: Side,
        block_id: Uuid,
    },
    NoncontiguousBlocks {
        side: Side,
        group_id: Uuid,
    },
    UnorderedGroup {
        side: Side,
        group_id: Uuid,
    },
    OmittedSourceProse {
        group_id: Uuid,
        block_id: Uuid,
    },
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AlignmentRecord {
    pub schema_version: u32,
    pub project_id: Uuid,
    pub track_reference: String,
    pub plan: AlignmentPlan,
    pub additions_approval: Option<AdditionApproval>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AdditionApproval {
    pub review_sha256: ContentHash,
    pub approved_by: String,
}

#[derive(Debug, Serialize)]
pub struct StoredAlignment {
    pub path: PathBuf,
    pub sha256: ContentHash,
    pub alignment: AlignmentRecord,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Project(#[from] narrative_project::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("unsupported bilingual alignment schema version {0}")]
    UnsupportedVersion(u32),
    #[error(
        "the alignment target does not belong to the supplied source and target revisions in this track"
    )]
    WrongPair,
    #[error(
        "the alignment contains {0} structural issues; use translation align check for details"
    )]
    InvalidPlan(usize),
    #[error(
        "target additions require the exact alignment review SHA-256 and a nonempty author label"
    )]
    UnapprovedAdditions,
    #[error("this plan has no target-only additions to approve")]
    NoAdditions,
    #[error("stored alignment has inconsistent project, track, or approval provenance")]
    InvalidRecord,
    #[error("alignment block {0} does not have a verifiable passage in its bound revision")]
    InvalidPassage(Uuid),
}

pub fn check(
    project: &Project,
    track: &TranslationTrack,
    plan: &AlignmentPlan,
) -> Result<AlignmentReview, Error> {
    let pair = load_pair(project, track, plan)?;
    validate(project, track, plan, &pair)
}

pub fn record(
    project: &Project,
    track: &TranslationTrack,
    plan: AlignmentPlan,
    authorize_additions: Option<(ContentHash, &str)>,
) -> Result<StoredAlignment, Error> {
    let review = check(project, track, &plan)?;
    if !review.issues.is_empty() {
        return Err(Error::InvalidPlan(review.issues.len()));
    }
    let additions_approval = match (
        review.additions_requiring_approval.is_empty(),
        authorize_additions,
    ) {
        (true, None) => None,
        (true, Some(_)) => return Err(Error::NoAdditions),
        (false, Some((review_sha256, actor)))
            if review_sha256 == review.review_sha256 && !actor.trim().is_empty() =>
        {
            Some(AdditionApproval {
                review_sha256,
                approved_by: actor.trim().to_owned(),
            })
        }
        (false, _) => return Err(Error::UnapprovedAdditions),
    };
    let alignment = AlignmentRecord {
        schema_version: SCHEMA_VERSION,
        project_id: project.config().project_id,
        track_reference: track.reference_path(TranslationReference::TrackRules),
        plan,
        additions_approval,
    };
    let (path, sha256) =
        project.store_translation_artifact(track, TranslationArtifact::Alignment, &alignment)?;
    Ok(StoredAlignment {
        path,
        sha256,
        alignment,
    })
}

pub fn load(
    project: &Project,
    track: &TranslationTrack,
    hash: &ContentHash,
) -> Result<AlignmentRecord, Error> {
    let record: AlignmentRecord =
        project.load_translation_artifact(track, TranslationArtifact::Alignment, hash)?;
    if record.schema_version != SCHEMA_VERSION
        || record.project_id != project.config().project_id
        || record.track_reference != track.reference_path(TranslationReference::TrackRules)
    {
        return Err(Error::InvalidRecord);
    }
    let expected_hash = review_hash(project, track, &record.plan)?;
    let has_additions = record
        .plan
        .groups
        .iter()
        .any(|group| group.source_blocks.is_empty() && !group.target_blocks.is_empty());
    match (has_additions, &record.additions_approval) {
        (false, None) => Ok(record),
        (true, Some(approval))
            if approval.review_sha256 == expected_hash
                && !approval.approved_by.trim().is_empty() =>
        {
            Ok(record)
        }
        _ => Err(Error::InvalidRecord),
    }
}

pub(crate) struct Pair {
    pub source: Revision,
    pub target: Revision,
    pub source_text: String,
    pub target_text: String,
    pub source_current: bool,
    pub target_current: bool,
}

#[derive(Debug, Serialize)]
pub struct Passage {
    pub reference: SourceRef,
    pub text: String,
}

pub(crate) struct Passages<'a> {
    blocks: HashMap<Uuid, &'a narrative_project::Block>,
    revision: &'a Revision,
    text: &'a str,
    document: Uuid,
}

impl<'a> Passages<'a> {
    pub(crate) fn new(revision: &'a Revision, text: &'a str, document: Uuid) -> Self {
        let blocks = revision
            .scenes
            .iter()
            .flat_map(|scene| &scene.blocks)
            .map(|block| (block.id, block))
            .collect();
        Self {
            blocks,
            revision,
            text,
            document,
        }
    }

    pub(crate) fn get(&self, id: Uuid) -> Result<(SourceRef, &'a str), Error> {
        let block = self.blocks.get(&id).ok_or(Error::InvalidPassage(id))?;
        let reference = self.revision.source_ref(self.document, block);
        let text = reference
            .byte_range
            .slice(self.text)
            .ok_or(Error::InvalidPassage(id))?;
        Ok((reference, text))
    }

    pub(crate) fn collect(&self, ids: &[Uuid]) -> Result<Vec<Passage>, Error> {
        ids.iter()
            .map(|&id| {
                let (reference, text) = self.get(id)?;
                Ok(Passage {
                    reference,
                    text: text.to_owned(),
                })
            })
            .collect()
    }
}

pub(crate) fn load_pair(
    project: &Project,
    track: &TranslationTrack,
    plan: &AlignmentPlan,
) -> Result<Pair, Error> {
    if plan.schema_version != SCHEMA_VERSION {
        return Err(Error::UnsupportedVersion(plan.schema_version));
    }
    let (source, source_current) = project.translation_source_revision(&plan.source)?;
    let source_text = project.load_snapshot(&source)?;
    let (draft, target_current, target_text) = project.translation_draft(
        track,
        plan.source.document_id,
        Some(plan.target.revision_id),
    )?;
    if draft.source != plan.source || draft.target != plan.target {
        return Err(Error::WrongPair);
    }
    Ok(Pair {
        source,
        target: draft.revision,
        source_text,
        target_text,
        source_current,
        target_current,
    })
}

fn review_hash(
    project: &Project,
    track: &TranslationTrack,
    plan: &AlignmentPlan,
) -> Result<ContentHash, Error> {
    let identity = (
        SCHEMA_VERSION,
        "alignment_review",
        project.config().project_id,
        track.reference_path(TranslationReference::TrackRules),
        plan,
    );
    Ok(ContentHash::of(&serde_json::to_vec(&identity)?))
}

pub(crate) fn validate(
    project: &Project,
    track: &TranslationTrack,
    plan: &AlignmentPlan,
    pair: &Pair,
) -> Result<AlignmentReview, Error> {
    let mut group_ids = HashSet::new();
    let mut groups = Vec::new();
    let mut issues = Vec::new();
    let mut additions_requiring_approval = Vec::new();
    let mut source = Coverage::new(Side::Source, &pair.source);
    let mut target = Coverage::new(Side::Target, &pair.target);
    let mut has_bilingual = false;
    for group in &plan.groups {
        let group_id = group.group_id;
        if group_id.is_nil() || !group_ids.insert(group_id) {
            issues.push(AlignmentIssue::InvalidGroupId { group_id });
        }
        let mapping = mapping(group);
        match mapping {
            None => issues.push(AlignmentIssue::EmptyGroup { group_id }),
            Some(Mapping::NonTranslatable) => {
                for block_id in &group.source_blocks {
                    if let Some((_, kind)) = source.positions.get(block_id)
                        && *kind != BlockKind::ThematicBreak
                    {
                        issues.push(AlignmentIssue::OmittedSourceProse {
                            group_id,
                            block_id: *block_id,
                        });
                    }
                }
            }
            Some(Mapping::TargetAddition) => additions_requiring_approval.push(group_id),
            Some(_) => has_bilingual = true,
        }
        if (group.reordered || mapping.is_some_and(|mapping| mapping != Mapping::OneToOne))
            && group.rationale.trim().is_empty()
        {
            issues.push(AlignmentIssue::MissingRationale { group_id });
        }
        source.visit(group_id, &group.source_blocks, false, &mut issues);
        target.visit(group_id, &group.target_blocks, group.reordered, &mut issues);
        groups.push(GroupMapping { group_id, mapping });
    }
    if !has_bilingual {
        issues.push(AlignmentIssue::NoBilingualGroups);
    }
    source.report_missing(&mut issues);
    target.report_missing(&mut issues);
    Ok(AlignmentReview {
        review_sha256: review_hash(project, track, plan)?,
        source_current: pair.source_current,
        target_current: pair.target_current,
        groups,
        issues,
        additions_requiring_approval,
    })
}

fn mapping(group: &AlignmentGroup) -> Option<Mapping> {
    match (group.source_blocks.len(), group.target_blocks.len()) {
        (0, 0) => None,
        (0, _) => Some(Mapping::TargetAddition),
        (_, 0) => Some(Mapping::NonTranslatable),
        (1, 1) => Some(Mapping::OneToOne),
        (1, _) => Some(Mapping::OneToMany),
        (_, 1) => Some(Mapping::ManyToOne),
        _ => Some(Mapping::ManyToMany),
    }
}

struct Coverage {
    side: Side,
    ordered: Vec<Uuid>,
    positions: HashMap<Uuid, (usize, BlockKind)>,
    used: HashSet<Uuid>,
    furthest: Option<usize>,
}

impl Coverage {
    fn new(side: Side, revision: &Revision) -> Self {
        let mut ordered = Vec::new();
        let mut positions = HashMap::new();
        for block in revision.scenes.iter().flat_map(|scene| &scene.blocks) {
            positions.insert(block.id, (ordered.len(), block.kind));
            ordered.push(block.id);
        }
        Self {
            side,
            ordered,
            positions,
            used: HashSet::new(),
            furthest: None,
        }
    }

    fn visit(
        &mut self,
        group_id: Uuid,
        blocks: &[Uuid],
        reordered: bool,
        issues: &mut Vec<AlignmentIssue>,
    ) {
        let side = self.side;
        let mut first = None;
        let mut previous = None;
        let mut contiguous = true;
        for &block_id in blocks {
            let Some(&(position, _)) = self.positions.get(&block_id) else {
                issues.push(AlignmentIssue::UnknownBlock {
                    side,
                    group_id,
                    block_id,
                });
                continue;
            };
            if !self.used.insert(block_id) {
                issues.push(AlignmentIssue::DuplicateBlock {
                    side,
                    group_id,
                    block_id,
                });
            }
            first.get_or_insert(position);
            if previous.is_some_and(|previous| previous + 1 != position) {
                contiguous = false;
            }
            previous = Some(position);
        }
        if !contiguous {
            issues.push(AlignmentIssue::NoncontiguousBlocks { side, group_id });
        }
        if let Some(first) = first
            && let Some(previous) = previous
        {
            if !reordered && self.furthest.is_some_and(|furthest| first <= furthest) {
                issues.push(AlignmentIssue::UnorderedGroup { side, group_id });
            }
            self.furthest = Some(
                self.furthest
                    .map_or(previous, |furthest| furthest.max(previous)),
            );
        }
    }

    fn report_missing(&self, issues: &mut Vec<AlignmentIssue>) {
        issues.extend(
            self.ordered
                .iter()
                .filter(|id| !self.used.contains(id))
                .map(|&block_id| AlignmentIssue::MissingBlock {
                    side: self.side,
                    block_id,
                }),
        );
    }
}
