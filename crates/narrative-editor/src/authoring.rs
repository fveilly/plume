use crate::{Editor, Error, RangeBuffer, Result};
use narrative_context::extraction::Limits;
use narrative_core::ContentHash;
use narrative_workflows::authoring::{self, Prepare, Turn};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case")]
pub enum AuthoringCommand {
    PinTarget {
        options: narrative_translation::authoring::Pin,
    },
    StartTarget {
        options: Prepare,
    },
    List {
        document_id: Uuid,
    },
    Start {
        options: Prepare,
    },
    Inspect {
        id: Uuid,
    },
    Impact {
        id: Uuid,
        #[serde(default)]
        allow_private: bool,
    },
    Reextract {
        id: Uuid,
        limits: Limits,
    },
    Preview {
        id: Uuid,
        turn: Turn,
    },
    Stage {
        id: Uuid,
        turn: Turn,
        approval: ContentHash,
        replacement: String,
        label: Option<String>,
    },
    Select {
        id: Uuid,
        proposal: ContentHash,
    },
    Reject {
        id: Uuid,
        proposal: ContentHash,
    },
    Constraints {
        id: Uuid,
        constraints: Vec<String>,
    },
    Apply {
        id: Uuid,
        proposal: ContentHash,
        result: ContentHash,
        buffer: RangeBuffer,
    },
    ApplyTarget {
        id: Uuid,
        proposal: ContentHash,
        result: ContentHash,
        buffer: narrative_translation::authoring::Buffer,
    },
    Undo {
        id: Uuid,
        buffer: RangeBuffer,
    },
}

impl Editor {
    pub fn authoring(&self, command: AuthoringCommand) -> Result<serde_json::Value> {
        let project = self.project().reopen()?;
        match command {
            AuthoringCommand::PinTarget { options } => {
                json(authoring::pin_target(&project, options)?)
            }
            AuthoringCommand::StartTarget { options } => {
                json(authoring::start_target(&project, options)?)
            }
            AuthoringCommand::List { document_id } => json(authoring::list(&project, document_id)?),
            AuthoringCommand::Start { options } => json(authoring::start(&project, options)?),
            AuthoringCommand::Inspect { id } => json(authoring::inspect(&project, id)?),
            AuthoringCommand::Impact { id, allow_private } => {
                let edit = authoring::accepted_edit(&project, id)?;
                if allow_private {
                    json(edit.review(&project).map_err(authoring::Error::from)?)
                } else {
                    json(edit.summary(&project).map_err(authoring::Error::from)?)
                }
            }
            AuthoringCommand::Reextract { id, limits } => json(
                authoring::accepted_edit(&project, id)?
                    .prepare_extraction(&project, limits)
                    .map_err(authoring::Error::from)?,
            ),
            AuthoringCommand::Preview { id, turn } => {
                json(authoring::preview(&project, id, &turn)?)
            }
            AuthoringCommand::Stage {
                id,
                turn,
                approval,
                replacement,
                label,
            } => json(authoring::stage(
                &project,
                id,
                &turn,
                &approval,
                replacement,
                label,
            )?),
            AuthoringCommand::Select { id, proposal } => {
                json(authoring::select(&project, id, &proposal)?)
            }
            AuthoringCommand::Reject { id, proposal } => {
                json(authoring::reject(&project, id, &proposal)?)
            }
            AuthoringCommand::Constraints { id, constraints } => {
                json(authoring::set_constraints(&project, id, constraints)?)
            }
            AuthoringCommand::Apply {
                id,
                proposal,
                result,
                buffer,
            } => {
                let applied = authoring::apply(&project, id, &proposal, &result, &buffer)?;
                json(self.chapter(applied.document_id)?)
            }
            AuthoringCommand::Undo { id, buffer } => {
                let applied = authoring::undo(&project, id, &buffer)?;
                json(self.chapter(applied.document_id)?)
            }
            AuthoringCommand::ApplyTarget {
                id,
                proposal,
                result,
                buffer,
            } => json(authoring::apply_target(
                &project, id, &proposal, &result, &buffer,
            )?),
        }
    }
}

fn json(value: impl Serialize) -> Result<serde_json::Value> {
    serde_json::to_value(value).map_err(Error::AuthoringResponse)
}
