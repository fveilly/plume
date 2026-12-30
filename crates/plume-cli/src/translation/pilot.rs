use super::{Track, read_input};
use crate::print_json;
use clap::Subcommand;
use narrative_core::ContentHash;
use narrative_project::Project;
use narrative_translation::pilot;
use std::{error::Error, path::PathBuf};
use uuid::Uuid;

#[derive(Subcommand)]
pub(crate) enum PilotCommand {
    /// Show current exact paired passages, required roles, and terminology or intake blockers.
    Prepare {
        #[command(flatten)]
        track: Track,
        #[arg(long)]
        alignment: ContentHash,
    },
    /// List each translation pass once with its role, state and exact audit requests.
    Plan {
        #[command(flatten)]
        track: Track,
        #[arg(long)]
        alignment: ContentHash,
        /// Also ask for this translation role. A pass that already needs it is not repeated.
        #[arg(long)]
        role: Vec<String>,
        /// Maximum compact JSON size of each audit request in UTF-8 bytes.
        #[arg(long)]
        budget: usize,
        #[arg(long, default_value_t = 1)]
        examples: usize,
    },
    /// Record a complete manual audit report for the reviewed pair.
    Audit {
        file: PathBuf,
        #[command(flatten)]
        track: Track,
        #[arg(long)]
        alignment: ContentHash,
        #[arg(long)]
        actor: String,
        #[arg(long, required = true)]
        accept: bool,
    },
    /// Open an exact local audit, including any restricted continuity details.
    ShowAudit {
        #[command(flatten)]
        track: Track,
        #[arg(long)]
        audit: ContentHash,
        #[arg(long, required = true)]
        allow_private: bool,
    },
    /// Preview or explicitly accept an exact target-only repair for an audit finding.
    Repair {
        file: PathBuf,
        #[command(flatten)]
        track: Track,
        /// Supply the exact repair preview SHA-256 to apply the repair.
        #[arg(long, requires = "actor")]
        accept: Option<ContentHash>,
        #[arg(long, requires = "accept")]
        actor: Option<String>,
    },
    /// Prepare a candidate using the exact current audit reports.
    Finalize {
        #[command(flatten)]
        track: Track,
        #[arg(long)]
        alignment: ContentHash,
        #[arg(long, required = true)]
        audit: Vec<ContentHash>,
    },
    /// Record explicit author approval of a prepared candidate.
    Approve {
        #[command(flatten)]
        track: Track,
        #[arg(long)]
        candidate: ContentHash,
        #[arg(long)]
        actor: String,
        #[arg(long, requires = "waiver_rationale")]
        waive: Vec<Uuid>,
        #[arg(long, requires = "waive")]
        waiver_rationale: Option<String>,
        #[arg(long, required = true)]
        accept: bool,
    },
    /// Export the exact current approved target to a Markdown file.
    Publish {
        output: PathBuf,
        #[command(flatten)]
        track: Track,
        #[arg(long)]
        approval: ContentHash,
        #[arg(long, required = true)]
        accept: bool,
    },
}

pub(super) fn run(project: &Project, command: PilotCommand) -> Result<(), Box<dyn Error>> {
    match command {
        PilotCommand::Prepare { track, alignment } => {
            print_json(&pilot::prepare(project, &track.into(), &alignment)?)?;
        }
        PilotCommand::Plan {
            track,
            alignment,
            role,
            budget,
            examples,
        } => {
            print_json(&pilot::stage_plan(
                project,
                &track.into(),
                &alignment,
                &role,
                budget,
                examples,
            )?)?;
        }
        PilotCommand::Audit {
            file,
            track,
            alignment,
            actor,
            accept: _,
        } => {
            print_json(&pilot::audit(
                project,
                &track.into(),
                &alignment,
                read_input(&file)?,
                &actor,
            )?)?;
        }
        PilotCommand::ShowAudit { track, audit, .. } => {
            print_json(&pilot::open_audit(project, &track.into(), &audit)?)?;
        }
        PilotCommand::Repair {
            file,
            track,
            accept,
            actor,
        } => {
            let plan = read_input(&file)?;
            let track = track.into();
            if let Some((expected, author)) = accept.zip(actor) {
                print_json(&pilot::apply_repair(
                    project, &track, plan, &expected, &author,
                )?)?;
            } else {
                print_json(&pilot::preview_repair(project, &track, plan)?)?;
            }
        }
        PilotCommand::Finalize {
            track,
            alignment,
            audit,
        } => {
            print_json(&pilot::finalize(project, &track.into(), &alignment, audit)?)?;
        }
        PilotCommand::Approve {
            track,
            candidate,
            actor,
            waive,
            waiver_rationale,
            accept: _,
        } => {
            print_json(&pilot::approve(
                project,
                &track.into(),
                candidate,
                &actor,
                waive,
                waiver_rationale,
            )?)?;
        }
        PilotCommand::Publish {
            output,
            track,
            approval,
            accept: _,
        } => {
            print_json(&pilot::publish(project, &track.into(), approval, &output)?)?;
        }
    }
    Ok(())
}
