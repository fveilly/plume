use crate::{Editor, Error, Result};
use narrative_core::{ContentHash, Locale};
use narrative_project::{TermRevision, TranslationTrack};
use narrative_translation::{
    facts, pilot,
    workbench::{self, DraftEdit, View},
};
use serde::Deserialize;
use serde_json::Value as Json;
use uuid::Uuid;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrackSettings {
    target: Locale,
    edition: Option<String>,
}

impl TrackSettings {
    fn track(self, source: &Locale) -> Result<TranslationTrack> {
        if self.target == *source {
            return Err(Error::TranslationTrack(
                "Choose a target language that differs from the source language.".into(),
            ));
        }
        Ok(TranslationTrack {
            target: self.target,
            name: self
                .edition
                .as_deref()
                .map(str::parse)
                .transpose()
                .map_err(|message: &str| Error::TranslationTrack(message.to_owned()))?,
        })
    }
}

#[derive(Debug, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum TranslationRequest {
    Inspect {
        track: TrackSettings,
        document_id: Uuid,
        alignment: Option<ContentHash>,
    },
    SaveDraft {
        track: TrackSettings,
        edit: DraftEdit,
    },
    ApproveTerm {
        track: TrackSettings,
        document_id: Uuid,
        alignment: ContentHash,
        entry_id: Uuid,
        revision: TermRevision,
    },
}

/// The author's view of the facts an edition rests on.
#[derive(Debug, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum TranslationFactsRequest {
    /// The facts recorded in each group of a current pair.
    Groups {
        track: TrackSettings,
        alignment: ContentHash,
    },
    Link {
        track: TrackSettings,
        link: facts::LinkRequest,
    },
    Unlink {
        track: TrackSettings,
        link: ContentHash,
    },
    /// The groups a previewed change touches in every edition, or without one those that still
    /// rest on an earlier value.
    Impact { change_sha256: Option<ContentHash> },
}

impl Editor {
    pub fn translation_facts(&self, command: TranslationFactsRequest) -> Result<Json> {
        let project = self.project().reopen()?;
        let source = &project.config().source_locale;
        let failed = |error: pilot::Error| Error::from(workbench::Error::from(error));
        let (track, alignment) = match command {
            TranslationFactsRequest::Impact { change_sha256 } => {
                let report =
                    facts::impact(&project, change_sha256.as_ref(), None).map_err(failed)?;
                return Ok(serde_json::to_value(report)?);
            }
            TranslationFactsRequest::Groups { track, alignment } => {
                (track.track(source)?, alignment)
            }
            TranslationFactsRequest::Link { track, link } => {
                let track = track.track(source)?;
                let alignment = link.alignment.clone();
                facts::link(&project, &track, link, "author")
                    .map_err(|error| failed(error.into()))?;
                (track, alignment)
            }
            TranslationFactsRequest::Unlink { track, link } => {
                let track = track.track(source)?;
                facts::withdraw(&project, &track, &link, "author")
                    .map_err(|error| failed(error.into()))?;
                return Ok(Json::Null);
            }
        };
        let groups = facts::group_facts(&project, &track, &alignment).map_err(failed)?;
        Ok(serde_json::to_value(groups)?)
    }

    pub fn translation_examples(
        &self,
        track: TrackSettings,
        document_id: Uuid,
        alignment: &ContentHash,
        group_id: Uuid,
    ) -> Result<Vec<narrative_translation::calibration::CalibrationExample>> {
        let project = self.project().reopen()?;
        let track = track.track(&project.config().source_locale)?;
        Ok(workbench::related_examples(
            &project,
            &track,
            document_id,
            alignment,
            group_id,
        )?)
    }

    pub fn translation(&self, command: TranslationRequest) -> Result<View> {
        let project = self.project().reopen()?;
        let source = &project.config().source_locale;
        let (track, document, alignment) = match command {
            TranslationRequest::Inspect {
                track,
                document_id,
                alignment,
            } => (track.track(source)?, document_id, alignment),
            TranslationRequest::SaveDraft { track, edit } => {
                let track = track.track(source)?;
                let document = edit.source.document_id;
                let previous = edit.target.clone();
                let alignment = edit.scope.as_ref().map(|scope| scope.alignment.clone());
                let draft = workbench::save(&project, &track, edit)?;
                (
                    track,
                    document,
                    alignment.filter(|_| previous.as_ref() == Some(&draft.target)),
                )
            }
            TranslationRequest::ApproveTerm {
                track,
                document_id,
                alignment,
                entry_id,
                revision,
            } => {
                let track = track.track(source)?;
                let view =
                    workbench::inspect(&project, &track, document_id, Some(alignment.clone()))?;
                let progress = view.progress.ok_or(workbench::Error::StalePair)?;
                if !progress.term_inventory.entries.iter().any(|term| {
                    term.definition.entry_id == entry_id
                        && term.revision == revision
                        && term.decision.as_ref().is_none_or(|decision| {
                            decision.state == narrative_project::ReferenceState::Current
                        })
                }) {
                    return Err(Error::TranslationTrack("The glossary term changed or its naming decision is unresolved. Reload the pair.".into()));
                }
                project.approve_translation_term(&track, entry_id, &revision, "author")?;
                (track, document_id, Some(alignment))
            }
        };
        Ok(workbench::inspect(&project, &track, document, alignment)?)
    }
}
