use super::{TranslationReference, TranslationTrack, approval_time};
use crate::{
    DecisionError, DecisionRevision, DecisionScope, Error, Project, ReferenceState, Result,
    decision::decision_revision_path, json_bytes, storage, write_json,
};
use narrative_core::{ContentHash, Locale, SCHEMA_VERSION};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, ops::Range};
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};
use uuid::Uuid;

#[derive(Debug, thiserror::Error)]
pub enum GlossaryError {
    #[error("invalid translation glossary: {0}")]
    Invalid(String),
    #[error("translation glossary is missing at {0}")]
    Missing(String),
    #[error("unknown glossary entry {0}")]
    UnknownEntry(Uuid),
    #[error("glossary entry {0} changed since review; inspect its current revision and checksum")]
    Stale(Uuid),
    #[error(
        "glossary entry {0} reuses an approved revision UUID for different content; assign a new revision UUID"
    )]
    ReusedRevision(Uuid),
    #[error("glossary entry {0} has a naming decision that is not active and applicable")]
    UnverifiedDecision(Uuid),
    #[error("glossary approval requires a nonempty author label")]
    MissingApprover,
    #[error("glossary approval has invalid provenance or checksum: {0}")]
    InvalidApproval(String),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Glossary {
    schema_version: u32,
    source_locale: Locale,
    target_locale: Locale,
    entries: Vec<TermDefinition>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TermDefinition {
    pub entry_id: Uuid,
    pub revision_id: Uuid,
    pub source_forms: Vec<String>,
    pub target_forms: Vec<String>,
    pub kind: TermKind,
    pub scope: TermScope,
    pub policy: TermPolicy,
    pub priority: String,
    pub rationale: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entity_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub naming_decision: Option<NamingDecision>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TermKind {
    ProperName,
    Place,
    Title,
    TechnicalTerm,
    Idiom,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TermPolicy {
    Literal,
    Preserve,
    Adapt,
    CaseByCase,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum TermScope {
    Book,
    Chapter { document_id: Uuid },
    Scene { document_id: Uuid, scene_id: Uuid },
}

impl TermScope {
    pub fn applies(&self, document: Uuid, scene: Uuid) -> bool {
        match *self {
            Self::Book => true,
            Self::Chapter { document_id } => document == document_id,
            Self::Scene {
                document_id,
                scene_id,
            } => document == document_id && scene == scene_id,
        }
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct NamingDecision {
    pub decision_id: Uuid,
    pub revision: DecisionRevision,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TermRevision {
    pub id: Uuid,
    pub sha256: ContentHash,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TermStatus {
    Candidate,
    Approved,
    Stale,
}

#[derive(Debug, Serialize)]
pub struct Term {
    pub definition: TermDefinition,
    pub revision: TermRevision,
    pub status: TermStatus,
    pub decision: Option<TermDecision>,
    pub approval: Option<TermApprovalRef>,
}

#[derive(Debug, Serialize)]
pub struct TermApprovalRef {
    pub path: String,
    pub sha256: ContentHash,
    pub approved_by: String,
}

#[derive(Debug, Serialize)]
pub struct TermDecision {
    pub state: ReferenceState,
    pub source: Option<DecisionSource>,
}

#[derive(Debug, Serialize)]
pub struct DecisionSource {
    pub path: String,
    pub sha256: ContentHash,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TermApproval {
    pub schema_version: u32,
    pub project_id: Uuid,
    pub glossary_path: String,
    pub source_locale: Locale,
    pub target_locale: Locale,
    pub revision: TermRevision,
    pub definition: TermDefinition,
    pub approved_by: String,
    pub approved_at_unix_ms: u64,
}

impl Project {
    pub fn translation_terms(&self, track: &TranslationTrack) -> Result<Option<Vec<Term>>> {
        self.read_translation_reference(track, TranslationReference::Glossary)?
            .map(|text| self.inspect_translation_terms(track, &text))
            .transpose()
    }

    pub fn inspect_translation_terms(
        &self,
        track: &TranslationTrack,
        text: &str,
    ) -> Result<Vec<Term>> {
        self.parse_glossary(track, text)?
            .entries
            .into_iter()
            .map(|definition| {
                let revision = definition.revision()?;
                let decision = self.term_decision(track, &definition)?;
                let mut status = TermStatus::Candidate;
                let approval =
                    self.read_term_approval(track, definition.entry_id, definition.revision_id)?
                        .map(|(record, path, sha256)| {
                            status = if record.revision == revision
                                && decision.as_ref().is_none_or(|decision| {
                                    decision.state == ReferenceState::Current
                                }) {
                                TermStatus::Approved
                            } else {
                                TermStatus::Stale
                            };
                            TermApprovalRef {
                                path,
                                sha256,
                                approved_by: record.approved_by,
                            }
                        });
                Ok(Term {
                    definition,
                    revision,
                    status,
                    decision,
                    approval,
                })
            })
            .collect()
    }

    pub fn approve_translation_term(
        &self,
        track: &TranslationTrack,
        entry_id: Uuid,
        expected: &TermRevision,
        actor: &str,
    ) -> Result<TermApproval> {
        let actor = actor.trim();
        if actor.is_empty() {
            return Err(GlossaryError::MissingApprover.into());
        }
        let _lock = self.lock()?;
        let glossary_path = track.reference_path(TranslationReference::Glossary);
        let text = self
            .read_translation_reference(track, TranslationReference::Glossary)?
            .ok_or_else(|| GlossaryError::Missing(glossary_path.clone()))?;
        let definition = self
            .parse_glossary(track, &text)?
            .entries
            .into_iter()
            .find(|entry| entry.entry_id == entry_id)
            .ok_or(GlossaryError::UnknownEntry(entry_id))?;
        let revision = definition.revision()?;
        if revision != *expected {
            return Err(GlossaryError::Stale(entry_id).into());
        }
        if self
            .term_decision(track, &definition)?
            .is_some_and(|decision| decision.state != ReferenceState::Current)
        {
            return Err(GlossaryError::UnverifiedDecision(entry_id).into());
        }
        if let Some((existing, _, _)) = self.read_term_approval(track, entry_id, revision.id)? {
            if existing.revision != revision {
                return Err(GlossaryError::ReusedRevision(entry_id).into());
            }
            return Ok(existing);
        }
        let approval = TermApproval {
            schema_version: SCHEMA_VERSION,
            project_id: self.config().project_id,
            glossary_path,
            source_locale: self.config().source_locale.clone(),
            target_locale: track.target.clone(),
            revision,
            definition,
            approved_by: actor.to_owned(),
            approved_at_unix_ms: approval_time(),
        };
        let directory = format!("{}/glossary-approvals", track.directory());
        storage::mkdir(&self.path(&directory)?)?;
        storage::mkdir(&self.path(&format!("{directory}/{entry_id}"))?)?;
        let path = self.path(&approval_path(track, entry_id, expected.id))?;
        write_json(&path, &approval, false)?;
        storage::sync_parent(&path)?;
        Ok(approval)
    }

    fn parse_glossary(&self, track: &TranslationTrack, text: &str) -> Result<Glossary> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let invalid = |message| GlossaryError::Invalid(message);
        let glossary: Glossary =
            serde_json::from_str(text).map_err(|error| invalid(error.to_string()))?;
        if glossary.schema_version != SCHEMA_VERSION {
            return Err(invalid(format!("expected schema version {SCHEMA_VERSION}")).into());
        }
        if glossary.source_locale != self.config().source_locale
            || glossary.target_locale != track.target
            || glossary.source_locale == glossary.target_locale
        {
            return Err(invalid(format!(
                "expected locale pair {} to {}",
                self.config().source_locale,
                track.target
            ))
            .into());
        }
        let mut ids = HashSet::new();
        for entry in &glossary.entries {
            if entry.entry_id.is_nil() || entry.revision_id.is_nil() || !ids.insert(entry.entry_id)
            {
                return Err(invalid(format!(
                    "invalid or repeated identity for entry {}",
                    entry.entry_id
                ))
                .into());
            }
            if entry.source_forms.is_empty()
                || entry
                    .source_forms
                    .iter()
                    .any(|form| term_words(form).is_empty())
                || entry.target_forms.is_empty()
                || entry.target_forms.iter().any(|form| form.trim().is_empty())
                || entry.rationale.trim().is_empty()
                || entry.priority.is_empty()
                || entry
                    .priority
                    .chars()
                    .any(|c| c.is_whitespace() || c.is_control())
            {
                return Err(invalid(format!(
                    "entry {} needs source forms, target forms, a priority label and a rationale",
                    entry.entry_id
                ))
                .into());
            }
        }
        Ok(glossary)
    }

    fn read_term_approval(
        &self,
        track: &TranslationTrack,
        entry_id: Uuid,
        revision_id: Uuid,
    ) -> Result<Option<(TermApproval, String, ContentHash)>> {
        let relative = approval_path(track, entry_id, revision_id);
        let path = self.path(&relative)?;
        if storage::metadata(&path)?.is_none() {
            return Ok(None);
        }
        let bytes = storage::read(&path, storage::MAX_METADATA_BYTES)?;
        let record: TermApproval = serde_json::from_slice(&bytes)
            .map_err(|_| GlossaryError::InvalidApproval(relative.clone()))?;
        if record.schema_version != SCHEMA_VERSION
            || record.project_id != self.config().project_id
            || record.glossary_path != track.reference_path(TranslationReference::Glossary)
            || record.source_locale != self.config().source_locale
            || record.target_locale != track.target
            || record.definition.entry_id != entry_id
            || record.revision.id != revision_id
            || record.definition.revision()? != record.revision
            || record.approved_by.trim().is_empty()
        {
            return Err(GlossaryError::InvalidApproval(relative).into());
        }
        Ok(Some((record, relative, ContentHash::of(&bytes))))
    }

    fn term_decision(
        &self,
        track: &TranslationTrack,
        term: &TermDefinition,
    ) -> Result<Option<TermDecision>> {
        let Some(link) = &term.naming_decision else {
            return Ok(None);
        };
        let (state, source) = match self.decision(link.decision_id, Some(link.revision.id)) {
            Ok(decision) => {
                let expected_scope = match decision.definition.scope {
                    DecisionScope::Book | DecisionScope::Universe { .. } => true,
                    DecisionScope::Locale { locale } => locale == track.target,
                    DecisionScope::Edition { name } => {
                        track.name.as_ref().is_some_and(|track| track.0 == name)
                    }
                };
                let state = if !expected_scope || decision.version.revision != link.revision {
                    ReferenceState::Unresolved
                } else if decision.summary.active_revision.as_ref() == Some(&link.revision) {
                    ReferenceState::Current
                } else {
                    ReferenceState::Stale
                };
                (
                    state,
                    Some(DecisionSource {
                        path: decision_revision_path(link.decision_id, link.revision.id),
                        sha256: decision.version.revision.sha256,
                    }),
                )
            }
            Err(Error::Decision(
                DecisionError::Unknown(_) | DecisionError::UnknownRevision { .. },
            )) => (ReferenceState::Unresolved, None),
            Err(error) => return Err(error),
        };
        Ok(Some(TermDecision { state, source }))
    }
}

impl TermDefinition {
    fn revision(&self) -> Result<TermRevision> {
        Ok(TermRevision {
            id: self.revision_id,
            sha256: ContentHash::of(&json_bytes(self)?),
        })
    }
}

fn approval_path(track: &TranslationTrack, entry: Uuid, revision: Uuid) -> String {
    format!(
        "{}/glossary-approvals/{entry}/{revision}.json",
        track.directory()
    )
}

pub struct TermWord {
    pub key: String,
    pub range: Range<usize>,
}

/// The words of `text` keyed without case or accents, so a name is found
/// however a reader would type it ("Theo" finds "Théo").
pub fn folded_words(text: &str) -> Vec<TermWord> {
    term_words(text)
        .into_iter()
        .map(|word| TermWord {
            key: word
                .key
                .nfd()
                .filter(|ch| !is_combining_mark(*ch))
                .collect(),
            range: word.range,
        })
        .collect()
}

pub fn term_words(text: &str) -> Vec<TermWord> {
    let mut start = None;
    let mut words = Vec::new();
    for (offset, ch) in text.char_indices().chain([(text.len(), ' ')]) {
        if (ch.is_alphanumeric() && ch != 'ʼ') || (start.is_some() && is_combining_mark(ch)) {
            start.get_or_insert(offset);
        } else if let Some(begin) = start.take() {
            let range = begin..offset;
            let key = text[range.clone()]
                .chars()
                .flat_map(char::to_lowercase)
                .nfc()
                .collect();
            words.push(TermWord { key, range });
        }
    }
    words
}
