use crate::{Editor, Result};
use narrative_core::{ContentHash, SCHEMA_VERSION};
use narrative_project::change_impact::{
    CandidateOption, Limits, MAX_CANDIDATES, Mutation, Request, Review, SavedPreview, repairs,
};
use narrative_workflows::impact_scan;
use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use tokio::sync::oneshot;
use uuid::Uuid;

pub use narrative_workflows::impact_scan::Progress as ScanProgress;

#[derive(Default)]
pub(super) struct ScanSlot(Mutex<Option<PendingScan>>);

struct PendingScan {
    approval: ContentHash,
    cancel: Option<oneshot::Sender<()>>,
}

struct Running<'a>(&'a ScanSlot);

impl Drop for Running<'_> {
    fn drop(&mut self) {
        *self
            .0
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }
}

#[derive(Debug, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum ChangeImpactRequest {
    Options,
    Preview {
        candidates: Vec<Mutation>,
        scan_documents: Option<Vec<Uuid>>,
        #[serde(default)]
        limits: Limits,
    },
    Show {
        sha256: ContentHash,
    },
    RepairStage {
        request: repairs::Request,
    },
    RepairShow {
        sha256: ContentHash,
    },
    RepairCancel {
        sha256: ContentHash,
    },
    RepairCommit {
        sha256: ContentHash,
        author: String,
        accept_open_issues: bool,
        #[serde(default)]
        activate_decisions: bool,
        #[serde(default)]
        activate_worldbuilding: bool,
    },
    RepairRevert {
        sha256: ContentHash,
        commit: ContentHash,
        author: String,
    },
    SemanticPlan {
        options: impact_scan::Options,
    },
    SemanticShow {
        sha256: ContentHash,
    },
    /// Keep a scan's findings on facts as possible uses to review.
    SemanticKeep {
        sha256: ContentHash,
    },
}

#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum ChangeImpactResponse {
    Options {
        candidates: Vec<CandidateOption>,
        chapters: Vec<ChapterOption>,
        recent: Vec<SavedPreview>,
        limits: Limits,
        max_candidates: usize,
    },
    Preview {
        sha256: ContentHash,
        review: Box<Review>,
    },
    SemanticPlan(Box<impact_scan::PlanView>),
    SemanticResult(Box<impact_scan::RunView>),
    SemanticKept(impact_scan::Kept),
    Repair(Box<repairs::ReviewStage>),
}

#[derive(Debug, Serialize)]
pub struct ChapterOption {
    pub id: Uuid,
    pub file_name: String,
}

impl Editor {
    pub fn change_impact(&self, command: ChangeImpactRequest) -> Result<ChangeImpactResponse> {
        let project = self.project().reopen()?;
        match command {
            ChangeImpactRequest::Options => Ok(ChangeImpactResponse::Options {
                candidates: project.change_impact_candidates()?,
                chapters: project
                    .manifest()?
                    .chapters
                    .into_iter()
                    .map(|chapter| ChapterOption {
                        id: chapter.document_id,
                        file_name: chapter.file_name,
                    })
                    .collect(),
                recent: project.recent_change_impact_previews()?,
                limits: Limits::default(),
                max_candidates: MAX_CANDIDATES,
            }),
            ChangeImpactRequest::Preview {
                candidates,
                scan_documents,
                limits,
            } => {
                let receipt = project.preview_change_impact(Request {
                    schema_version: SCHEMA_VERSION,
                    candidates,
                    scan_documents,
                    limits,
                })?;
                let review = Box::new(project.review_change_impact(&receipt.change_sha256)?);
                Ok(ChangeImpactResponse::Preview {
                    sha256: receipt.change_sha256,
                    review,
                })
            }
            ChangeImpactRequest::Show { sha256 } => {
                let review = Box::new(project.review_change_impact(&sha256)?);
                Ok(ChangeImpactResponse::Preview { sha256, review })
            }
            ChangeImpactRequest::RepairStage { request } => Ok(ChangeImpactResponse::Repair(
                Box::new(project.stage_repairs(request)?),
            )),
            ChangeImpactRequest::RepairShow { sha256 } => Ok(ChangeImpactResponse::Repair(
                Box::new(project.review_repairs(&sha256)?),
            )),
            ChangeImpactRequest::RepairCancel { sha256 } => Ok(ChangeImpactResponse::Repair(
                Box::new(project.cancel_repairs(&sha256)?),
            )),
            ChangeImpactRequest::RepairCommit {
                sha256,
                author,
                accept_open_issues,
                activate_decisions,
                activate_worldbuilding,
            } => {
                if activate_worldbuilding {
                    if activate_decisions {
                        return Err(narrative_project::Error::from(narrative_project::change_impact::repairs::RepairError::ActivationMismatch).into());
                    }
                    project.commit_repairs_with_worldbuilding(
                        &sha256,
                        &author,
                        accept_open_issues,
                    )?;
                } else if activate_decisions {
                    project.commit_repairs_with_decisions(&sha256, &author, accept_open_issues)?;
                } else {
                    project.commit_repairs(&sha256, &author, accept_open_issues)?;
                }
                Ok(ChangeImpactResponse::Repair(Box::new(
                    project.review_repairs(&sha256)?,
                )))
            }
            ChangeImpactRequest::RepairRevert {
                sha256,
                commit,
                author,
            } => {
                project.revert_repairs(&sha256, &commit, &author)?;
                Ok(ChangeImpactResponse::Repair(Box::new(
                    project.review_repairs(&sha256)?,
                )))
            }
            ChangeImpactRequest::SemanticPlan { options } => {
                Ok(ChangeImpactResponse::SemanticPlan(Box::new(
                    impact_scan::prepare(&project, options)?,
                )))
            }
            ChangeImpactRequest::SemanticKeep { sha256 } => Ok(ChangeImpactResponse::SemanticKept(
                impact_scan::keep(&project, &sha256)?,
            )),
            ChangeImpactRequest::SemanticShow { sha256 } => {
                Ok(ChangeImpactResponse::SemanticResult(Box::new(
                    impact_scan::show(&project, &sha256)?,
                )))
            }
        }
    }

    pub async fn run_impact_scan(
        &self,
        approval: &ContentHash,
        progress: impl FnMut(ScanProgress),
    ) -> Result<ChangeImpactResponse> {
        let (cancel, cancelled) = oneshot::channel();
        {
            let mut slot = self
                .impact_scan
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if slot.is_some() {
                return Err(crate::Error::ImpactScanRunning);
            }
            *slot = Some(PendingScan {
                approval: approval.clone(),
                cancel: Some(cancel),
            });
        }
        let _running = Running(&self.impact_scan);
        let project = self.project().reopen()?;
        let result = impact_scan::run(
            &project,
            approval,
            async move {
                let _ = cancelled.await;
            },
            progress,
        )
        .await?;
        Ok(ChangeImpactResponse::SemanticResult(Box::new(result)))
    }

    pub fn cancel_impact_scan(&self, approval: &ContentHash) -> bool {
        let mut slot = self
            .impact_scan
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        slot.as_mut()
            .filter(|running| &running.approval == approval)
            .and_then(|running| running.cancel.take())
            .is_some_and(|sender| sender.send(()).is_ok())
    }
}
