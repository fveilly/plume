use super::{
    AssertionRef, AssertionRevision, ContractError, LiteraryUsage, Property, Records, StoreError,
    store,
};
use crate::{
    Error, MAX_METADATA_BYTES, Project, Result,
    artifact::{ArtifactRef, FormatVersion},
    canon::ScenePositions,
    evidence::Evidence,
    storage, write_json,
};
use narrative_core::ContentHash;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

const PATH: &str = "bible/knowledge-reviews.json";

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ReviewTarget {
    Assertion { assertion: AssertionRef },
    LiteraryUsage { usage: ArtifactRef },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewBinding {
    pub project_id: Uuid,
    pub property: ArtifactRef,
    pub target: ReviewTarget,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Disposition {
    Approved,
    Rejected,
    Withdrawn,
}

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewReceipt {
    pub id: Uuid,
    pub binding: ReviewBinding,
    pub disposition: Disposition,
    pub actor: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ReviewLog {
    schema_version: FormatVersion<1>,
    project_id: Uuid,
    receipts: Vec<ReviewReceipt>,
}

impl Property {
    pub fn reference(&self) -> Result<ArtifactRef> {
        Ok(ArtifactRef {
            id: self.id,
            sha256: ContentHash::of(&serde_json::to_vec(self)?),
        })
    }
}

impl LiteraryUsage {
    pub fn reference(&self) -> Result<ArtifactRef> {
        Ok(ArtifactRef {
            id: self.id,
            sha256: ContentHash::of(&serde_json::to_vec(self)?),
        })
    }
}

impl Records {
    pub fn assertion_review_binding(&self, revision_id: Uuid) -> Result<ReviewBinding> {
        let record = self
            .assertions
            .iter()
            .find(|record| record.revision_id == revision_id)
            .ok_or(StoreError::StaleReview)?;
        let assertion = record.reference().map_err(StoreError::from)?;
        self.review_binding(record.property_id, ReviewTarget::Assertion { assertion })
    }

    pub fn usage_review_binding(&self, id: Uuid) -> Result<ReviewBinding> {
        let record = self
            .usages
            .iter()
            .find(|record| record.id == id)
            .ok_or(StoreError::StaleReview)?;
        self.review_binding(
            record.property_id,
            ReviewTarget::LiteraryUsage {
                usage: record.reference()?,
            },
        )
    }

    fn review_binding(&self, property_id: Uuid, target: ReviewTarget) -> Result<ReviewBinding> {
        let property = self
            .properties
            .iter()
            .find(|property| property.id == property_id)
            .ok_or(StoreError::Contract(ContractError::UnknownProperty(
                property_id,
            )))?;
        Ok(ReviewBinding {
            project_id: self.project_id,
            property: property.reference()?,
            target,
        })
    }
}

impl Project {
    pub fn knowledge_reviews(&self) -> Result<Vec<ReviewReceipt>> {
        Ok(self.read_knowledge_reviews()?.receipts)
    }

    /// Commits an explicit author decision separately from the immutable knowledge document.
    pub fn review_knowledge(
        &self,
        binding: &ReviewBinding,
        disposition: Disposition,
        actor: &str,
    ) -> Result<ReviewReceipt> {
        let mut receipts =
            self.review_all_knowledge(std::slice::from_ref(binding), disposition, actor)?;
        Ok(receipts.pop().expect("one receipt for each decision"))
    }

    /// Commits the same decision on several records at once, or on none of them.
    pub fn review_all_knowledge(
        &self,
        bindings: &[ReviewBinding],
        disposition: Disposition,
        actor: &str,
    ) -> Result<Vec<ReviewReceipt>> {
        if !valid_author(actor) {
            return Err(StoreError::InvalidReviewAuthor.into());
        }
        let _lock = self.lock()?;
        let project_id = self.config().project_id;
        if bindings.iter().any(|it| it.project_id != project_id) {
            return Err(StoreError::ForeignProject.into());
        }
        let mut log = self.read_knowledge_reviews()?;
        let known = log.receipts.len();
        let mut review = None;
        let mut receipts = Vec::with_capacity(bindings.len());
        for binding in bindings {
            let receipt = |id| ReviewReceipt {
                id,
                binding: binding.clone(),
                disposition,
                actor: actor.to_owned(),
            };
            let previous = log
                .receipts
                .iter()
                .rev()
                .find(|receipt| &receipt.binding == binding);
            if let Some(previous) = previous
                && previous.disposition == disposition
                && previous.actor == actor
            {
                receipts.push(receipt(previous.id));
                continue;
            }
            if !can_record(previous.map(|receipt| receipt.disposition), disposition) {
                return Err(StoreError::ConflictingReview.into());
            }
            if disposition != Disposition::Withdrawn {
                let (records, evidence, scenes) = match &mut review {
                    Some(review) => review,
                    None => {
                        let snapshot = self.load_knowledge()?.ok_or(StoreError::StaleReview)?;
                        let manifest = self.manifest()?;
                        review.insert((
                            snapshot.records,
                            Evidence::at_manifest(self, manifest.clone()),
                            ScenePositions::at_manifest(self, manifest, []),
                        ))
                    }
                };
                validate_review(self, records, binding, disposition, evidence, scenes)?;
            }
            let id = Uuid::new_v4();
            log.receipts.push(receipt(id));
            receipts.push(receipt(id));
        }
        if log.receipts.len() > known {
            let path = self.checked_file_path(PATH)?;
            write_json(&path, &log, storage::metadata(&path)?.is_some())?;
            storage::sync_parent(&path)?;
        }
        Ok(receipts)
    }

    fn read_knowledge_reviews(&self) -> Result<ReviewLog> {
        let path = self.checked_file_path(PATH)?;
        let bytes = match storage::read(&path, MAX_METADATA_BYTES) {
            Ok(bytes) => bytes,
            Err(Error::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => {
                return Ok(ReviewLog {
                    schema_version: FormatVersion,
                    project_id: self.config().project_id,
                    receipts: Vec::new(),
                });
            }
            Err(error) => return Err(error),
        };
        let log: ReviewLog = serde_json::from_slice(&bytes)?;
        if log.project_id != self.config().project_id {
            return Err(StoreError::ForeignProject.into());
        }
        let mut states = HashMap::new();
        let mut ids = HashSet::new();
        for receipt in &log.receipts {
            if receipt.binding.project_id != log.project_id
                || receipt.id.is_nil()
                || !ids.insert(receipt.id)
                || !valid_author(&receipt.actor)
                || !can_record(
                    states.insert(binding_key(&receipt.binding)?, receipt.disposition),
                    receipt.disposition,
                )
            {
                return Err(StoreError::InvalidReviewHistory.into());
            }
        }
        Ok(log)
    }
}

fn binding_key(binding: &ReviewBinding) -> Result<ContentHash> {
    Ok(ContentHash::of(&serde_json::to_vec(binding)?))
}

fn valid_author(actor: &str) -> bool {
    !actor.is_empty() && actor.trim() == actor && !actor.chars().any(char::is_control)
}

fn can_record(previous: Option<Disposition>, next: Disposition) -> bool {
    matches!(
        (previous, next),
        (None, Disposition::Approved | Disposition::Rejected)
            | (Some(Disposition::Approved), Disposition::Withdrawn)
    )
}

fn validate_review(
    project: &Project,
    records: &Records,
    binding: &ReviewBinding,
    disposition: Disposition,
    evidence: &mut Evidence<'_>,
    scenes: &mut ScenePositions<'_>,
) -> Result<()> {
    if disposition == Disposition::Approved {
        let property = records
            .properties
            .iter()
            .find(|property| property.id == binding.property.id)
            .ok_or(StoreError::StaleReview)?;
        project.require_knowledge_entity(property.subject_id, None)?;
    }
    match &binding.target {
        ReviewTarget::Assertion { assertion } => {
            let record = latest_revision(records, assertion)?;
            if records.assertion_review_binding(record.revision_id)? != *binding {
                return Err(StoreError::StaleReview.into());
            }
            if disposition == Disposition::Approved {
                if !record.has_active_support() {
                    return Err(StoreError::UnverifiedSupport.into());
                }
                store::validate_assertion(project, record, evidence, scenes)?;
            }
        }
        ReviewTarget::LiteraryUsage { usage } => {
            let record = records
                .usages
                .iter()
                .find(|record| record.id == usage.id)
                .ok_or(StoreError::StaleReview)?;
            if records.usage_review_binding(record.id)? != *binding {
                return Err(StoreError::StaleReview.into());
            }
            if disposition == Disposition::Approved {
                // A successor that is pending or was turned down leaves the approved revision
                // in force.
                if let Some(assertion) = &record.assertion
                    && project
                        .approved_facts()?
                        .active(assertion.assertion_id)
                        .is_none_or(|active| active.revision_id != assertion.revision.id)
                {
                    latest_revision(records, assertion)?;
                }
                store::validate_usage(project, record, evidence, scenes)?;
            }
        }
    }
    Ok(())
}

fn latest_revision<'a>(
    records: &'a Records,
    expected: &AssertionRef,
) -> Result<&'a AssertionRevision> {
    let latest = records
        .assertions
        .iter()
        .filter(|record| record.id == expected.assertion_id)
        .max_by_key(|record| record.revision_number)
        .ok_or(StoreError::StaleReview)?;
    if latest.reference().map_err(StoreError::from)? != *expected {
        return Err(StoreError::StaleReview.into());
    }
    Ok(latest)
}

impl Project {
    /// Takes the facts of several books with the author's decisions on them. One property that
    /// two books follow about one subject becomes one, so that a later change follows an
    /// earlier one.
    pub(crate) fn absorb_knowledge(
        &self,
        sources: &[crate::merge::MergeSource],
        relabel: &mut crate::merge::Relabel,
    ) -> Result<()> {
        // What the project says stays first and unchanged.
        let host = &sources[0].project;
        let mut whole = match host.load_knowledge()? {
            Some(saved) => saved.records,
            None => Records {
                schema_version: FormatVersion,
                project_id: host.config().project_id,
                properties: Vec::new(),
                assertions: Vec::new(),
                usages: Vec::new(),
            },
        };
        let mut log = host.read_knowledge_reviews()?;
        let mut is_known = false;
        for source in &sources[1..] {
            let Some(saved) = source.project.load_knowledge()? else {
                continue;
            };
            is_known = true;
            for old in &saved.records.properties {
                let mut property: Property = relabel.item(old)?;
                let slot = |property: &Property| {
                    (
                        property.subject_id,
                        property.predicate.clone(),
                        property.argument_key.clone(),
                    )
                };
                let known = whole
                    .properties
                    .iter()
                    .find(|known| slot(known) == slot(&property));
                let kept = match known {
                    Some(known) if known.value_type == property.value_type => {
                        relabel.ids.insert(property.id, known.id);
                        known.reference()?
                    }
                    known => {
                        // One word with two kinds of values stays two properties.
                        if known.is_some() {
                            property.predicate =
                                format!("{} ({})", property.predicate, source.title);
                        }
                        let kept = property.reference()?;
                        whole.properties.push(property);
                        kept
                    }
                };
                relabel.hashes.insert(old.reference()?.sha256, kept.sha256);
            }
            // A revision pins the one before it.
            let mut order: Vec<_> = saved.records.assertions.iter().collect();
            order.sort_by_key(|assertion| assertion.revision_number);
            for old in order {
                let assertion: AssertionRevision = relabel.item(old)?;
                let sha256 = |record: &AssertionRevision| {
                    let pin = record.reference().map_err(StoreError::from)?;
                    Ok::<_, Error>(pin.revision.sha256)
                };
                relabel.hashes.insert(sha256(old)?, sha256(&assertion)?);
                whole.assertions.push(assertion);
            }
            for old in &saved.records.usages {
                let usage: LiteraryUsage = relabel.item(old)?;
                let new = usage.reference()?.sha256;
                relabel.hashes.insert(old.reference()?.sha256, new);
                whole.usages.push(usage);
            }
            for receipt in source.project.knowledge_reviews()? {
                log.receipts.push(relabel.item(&receipt)?);
            }
        }
        if !is_known {
            return Ok(());
        }
        whole.validate().map_err(StoreError::from)?;
        storage::mkdir(&self.path("bible")?)?;
        write_json(&self.checked_file_path(store::PATH)?, &whole, false)?;
        write_json(&self.checked_file_path(PATH)?, &log, false)
    }
}
