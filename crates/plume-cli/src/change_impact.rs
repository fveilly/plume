use crate::print_json;
use clap::Subcommand;
use narrative_core::ContentHash;
use narrative_project::Project;
use narrative_workflows::impact_scan::{self, Connection, Options};
use std::{error::Error, path::PathBuf};
use uuid::Uuid;

#[derive(Subcommand)]
pub(super) enum ChangeImpactCommand {
    /// Freeze exact candidates and run a local deterministic impact preview.
    Preview {
        request: PathBuf,
        #[arg(long, required = true)]
        allow_private: bool,
    },
    /// Open a restricted report and check its base and candidate revisions.
    Show {
        sha256: ContentHash,
        #[arg(long, required = true)]
        allow_private: bool,
    },
    /// Stage and validate a private group of scene-scoped manuscript repairs.
    RepairStage {
        request: PathBuf,
        #[arg(long, required = true)]
        allow_private: bool,
    },
    /// Review frozen staged diffs, prerequisite batches, and current readiness.
    RepairShow {
        sha256: ContentHash,
        #[arg(long, required = true)]
        allow_private: bool,
    },
    /// Cancel an exact staged repair plan and retain its review history.
    RepairCancel {
        sha256: ContentHash,
        #[arg(long, required = true)]
        allow_private: bool,
    },
    /// Publish the exact staged manuscript repairs with acknowledged open issues.
    RepairCommit {
        sha256: ContentHash,
        #[arg(long)]
        author: String,
        #[arg(long, required = true)]
        accept_open_issues: bool,
        #[arg(long)]
        activate_decisions: bool,
        #[arg(long, conflicts_with = "activate_decisions")]
        activate_worldbuilding: bool,
        #[arg(long, required = true)]
        allow_private: bool,
    },
    /// Restore the exact pre-commit manuscript snapshots as a new checked transaction.
    RepairRevert {
        sha256: ContentHash,
        #[arg(long)]
        commit: ContentHash,
        #[arg(long)]
        author: String,
        #[arg(long, required = true)]
        accept: bool,
        #[arg(long, required = true)]
        allow_private: bool,
    },
    /// Prepare a bounded local semantic scan for review without sending a request.
    SemanticPlan {
        sha256: ContentHash,
        #[arg(long)]
        document: Uuid,
        #[arg(long, default_value_t = 1)]
        start_scene: usize,
        #[arg(long, default_value_t = 6)]
        max_scenes: usize,
        #[arg(long, default_value_t = 48_000)]
        input_budget: usize,
        #[arg(long, default_value = "http://127.0.0.1:11434")]
        endpoint: String,
        #[arg(long)]
        model: String,
        #[arg(long, default_value_t = 8192)]
        context_window: usize,
        #[arg(long, default_value_t = 768)]
        max_output_tokens: usize,
        #[arg(long, required = true)]
        allow_private: bool,
    },
    /// Run the exact approved plan on its loopback model. Ctrl+C cancels the scan.
    SemanticRun {
        #[arg(long)]
        approve: ContentHash,
        #[arg(long, required = true)]
        allow_private: bool,
    },
    /// Record a current result's findings on facts as possible uses to review.
    SemanticKeep {
        sha256: ContentHash,
        #[arg(long, required = true)]
        allow_private: bool,
    },
    /// Open a restricted semantic result and recheck its frozen base.
    SemanticShow {
        sha256: ContentHash,
        #[arg(long, required = true)]
        allow_private: bool,
    },
}

pub(super) fn run(project: &Project, command: ChangeImpactCommand) -> Result<(), Box<dyn Error>> {
    match command {
        ChangeImpactCommand::Preview {
            request,
            allow_private: _,
        } => {
            print_json(&project.preview_change_file(&request)?)?;
        }
        ChangeImpactCommand::Show {
            sha256,
            allow_private: _,
        } => {
            print_json(&project.review_change_impact(&sha256)?)?;
        }
        ChangeImpactCommand::RepairStage {
            request,
            allow_private: _,
        } => print_json(&project.stage_repair_file(&request)?)?,
        ChangeImpactCommand::RepairShow {
            sha256,
            allow_private: _,
        } => print_json(&project.review_repairs(&sha256)?)?,
        ChangeImpactCommand::RepairCancel {
            sha256,
            allow_private: _,
        } => print_json(&project.cancel_repairs(&sha256)?)?,
        ChangeImpactCommand::RepairCommit {
            sha256,
            author,
            accept_open_issues,
            activate_decisions,
            activate_worldbuilding,
            allow_private: _,
        } => {
            let result = if activate_worldbuilding {
                project.commit_repairs_with_worldbuilding(&sha256, &author, accept_open_issues)?
            } else if activate_decisions {
                project.commit_repairs_with_decisions(&sha256, &author, accept_open_issues)?
            } else {
                project.commit_repairs(&sha256, &author, accept_open_issues)?
            };
            print_json(&result)?;
        }
        ChangeImpactCommand::RepairRevert {
            sha256,
            commit,
            author,
            accept: _,
            allow_private: _,
        } => print_json(&project.revert_repairs(&sha256, &commit, &author)?)?,
        ChangeImpactCommand::SemanticPlan {
            sha256,
            document,
            start_scene,
            max_scenes,
            input_budget,
            endpoint,
            model,
            context_window,
            max_output_tokens,
            allow_private: _,
        } => {
            print_json(&impact_scan::prepare(
                project,
                Options {
                    change_sha256: sha256,
                    document_id: document,
                    start_scene,
                    max_scenes,
                    input_budget,
                    connection: Connection {
                        endpoint,
                        model,
                        context_window,
                        max_output_tokens,
                    },
                },
            )?)?;
        }
        ChangeImpactCommand::SemanticRun {
            approve,
            allow_private: _,
        } => {
            let runtime = crate::remote::runtime()?;
            let result = runtime.block_on(impact_scan::run(
                project,
                &approve,
                async {
                    let _ = tokio::signal::ctrl_c().await;
                },
                |progress| {
                    if let Some(scene) = progress.current_scene {
                        eprintln!(
                            "Reviewing scene {scene} ({} of {} requests finished)",
                            progress.finished, progress.planned
                        );
                    }
                },
            ))?;
            print_json(&result)?;
        }
        ChangeImpactCommand::SemanticKeep {
            sha256,
            allow_private: _,
        } => print_json(&impact_scan::keep(project, &sha256)?)?,
        ChangeImpactCommand::SemanticShow {
            sha256,
            allow_private: _,
        } => print_json(&impact_scan::show(project, &sha256)?)?,
    }
    Ok(())
}
