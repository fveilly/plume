use super::{
    ApprovedRecords, ChangeError, DependencyImpact, Head, Limits, TraversalCoverage, graph,
    record_head,
};
use crate::{
    Error, Project, ReferenceState, Result, RevisionBinding, Scene,
    canon::{AuditFinding, SceneRef, continuity_findings, new_chronology_findings},
    chronology,
    evidence::Evidence,
};
use narrative_core::SourceRef;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

#[derive(Debug, Serialize)]
pub struct SourceEdit {
    pub before: Option<RevisionBinding>,
    pub after: RevisionBinding,
    pub current: bool,
    pub scene_layout_resolved: bool,
    pub changed_scenes: Vec<SceneRef>,
    pub removed_scenes: Vec<SceneRef>,
    pub previous_source_approved: bool,
    pub source_approved: bool,
}

#[derive(Debug, Serialize)]
pub struct SourceEditReview {
    pub edit: SourceEdit,
    pub canon: Vec<AffectedCanon>,
    pub dependencies: DependencyImpact,
    pub dependency_coverage: TraversalCoverage,
}

#[derive(Debug, Serialize)]
pub struct AffectedCanon {
    pub record: Head,
    pub entry: serde_json::Value,
    pub affected_sources: Vec<SourceConsequence>,
    pub affected_disclosures: Vec<SceneRef>,
    pub current_supports: usize,
    pub findings: Vec<AuditFinding>,
}

#[derive(Debug, Serialize)]
pub struct SourceConsequence {
    pub source: SourceRef,
    pub state: ReferenceState,
}

impl Project {
    /// Compare committed revisions. Absolute offset changes alone leave a scene out of the scan.
    pub fn source_edit(
        &self,
        before: Option<&RevisionBinding>,
        after: &RevisionBinding,
    ) -> Result<SourceEdit> {
        let manifest = self.manifest()?;
        let chapter = manifest
            .chapters
            .iter()
            .find(|chapter| chapter.document_id == after.document_id)
            .ok_or(Error::UnknownDocument(after.document_id))?;
        let revision = chapter
            .revision(after.revision_id)
            .filter(|revision| revision.sha256 == after.sha256)
            .ok_or(ChangeError::StaleSourceEdit)?;
        let base = before
            .map(|binding| {
                if binding.document_id != after.document_id
                    || binding.revision_id == after.revision_id
                {
                    return Err(ChangeError::StaleSourceEdit);
                }
                chapter
                    .revisions
                    .iter()
                    .take_while(|item| item.id != after.revision_id)
                    .find(|item| item.id == binding.revision_id && item.sha256 == binding.sha256)
                    .ok_or(ChangeError::StaleSourceEdit)
            })
            .transpose()?;
        let current = if chapter
            .latest()
            .is_some_and(|latest| latest.id == revision.id)
        {
            match self.require_current(chapter, revision) {
                Ok(()) => true,
                Err(Error::UnindexedChapter(_)) => false,
                Err(Error::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => {
                    false
                }
                Err(error) => return Err(error),
            }
        } else {
            false
        };
        let old_scenes: BTreeMap<_, _> = base
            .into_iter()
            .flat_map(|base| &base.scenes)
            .map(|scene| (scene.id, scene))
            .collect();
        let changed_scenes = revision
            .scenes
            .iter()
            .filter(|scene| {
                old_scenes
                    .get(&scene.id)
                    .is_none_or(|old| !same_scene(old, scene))
            })
            .map(|scene| SceneRef {
                scene_id: scene.id,
                source: after.clone(),
            })
            .collect();
        let current_ids: BTreeSet<_> = revision.scenes.iter().map(|scene| scene.id).collect();
        let removed_scenes = before
            .into_iter()
            .flat_map(|binding| {
                base.into_iter()
                    .flat_map(|base| &base.scenes)
                    .filter(|scene| !current_ids.contains(&scene.id))
                    .map(|scene| SceneRef {
                        scene_id: scene.id,
                        source: binding.clone(),
                    })
            })
            .collect();
        let previous_source_approved = base
            .map(|base| self.source_approval_for(after.document_id, base))
            .transpose()?
            .flatten()
            .is_some();
        Ok(SourceEdit {
            before: before.cloned(),
            after: after.clone(),
            current,
            scene_layout_resolved: revision.scene_layout_resolved(),
            changed_scenes,
            removed_scenes,
            previous_source_approved,
            source_approved: current
                && self
                    .source_approval_for(after.document_id, revision)?
                    .is_some(),
        })
    }

    /// Restricted local review for the exact accepted source edit.
    pub fn review_source_edit(
        &self,
        before: Option<&RevisionBinding>,
        after: &RevisionBinding,
    ) -> Result<SourceEditReview> {
        let _lock = self.lock()?;
        let project = self.reopen()?;
        let edit = project.source_edit(before, after)?;
        if !edit.current {
            return Err(ChangeError::StaleSourceEdit.into());
        }
        let scene_ids: BTreeSet<_> = edit
            .changed_scenes
            .iter()
            .chain(&edit.removed_scenes)
            .map(|scene| scene.scene_id)
            .collect();
        let manifest = project.manifest()?;
        let blocks: BTreeSet<Uuid> = manifest
            .chapters
            .iter()
            .filter(|chapter| chapter.document_id == after.document_id)
            .flat_map(|chapter| {
                before
                    .and_then(|binding| chapter.revision(binding.revision_id))
                    .into_iter()
                    .chain(chapter.revision(after.revision_id))
            })
            .flat_map(|revision| &revision.scenes)
            .filter(|scene| scene_ids.contains(&scene.id))
            .flat_map(|scene| &scene.blocks)
            .map(|block| block.id)
            .collect();
        let records = ApprovedRecords::read(&project)?;
        let mut evidence = Evidence::at_manifest(&project, manifest);
        let conflicts = chronology::Records::read(&records.canon, |_| None, &mut evidence)?
            .confirmed_conflicts()
            .conflicts;
        let mut canon = Vec::new();
        for record in &records.canon {
            let definition = &record.definition;
            let affected_sources = definition
                .sources()
                .filter(|source| {
                    source.document_id == after.document_id && blocks.contains(&source.block_id)
                })
                .map(|source| {
                    Ok(SourceConsequence {
                        source: source.clone(),
                        state: evidence.state(source)?,
                    })
                })
                .collect::<Result<Vec<_>>>()?;
            let affected_disclosures: Vec<_> = definition
                .disclosure_scenes()
                .filter(|scene| {
                    scene.source.document_id == after.document_id
                        && scene_ids.contains(&scene.scene_id)
                })
                .cloned()
                .collect();
            if affected_sources.is_empty() && affected_disclosures.is_empty() {
                continue;
            }
            let mut current_supports = 0;
            for source in &definition.evidence {
                current_supports += usize::from(evidence.state(source)? == ReferenceState::Current);
            }
            let mut findings = continuity_findings(record, &records.canon, &mut evidence)?;
            new_chronology_findings(record.id, &conflicts, &mut findings);
            canon.push(AffectedCanon {
                record: record_head(record),
                entry: serde_json::to_value(&definition.entry)?,
                affected_sources,
                affected_disclosures,
                current_supports,
                findings,
            });
        }
        let (dependencies, dependency_coverage) = graph::review(
            &project,
            &records,
            &project.approved_facts()?,
            canon.iter().map(|impact| impact.record.node),
            Limits::default(),
        )?;
        let chapter = project.chapter_by_id(after.document_id)?;
        if RevisionBinding::new(after.document_id, chapter.revision()) != *after {
            return Err(ChangeError::StaleSourceEdit.into());
        }
        Ok(SourceEditReview {
            edit,
            canon,
            dependencies,
            dependency_coverage,
        })
    }
}

fn same_scene(left: &Scene, right: &Scene) -> bool {
    left.blocks
        .iter()
        .map(|block| (block.id, block.kind, &block.sha256))
        .eq(right
            .blocks
            .iter()
            .map(|block| (block.id, block.kind, &block.sha256)))
}
