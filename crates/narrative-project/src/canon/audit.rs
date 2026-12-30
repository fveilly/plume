use super::{
    Assertion, CanonError, CanonRecord, CanonRevision, CanonStatus, Endpoint, Entry, StoryTime,
    store::validate_references, visibility::ScenePositions,
};
use crate::{
    MAX_METADATA_BYTES, Project, ReferenceState, Result, RevisionBinding, check_metadata_size,
    check_version,
    chronology::{self, Conflict, Statement},
    evidence::Evidence,
    json_bytes, storage,
};
use narrative_core::{ContentHash, SCHEMA_VERSION, SourceRef};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use uuid::Uuid;

const RESTRICTED: &str = ".narrative/restricted-canon";

#[derive(Debug, Deserialize, Serialize)]
pub struct RestrictedAudit {
    pub schema_version: u32,
    pub project_id: Uuid,
    pub candidate: CanonRecord,
    pub findings: Vec<AuditFinding>,
}

#[derive(Debug, Serialize)]
pub struct AuditReceipt {
    pub audit_sha256: ContentHash,
    pub needs_review: bool,
    pub guidance: Option<&'static str>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AuditFinding {
    AuthorityConflict {
        record_id: Uuid,
        revision: CanonRevision,
        competing_value: String,
        evidence: Vec<SourceRef>,
        evidence_current: bool,
    },
    AuthorityOverlapUncertain {
        record_id: Uuid,
        revision: CanonRevision,
        competing_value: String,
        story_time: StoryTime,
    },
    InvalidPrecedence {
        record_id: Uuid,
        revision: CanonRevision,
        story_time: StoryTime,
        relation_evidence: SourceRef,
    },
    /// Recorded dates and delays that cannot all hold.
    ChronologyConflict { statements: Vec<Statement> },
}

impl AuditFinding {
    pub(super) fn blocking(&self) -> bool {
        matches!(
            self,
            Self::AuthorityConflict { .. }
                | Self::InvalidPrecedence { .. }
                | Self::ChronologyConflict { .. }
        )
    }
}

impl Project {
    /// Return a spoiler-safe approval signal for confirmed conflicts grounded in this source.
    /// Unchanged passages that rest on what an approved fact said before count as conflicts.
    pub fn canon_blocks_translation(&self, source: &RevisionBinding) -> Result<bool> {
        if self
            .approved_facts()?
            .outdated()
            .iter()
            .any(|passage| source_matches(source, &passage.source))
        {
            return Ok(true);
        }
        let active = self.active_canon()?;
        let mut evidence = Evidence::new(self)?;
        let mut scoped = BTreeSet::new();
        for record in &active {
            for reference in &record.definition.evidence {
                if source_matches(source, reference)
                    && evidence.state(reference)? == ReferenceState::Current
                {
                    scoped.insert(record.id);
                    break;
                }
            }
        }
        for record in &active {
            let local = scoped.contains(&record.id);
            let related_precedence = record.definition.dependencies.iter().any(|edge| {
                edge.relation.is_order() && (source_matches(source, &edge.evidence)
                    || matches!(edge.target, Endpoint::Record { record_id, .. } if scoped.contains(&record_id)))
            });
            if !local && !related_precedence {
                continue;
            }
            for finding in findings(record, &active, &mut evidence)? {
                let opposing_id = match finding {
                    AuditFinding::AuthorityConflict { record_id, .. } if local => record_id,
                    AuditFinding::InvalidPrecedence {
                        record_id,
                        relation_evidence,
                        ..
                    } if (local
                        || scoped.contains(&record_id)
                        || source_matches(source, &relation_evidence))
                        && evidence.state(&relation_evidence)? == ReferenceState::Current =>
                    {
                        record_id
                    }
                    _ => continue,
                };
                if let Some(other) = active.iter().find(|other| other.id == opposing_id) {
                    for reference in &other.definition.evidence {
                        if evidence.state(reference)? == ReferenceState::Current {
                            return Ok(true);
                        }
                    }
                }
            }
        }
        for conflict in chronology::Records::read(&active, |_| None, &mut evidence)?
            .confirmed_conflicts()
            .conflicts
        {
            if conflict.events().iter().any(|id| scoped.contains(id))
                || conflict.statements.iter().any(|statement| {
                    matches!(statement, Statement::Order { evidence, .. }
                        if source_matches(source, evidence))
                })
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub fn audit_canon(&self, id: Uuid, revision: &CanonRevision) -> Result<AuditReceipt> {
        let _lock = self.lock()?;
        let candidate = self.canon_record(id, Some(revision.id))?;
        if candidate.revision != *revision || candidate.status != CanonStatus::Proposed {
            return Err(CanonError::StaleReview.into());
        }
        let active = self.active_canon()?;
        let mut evidence = Evidence::new(self)?;
        let mut positions = ScenePositions::new(self)?;
        validate_references(
            self,
            id,
            &candidate.definition,
            None,
            &active,
            &mut evidence,
            &mut positions,
        )?;
        let mut findings = findings(&candidate, &active, &mut evidence)?;
        chronology_findings(&candidate, &active, &mut evidence, &mut findings)?;
        let needs_review = !findings.is_empty();
        let audit = RestrictedAudit {
            schema_version: SCHEMA_VERSION,
            project_id: self.config().project_id,
            candidate,
            findings,
        };
        let bytes = json_bytes(&audit)?;
        let audit_sha256 = ContentHash::of(&bytes);
        storage::mkdir(&self.path(RESTRICTED)?)?;
        let ignore = self.checked_file_path(&format!("{RESTRICTED}/.gitignore"))?;
        if storage::metadata(&ignore)?.is_none() {
            storage::write(&ignore, b"*\n!.gitignore\n", false)?;
            storage::sync_parent(&ignore)?;
        }
        let path = self.checked_file_path(&format!("{RESTRICTED}/{audit_sha256}.json"))?;
        check_metadata_size(&path, &bytes)?;
        if storage::metadata(&path)?.is_none() {
            storage::write(&path, &bytes, false)?;
            storage::sync_parent(&path)?;
        } else if storage::read(&path, MAX_METADATA_BYTES)? != bytes {
            return Err(CanonError::CorruptAudit.into());
        }
        Ok(AuditReceipt { audit_sha256, needs_review, guidance: needs_review.then_some("Review continuity before revising. Preserve ambiguity in the passage until the author resolves the issue.") })
    }

    pub fn restricted_canon_audit(&self, id: &ContentHash) -> Result<RestrictedAudit> {
        let path = self.checked_file_path(&format!("{RESTRICTED}/{id}.json"))?;
        let bytes = storage::read(&path, MAX_METADATA_BYTES)?;
        if ContentHash::of(&bytes) != *id {
            return Err(CanonError::CorruptAudit.into());
        }
        let audit: RestrictedAudit = serde_json::from_slice(&bytes)?;
        check_version("canon audit", audit.schema_version)?;
        if audit.project_id != self.config().project_id {
            return Err(CanonError::CorruptAudit.into());
        }
        Ok(audit)
    }
}

fn source_matches(source: &RevisionBinding, reference: &SourceRef) -> bool {
    reference.document_id == source.document_id
        && reference.revision_id == source.revision_id
        && reference.revision_sha256 == source.sha256
}

/// Adds the contradictions between recorded dates and delays that a candidate takes part in.
pub(crate) fn chronology_findings(
    candidate: &CanonRecord,
    active: &[CanonRecord],
    evidence: &mut Evidence<'_>,
    findings: &mut Vec<AuditFinding>,
) -> Result<()> {
    if !matches!(candidate.definition.entry, Entry::Event { .. }) {
        return Ok(());
    }
    let records = active
        .iter()
        .filter(|record| record.id != candidate.id)
        .chain([candidate]);
    let conflicts = chronology::Records::read(records, |_| None, evidence)?
        .confirmed_conflicts()
        .conflicts;
    new_chronology_findings(candidate.id, &conflicts, findings);
    Ok(())
}

/// Leaves out a contradiction already reported between the record and one other event.
pub(crate) fn new_chronology_findings(
    id: Uuid,
    conflicts: &[Conflict],
    findings: &mut Vec<AuditFinding>,
) {
    let reported: Vec<_> = findings
        .iter()
        .filter_map(|finding| match finding {
            AuditFinding::InvalidPrecedence { record_id, .. } => {
                Some(BTreeSet::from([id, *record_id]))
            }
            _ => None,
        })
        .collect();
    findings.extend(
        conflicts
            .iter()
            .filter(|conflict| {
                let events = conflict.events();
                events.contains(&id) && !reported.contains(&events)
            })
            .map(|conflict| AuditFinding::ChronologyConflict {
                statements: conflict.statements.clone(),
            }),
    );
}

pub(crate) fn findings(
    candidate: &CanonRecord,
    active: &[CanonRecord],
    evidence: &mut Evidence<'_>,
) -> Result<Vec<AuditFinding>> {
    let mut findings = Vec::new();
    let definition = &candidate.definition;
    if !definition.established() {
        return Ok(findings);
    }
    if let Entry::Claim {
        subject,
        predicate,
        value,
        assertion: Assertion::Fact,
        single_value: true,
    } = &definition.entry
    {
        for other in active
            .iter()
            .filter(|other| other.id != candidate.id && other.definition.established())
        {
            let Entry::Claim {
                subject: other_subject,
                predicate: other_predicate,
                value: other_value,
                assertion: Assertion::Fact,
                single_value: true,
            } = &other.definition.entry
            else {
                continue;
            };
            if subject.entity_id != other_subject.entity_id
                || predicate != other_predicate
                || value == other_value
            {
                continue;
            }
            let time = definition.story_time;
            let competing_time = other.definition.story_time;
            if !time.may_overlap(competing_time) {
                continue;
            }
            let finding = if time.definite().is_some() && competing_time.definite().is_some() {
                let mut current = true;
                for source in &other.definition.evidence {
                    current &= evidence.state(source)? == ReferenceState::Current;
                }
                AuditFinding::AuthorityConflict {
                    record_id: other.id,
                    revision: other.revision.clone(),
                    competing_value: other_value.clone(),
                    evidence: other.definition.evidence.clone(),
                    evidence_current: current,
                }
            } else {
                AuditFinding::AuthorityOverlapUncertain {
                    record_id: other.id,
                    revision: other.revision.clone(),
                    competing_value: other_value.clone(),
                    story_time: competing_time,
                }
            };
            findings.push(finding);
        }
    }
    if definition.story_time.definite().is_some() {
        for edge in definition
            .dependencies
            .iter()
            .filter(|edge| edge.relation.is_order())
        {
            let Endpoint::Record {
                record_id,
                revision,
            } = &edge.target
            else {
                continue;
            };
            let Some(other) = active.iter().find(|record| {
                record.id == *record_id
                    && record.answers(edge.relation, revision)
                    && record.definition.established()
            }) else {
                continue;
            };
            let order = edge
                .relation
                .in_order(definition.story_time, other.definition.story_time);
            if order.is_some_and(|(before, after)| before.violates_precedence(after)) {
                findings.push(AuditFinding::InvalidPrecedence {
                    record_id: *record_id,
                    revision: revision.clone(),
                    story_time: other.definition.story_time,
                    relation_evidence: edge.evidence.clone(),
                });
            }
        }
    }
    Ok(findings)
}
