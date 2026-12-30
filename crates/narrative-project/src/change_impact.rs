//! Restricted, read-only analysis of a proposed group of canon changes.

mod continuity;
mod facts;
mod graph;
mod mentions;
mod options;
pub mod repairs;
mod source_edit;

pub(crate) use continuity::changes as canon_changes;
pub use continuity::{Assessment, AudienceShift, Continuity, ContinuityLink, Shift};
pub use facts::{FactBase, FactCoverage, FactImpact, FactUse, NamedRevision};
pub use graph::{DependencyImpact, DependencyReview, Link, ReviewedEdge, TraversalCoverage};
pub use mentions::{ChapterScan, ChapterScanState, Mention, MentionCoverage};
pub use options::{CandidateOption, ChangeKind, SavedPreview};
pub use source_edit::{SourceEdit, SourceEditReview};

use crate::{
    Candidate, CandidateStatus, Decision, DecisionRevision, DecisionScope, DecisionStatus,
    EditorialRules, Entity, Error, MAX_METADATA_BYTES, MAX_SOURCE_BYTES, Manifest, Project, Result,
    RevisionBinding,
    canon::{CanonError, CanonRecord, CanonStatus, StoryTime, Visibility},
    catalog::entity_body,
    check_metadata_size, check_version, json_bytes,
    knowledge::{ApprovedFacts, FactStatement},
    manuscript::{latest, working_hash},
    storage, utf8,
};
use narrative_core::{ContentHash, Locale, SCHEMA_VERSION};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
};
use uuid::Uuid;

const ROOT: &str = ".narrative/change-impact";
pub const MAX_CANDIDATES: usize = 16;

#[derive(Debug, thiserror::Error)]
pub enum ChangeError {
    #[error("change impact requires 1 to 16 candidates for distinct active records")]
    InvalidCandidates,
    #[error("candidate {0} or its active base changed; refresh the exact candidate revision")]
    StaleCandidate(Uuid),
    #[error(
        "candidate {0} is outside the supported rename, attribute, rule, event timing, revelation, or fact operations"
    )]
    Unsupported(Uuid),
    #[error("change impact limits exceed the supported local preview bounds")]
    InvalidLimits,
    #[error("change impact scan scope contains an unknown or duplicate manuscript document")]
    InvalidScope,
    #[error("a manuscript write is pending; run plume index before previewing change impact")]
    PendingWrite,
    #[error("the project changed during change impact analysis; run the preview again")]
    ChangedDuringPreview,
    #[error("the change impact report does not match the project or supplied checksum")]
    CorruptReport,
    #[error("the accepted edit no longer matches the current manuscript revision")]
    StaleSourceEdit,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub schema_version: u32,
    pub candidates: Vec<Mutation>,
    #[serde(default)]
    pub scan_documents: Option<Vec<Uuid>>,
    #[serde(default)]
    pub limits: Limits,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Mutation {
    Entity {
        candidate_id: Uuid,
        revision: crate::CatalogRevision,
    },
    Decision {
        decision_id: Uuid,
        revision: DecisionRevision,
    },
    Canon {
        record_id: Uuid,
        revision: crate::canon::CanonRevision,
    },
    /// A successor to an approved fact, as a correction of what the fact always was.
    Fact {
        assertion_id: Uuid,
        revision: DecisionRevision,
    },
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Limits {
    pub dependency_depth: usize,
    pub dependency_edges: usize,
    pub manuscript_bytes: usize,
    pub mentions: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            dependency_depth: 8,
            dependency_edges: 256,
            manuscript_bytes: 1024 * 1024,
            mentions: 200,
        }
    }
}

impl Limits {
    fn validate(self) -> Result<()> {
        if !(1..=16).contains(&self.dependency_depth)
            || !(1..=1_000).contains(&self.dependency_edges)
            || self.manuscript_bytes > 16 * 1024 * 1024
            || self.mentions > 1_000
        {
            return Err(ChangeError::InvalidLimits.into());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum Node {
    Entity(Uuid),
    Decision(Uuid),
    Record(Uuid),
    Fact(Uuid),
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Head {
    pub node: Node,
    pub revision: DecisionRevision,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Classification {
    ReviewOnly,
    PossibleImpact,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Overlay {
    pub active: Head,
    pub candidate: Mutation,
    pub changes: Vec<Change>,
    pub before: String,
    pub after: String,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Change {
    Rename {
        before: Vec<String>,
        after: Vec<String>,
    },
    Attributes {
        before: BTreeMap<String, String>,
        after: BTreeMap<String, String>,
    },
    Rule {
        before: String,
        after: String,
        before_constraints: Vec<String>,
        after_constraints: Vec<String>,
    },
    EventTiming {
        before: StoryTime,
        after: StoryTime,
    },
    Revelation {
        before: Box<Visibility>,
        after: Box<Visibility>,
    },
    Claim {
        before: String,
        after: String,
        before_time: StoryTime,
        after_time: StoryTime,
    },
    CanonEvidence {
        before: usize,
        after: usize,
        dependencies_changed: bool,
    },
    Fact {
        before: Box<FactStatement>,
        after: Box<FactStatement>,
    },
}

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Base {
    pub indexed_manifest_sha256: ContentHash,
    pub inputs: BTreeMap<String, Option<ContentHash>>,
    pub chapters: Vec<ChapterBase>,
    pub active_heads: Vec<Head>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub facts: Option<FactBase>,
}

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ChapterBase {
    pub indexed: RevisionBinding,
    pub working_sha256: Option<ContentHash>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Coverage {
    pub dependency_graph: TraversalCoverage,
    pub manuscript: MentionCoverage,
    pub excluded: Vec<Excluded>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Excluded {
    ImplicitAndSemanticDependencies,
    TranslationAndDerivedArtifacts,
    OverlayConsistencyValidation,
    OtherCandidatesAndHistoricalRecords,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Report {
    pub schema_version: u32,
    pub project_id: Uuid,
    pub source_locale: Locale,
    pub base: Base,
    pub request: Request,
    pub overlay: Vec<Overlay>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<RecordLabel>,
    pub dependencies: DependencyImpact,
    pub mentions: Vec<Mention>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuity: Option<Continuity>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub facts: Option<FactImpact>,
    pub coverage: Coverage,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct RecordLabel {
    pub node: Node,
    pub title: String,
}

#[derive(Debug, Serialize)]
pub struct Receipt {
    pub change_sha256: ContentHash,
    pub dependent_records: usize,
    pub candidate_mentions: usize,
    pub unresolved_mentions: usize,
    pub reviewed_fact_links: usize,
    pub unreviewed_fact_links: usize,
}

#[derive(Debug, Serialize)]
pub struct Review {
    pub status: ReviewStatus,
    pub report: Report,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewStatus {
    NeedsReview,
    Stale,
}

impl Project {
    pub fn preview_change_file(&self, path: &Path) -> Result<Receipt> {
        let bytes = storage::read(path, MAX_SOURCE_BYTES)?;
        let request = serde_json::from_str(utf8(path, &bytes)?.trim_start_matches('\u{feff}'))?;
        self.preview_change_impact(request)
    }

    pub fn preview_change_impact(&self, request: Request) -> Result<Receipt> {
        check_version("change impact request", request.schema_version)?;
        request.limits.validate()?;
        if !(1..=MAX_CANDIDATES).contains(&request.candidates.len()) {
            return Err(ChangeError::InvalidCandidates.into());
        }
        let _lock = self.lock()?;
        let project = self.reopen()?;
        if project.pending_manuscript_path()?.is_some() || project.has_rename_journal()? {
            return Err(ChangeError::PendingWrite.into());
        }
        let inputs = project.impact_inputs()?;
        let manifest = project.manifest()?;
        let records = ApprovedRecords::read(&project)?;
        let approved = project.approved_facts()?;
        let base = project.impact_base(inputs, &manifest, &records, &approved)?;
        let scope = scan_scope(&manifest, request.scan_documents.as_deref())?;
        let overlay = request
            .candidates
            .iter()
            .map(|mutation| project.freeze_change(mutation, &records, &approved))
            .collect::<Result<Vec<_>>>()?;
        let changed: HashSet<_> = overlay.iter().map(|change| change.active.node).collect();
        if changed.len() != overlay.len() {
            return Err(ChangeError::InvalidCandidates.into());
        }
        let (dependencies, dependency_graph) = graph::review(
            &project,
            &records,
            &approved,
            overlay.iter().map(|change| change.active.node),
            request.limits,
        )?;
        let (mentions, manuscript) = mentions::scan(
            &project,
            manifest.chapters.iter().zip(&base.chapters),
            &records.entities,
            &overlay,
            &scope,
            request.limits,
        )?;
        let continuity = continuity::review(
            &project,
            &records,
            &overlay,
            &dependencies,
            request.limits.dependency_edges,
        )?;
        let facts = facts::review(
            &approved,
            overlay.iter().map(|change| change.active.node),
            &dependencies,
            request.limits,
        );
        if !project.impact_base_matches(&base)? {
            return Err(ChangeError::ChangedDuringPreview.into());
        }
        let labels = records.report_labels(
            &approved,
            &overlay,
            &dependencies,
            &mentions,
            continuity.as_ref(),
        );
        let report = Report {
            schema_version: SCHEMA_VERSION,
            project_id: project.config().project_id,
            source_locale: project.config().source_locale.clone(),
            base,
            request,
            overlay,
            labels,
            dependencies,
            mentions,
            continuity,
            facts: Some(facts),
            coverage: Coverage {
                dependency_graph,
                manuscript,
                excluded: vec![
                    Excluded::ImplicitAndSemanticDependencies,
                    Excluded::TranslationAndDerivedArtifacts,
                    Excluded::OverlayConsistencyValidation,
                    Excluded::OtherCandidatesAndHistoricalRecords,
                ],
            },
        };
        let change_sha256 = project.store_impact(&report)?;
        let links = report.facts.as_ref().map(|facts| &facts.coverage);
        Ok(Receipt {
            change_sha256,
            dependent_records: report.dependencies.records.len(),
            candidate_mentions: report.mentions.len(),
            unresolved_mentions: report
                .mentions
                .iter()
                .filter(|mention| mention.ambiguous())
                .count(),
            reviewed_fact_links: links.map_or(0, |links| links.reviewed_links),
            unreviewed_fact_links: links.map_or(0, |links| links.unreviewed_links),
        })
    }

    pub fn review_change_impact(&self, sha256: &ContentHash) -> Result<Review> {
        let _lock = self.lock()?;
        let project = self.reopen()?;
        project.review_change_impact_locked(sha256)
    }

    fn review_change_impact_locked(&self, sha256: &ContentHash) -> Result<Review> {
        let report = self.read_impact_report(sha256)?;
        let mut status = ReviewStatus::Stale;
        if self.impact_base_matches(&report.base)? && self.impact_candidates_match(&report)? {
            status = ReviewStatus::NeedsReview;
        }
        Ok(Review { status, report })
    }

    fn read_impact_report(&self, sha256: &ContentHash) -> Result<Report> {
        let bytes = storage::read(&self.impact_path(sha256)?, MAX_METADATA_BYTES)?;
        if ContentHash::of(&bytes) != *sha256 {
            return Err(ChangeError::CorruptReport.into());
        }
        let report: Report = serde_json::from_slice(&bytes)?;
        check_version("change impact report", report.schema_version)?;
        if report.project_id != self.config().project_id {
            return Err(ChangeError::CorruptReport.into());
        }
        Ok(report)
    }

    fn impact_candidates_match(&self, report: &Report) -> Result<bool> {
        for candidate in &report.overlay {
            if !self.open_impact_candidate(candidate)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn impact_path(&self, sha256: &ContentHash) -> Result<PathBuf> {
        self.checked_file_path(&format!("{ROOT}/{sha256}.json"))
    }

    fn store_impact(&self, report: &Report) -> Result<ContentHash> {
        let bytes = json_bytes(report)?;
        let hash = ContentHash::of(&bytes);
        let path = self.impact_path(&hash)?;
        self.store_impact_artifact(&path, &bytes)?;
        Ok(hash)
    }

    /// Store a private scan plan or result alongside the deterministic previews.
    pub fn store_impact_scan(&self, bytes: &[u8]) -> Result<ContentHash> {
        let _lock = self.lock()?;
        let hash = ContentHash::of(bytes);
        let directory = format!("{ROOT}/semantic");
        storage::mkdir(&self.path(ROOT)?)?;
        storage::mkdir(&self.path(&directory)?)?;
        let path = self.checked_file_path(&format!("{directory}/{hash}.json"))?;
        self.store_impact_artifact(&path, bytes)?;
        Ok(hash)
    }

    pub fn load_impact_scan(&self, hash: &ContentHash) -> Result<Vec<u8>> {
        let path = self.checked_file_path(&format!("{ROOT}/semantic/{hash}.json"))?;
        let bytes = storage::read(&path, MAX_METADATA_BYTES)?;
        if ContentHash::of(&bytes) != *hash {
            return Err(ChangeError::CorruptReport.into());
        }
        Ok(bytes)
    }

    fn store_impact_artifact(&self, path: &Path, bytes: &[u8]) -> Result<()> {
        check_metadata_size(path, bytes)?;
        storage::mkdir(&self.path(ROOT)?)?;
        let ignore = self.checked_file_path(&format!("{ROOT}/.gitignore"))?;
        if storage::metadata(&ignore)?.is_none() {
            storage::write(&ignore, b"*\n!.gitignore\n", false)?;
            storage::sync_parent(&ignore)?;
        }
        if storage::metadata(path)?.is_none() {
            storage::write(path, bytes, false)?;
            storage::sync_parent(path)?;
        } else if storage::read(path, MAX_METADATA_BYTES)? != bytes {
            return Err(ChangeError::CorruptReport.into());
        }
        Ok(())
    }

    fn impact_inputs(&self) -> Result<BTreeMap<String, Option<ContentHash>>> {
        [
            crate::CONFIG,
            EditorialRules::Book.file_name(),
            EditorialRules::Style.file_name(),
            crate::patch::LOCKS,
        ]
        .into_iter()
        .map(|relative| {
            Ok((
                relative.into(),
                working_hash(&self.checked_file_path(relative)?)?,
            ))
        })
        .collect()
    }

    fn impact_base(
        &self,
        inputs: BTreeMap<String, Option<ContentHash>>,
        manifest: &Manifest,
        records: &ApprovedRecords,
        approved: &ApprovedFacts,
    ) -> Result<Base> {
        let chapters = manifest
            .chapters
            .iter()
            .map(|chapter| {
                Ok(ChapterBase {
                    indexed: RevisionBinding::new(chapter.document_id, latest(chapter)?),
                    working_sha256: working_hash(&self.manuscript_path(&chapter.file_name)?)?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Base {
            indexed_manifest_sha256: ContentHash::of(&serde_json::to_vec(manifest)?),
            inputs,
            chapters,
            active_heads: records.heads(),
            facts: Some(facts::base(approved)?),
        })
    }

    fn impact_base_matches(&self, base: &Base) -> Result<bool> {
        if self.pending_manuscript_path()?.is_some() || self.has_rename_journal()? {
            return Ok(false);
        }
        let inputs = self.impact_inputs()?;
        if inputs != base.inputs {
            return Ok(false);
        }
        let mut now = self.impact_base(
            inputs,
            &self.manifest()?,
            &ApprovedRecords::read(self)?,
            &self.approved_facts()?,
        )?;
        if base.facts.is_none() {
            now.facts = None;
        }
        Ok(now == *base)
    }

    fn freeze_change(
        &self,
        mutation: &Mutation,
        records: &ApprovedRecords,
        approved: &ApprovedFacts,
    ) -> Result<Overlay> {
        let (active, changes, before, after) = match mutation {
            Mutation::Entity {
                candidate_id,
                revision,
            } => {
                let candidate = self.catalog_candidate(*candidate_id, None)?;
                let base = candidate
                    .base
                    .as_ref()
                    .ok_or(ChangeError::Unsupported(*candidate_id))?;
                let active = records
                    .entities
                    .iter()
                    .find(|entity| entity.id == candidate.entity_id && &entity.revision == base)
                    .ok_or(ChangeError::StaleCandidate(*candidate_id))?;
                if !matches!(
                    candidate.status,
                    CandidateStatus::Pending | CandidateStatus::Deferred
                ) || &candidate.revision != revision
                {
                    return Err(ChangeError::StaleCandidate(*candidate_id).into());
                }
                let changes = entity_changes(active, &candidate)?;
                if changes.is_empty() {
                    return Err(ChangeError::Unsupported(*candidate_id).into());
                }
                (
                    entity_head(active),
                    changes,
                    active.markdown.clone(),
                    candidate.markdown,
                )
            }
            Mutation::Decision {
                decision_id,
                revision,
            } => {
                let candidate = self.decision(*decision_id, Some(revision.id))?;
                let base = candidate
                    .version
                    .base
                    .as_ref()
                    .ok_or(ChangeError::Unsupported(*decision_id))?;
                let active = records
                    .decisions
                    .iter()
                    .find(|item| item.summary.id == *decision_id && &item.version.revision == base)
                    .ok_or(ChangeError::StaleCandidate(*decision_id))?;
                if candidate.summary.candidate_revision.as_ref() != Some(revision) {
                    return Err(ChangeError::StaleCandidate(*decision_id).into());
                }
                let change = rule_change(active, &candidate)
                    .ok_or(ChangeError::Unsupported(*decision_id))?;
                (
                    decision_head(active),
                    vec![change],
                    active.json.clone(),
                    candidate.json,
                )
            }
            Mutation::Canon {
                record_id,
                revision,
            } => {
                let candidate = self.canon_record(*record_id, None)?;
                if candidate.status != CanonStatus::Proposed || candidate.revision != *revision {
                    return Err(ChangeError::StaleCandidate(*record_id).into());
                }
                let base = candidate
                    .base
                    .as_ref()
                    .ok_or(ChangeError::Unsupported(*record_id))?;
                let active = records
                    .canon
                    .iter()
                    .find(|record| record.id == *record_id && &record.revision == base)
                    .ok_or(ChangeError::StaleCandidate(*record_id))?;
                let changes = continuity::changes(active, &candidate);
                if changes.is_empty() {
                    return Err(ChangeError::Unsupported(*record_id).into());
                }
                (
                    record_head(active),
                    changes,
                    active.json.clone(),
                    candidate.json,
                )
            }
            Mutation::Fact {
                assertion_id,
                revision,
            } => {
                let (active, candidate) = approved
                    .proposal(*assertion_id)
                    .ok_or(ChangeError::StaleCandidate(*assertion_id))?;
                if facts::head(candidate)?.revision != *revision {
                    return Err(ChangeError::StaleCandidate(*assertion_id).into());
                }
                let change = facts::change(active, candidate)
                    .ok_or(ChangeError::Unsupported(*assertion_id))?;
                (
                    facts::head(active)?,
                    vec![change],
                    serde_json::to_string_pretty(active)?,
                    serde_json::to_string_pretty(candidate)?,
                )
            }
        };
        Ok(Overlay {
            active,
            candidate: mutation.clone(),
            changes,
            before,
            after,
        })
    }

    fn open_impact_candidate(&self, overlay: &Overlay) -> Result<bool> {
        match &overlay.candidate {
            Mutation::Entity {
                candidate_id,
                revision,
            } => match self.catalog_candidate_for_repair(*candidate_id, None) {
                Ok(candidate) => Ok(candidate.revision == *revision
                    && matches!(
                        candidate.status,
                        CandidateStatus::Pending | CandidateStatus::Deferred
                    )),
                Err(Error::Catalog(crate::CatalogError::UnknownCandidate(_))) => Ok(false),
                Err(error) => Err(error),
            },
            Mutation::Decision {
                decision_id,
                revision,
            } => match self.decision_for_repair(*decision_id, Some(revision.id)) {
                Ok(candidate) => Ok(candidate.summary.candidate_revision.as_ref()
                    == Some(revision)
                    && matches!(
                        candidate.status,
                        DecisionStatus::Proposed
                            | DecisionStatus::Provisional
                            | DecisionStatus::Reopened
                    )),
                Err(Error::Decision(
                    crate::DecisionError::Unknown(_) | crate::DecisionError::UnknownRevision { .. },
                )) => Ok(false),
                Err(error) => Err(error),
            },
            Mutation::Canon {
                record_id,
                revision,
            } => match self.canon_record_for_repair(*record_id, None) {
                Ok(candidate) => Ok(
                    candidate.status == CanonStatus::Proposed && candidate.revision == *revision
                ),
                Err(Error::Canon(CanonError::Unknown(_))) => Ok(false),
                Err(error) => Err(error),
            },
            Mutation::Fact {
                assertion_id,
                revision,
            } => match self.approved_facts_for_repair()?.proposal(*assertion_id) {
                Some((_, candidate)) => Ok(facts::head(candidate)?.revision == *revision),
                None => Ok(false),
            },
        }
    }
}

struct ApprovedRecords {
    entities: Vec<Entity>,
    decisions: Vec<Decision>,
    canon: Vec<CanonRecord>,
}

impl ApprovedRecords {
    fn read(project: &Project) -> Result<Self> {
        Ok(Self {
            entities: project.catalog_entities_for_repair(None)?,
            decisions: project.active_decisions()?,
            canon: project.active_canon()?,
        })
    }

    fn heads(&self) -> Vec<Head> {
        let mut heads: Vec<_> = self
            .entities
            .iter()
            .map(entity_head)
            .chain(self.decisions.iter().map(decision_head))
            .chain(self.canon.iter().map(record_head))
            .collect();
        heads.sort_unstable_by_key(|head| head.node);
        heads
    }

    fn report_labels(
        &self,
        approved: &ApprovedFacts,
        overlay: &[Overlay],
        dependencies: &DependencyImpact,
        mentions: &[Mention],
        continuity: Option<&Continuity>,
    ) -> Vec<RecordLabel> {
        let included: HashSet<_> =
            overlay
                .iter()
                .map(|change| change.active.node)
                .chain(
                    dependencies
                        .edges
                        .iter()
                        .flat_map(|edge| [edge.dependent.node, edge.pinned_reference.node]),
                )
                .chain(mentions.iter().flat_map(|mention| {
                    mention.possible_entities.iter().copied().map(Node::Entity)
                }))
                .chain(continuity.into_iter().flat_map(Continuity::label_nodes))
                .collect();
        let mut labels: Vec<_> = self
            .entities
            .iter()
            .map(|entity| (Node::Entity(entity.id), entity.metadata.name.as_str()))
            .chain(self.decisions.iter().map(|item| {
                (
                    Node::Decision(item.summary.id),
                    item.definition.decision.as_str(),
                )
            }))
            .chain(self.canon.iter().map(|record| {
                (
                    Node::Record(record.id),
                    match &record.definition.entry {
                        crate::canon::Entry::Claim { predicate, .. } => predicate.as_str(),
                        crate::canon::Entry::Event { title, .. } => title.as_str(),
                    },
                )
            }))
            .filter(|(node, _)| included.contains(node))
            .map(|(node, title)| RecordLabel {
                node,
                title: record_title(title),
            })
            .collect();
        labels.extend(
            approved
                .all_active()
                .map(|record| (Node::Fact(record.id), record.property_id))
                .filter(|(node, _)| included.contains(node))
                .map(|(node, property_id)| RecordLabel {
                    node,
                    title: record_title(&self.fact_title(approved, property_id)),
                }),
        );
        labels.sort_unstable_by_key(|label| label.node);
        labels
    }
}

impl ApprovedRecords {
    fn fact_title(&self, approved: &ApprovedFacts, property_id: Uuid) -> String {
        let Some(property) = approved.property(property_id) else {
            return String::new();
        };
        let subject = self
            .entities
            .iter()
            .find(|entity| entity.id == property.subject_id)
            .map(|entity| entity.metadata.name.as_str());
        subject
            .into_iter()
            .chain([property.predicate.as_str()])
            .chain(property.argument_key.as_deref())
            .collect::<Vec<_>>()
            .join(" · ")
    }
}

fn record_title(text: &str) -> String {
    let title = text.trim().lines().next().unwrap_or_default();
    let mut chars = title.chars();
    let mut display: String = chars.by_ref().take(120).collect();
    if chars.next().is_some() {
        display.push('…');
    }
    display
}

fn entity_changes(active: &Entity, candidate: &Candidate) -> Result<Vec<Change>> {
    let old = &active.metadata;
    let new = &candidate.metadata;
    if old.kind != new.kind
        || old.locale_forms != new.locale_forms
        || old.evidence != new.evidence
        || entity_body(&active.markdown)? != entity_body(&candidate.markdown)?
    {
        return Ok(Vec::new());
    }
    let mut changes = Vec::new();
    if old.name != new.name || old.aliases != new.aliases {
        changes.push(Change::Rename {
            before: old.source_names().map(str::to_owned).collect(),
            after: new.source_names().map(str::to_owned).collect(),
        });
    }
    if old.properties != new.properties {
        changes.push(Change::Attributes {
            before: old.properties.clone(),
            after: new.properties.clone(),
        });
    }
    Ok(changes)
}

fn rule_change(active: &Decision, candidate: &Decision) -> Option<Change> {
    let old = &active.definition;
    let new = &candidate.definition;
    if !matches!(
        old.scope,
        DecisionScope::Book | DecisionScope::Universe { .. }
    ) || old.scope != new.scope
        || old.visibility != new.visibility
        || (old.decision == new.decision && old.constraints == new.constraints)
    {
        return None;
    }
    Some(Change::Rule {
        before: old.decision.clone(),
        after: new.decision.clone(),
        before_constraints: old.constraints.clone(),
        after_constraints: new.constraints.clone(),
    })
}

fn entity_head(entity: &Entity) -> Head {
    Head {
        node: Node::Entity(entity.id),
        revision: entity_revision(&entity.revision),
    }
}

pub(crate) fn entity_revision(revision: &crate::CatalogRevision) -> DecisionRevision {
    DecisionRevision {
        id: revision.id,
        sha256: revision.sha256.clone(),
    }
}

fn decision_head(decision: &Decision) -> Head {
    Head {
        node: Node::Decision(decision.summary.id),
        revision: decision.version.revision.clone(),
    }
}

fn record_head(record: &CanonRecord) -> Head {
    Head {
        node: Node::Record(record.id),
        revision: record.revision.clone(),
    }
}

fn scan_scope(manifest: &Manifest, documents: Option<&[Uuid]>) -> Result<HashSet<Uuid>> {
    let active: HashSet<_> = manifest
        .chapters
        .iter()
        .map(|chapter| chapter.document_id)
        .collect();
    let Some(documents) = documents else {
        return Ok(active);
    };
    let requested: HashSet<_> = documents.iter().copied().collect();
    if requested.len() != documents.len() || !requested.is_subset(&active) {
        return Err(ChangeError::InvalidScope.into());
    }
    Ok(requested)
}
