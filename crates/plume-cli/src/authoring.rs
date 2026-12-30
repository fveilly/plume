use crate::print_json;
use clap::{Args, Subcommand, ValueEnum};
use narrative_core::ContentHash;
use narrative_project::Project;
use narrative_workflows::authoring::{self, Mode, Turn};
use serde::de::DeserializeOwned;
use std::{error::Error, path::PathBuf};
use uuid::Uuid;

#[derive(Args)]
pub(super) struct ExtractionBudget {
    #[arg(long, default_value_t = 6000)]
    budget: usize,
    #[arg(long, default_value_t = 4000)]
    output_cap: usize,
}

impl From<ExtractionBudget> for narrative_context::extraction::Limits {
    fn from(args: ExtractionBudget) -> Self {
        Self {
            input_cap: args.budget,
            output_cap: args.output_cap,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
pub(super) enum TurnMode {
    Draft,
    Refine,
    Regenerate,
    Manual,
}

#[derive(Args)]
pub(super) struct TurnArgs {
    #[arg(long, default_value = "draft")]
    mode: TurnMode,
    #[arg(long)]
    instruction: Option<String>,
}

impl From<TurnArgs> for Turn {
    fn from(args: TurnArgs) -> Self {
        Self {
            mode: match args.mode {
                TurnMode::Draft => Mode::Draft,
                TurnMode::Refine => Mode::Refine,
                TurnMode::Regenerate => Mode::Regenerate,
                TurnMode::Manual => Mode::Manual,
            },
            instruction: args.instruction,
        }
    }
}

#[derive(Subcommand)]
pub(super) enum Command {
    /// Pin a UTF-16 selection in a saved, aligned translation group.
    PinTarget {
        #[arg(long)]
        spec: PathBuf,
    },
    /// Save a target-language session from an exact translation range grant.
    StartTarget {
        #[arg(long)]
        spec: PathBuf,
    },
    /// Save a session from a local JSON specification and an existing range grant.
    Start {
        #[arg(long)]
        spec: PathBuf,
    },
    /// List sessions for a saved document UUID.
    List { document: Uuid },
    /// Reopen the session with its saved alternatives and exact before/after diffs.
    Inspect { id: Uuid },
    /// Show consequences of an accepted source edit. Private details require explicit access.
    Impact {
        id: Uuid,
        #[arg(long)]
        allow_private: bool,
    },
    /// Prepare a saved extraction plan for the changed scenes of an exact accepted edit.
    Reextract {
        id: Uuid,
        #[command(flatten)]
        budget: ExtractionBudget,
    },
    /// Show the exact context and approval digest for a turn.
    Preview {
        id: Uuid,
        #[command(flatten)]
        turn: TurnArgs,
    },
    /// Stage a local Markdown replacement or mock reply against the preview.
    Stage {
        id: Uuid,
        #[command(flatten)]
        turn: TurnArgs,
        #[arg(long)]
        approve: ContentHash,
        #[arg(long)]
        from: PathBuf,
        #[arg(long)]
        label: Option<String>,
    },
    /// Choose a saved draft for refinement or promotion.
    Select { id: Uuid, proposal: ContentHash },
    /// Reject a saved draft while keeping its history.
    Reject { id: Uuid, proposal: ContentHash },
    /// Replace the session constraints with an explicit JSON array of strings.
    Constraints {
        id: Uuid,
        #[arg(long)]
        from: PathBuf,
    },
    /// Apply the chosen draft against the exact editor buffer.
    Apply {
        id: Uuid,
        #[arg(long)]
        proposal: ContentHash,
        #[arg(long)]
        result: ContentHash,
        #[arg(long)]
        buffer: PathBuf,
        #[arg(long, required = true)]
        accept: bool,
    },
    /// Apply the chosen draft to the pinned translation group.
    ApplyTarget {
        id: Uuid,
        #[arg(long)]
        proposal: ContentHash,
        #[arg(long)]
        result: ContentHash,
        #[arg(long)]
        buffer: PathBuf,
        #[arg(long, required = true)]
        accept: bool,
    },
    /// Undo the accepted edit while its revision and clean buffer still match.
    Undo {
        id: Uuid,
        #[arg(long)]
        buffer: PathBuf,
        #[arg(long, required = true)]
        accept: bool,
    },
}

pub(super) fn run(project: &Project, command: Command) -> Result<(), Box<dyn Error>> {
    match command {
        Command::PinTarget { spec } => {
            print_json(&authoring::pin_target(project, read_json(project, spec)?)?)?
        }
        Command::StartTarget { spec } => print_json(&authoring::start_target(
            project,
            read_json(project, spec)?,
        )?)?,
        Command::Start { spec } => {
            print_json(&authoring::start(project, read_json(project, spec)?)?)?
        }
        Command::List { document } => print_json(&authoring::list(project, document)?)?,
        Command::Inspect { id } => print_json(&authoring::inspect(project, id)?)?,
        Command::Impact { id, allow_private } => {
            let edit = authoring::accepted_edit(project, id)?;
            if allow_private {
                print_json(&edit.review(project)?)?;
            } else {
                print_json(&edit.summary(project)?)?;
            }
        }
        Command::Reextract { id, budget } => print_json(
            &authoring::accepted_edit(project, id)?.prepare_extraction(project, budget.into())?,
        )?,
        Command::Preview { id, turn } => {
            print_json(&authoring::preview(project, id, &turn.into())?)?
        }
        Command::Stage {
            id,
            turn,
            approve,
            from,
            label,
        } => print_json(&authoring::stage(
            project,
            id,
            &turn.into(),
            &approve,
            project.read_local_text(&from)?,
            label,
        )?)?,
        Command::Select { id, proposal } => {
            print_json(&authoring::select(project, id, &proposal)?)?
        }
        Command::Reject { id, proposal } => {
            print_json(&authoring::reject(project, id, &proposal)?)?
        }
        Command::Constraints { id, from } => print_json(&authoring::set_constraints(
            project,
            id,
            read_json(project, from)?,
        )?)?,
        Command::Apply {
            id,
            proposal,
            result,
            buffer,
            accept: true,
        } => print_json(&authoring::apply(
            project,
            id,
            &proposal,
            &result,
            &read_json(project, buffer)?,
        )?)?,
        Command::ApplyTarget {
            id,
            proposal,
            result,
            buffer,
            accept: true,
        } => print_json(&authoring::apply_target(
            project,
            id,
            &proposal,
            &result,
            &read_json(project, buffer)?,
        )?)?,
        Command::Undo {
            id,
            buffer,
            accept: true,
        } => print_json(&authoring::undo(project, id, &read_json(project, buffer)?)?)?,
        Command::Apply { .. } | Command::Undo { .. } => {
            return Err("use --accept to change the manuscript".into());
        }
        Command::ApplyTarget { .. } => return Err("use --accept to change the target draft".into()),
    }
    Ok(())
}

fn read_json<T: DeserializeOwned>(project: &Project, path: PathBuf) -> Result<T, Box<dyn Error>> {
    Ok(serde_json::from_str(&project.read_local_text(&path)?)?)
}
