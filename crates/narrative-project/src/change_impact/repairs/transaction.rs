use super::{AuthorityPins, RepairError, Stage, StageStatus, selected_patches, validated_status};
use crate::{
    Manifest, Project, Result, Revision, RevisionBinding, check_metadata_size, check_version,
    json_bytes,
    manuscript::{clear_journal, latest, working_hash},
    storage,
};
use crate::{
    ReferenceState,
    canon::{CanonRepairBinding, CanonRepairEdit, RepairCanonHistory, ScenePositions, SceneRef},
    catalog::{
        EntityRepairBinding, EntityRepairEdit, EntityRepairSource, RepairCatalog,
        ReviewedEntityCandidate,
    },
    change_impact::{ApprovedRecords, Head, Mutation, Node, entity_revision},
    decision::{DecisionRepairBinding, DecisionRepairEdit, RepairDecisionRegistry},
    evidence::Evidence,
};
use narrative_core::{ContentHash, SCHEMA_VERSION, SourceRef};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};
use uuid::Uuid;

#[cfg(test)]
mod tests;

const JOURNAL: &str = ".narrative/pending-repairs.json";

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum TransactionKind {
    Commit,
    Revert { commit_sha256: ContentHash },
}

impl TransactionKind {
    fn suffix(&self) -> &'static str {
        match self {
            Self::Commit => ".commit.json",
            Self::Revert { .. } => ".revert.json",
        }
    }
}

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Transaction {
    pub schema_version: u32,
    pub project_id: Uuid,
    pub transaction_id: Uuid,
    pub stage_sha256: ContentHash,
    pub change_sha256: ContentHash,
    pub operation: TransactionKind,
    pub author: String,
    pub chapters: Vec<TransactionChapter>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decisions: Vec<DecisionRepairBinding>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub entities: Vec<EntityRepairBinding>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub canon: Vec<CanonRepairBinding>,
}

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TransactionChapter {
    pub before: RevisionBinding,
    pub after: RevisionBinding,
}

#[derive(Debug, Serialize)]
pub struct TransactionView {
    pub receipt_sha256: ContentHash,
    pub transaction: Transaction,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Pending {
    base_manifest: ContentHash,
    result_manifest: ContentHash,
    revisions: Vec<Revision>,
    inputs: BTreeMap<String, Option<ContentHash>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    decisions: Option<RepairDecisionRegistry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    catalog: Option<RepairCatalog>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    canon: Vec<RepairCanonHistory>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    revert_heads: Option<Vec<Head>>,
    transaction: Transaction,
}

#[derive(Clone, Copy, PartialEq)]
enum Activation {
    Manuscript,
    Decisions,
    Worldbuilding,
}

#[derive(PartialEq)]
struct AuthorityPhases {
    decisions: bool,
    catalog: bool,
    canon: BTreeSet<Uuid>,
}

impl AuthorityPhases {
    fn published(&self, node: Node) -> bool {
        match node {
            Node::Entity(_) => self.catalog,
            Node::Decision(_) => self.decisions,
            Node::Record(id) => self.canon.contains(&id),
            // Facts are approved apart from a repair, against their own review binding.
            Node::Fact(_) => false,
        }
    }
}

impl Transaction {
    fn authority_count(&self) -> usize {
        self.decisions.len() + self.entities.len() + self.canon.len()
    }

    fn authority_changes(&self) -> impl Iterator<Item = (Head, Head, Option<Mutation>)> + '_ {
        let change = |node, before, after, candidate| {
            (
                Head {
                    node,
                    revision: before,
                },
                Head {
                    node,
                    revision: after,
                },
                candidate,
            )
        };
        self.decisions
            .iter()
            .map(move |item| {
                change(
                    Node::Decision(item.decision_id),
                    item.before.clone(),
                    item.after.clone(),
                    item.reviewed_candidate
                        .clone()
                        .map(|revision| Mutation::Decision {
                            decision_id: item.decision_id,
                            revision,
                        }),
                )
            })
            .chain(self.entities.iter().map(move |item| {
                change(
                    Node::Entity(item.entity_id),
                    entity_revision(&item.before),
                    entity_revision(&item.after),
                    item.reviewed_candidate
                        .as_ref()
                        .map(|reviewed| Mutation::Entity {
                            candidate_id: reviewed.id,
                            revision: reviewed.revision.clone(),
                        }),
                )
            }))
            .chain(self.canon.iter().map(move |item| {
                change(
                    Node::Record(item.record_id),
                    item.before.clone(),
                    item.after.clone(),
                    item.reviewed_candidate
                        .clone()
                        .map(|revision| Mutation::Canon {
                            record_id: item.record_id,
                            revision,
                        }),
                )
            }))
    }
}

#[derive(Default)]
struct AuthorityEdits {
    decisions: Vec<DecisionRepairEdit>,
    entities: Vec<EntityRepairEdit>,
    canon: Vec<CanonRepairEdit>,
}

struct PreparedAuthority {
    decision_registry: Option<RepairDecisionRegistry>,
    catalog: Option<RepairCatalog>,
    canon_histories: Vec<RepairCanonHistory>,
    decisions: Vec<DecisionRepairBinding>,
    entities: Vec<EntityRepairBinding>,
    canon: Vec<CanonRepairBinding>,
}

impl Project {
    /// Publish the exact staged manuscript repairs after the author accepts the open issues.
    pub fn commit_repairs(
        &self,
        hash: &ContentHash,
        author: &str,
        accept_open_issues: bool,
    ) -> Result<TransactionView> {
        self.commit_repair_scope(hash, author, accept_open_issues, Activation::Manuscript)
    }

    pub fn commit_repairs_with_decisions(
        &self,
        hash: &ContentHash,
        author: &str,
        accept_open_issues: bool,
    ) -> Result<TransactionView> {
        self.commit_repair_scope(hash, author, accept_open_issues, Activation::Decisions)
    }

    pub fn commit_repairs_with_worldbuilding(
        &self,
        hash: &ContentHash,
        author: &str,
        accept_open_issues: bool,
    ) -> Result<TransactionView> {
        self.commit_repair_scope(hash, author, accept_open_issues, Activation::Worldbuilding)
    }

    fn commit_repair_scope(
        &self,
        hash: &ContentHash,
        author: &str,
        accept_open_issues: bool,
        activation: Activation,
    ) -> Result<TransactionView> {
        let author = author.trim();
        if author.is_empty() || !accept_open_issues {
            return Err(RepairError::CommitRefused.into());
        }
        let _lock = self.lock()?;
        let project = self.reopen()?;
        let stage = project.read_repair_stage(hash)?;
        if let Some(receipt) = project.read_repair_receipt(hash, ".commit.json")? {
            let has_metadata =
                !receipt.transaction.entities.is_empty() || !receipt.transaction.canon.is_empty();
            let has_decisions = !receipt.transaction.decisions.is_empty();
            let matches = match activation {
                Activation::Manuscript => !has_decisions && !has_metadata,
                Activation::Decisions => has_decisions && !has_metadata,
                Activation::Worldbuilding => has_decisions || has_metadata,
            };
            if !matches {
                return Err(RepairError::ActivationMismatch.into());
            }
            return Ok(receipt);
        }
        let pending = project.prepare_repair_commit(hash, stage, author, activation)?;
        project.install_repair_journal(&pending)?;
        project.finish_repair_journal(pending)
    }

    /// Restore the exact pre-commit manuscript snapshots as new revisions.
    pub fn revert_repairs(
        &self,
        stage: &ContentHash,
        expected_commit: &ContentHash,
        author: &str,
    ) -> Result<TransactionView> {
        let author = author.trim();
        if author.is_empty() {
            return Err(RepairError::CommitRefused.into());
        }
        let _lock = self.lock()?;
        let project = self.reopen()?;
        let (Some(commit), revert) = project.repair_receipts(stage)? else {
            return Err(RepairError::ReceiptMismatch.into());
        };
        if commit.receipt_sha256 != *expected_commit {
            return Err(RepairError::ReceiptMismatch.into());
        }
        if let Some(receipt) = revert {
            return Ok(receipt);
        }
        let pending = project.prepare_repair_revert(commit, author)?;
        project.install_repair_journal(&pending)?;
        project.finish_repair_journal(pending)
    }

    pub fn recover_repair_transaction(&self) -> Result<Option<TransactionView>> {
        let _lock = self.lock_with_pending_repair()?;
        self.reopen()?.recover_repair_locked()
    }

    pub(crate) fn require_no_repair_transaction(&self) -> Result<()> {
        if self.has_pending_import()? {
            return Err(crate::merge::MergeError::Interrupted.into());
        }
        if storage::metadata(&self.checked_file_path(JOURNAL)?)?.is_some() {
            return Err(RepairError::PendingTransaction.into());
        }
        Ok(())
    }

    pub(crate) fn recover_repair_locked(&self) -> Result<Option<TransactionView>> {
        let path = self.checked_file_path(JOURNAL)?;
        if storage::metadata(&path)?.is_none() {
            return Ok(None);
        }
        let pending: Pending =
            serde_json::from_slice(&storage::read(&path, storage::MAX_METADATA_BYTES)?)?;
        self.whole().finish_repair_journal(pending).map(Some)
    }

    pub(super) fn repair_receipts(
        &self,
        stage: &ContentHash,
    ) -> Result<(Option<TransactionView>, Option<TransactionView>)> {
        let commit = self.read_repair_receipt(stage, ".commit.json")?;
        let revert = self.read_repair_receipt(stage, ".revert.json")?;
        if let Some(revert) = &revert {
            let TransactionKind::Revert { commit_sha256 } = &revert.transaction.operation else {
                return Err(RepairError::CorruptStage.into());
            };
            if commit
                .as_ref()
                .is_none_or(|commit| &commit.receipt_sha256 != commit_sha256)
            {
                return Err(RepairError::CorruptStage.into());
            }
        }
        Ok((commit, revert))
    }

    fn read_repair_receipt(
        &self,
        stage: &ContentHash,
        suffix: &str,
    ) -> Result<Option<TransactionView>> {
        let path = self.repair_path(stage, suffix)?;
        if storage::metadata(&path)?.is_none() {
            return Ok(None);
        }
        let bytes = storage::read(&path, storage::MAX_METADATA_BYTES)?;
        let transaction: Transaction = serde_json::from_slice(&bytes)?;
        self.validate_repair_receipt(&transaction)?;
        if transaction.stage_sha256 != *stage || transaction.operation.suffix() != suffix {
            return Err(RepairError::CorruptStage.into());
        }
        Ok(Some(TransactionView {
            receipt_sha256: ContentHash::of(&bytes),
            transaction,
        }))
    }

    fn validate_repair_receipt(&self, receipt: &Transaction) -> Result<()> {
        check_version("grouped repair transaction", receipt.schema_version)?;
        let documents: BTreeSet<_> = receipt
            .chapters
            .iter()
            .map(|chapter| chapter.before.document_id)
            .collect();
        let decisions: BTreeSet<_> = receipt
            .decisions
            .iter()
            .map(|binding| binding.decision_id)
            .collect();
        let entities: BTreeSet<_> = receipt
            .entities
            .iter()
            .map(|binding| binding.entity_id)
            .collect();
        let canon: BTreeSet<_> = receipt
            .canon
            .iter()
            .map(|binding| binding.record_id)
            .collect();
        if receipt.project_id != self.config().project_id
            || receipt.author.trim().is_empty()
            || documents.is_empty()
            || documents.len() != receipt.chapters.len()
            || decisions.len() != receipt.decisions.len()
            || entities.len() != receipt.entities.len()
            || canon.len() != receipt.canon.len()
            || receipt.canon.iter().any(|binding| {
                binding.before.id == binding.after.id
                    || binding.reviewed_candidate.is_some()
                        != (receipt.operation == TransactionKind::Commit)
            })
            || receipt.entities.iter().any(|binding| {
                binding.before.id == binding.after.id
                    || binding.reviewed_candidate.is_some()
                        != (receipt.operation == TransactionKind::Commit)
            })
            || receipt.decisions.iter().any(|binding| {
                binding.before.id == binding.after.id
                    || binding.reviewed_candidate.is_some()
                        != (receipt.operation == TransactionKind::Commit)
            })
            || receipt.chapters.iter().any(|entry| {
                entry.before.document_id != entry.after.document_id
                    || entry.before.revision_id == entry.after.revision_id
                    || entry.before.sha256 == entry.after.sha256
            })
        {
            return Err(RepairError::CorruptStage.into());
        }
        Ok(())
    }

    fn prepare_repair_commit(
        &self,
        hash: &ContentHash,
        stage: Stage,
        author: &str,
        activation: Activation,
    ) -> Result<Pending> {
        if validated_status(&stage) != StageStatus::ValidatedWithOpenIssues
            || self.cancelled_repairs(hash)?
        {
            return Err(RepairError::CommitRefused.into());
        }
        let preview = self.review_change_impact_locked(&stage.request.change_sha256)?;
        if preview.status != crate::change_impact::ReviewStatus::NeedsReview {
            return Err(RepairError::StaleImpact.into());
        }
        let mut edits = AuthorityEdits::default();
        if activation != Activation::Manuscript {
            for overlay in &preview.report.overlay {
                match (&overlay.active.node, &overlay.candidate) {
                    (
                        Node::Decision(id),
                        Mutation::Decision {
                            decision_id,
                            revision,
                        },
                    ) if id == decision_id => {
                        edits.decisions.push(DecisionRepairEdit {
                            id: *id,
                            before: overlay.active.revision.clone(),
                            definition: revision.clone(),
                            activate_candidate: true,
                        });
                    }
                    (
                        Node::Entity(id),
                        Mutation::Entity {
                            candidate_id,
                            revision,
                        },
                    ) if activation == Activation::Worldbuilding => {
                        edits.entities.push(EntityRepairEdit {
                            id: *id,
                            before: crate::CatalogRevision {
                                id: overlay.active.revision.id,
                                sha256: overlay.active.revision.sha256.clone(),
                            },
                            source: EntityRepairSource::Candidate(ReviewedEntityCandidate {
                                id: *candidate_id,
                                revision: revision.clone(),
                            }),
                        });
                    }
                    (
                        Node::Record(id),
                        Mutation::Canon {
                            record_id,
                            revision,
                        },
                    ) if id == record_id && activation == Activation::Worldbuilding => {
                        edits.canon.push(CanonRepairEdit {
                            id: *id,
                            before: overlay.active.revision.clone(),
                            definition: revision.clone(),
                            activate_candidate: true,
                        });
                    }
                    _ => return Err(RepairError::DecisionActivationScope.into()),
                }
            }
        }
        let manifest = self.manifest()?;
        let mut patches = selected_patches(stage.request.groups.iter());
        let mut revisions = Vec::new();
        let mut chapters = Vec::new();
        for expected in &stage.chapters {
            let document = expected.base.document_id;
            let chapter = manifest
                .chapters
                .iter()
                .find(|chapter| chapter.document_id == document)
                .ok_or(RepairError::CorruptStage)?;
            let base = latest(chapter)?;
            if expected.base != RevisionBinding::new(document, base)
                || expected.file_name != chapter.file_name
            {
                return Err(RepairError::StaleImpact.into());
            }
            let patches = patches.remove(&document).ok_or(RepairError::CorruptStage)?;
            let draft = self.render_repair_draft(chapter, base, &patches)?;
            let revision = self.new_revision(
                &draft.text,
                Some(base.id),
                draft.scenes,
                draft.diagnostics,
                draft.manual_scene_starts,
            )?;
            if revision.sha256 != expected.result_sha256 {
                return Err(RepairError::CorruptStage.into());
            }
            self.save_repair_snapshot(&revision, draft.text.as_bytes())?;
            chapters.push(TransactionChapter {
                before: expected.base.clone(),
                after: RevisionBinding::new(document, &revision),
            });
            revisions.push(revision);
        }
        if !patches.is_empty() {
            return Err(RepairError::CorruptStage.into());
        }
        let authority =
            self.prepare_repair_authority(&manifest, &chapters, &revisions, edits, author)?;
        if self
            .review_change_impact_locked(&stage.request.change_sha256)?
            .status
            != crate::change_impact::ReviewStatus::NeedsReview
        {
            return Err(RepairError::StaleImpact.into());
        }
        let transaction = Transaction {
            schema_version: SCHEMA_VERSION,
            project_id: self.config().project_id,
            transaction_id: Uuid::new_v4(),
            stage_sha256: hash.clone(),
            change_sha256: stage.request.change_sha256,
            operation: TransactionKind::Commit,
            author: author.into(),
            chapters,
            decisions: authority.decisions,
            entities: authority.entities,
            canon: authority.canon,
        };
        self.prepare_repair_journal(
            manifest,
            revisions,
            transaction,
            authority.decision_registry,
            authority.catalog,
            authority.canon_histories,
        )
    }

    fn prepare_repair_revert(&self, commit: TransactionView, author: &str) -> Result<Pending> {
        self.require_single_repair_journal()?;
        let manifest = self.manifest()?;
        let mut chapters = Vec::new();
        let mut revisions = Vec::new();
        for committed in &commit.transaction.chapters {
            let document = committed.after.document_id;
            let chapter = manifest
                .chapters
                .iter()
                .find(|chapter| chapter.document_id == document)
                .ok_or(RepairError::RevertConflict(document))?;
            let current = latest(chapter)?;
            let original = chapter
                .revision(committed.before.revision_id)
                .ok_or(RepairError::RevertConflict(document))?;
            if RevisionBinding::new(document, current) != committed.after
                || RevisionBinding::new(document, original) != committed.before
                || original.scene_separator != self.config().scene_separator
                || working_hash(&self.manuscript_path(&chapter.file_name)?)?.as_ref()
                    != Some(&current.sha256)
            {
                return Err(RepairError::RevertConflict(document).into());
            }
            let protected = self.protected_blocks(document, current)?;
            Self::verify_passage_locks(&protected, &original.scenes)?;
            let source = self.load_snapshot(original)?;
            let mut revision = self.new_revision(
                &source,
                Some(current.id),
                original.scenes.clone(),
                original.identity_diagnostics.clone(),
                original.manual_scene_starts.clone(),
            )?;
            revision.restored_from_revision_id = Some(original.id);
            self.save_repair_snapshot(&revision, source.as_bytes())?;
            chapters.push(TransactionChapter {
                before: committed.after.clone(),
                after: RevisionBinding::new(document, &revision),
            });
            revisions.push(revision);
        }
        let decisions = commit
            .transaction
            .decisions
            .iter()
            .map(|binding| DecisionRepairEdit {
                id: binding.decision_id,
                before: binding.after.clone(),
                definition: binding.before.clone(),
                activate_candidate: false,
            })
            .collect();
        let entities = commit
            .transaction
            .entities
            .iter()
            .map(|binding| EntityRepairEdit {
                id: binding.entity_id,
                before: binding.after.clone(),
                source: EntityRepairSource::Restore(binding.before.clone()),
            })
            .collect();
        let canon = commit
            .transaction
            .canon
            .iter()
            .map(|binding| CanonRepairEdit {
                id: binding.record_id,
                before: binding.after.clone(),
                definition: binding.before.clone(),
                activate_candidate: false,
            })
            .collect();
        let authority = self.prepare_repair_authority(
            &manifest,
            &chapters,
            &revisions,
            AuthorityEdits {
                decisions,
                entities,
                canon,
            },
            author,
        )?;
        let transaction = Transaction {
            schema_version: SCHEMA_VERSION,
            project_id: self.config().project_id,
            transaction_id: Uuid::new_v4(),
            stage_sha256: commit.transaction.stage_sha256,
            change_sha256: commit.transaction.change_sha256,
            operation: TransactionKind::Revert {
                commit_sha256: commit.receipt_sha256,
            },
            author: author.into(),
            chapters,
            decisions: authority.decisions,
            entities: authority.entities,
            canon: authority.canon,
        };
        self.prepare_repair_journal(
            manifest,
            revisions,
            transaction,
            authority.decision_registry,
            authority.catalog,
            authority.canon_histories,
        )
    }

    fn prepare_repair_authority(
        &self,
        manifest: &Manifest,
        chapters: &[TransactionChapter],
        revisions: &[Revision],
        edits: AuthorityEdits,
        author: &str,
    ) -> Result<PreparedAuthority> {
        let mut pins = AuthorityPins::new(
            edits
                .entities
                .iter()
                .map(|edit| {
                    (
                        Node::Entity(edit.id),
                        entity_revision(edit.definition_base()),
                    )
                })
                .chain(edits.decisions.iter().map(|edit| {
                    (
                        Node::Decision(edit.id),
                        if edit.activate_candidate {
                            &edit.before
                        } else {
                            &edit.definition
                        }
                        .clone(),
                    )
                }))
                .chain(edits.canon.iter().map(|edit| {
                    (
                        Node::Record(edit.id),
                        if edit.activate_candidate {
                            &edit.before
                        } else {
                            &edit.definition
                        }
                        .clone(),
                    )
                }))
                .collect(),
        );
        let mut rebind = self.repair_evidence_rebinder(manifest, chapters, revisions);
        let (catalog, entities) = if edits.entities.is_empty() {
            (None, Vec::new())
        } else {
            let (catalog, entities) = self.prepare_repair_catalog(edits.entities, &mut rebind)?;
            (Some(catalog), entities)
        };
        for binding in &entities {
            pins.record(
                Node::Entity(binding.entity_id),
                entity_revision(&binding.after),
            );
        }
        let (decision_registry, decisions) = if edits.decisions.is_empty() {
            (None, Vec::new())
        } else {
            let (registry, decisions) =
                self.prepare_repair_decisions(edits.decisions, &mut pins, author, &mut rebind)?;
            (Some(registry), decisions)
        };
        let (canon_histories, canon) = if edits.canon.is_empty() {
            (Vec::new(), Vec::new())
        } else {
            let mut prospective = manifest.clone();
            apply_repair_chapters(&mut prospective, chapters.iter().zip(revisions))
                .ok_or(RepairError::CorruptStage)?;
            let staged = || chapters.iter().map(|chapter| chapter.after.document_id);
            let mut evidence =
                Evidence::at_manifest(self, prospective.clone()).with_staged_documents(staged());
            let mut positions = ScenePositions::at_manifest(self, prospective, staged());
            self.prepare_repair_canon(
                edits.canon,
                &mut pins,
                author,
                &mut rebind,
                |anchor| {
                    let Some((entry, target)) = chapters
                        .iter()
                        .zip(revisions)
                        .find(|(entry, _)| entry.before.document_id == anchor.source.document_id)
                    else {
                        return Ok(anchor.clone());
                    };
                    let invalid = || RepairError::SceneRebind(anchor.scene_id);
                    let source_id = target
                        .restored_from_revision_id
                        .or(target.parent_revision_id)
                        .ok_or_else(invalid)?;
                    let source = manifest
                        .chapters
                        .iter()
                        .find(|chapter| chapter.document_id == anchor.source.document_id)
                        .and_then(|chapter| chapter.revision(source_id))
                        .ok_or_else(invalid)?;
                    if anchor.source != RevisionBinding::new(entry.before.document_id, source)
                        || !source.scene_layout_resolved()
                        || !target.scene_layout_resolved()
                        || !source
                            .scenes
                            .iter()
                            .any(|scene| scene.id == anchor.scene_id)
                        || !target
                            .scenes
                            .iter()
                            .any(|scene| scene.id == anchor.scene_id)
                    {
                        return Err(invalid().into());
                    }
                    Ok(SceneRef {
                        source: entry.after.clone(),
                        scene_id: anchor.scene_id,
                    })
                },
                (&mut evidence, &mut positions),
            )?
        };
        Ok(PreparedAuthority {
            decision_registry,
            catalog,
            canon_histories,
            decisions,
            entities,
            canon,
        })
    }

    fn repair_evidence_rebinder<'a>(
        &'a self,
        manifest: &'a Manifest,
        chapters: &'a [TransactionChapter],
        revisions: &'a [Revision],
    ) -> impl FnMut(&SourceRef) -> Result<SourceRef> + 'a {
        let mut evidence = Evidence::at_manifest(self, manifest.clone());
        move |reference: &SourceRef| {
            let Some((_, target)) = chapters
                .iter()
                .zip(revisions)
                .find(|(entry, _)| entry.before.document_id == reference.document_id)
            else {
                return if evidence.state(reference)? == ReferenceState::Current {
                    Ok(reference.clone())
                } else {
                    Err(RepairError::EvidenceRebind(reference.block_id).into())
                };
            };
            self.rebind_repair_span(manifest, reference, target)
        }
    }

    fn rebind_repair_span(
        &self,
        manifest: &Manifest,
        reference: &SourceRef,
        target: &Revision,
    ) -> Result<SourceRef> {
        let invalid = || RepairError::EvidenceRebind(reference.block_id);
        let expected = target
            .restored_from_revision_id
            .or(target.parent_revision_id)
            .ok_or_else(invalid)?;
        let source = manifest
            .chapters
            .iter()
            .find(|chapter| chapter.document_id == reference.document_id)
            .and_then(|chapter| chapter.revision(expected))
            .filter(|revision| {
                revision.id == reference.revision_id && revision.sha256 == reference.revision_sha256
            })
            .ok_or_else(invalid)?;
        let old = source
            .scenes
            .iter()
            .flat_map(|scene| &scene.blocks)
            .find(|block| block.id == reference.block_id)
            .ok_or_else(invalid)?;
        let new = target
            .scenes
            .iter()
            .flat_map(|scene| &scene.blocks)
            .find(|block| block.id == old.id && block.sha256 == old.sha256)
            .ok_or_else(invalid)?;
        let range = reference.byte_range;
        if range.start < old.byte_range.start
            || range.end > old.byte_range.end
            || range.start >= range.end
        {
            return Err(invalid().into());
        }
        let old_bytes = self.load_snapshot(source)?;
        let new_bytes = self.load_snapshot(target)?;
        let mut rebound = target.source_ref(reference.document_id, new);
        rebound.byte_range = (new.byte_range.start + (range.start - old.byte_range.start)
            ..new.byte_range.start + (range.end - old.byte_range.start))
            .into();
        if range
            .slice(&old_bytes)
            .zip(rebound.byte_range.slice(&new_bytes))
            .is_none_or(|(before, after)| before != after)
        {
            return Err(invalid().into());
        }
        Ok(rebound)
    }

    fn save_repair_snapshot(&self, revision: &Revision, bytes: &[u8]) -> Result<()> {
        self.store_snapshot(revision, bytes)?;
        storage::sync_parent(&self.snapshot_path(&revision.sha256)?)
    }

    fn prepare_repair_journal(
        &self,
        mut manifest: Manifest,
        revisions: Vec<Revision>,
        transaction: Transaction,
        decisions: Option<RepairDecisionRegistry>,
        catalog: Option<RepairCatalog>,
        canon: Vec<RepairCanonHistory>,
    ) -> Result<Pending> {
        self.validate_repair_receipt(&transaction)?;
        let base_manifest = manifest_hash(&manifest)?;
        let revert_heads = if transaction.operation != TransactionKind::Commit
            && transaction.authority_count() != 0
        {
            Some(ApprovedRecords::read(self)?.heads())
        } else {
            None
        };
        let mut pending = Pending {
            base_manifest,
            result_manifest: ContentHash::of(b""),
            revisions,
            inputs: self.impact_inputs()?,
            decisions,
            catalog,
            canon,
            revert_heads,
            transaction,
        };
        pending.apply_manifest(&mut manifest)?;
        // Refuse now what could not be published later.
        drop(self.stage_manifest(&manifest)?);
        pending.result_manifest = manifest_hash(&manifest)?;
        Ok(pending)
    }

    fn install_repair_journal(&self, pending: &Pending) -> Result<()> {
        self.require_single_repair_journal()?;
        let manifest = self.manifest()?;
        if manifest_hash(&manifest)? != pending.base_manifest {
            return Err(pending.conflict());
        }
        let paths = self.repair_paths(pending, &manifest)?;
        for (entry, path) in pending.transaction.chapters.iter().zip(&paths) {
            if working_hash(path)?.as_ref() != Some(&entry.before.sha256) {
                return Err(pending.conflict());
            }
        }
        let phases = self.repair_authority_phases(pending)?;
        if phases.catalog || phases.decisions || !phases.canon.is_empty() {
            return Err(pending.conflict());
        }
        self.verify_repair_inputs(pending, &manifest, &phases)?;
        let path = self.checked_file_path(JOURNAL)?;
        let bytes = json_bytes(pending)?;
        check_metadata_size(&path, &bytes)?;
        storage::write(&path, &bytes, false)?;
        storage::sync_parent(&path)
    }

    fn require_single_repair_journal(&self) -> Result<()> {
        if self.pending_manuscript_path()?.is_some() || self.has_rename_journal()? {
            return Err(crate::Error::MultipleWriteJournals);
        }
        Ok(())
    }

    fn repair_paths(
        &self,
        pending: &Pending,
        manifest: &Manifest,
    ) -> Result<Vec<std::path::PathBuf>> {
        pending
            .transaction
            .chapters
            .iter()
            .map(|entry| {
                let chapter = manifest
                    .chapters
                    .iter()
                    .find(|chapter| chapter.document_id == entry.before.document_id)
                    .ok_or_else(|| pending.conflict())?;
                self.manuscript_path(&chapter.file_name)
            })
            .collect()
    }

    fn finish_repair_journal(&self, pending: Pending) -> Result<TransactionView> {
        self.require_single_repair_journal()?;
        self.validate_repair_receipt(&pending.transaction)?;
        let manifest = self.read_manifest()?;
        let observed_manifest = manifest_hash(&manifest)?;
        if let Some(base) = pending.base_of(&manifest)? {
            self.publish_repair_manifest(&pending, base)?;
        } else if observed_manifest == pending.result_manifest {
            let phases = self.repair_authority_phases(&pending)?;
            if (pending.decisions.is_some() && !phases.decisions)
                || (pending.catalog.is_some() && !phases.catalog)
                || phases.canon.len() != pending.canon.len()
            {
                return Err(pending.conflict());
            }
            for (entry, revision) in pending.bound_revisions()? {
                let chapter = manifest
                    .chapters
                    .iter()
                    .find(|chapter| chapter.document_id == entry.after.document_id)
                    .ok_or_else(|| pending.conflict())?;
                if RevisionBinding::new(chapter.document_id, latest(chapter)?) != entry.after {
                    return Err(pending.conflict());
                }
                self.load_snapshot(revision)?;
            }
        } else {
            return Err(pending.conflict());
        }
        self.sync_manifests()?;
        let receipt = self.repair_path(
            &pending.transaction.stage_sha256,
            pending.transaction.operation.suffix(),
        )?;
        let bytes = json_bytes(&pending.transaction)?;
        self.store_impact_artifact(&receipt, &bytes)?;
        clear_journal(&self.checked_file_path(JOURNAL)?)?;
        Ok(TransactionView {
            receipt_sha256: ContentHash::of(&bytes),
            transaction: pending.transaction,
        })
    }

    fn publish_repair_manifest(&self, pending: &Pending, mut manifest: Manifest) -> Result<()> {
        let phases = self.repair_authority_phases(pending)?;
        self.verify_repair_inputs(pending, &manifest, &phases)?;
        let paths = self.repair_paths(pending, &manifest)?;
        // Validate every working file and stage every remaining replacement before publishing any.
        let mut staged = Vec::new();
        for ((entry, revision), path) in pending.bound_revisions()?.zip(&paths) {
            let source = self.load_snapshot(revision)?;
            let actual = working_hash(path)?;
            if actual.as_ref() == Some(&entry.after.sha256) {
                staged.push(None);
            } else if actual.as_ref() == Some(&entry.before.sha256) {
                staged.push(Some(storage::stage(path, source.as_bytes())?));
            } else {
                return Err(pending.conflict());
            }
        }
        pending.apply_manifest(&mut manifest)?;
        if manifest_hash(&manifest)? != pending.result_manifest {
            return Err(pending.conflict());
        }
        let staged_manifest = self.stage_manifest(&manifest)?;
        let staged_decisions = pending
            .decisions
            .as_ref()
            .filter(|_| !phases.decisions)
            .map(|registry| {
                let path = self.repair_decision_registry_path()?;
                let temp = storage::stage(&path, registry.json.as_bytes())?;
                Ok::<_, crate::Error>((path, temp, &registry.before))
            })
            .transpose()?;
        let staged_catalog = pending
            .catalog
            .as_ref()
            .filter(|_| !phases.catalog)
            .map(|catalog| {
                let path = self.repair_catalog_path()?;
                let temp = storage::stage(&path, catalog.json.as_bytes())?;
                Ok::<_, crate::Error>((path, temp, &catalog.before))
            })
            .transpose()?;
        let staged_canon = pending
            .canon
            .iter()
            .filter(|history| !phases.canon.contains(&history.id))
            .map(|history| {
                let path = self.canon_history_path(history.id)?;
                let temp = storage::stage(&path, history.json.as_bytes())?;
                Ok((path, temp, &history.before))
            })
            .collect::<Result<Vec<_>>>()?;
        for ((entry, path), temp) in pending.transaction.chapters.iter().zip(&paths).zip(staged) {
            if let Some(temp) = temp {
                if working_hash(path)?.as_ref() != Some(&entry.before.sha256) {
                    return Err(pending.conflict());
                }
                storage::publish(path, temp, true)?;
                storage::sync_parent(path)?;
            }
        }
        self.verify_repair_files(pending, &paths)?;
        let current = pending
            .base_of(&self.read_manifest()?)?
            .ok_or_else(|| pending.conflict())?;
        if self.repair_authority_phases(pending)? != phases {
            return Err(pending.conflict());
        }
        self.verify_repair_inputs(pending, &current, &phases)?;
        for (path, temp, expected) in staged_catalog
            .into_iter()
            .chain(staged_decisions)
            .chain(staged_canon)
        {
            if ContentHash::of(&storage::read(&path, storage::MAX_METADATA_BYTES)?) != *expected {
                return Err(pending.conflict());
            }
            storage::publish(&path, temp, true)?;
            storage::sync_parent(&path)?;
        }
        let published = self.repair_authority_phases(pending)?;
        if (pending.decisions.is_some() && !published.decisions)
            || (pending.catalog.is_some() && !published.catalog)
            || published.canon.len() != pending.canon.len()
        {
            return Err(pending.conflict());
        }
        staged_manifest.publish()
    }

    fn verify_repair_files(&self, pending: &Pending, paths: &[impl AsRef<Path>]) -> Result<()> {
        for (entry, path) in pending.transaction.chapters.iter().zip(paths) {
            if working_hash(path.as_ref())?.as_ref() != Some(&entry.after.sha256) {
                return Err(pending.conflict());
            }
        }
        Ok(())
    }

    fn repair_authority_phases(&self, pending: &Pending) -> Result<AuthorityPhases> {
        let decisions = match (&pending.decisions, pending.transaction.decisions.is_empty()) {
            (None, true) => false,
            (Some(registry), false) => self
                .repair_decision_registry_phase(registry, &pending.transaction.decisions)?
                .ok_or_else(|| pending.conflict())?,
            _ => return Err(pending.conflict()),
        };
        let catalog = match (&pending.catalog, pending.transaction.entities.is_empty()) {
            (None, true) => false,
            (Some(catalog), false) => self
                .repair_catalog_phase(catalog, &pending.transaction.entities)?
                .ok_or_else(|| pending.conflict())?,
            _ => return Err(pending.conflict()),
        };
        if pending.canon.len() != pending.transaction.canon.len() {
            return Err(pending.conflict());
        }
        let mut canon = BTreeSet::new();
        for (prepared, binding) in pending.canon.iter().zip(&pending.transaction.canon) {
            let (published, _) = self.repair_canon_result(prepared, binding)?;
            if published.ok_or_else(|| pending.conflict())? {
                canon.insert(prepared.id);
            }
        }
        Ok(AuthorityPhases {
            decisions,
            catalog,
            canon,
        })
    }

    fn verify_repair_inputs(
        &self,
        pending: &Pending,
        manifest: &Manifest,
        phases: &AuthorityPhases,
    ) -> Result<()> {
        if self.impact_inputs()? != pending.inputs {
            return Err(pending.conflict());
        }
        let metadata_count = pending.transaction.authority_count();
        if metadata_count != 0 {
            let mut prospective = manifest.clone();
            pending.apply_manifest(&mut prospective)?;
            let staged = || {
                pending
                    .transaction
                    .chapters
                    .iter()
                    .map(|chapter| chapter.after.document_id)
            };
            let mut evidence =
                Evidence::at_manifest(self, prospective.clone()).with_staged_documents(staged());
            let references = pending
                .transaction
                .decisions
                .iter()
                .map(|binding| self.repair_decision_evidence(binding))
                .chain(
                    pending
                        .transaction
                        .entities
                        .iter()
                        .map(|binding| self.repair_entity_evidence(binding)),
                );
            for group in references {
                for reference in group? {
                    if evidence.state(&reference)? != ReferenceState::Current {
                        return Err(pending.conflict());
                    }
                }
            }
            if !pending.canon.is_empty() {
                let mut positions = ScenePositions::at_manifest(self, prospective, staged());
                for (prepared, binding) in pending.canon.iter().zip(&pending.transaction.canon) {
                    let (_, result) = self.repair_canon_result(prepared, binding)?;
                    for reference in result.definition.sources() {
                        if evidence.state(reference)? != ReferenceState::Current {
                            return Err(pending.conflict());
                        }
                    }
                    for scene in result.definition.disclosure_scenes() {
                        if positions.scene(scene)?.is_none() {
                            return Err(pending.conflict());
                        }
                    }
                }
            }
        }
        if pending.transaction.operation != TransactionKind::Commit {
            if let Some(expected) = &pending.revert_heads
                && self.repair_base_heads(pending, phases)? != *expected
            {
                return Err(pending.conflict());
            }
            return Ok(());
        }
        let report = self.read_impact_report(&pending.transaction.change_sha256)?;
        if report.base.indexed_manifest_sha256 != pending.base_manifest
            || report.base.inputs != pending.inputs
            || self.repair_base_heads(pending, phases)? != report.base.active_heads
            || (metadata_count != 0 && report.overlay.len() != metadata_count)
        {
            return Err(pending.conflict());
        }
        for (before, _, candidate) in pending.transaction.authority_changes() {
            if !report.overlay.iter().any(|overlay| {
                overlay.active == before && Some(&overlay.candidate) == candidate.as_ref()
            }) {
                return Err(pending.conflict());
            }
        }
        for overlay in &report.overlay {
            if !phases.published(overlay.active.node) && !self.open_impact_candidate(overlay)? {
                return Err(pending.conflict());
            }
        }
        let affected: BTreeSet<_> = pending
            .transaction
            .chapters
            .iter()
            .map(|chapter| chapter.before.document_id)
            .collect();
        for (chapter, pinned) in manifest.chapters.iter().zip(&report.base.chapters) {
            if !affected.contains(&chapter.document_id)
                && working_hash(&self.manuscript_path(&chapter.file_name)?)?
                    != pinned.working_sha256
            {
                return Err(pending.conflict());
            }
        }
        Ok(())
    }

    fn repair_base_heads(&self, pending: &Pending, phases: &AuthorityPhases) -> Result<Vec<Head>> {
        let mut heads = ApprovedRecords::read(self)?.heads();
        for (before, after, _) in pending.transaction.authority_changes() {
            let observed = if phases.published(after.node) {
                &after
            } else {
                &before
            };
            let head = heads
                .iter_mut()
                .find(|head| *head == observed)
                .ok_or_else(|| pending.conflict())?;
            *head = before;
        }
        Ok(heads)
    }
}

impl Pending {
    fn conflict(&self) -> crate::Error {
        RepairError::RecoveryConflict(self.transaction.transaction_id).into()
    }

    fn bound_revisions(&self) -> Result<impl Iterator<Item = (&TransactionChapter, &Revision)>> {
        if self.revisions.len() != self.transaction.chapters.len() {
            return Err(self.conflict());
        }
        let pairs = self.transaction.chapters.iter().zip(&self.revisions);
        if pairs.clone().any(|(entry, revision)| {
            RevisionBinding::new(entry.after.document_id, revision) != entry.after
                || revision.parent_revision_id != Some(entry.before.revision_id)
        }) {
            return Err(self.conflict());
        }
        Ok(pairs)
    }

    /// The history before this transaction, when `observed` is that history or
    /// one where only some books of a saga were replaced: an interruption can
    /// fall between two of their files. `None` once the transaction is complete.
    fn base_of(&self, observed: &Manifest) -> Result<Option<Manifest>> {
        let hash = manifest_hash(observed)?;
        if hash == self.base_manifest {
            return Ok(Some(observed.clone()));
        }
        if hash == self.result_manifest {
            return Ok(None);
        }
        let mut base = observed.clone();
        for revision in &self.revisions {
            for chapter in &mut base.chapters {
                if chapter.latest().is_some_and(|last| last.id == revision.id) {
                    chapter.revisions.pop();
                }
            }
        }
        Ok((manifest_hash(&base)? == self.base_manifest).then_some(base))
    }

    fn apply_manifest(&self, manifest: &mut Manifest) -> Result<()> {
        apply_repair_chapters(manifest, self.bound_revisions()?).ok_or_else(|| self.conflict())
    }
}

fn apply_repair_chapters<'a>(
    manifest: &mut Manifest,
    chapters: impl Iterator<Item = (&'a TransactionChapter, &'a Revision)>,
) -> Option<()> {
    for (entry, revision) in chapters {
        let chapter = manifest
            .chapters
            .iter_mut()
            .find(|chapter| chapter.document_id == entry.before.document_id)?;
        if RevisionBinding::new(chapter.document_id, chapter.latest()?) != entry.before
            || chapter.revision(revision.id).is_some()
        {
            return None;
        }
        chapter.revisions.push(revision.clone());
    }
    Some(())
}

fn manifest_hash(manifest: &Manifest) -> Result<ContentHash> {
    Ok(ContentHash::of(&serde_json::to_vec(manifest)?))
}
