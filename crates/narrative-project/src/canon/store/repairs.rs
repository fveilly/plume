use super::{
    AuthorityLookup, CanonError, CanonRecord, CanonRevision, History, Review, Version, audit,
    validate_references_with_authorities,
};
use crate::{
    MAX_METADATA_BYTES, MAX_SOURCE_BYTES, Project, Result,
    canon::{Assertion, Definition, Endpoint, Entry, ScenePositions, SceneRef, Visibility},
    change_impact::{
        Node,
        repairs::{AuthorityPins, RepairError},
    },
    check_metadata_size,
    evidence::Evidence,
    json_bytes, storage,
};
use narrative_core::{ContentHash, SourceRef};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use uuid::Uuid;

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CanonRepairBinding {
    pub record_id: Uuid,
    pub before: CanonRevision,
    pub after: CanonRevision,
    pub reviewed_candidate: Option<CanonRevision>,
    pub rebound_evidence: usize,
    pub rebound_disclosures: usize,
    #[serde(
        default,
        skip_serializing_if = "crate::change_impact::repairs::no_rebounds"
    )]
    pub rebound_dependencies: usize,
}

pub(crate) struct CanonRepairEdit {
    pub id: Uuid,
    pub before: CanonRevision,
    pub definition: CanonRevision,
    pub activate_candidate: bool,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RepairCanonHistory {
    pub id: Uuid,
    pub before: ContentHash,
    pub after: ContentHash,
    pub json: String,
}

impl Project {
    pub(crate) fn prepare_repair_canon(
        &self,
        edits: Vec<CanonRepairEdit>,
        pins: &mut AuthorityPins,
        author: &str,
        mut rebind: impl FnMut(&SourceRef) -> Result<SourceRef>,
        mut rebind_scene: impl FnMut(&SceneRef) -> Result<SceneRef>,
        (evidence, positions): (&mut Evidence<'_>, &mut ScenePositions<'_>),
    ) -> Result<(Vec<RepairCanonHistory>, Vec<CanonRepairBinding>)> {
        let mut prepared = Vec::new();
        let mut bindings = Vec::new();
        let mut candidates = Vec::new();
        let mut active = self.active_canon()?;
        active.retain(|record| !pins.contains(Node::Record(record.id)));
        let mut pending = Vec::new();
        for edit in edits {
            let path = self.canon_history_path(edit.id)?;
            let raw = storage::read(&path, MAX_METADATA_BYTES)?;
            let history = self.decode_canon_history(edit.id, &raw)?;
            if history.active().map(|version| &version.revision) != Some(&edit.before) {
                return Err(CanonError::StaleReview.into());
            }
            let latest = latest_version(&history);
            let record = if edit.activate_candidate {
                if latest.revision != edit.definition || latest.review.is_some() {
                    return Err(CanonError::StaleReview.into());
                }
                history.record(latest)?
            } else {
                if latest.review.is_none() {
                    return Err(CanonError::Pending.into());
                }
                let original = history
                    .versions
                    .iter()
                    .find(|version| {
                        version.revision == edit.definition
                            && version
                                .review
                                .as_ref()
                                .is_some_and(|review| review.accepted)
                    })
                    .ok_or(CanonError::StaleReview)?;
                history.record(original)?
            };
            pending.push((edit, path, ContentHash::of(&raw), history, record));
        }
        while !pending.is_empty() {
            let ready = pending
                .iter()
                .position(|(_, _, _, _, record)| {
                    record
                        .definition
                        .dependencies
                        .iter()
                        .all(|edge| match edge.target {
                            Endpoint::Record { record_id, .. } => {
                                pins.ready(Node::Record(record_id))
                            }
                            _ => true,
                        })
                })
                .ok_or(RepairError::DependencyCycle)?;
            let (edit, path, before, mut history, mut record) = pending.remove(ready);
            let mut rebound_evidence = 0;
            let mut rebound_disclosures = 0;
            let definition = &mut record.definition;
            let rebound_dependencies = rebind_dependencies(definition, pins)?;
            for source in definition.evidence.iter_mut().chain(
                definition
                    .dependencies
                    .iter_mut()
                    .map(|edge| &mut edge.evidence),
            ) {
                let updated = rebind(source)?;
                rebound_evidence += usize::from(updated != *source);
                *source = updated;
            }
            if let Visibility::Disclosed {
                reader_from,
                narrator_from,
                characters,
            } = &mut definition.visibility
            {
                for anchor in reader_from
                    .iter_mut()
                    .chain(narrator_from)
                    .chain(characters.iter_mut().map(|item| &mut item.from))
                {
                    let updated = rebind_scene(anchor)?;
                    rebound_disclosures += usize::from(updated != *anchor);
                    *anchor = updated;
                }
            }
            let changed =
                rebound_evidence != 0 || rebound_disclosures != 0 || rebound_dependencies != 0;
            if changed {
                record.json = String::from_utf8(json_bytes(definition)?).expect("JSON is UTF-8");
                if record.json.len() as u64 > MAX_SOURCE_BYTES {
                    return Err(crate::Error::TooLarge {
                        path,
                        max_bytes: MAX_SOURCE_BYTES,
                    });
                }
            }
            let review = Some(Review {
                accepted: true,
                actor: author.into(),
            });
            let reviewed_candidate = edit.activate_candidate.then(|| edit.definition.clone());
            if edit.activate_candidate && !changed {
                history
                    .versions
                    .last_mut()
                    .expect("verified history")
                    .review = review;
            } else {
                if edit.activate_candidate {
                    history
                        .versions
                        .last_mut()
                        .expect("verified history")
                        .superseded = true;
                }
                record.revision = CanonRevision {
                    id: Uuid::new_v4(),
                    sha256: ContentHash::of(record.json.as_bytes()),
                };
                history.versions.push(Version {
                    revision: record.revision.clone(),
                    base: Some(edit.before.clone()),
                    submitted_by: author.into(),
                    review,
                    definition_json: record.json,
                    superseded: false,
                    withdrawn_by: None,
                    links_only: false,
                    reworded: false,
                    extraction_reviews: record.extraction_reviews.clone(),
                });
            }
            let bytes = json_bytes(&history)?;
            check_metadata_size(&path, &bytes)?;
            self.decode_canon_history(edit.id, &bytes)?;
            prepared.push(RepairCanonHistory {
                id: edit.id,
                before,
                after: ContentHash::of(&bytes),
                json: String::from_utf8(bytes).expect("JSON is UTF-8"),
            });
            pins.record(Node::Record(edit.id), record.revision.clone());
            bindings.push(CanonRepairBinding {
                record_id: edit.id,
                before: edit.before,
                after: record.revision,
                reviewed_candidate,
                rebound_evidence,
                rebound_disclosures,
                rebound_dependencies,
            });
            candidates.push(history.record(latest_version(&history))?);
        }
        let audited_ids: BTreeSet<_> = candidates.iter().map(|record| record.id).collect();
        active.extend(candidates);
        for record in active
            .iter()
            .filter(|record| audited_ids.contains(&record.id))
        {
            validate_references_with_authorities(
                &AuthorityLookup {
                    project: self,
                    pins: Some(pins),
                },
                record.id,
                &record.definition,
                &active,
                evidence,
                positions,
            )?;
            if audit::findings(record, &active, evidence)?
                .iter()
                .any(|finding| finding.blocking())
            {
                return Err(CanonError::Conflict.into());
            }
        }
        Ok((prepared, bindings))
    }

    pub(crate) fn repair_canon_result(
        &self,
        prepared: &RepairCanonHistory,
        binding: &CanonRepairBinding,
    ) -> Result<(Option<bool>, CanonRecord)> {
        if prepared.id != binding.record_id
            || prepared.before == prepared.after
            || ContentHash::of(prepared.json.as_bytes()) != prepared.after
        {
            return Err(RepairError::CorruptStage.into());
        }
        let history = self.decode_canon_history(binding.record_id, prepared.json.as_bytes())?;
        let active = latest_version(&history);
        if history.active().map(|version| &version.revision) != Some(&binding.after)
            || active.base.as_ref() != Some(&binding.before)
            || (active.revision != binding.after)
            || binding.reviewed_candidate.as_ref().is_some_and(|reviewed| {
                *reviewed != binding.after
                    && !matches!(history.versions.as_slice(),
                    [.., candidate, _] if candidate.revision == *reviewed && candidate.superseded)
            })
        {
            return Err(RepairError::CorruptStage.into());
        }
        let path = self.canon_history_path(prepared.id)?;
        let observed = if storage::metadata(&path)?.is_some() {
            Some(ContentHash::of(&storage::read(&path, MAX_METADATA_BYTES)?))
        } else {
            None
        };
        let published = match observed.as_ref() {
            Some(hash) if *hash == prepared.before => Some(false),
            Some(hash) if *hash == prepared.after => Some(true),
            _ => None,
        };
        Ok((published, history.record(active)?))
    }
}

fn latest_version(history: &History) -> &Version {
    history.versions.last().expect("verified history")
}

fn rebind_dependencies(definition: &mut Definition, pins: &AuthorityPins) -> Result<usize> {
    let mut total = 0;
    let mut bind_entity = |reference: &mut crate::canon::EntityRef| -> Result<()> {
        total += usize::from(
            pins.rebind_entity(Node::Entity(reference.entity_id), &mut reference.revision)?,
        );
        Ok(())
    };
    match &mut definition.entry {
        Entry::Claim {
            subject, assertion, ..
        } => {
            bind_entity(subject)?;
            if let Assertion::Statement { speaker } | Assertion::Belief { holder: speaker } =
                assertion
            {
                bind_entity(speaker)?;
            }
        }
        Entry::Event {
            participants,
            location,
            ..
        } => {
            for entity in participants.iter_mut().chain(location) {
                bind_entity(entity)?;
            }
        }
    }
    if let Visibility::Disclosed { characters, .. } = &mut definition.visibility {
        for item in characters {
            bind_entity(&mut item.character)?;
        }
    }
    for dependency in &mut definition.dependencies {
        total += usize::from(match &mut dependency.target {
            Endpoint::Entity {
                entity_id,
                revision,
            } => pins.rebind_entity(Node::Entity(*entity_id), revision)?,
            Endpoint::Decision {
                decision_id,
                revision,
            } => pins.rebind(Node::Decision(*decision_id), revision)?,
            Endpoint::Record {
                record_id,
                revision,
            } => pins.rebind(Node::Record(*record_id), revision)?,
        });
    }
    Ok(total)
}
