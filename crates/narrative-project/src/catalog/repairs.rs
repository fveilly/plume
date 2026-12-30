use super::{
    CANDIDATES, CATALOG, CandidateStatus, Catalog, CatalogError, CatalogRevision, ENTITIES,
    parse_record, split_record,
};
use crate::{
    MAX_METADATA_BYTES, MAX_SOURCE_BYTES, Project, Result, change_impact::repairs::RepairError,
    check_metadata_size, json_bytes, storage,
};
use narrative_core::{ContentHash, SourceRef};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use uuid::Uuid;

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct EntityRepairBinding {
    pub entity_id: Uuid,
    pub before: CatalogRevision,
    pub after: CatalogRevision,
    pub reviewed_candidate: Option<ReviewedEntityCandidate>,
    pub rebound_evidence: usize,
}

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewedEntityCandidate {
    pub id: Uuid,
    pub revision: CatalogRevision,
}

pub(crate) struct EntityRepairEdit {
    pub id: Uuid,
    pub before: CatalogRevision,
    pub source: EntityRepairSource,
}

pub(crate) enum EntityRepairSource {
    Candidate(ReviewedEntityCandidate),
    Restore(CatalogRevision),
}

impl EntityRepairEdit {
    pub(crate) fn definition_base(&self) -> &CatalogRevision {
        match &self.source {
            EntityRepairSource::Candidate(_) => &self.before,
            EntityRepairSource::Restore(original) => original,
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RepairCatalog {
    pub before: ContentHash,
    pub after: ContentHash,
    pub json: String,
}

impl Project {
    pub(crate) fn prepare_repair_catalog(
        &self,
        edits: Vec<EntityRepairEdit>,
        mut rebind: impl FnMut(&SourceRef) -> Result<SourceRef>,
    ) -> Result<(RepairCatalog, Vec<EntityRepairBinding>)> {
        let path = self.repair_catalog_path()?;
        let before = ContentHash::of(&storage::read(&path, MAX_METADATA_BYTES)?);
        let mut catalog = self.read_catalog()?;
        let mut bindings = Vec::new();
        for edit in edits {
            catalog.require_base(edit.id, Some(&edit.before))?;
            self.read_record(ENTITIES, edit.id, &edit.before)?;
            let (mut markdown, mut metadata, reviewed_candidate) = match edit.source {
                EntityRepairSource::Candidate(reviewed) => {
                    let candidate = catalog.candidate(reviewed.id)?;
                    candidate.require_open(reviewed.id, &reviewed.revision)?;
                    if candidate.entity_id != edit.id
                        || candidate.base.as_ref() != Some(&edit.before)
                        || reviewed.revision.sha256 == edit.before.sha256
                    {
                        return Err(CatalogError::StaleCandidate(reviewed.id).into());
                    }
                    let (markdown, metadata) =
                        self.read_record(CANDIDATES, reviewed.id, &reviewed.revision)?;
                    (markdown, metadata, Some(reviewed))
                }
                EntityRepairSource::Restore(original) => {
                    let entity = &catalog.entities[&edit.id];
                    if !entity.history.contains(&original)
                        || catalog.candidates.values().any(|candidate| {
                            candidate.entity_id == edit.id
                                && candidate.base.as_ref() == Some(&edit.before)
                                && matches!(
                                    candidate.status,
                                    CandidateStatus::Pending | CandidateStatus::Deferred
                                )
                        })
                    {
                        return Err(CatalogError::StaleEntity(edit.id).into());
                    }
                    let (markdown, metadata) = self.read_record(ENTITIES, edit.id, &original)?;
                    (markdown, metadata, None)
                }
            };
            let mut rebound_evidence = 0;
            let mut seen = std::collections::HashSet::new();
            for reference in &mut metadata.evidence {
                let updated = rebind(reference)?;
                if !seen.insert((
                    updated.document_id,
                    updated.block_id,
                    updated.byte_range.start,
                    updated.byte_range.end,
                )) {
                    return Err(CatalogError::DuplicateEvidence(updated.block_id).into());
                }
                rebound_evidence += usize::from(updated != *reference);
                *reference = updated;
            }
            if rebound_evidence != 0 {
                let (_, body) = split_record(&markdown)?;
                let bom = if markdown.starts_with('\u{feff}') {
                    "\u{feff}"
                } else {
                    ""
                };
                let newline = if markdown
                    .split_once('\n')
                    .is_some_and(|(line, _)| line.ends_with('\r'))
                {
                    "\r\n"
                } else {
                    "\n"
                };
                let front_matter =
                    toml::to_string(&metadata).map_err(CatalogError::SerializeMetadata)?;
                let front_matter = front_matter.replace('\n', newline);
                markdown = format!("{bom}+++{newline}{front_matter}+++{newline}{body}");
                if parse_record(&markdown)? != metadata {
                    return Err(CatalogError::CorruptRecord(edit.before.id).into());
                }
            }
            if markdown.len() as u64 > MAX_SOURCE_BYTES {
                return Err(crate::Error::TooLarge {
                    path,
                    max_bytes: MAX_SOURCE_BYTES,
                });
            }
            let after = self.write_record(ENTITIES, edit.id, markdown.as_bytes())?;
            let entity = catalog
                .entities
                .get_mut(&edit.id)
                .expect("entity checked above");
            entity.active = after.clone();
            entity.history.push(after.clone());
            if let Some(reviewed) = &reviewed_candidate {
                let candidate = catalog
                    .candidates
                    .get_mut(&reviewed.id)
                    .expect("candidate checked above");
                candidate.status = CandidateStatus::Approved;
                candidate.approved_revision = Some(after.clone());
            }
            bindings.push(EntityRepairBinding {
                entity_id: edit.id,
                before: edit.before,
                after,
                reviewed_candidate,
                rebound_evidence,
            });
        }
        catalog.validate_history()?;
        let bytes = json_bytes(&catalog)?;
        check_metadata_size(&path, &bytes)?;
        Ok((
            RepairCatalog {
                before,
                after: ContentHash::of(&bytes),
                json: String::from_utf8(bytes).expect("JSON is UTF-8"),
            },
            bindings,
        ))
    }

    pub(crate) fn repair_catalog_path(&self) -> Result<PathBuf> {
        self.checked_file_path(CATALOG)
    }

    pub(crate) fn repair_entity_evidence(
        &self,
        binding: &EntityRepairBinding,
    ) -> Result<Vec<SourceRef>> {
        Ok(self
            .read_record(ENTITIES, binding.entity_id, &binding.after)?
            .1
            .evidence)
    }

    pub(crate) fn repair_catalog_phase(
        &self,
        prepared: &RepairCatalog,
        bindings: &[EntityRepairBinding],
    ) -> Result<Option<bool>> {
        if bindings.is_empty()
            || prepared.before == prepared.after
            || ContentHash::of(prepared.json.as_bytes()) != prepared.after
        {
            return Err(RepairError::CorruptStage.into());
        }
        let result: Catalog = serde_json::from_str(&prepared.json)?;
        crate::check_version("entity catalog", result.schema_version)?;
        result.validate_history()?;
        for binding in bindings {
            let entity = result
                .entities
                .get(&binding.entity_id)
                .ok_or(RepairError::CorruptStage)?;
            if !matches!(entity.history.as_slice(), [.., before, after] if *before == binding.before && *after == binding.after)
            {
                return Err(RepairError::CorruptStage.into());
            }
            self.read_record(ENTITIES, binding.entity_id, &binding.before)?;
            self.read_record(ENTITIES, binding.entity_id, &binding.after)?;
            if let Some(reviewed) = &binding.reviewed_candidate {
                let candidate = result.candidate(reviewed.id)?;
                if candidate.entity_id != binding.entity_id
                    || candidate.current != reviewed.revision
                    || candidate.base.as_ref() != Some(&binding.before)
                    || candidate.approved_revision.as_ref() != Some(&binding.after)
                {
                    return Err(RepairError::CorruptStage.into());
                }
                self.read_record(CANDIDATES, reviewed.id, &reviewed.revision)?;
            }
        }
        let path = self.repair_catalog_path()?;
        if storage::metadata(&path)?.is_none() {
            return Ok(None);
        }
        let actual = ContentHash::of(&storage::read(&path, MAX_METADATA_BYTES)?);
        if actual == prepared.before {
            Ok(Some(false))
        } else if actual == prepared.after {
            Ok(Some(true))
        } else {
            Ok(None)
        }
    }
}
