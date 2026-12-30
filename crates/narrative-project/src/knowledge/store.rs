use super::{
    AssertionRevision, Attribution, ContractError, Discovery, EpistemicStatus, LiteraryUsage,
    Provenance, Records, ReviewStatus, SourceAnchor, SupportBasis, SupportState, Value,
};
use crate::{
    CatalogError, Error, MAX_METADATA_BYTES, Project, ReferenceState, Result,
    canon::{Authority, EntityRef, ScenePositions, Visibility},
    check_metadata_size,
    evidence::Evidence,
    json_bytes, storage,
};
use narrative_core::ContentHash;
use uuid::Uuid;

pub(super) const PATH: &str = "bible/knowledge.json";

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error(transparent)]
    Contract(#[from] ContractError),
    #[error("the knowledge document belongs to a different project")]
    ForeignProject,
    #[error("the knowledge document changed; reload it before saving")]
    StaleHead,
    #[error("saved knowledge history is immutable: {0}")]
    ChangedHistory(&'static str),
    #[error("this draft write cannot approve or elevate record {0}")]
    RequiresReview(Uuid),
    #[error("the manuscript anchor for knowledge record {0} could not be verified in scope")]
    InvalidAnchor(Uuid),
    #[error("catalog identity or revision for entity {0} could not be verified")]
    InvalidEntity(Uuid),
    #[error("knowledge record {0} has a missing or stale disclosure scene")]
    InvalidDisclosure(Uuid),
    #[error("the reviewed knowledge binding is stale or no longer available")]
    StaleReview,
    #[error("verify current positive support before approving this assertion")]
    UnverifiedSupport,
    #[error("a knowledge review needs a nonempty single-line author label")]
    InvalidReviewAuthor,
    #[error("this disposition conflicts with an existing knowledge review")]
    ConflictingReview,
    #[error("the proposed value is the one already approved")]
    UnchangedFact,
    #[error("the saved knowledge review history is invalid")]
    InvalidReviewHistory,
}

#[derive(Debug)]
pub struct KnowledgeSnapshot {
    pub sha256: ContentHash,
    pub records: Records,
}

impl Project {
    /// Loads the portable author-local document. Callers must apply audience and approval policy
    /// before exposing any of its contents outside the author's project.
    pub fn load_knowledge(&self) -> Result<Option<KnowledgeSnapshot>> {
        let path = self.checked_file_path(PATH)?;
        let bytes = match storage::read(&path, MAX_METADATA_BYTES) {
            Ok(bytes) => bytes,
            Err(Error::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => {
                return Ok(None);
            }
            Err(error) => return Err(error),
        };
        let records = serde_json::from_slice(&bytes)?;
        self.validate_knowledge_document(&records)?;
        Ok(Some(KnowledgeSnapshot {
            sha256: ContentHash::of(&bytes),
            records,
        }))
    }

    /// Appends author-local draft records against the exact saved document. Existing records,
    /// including previous dispositions, remain intact. Approval requires a separate operation.
    pub fn save_knowledge_draft(
        &self,
        expected: Option<&ContentHash>,
        records: &Records,
    ) -> Result<ContentHash> {
        let _lock = self.lock()?;
        let current = self.load_knowledge()?;
        if current.as_ref().map(|saved| &saved.sha256) != expected {
            return Err(StoreError::StaleHead.into());
        }
        self.validate_knowledge_document(records)?;
        let (properties, assertions, usages) = if let Some(saved) = &current {
            (
                appended(&saved.records.properties, &records.properties, "properties")?,
                appended(&saved.records.assertions, &records.assertions, "assertions")?,
                appended(&saved.records.usages, &records.usages, "literary usages")?,
            )
        } else {
            (
                &records.properties[..],
                &records.assertions[..],
                &records.usages[..],
            )
        };
        if let Some(saved) = &current
            && properties.is_empty()
            && assertions.is_empty()
            && usages.is_empty()
        {
            return Ok(saved.sha256.clone());
        }
        for property in properties {
            self.require_knowledge_entity(property.subject_id, None)?;
        }
        if !assertions.is_empty() || !usages.is_empty() {
            let manifest = self.manifest()?;
            let mut evidence = Evidence::at_manifest(self, manifest.clone());
            let mut scenes = ScenePositions::at_manifest(self, manifest, []);
            for assertion in assertions {
                validate_assertion(self, assertion, &mut evidence, &mut scenes)?;
            }
            for usage in usages {
                validate_usage(self, usage, &mut evidence, &mut scenes)?;
            }
        }
        let path = self.checked_file_path(PATH)?;
        let bytes = json_bytes(records)?;
        check_metadata_size(&path, &bytes)?;
        let bible = self.path("bible")?;
        storage::mkdir(&bible)?;
        storage::sync_parent(&bible)?;
        storage::write(&path, &bytes, current.is_some())?;
        storage::sync_parent(&path)?;
        Ok(ContentHash::of(&bytes))
    }

    fn validate_knowledge_document(&self, records: &Records) -> Result<()> {
        if records.project_id != self.config().project_id {
            return Err(StoreError::ForeignProject.into());
        }
        records.validate().map_err(StoreError::from)?;
        Ok(())
    }

    pub(super) fn require_knowledge_entity(
        &self,
        id: Uuid,
        pinned: Option<&crate::CatalogRevision>,
    ) -> Result<()> {
        match self.catalog_entity(id, pinned.map(|revision| revision.id)) {
            Ok(entity) if pinned.is_none_or(|revision| revision == &entity.revision) => Ok(()),
            Ok(_)
            | Err(Error::Catalog(
                CatalogError::UnknownEntity(_) | CatalogError::UnknownRevision { .. },
            )) => Err(StoreError::InvalidEntity(id).into()),
            Err(error) => Err(error),
        }
    }
}

fn appended<'a, T: PartialEq>(old: &[T], proposed: &'a [T], kind: &'static str) -> Result<&'a [T]> {
    proposed
        .strip_prefix(old)
        .ok_or_else(|| StoreError::ChangedHistory(kind).into())
}

pub(super) fn validate_assertion(
    project: &Project,
    assertion: &AssertionRevision,
    evidence: &mut Evidence<'_>,
    scenes: &mut ScenePositions<'_>,
) -> Result<()> {
    let id = assertion.revision_id;
    if assertion.authority != Authority::Draft || assertion.review_status != ReviewStatus::Pending {
        return Err(StoreError::RequiresReview(id).into());
    }
    if let Value::Entity { entity } = &assertion.value {
        require_pinned_entity(project, entity)?;
    }
    if let EpistemicStatus::Belief {
        holder: Some(entity),
    } = &assertion.epistemic_status
    {
        require_pinned_entity(project, entity)?;
    }
    validate_attribution(project, &assertion.attribution)?;
    for support in &assertion.supports {
        if !matches!(support.basis, SupportBasis::Candidate) {
            return Err(StoreError::RequiresReview(support.id).into());
        }
        validate_attribution(project, &support.attribution)?;
        if let Provenance::Text { anchor } = &support.provenance {
            validate_anchor(
                evidence,
                support.id,
                anchor,
                support.state != SupportState::Active,
            )?;
        }
    }
    validate_visibility(project, scenes, id, &assertion.visibility)
}

pub(super) fn validate_usage(
    project: &Project,
    usage: &LiteraryUsage,
    evidence: &mut Evidence<'_>,
    scenes: &mut ScenePositions<'_>,
) -> Result<()> {
    if usage.review_status != ReviewStatus::Pending
        || matches!(usage.discovery, Discovery::Deterministic { .. })
    {
        return Err(StoreError::RequiresReview(usage.id).into());
    }
    validate_anchor(evidence, usage.id, &usage.target, false)?;
    validate_visibility(project, scenes, usage.id, &usage.visibility)
}

fn validate_anchor(
    evidence: &mut Evidence<'_>,
    id: Uuid,
    anchor: &SourceAnchor,
    historical_allowed: bool,
) -> Result<()> {
    match evidence.state_with_quote(&anchor.source, &anchor.quote)? {
        ReferenceState::Current => Ok(()),
        ReferenceState::Stale if historical_allowed => Ok(()),
        _ => Err(StoreError::InvalidAnchor(id).into()),
    }
}

fn validate_attribution(project: &Project, attribution: &Attribution) -> Result<()> {
    if let Attribution::Character {
        speaker: Some(entity),
    } = attribution
    {
        require_pinned_entity(project, entity)?;
    }
    Ok(())
}

fn require_pinned_entity(project: &Project, entity: &EntityRef) -> Result<()> {
    project.require_knowledge_entity(entity.entity_id, Some(&entity.revision))
}

fn validate_visibility(
    project: &Project,
    scenes: &mut ScenePositions<'_>,
    id: Uuid,
    visibility: &Visibility,
) -> Result<()> {
    if let Visibility::Disclosed {
        reader_from,
        narrator_from,
        characters,
    } = visibility
    {
        for disclosure in characters {
            require_pinned_entity(project, &disclosure.character)?;
        }
        for scene in reader_from
            .iter()
            .chain(narrator_from)
            .chain(characters.iter().map(|disclosure| &disclosure.from))
        {
            if scenes.scene(scene)?.is_none() {
                return Err(StoreError::InvalidDisclosure(id).into());
            }
        }
    }
    Ok(())
}
