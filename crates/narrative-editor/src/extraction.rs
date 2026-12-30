use crate::{Editor, Result};
use narrative_context::extraction::{Limits, bootstrap, bootstrap::review};
use narrative_core::ContentHash;
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;
use uuid::Uuid;

#[derive(Debug, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum ExtractionRequest {
    List,
    Generate {
        chapters: Vec<usize>,
        limits: Limits,
    },
    Inspect {
        id: Uuid,
    },
    Resume {
        id: Uuid,
        approve: ContentHash,
    },
    Refresh {
        id: Uuid,
    },
    Candidate {
        id: Uuid,
        sha256: ContentHash,
    },
    ReviewIdentity {
        id: Uuid,
        candidate: ContentHash,
        link_to: Option<Uuid>,
    },
    PreviewReview {
        id: Uuid,
        spec: review::Spec,
    },
    ApplyReview {
        id: Uuid,
        approve: ContentHash,
        spec: review::Spec,
    },
}

impl Editor {
    pub fn extraction(&self, command: ExtractionRequest) -> Result<Value> {
        let project = &self.project();
        Ok(match command {
            ExtractionRequest::List => serde_json::to_value(bootstrap::runs(project)?)?,
            ExtractionRequest::Generate { chapters, limits } => {
                serde_json::to_value(bootstrap::prepare(project, &chapters, limits)?)?
            }
            ExtractionRequest::Inspect { id } => {
                serde_json::to_value(bootstrap::inspect(project, id)?)?
            }
            ExtractionRequest::Resume { id, approve } => serde_json::to_value(
                bootstrap::resume_mock(project, id, &approve, &BTreeMap::new(), 1)?,
            )?,
            ExtractionRequest::Refresh { id } => {
                serde_json::to_value(bootstrap::refresh(project, id)?)?
            }
            ExtractionRequest::Candidate { id, sha256 } => {
                serde_json::to_value(review::show(project, id, &sha256)?)?
            }
            ExtractionRequest::ReviewIdentity {
                id,
                candidate,
                link_to,
            } => serde_json::to_value(bootstrap::review_identity(
                project, id, &candidate, link_to,
            )?)?,
            ExtractionRequest::PreviewReview { id, spec } => {
                serde_json::to_value(review::preview(project, id, spec)?)?
            }
            ExtractionRequest::ApplyReview { id, approve, spec } => {
                serde_json::to_value(review::apply(project, id, &approve, spec)?)?
            }
        })
    }
}
