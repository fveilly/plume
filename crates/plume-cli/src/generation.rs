use crate::{authoring::ExtractionBudget, print_json};
use clap::{Subcommand, ValueEnum};
use narrative_context::authoring::Budget;
use narrative_core::ContentHash;
use narrative_project::{
    Project,
    authoring::{GenerationStrategy, ReadScope},
    canon::Audience,
};
use narrative_workflows::generation::{self, Prepare};
use std::{error::Error, fs::File, io, path::PathBuf};
use uuid::Uuid;

#[derive(Clone, Copy, ValueEnum)]
pub(super) enum Strategy {
    Direct,
    PlanFirst,
}

#[derive(Subcommand)]
pub(super) enum Command {
    /// Save a brief, a reserved creation target and optional ordered scene briefs.
    Prepare {
        #[arg(long)]
        grant: ContentHash,
        #[arg(long)]
        brief: PathBuf,
        #[arg(long, default_value = "direct")]
        strategy: Strategy,
        /// Local JSON array of scene briefs and optional target_words for plan-first.
        #[arg(long, required_if_eq("strategy", "plan-first"))]
        outline: Option<PathBuf>,
        /// Optional JSON read grant for exact existing scenes and canon references.
        #[arg(long)]
        read_scope: Option<PathBuf>,
        #[arg(long, default_value_t = 6000)]
        budget: usize,
        #[arg(long, default_value_t = 8192)]
        context_window: usize,
        #[arg(long, default_value_t = 1024)]
        output_cap: usize,
        #[arg(long, default_value_t = 8192)]
        total_output: u64,
    },
    /// Preview the next stage's current inputs, budget and approval digest.
    Preview { id: Uuid },
    /// Stream a local JSON Lines fixture into the approved stage.
    RunMock {
        id: Uuid,
        #[arg(long)]
        approve: ContentHash,
        /// Local stream file. Use - to read from stdin.
        #[arg(long)]
        from: PathBuf,
    },
    /// Read stored drafts, progress and acceptance history.
    Inspect { id: Uuid },
    /// Show consequences of a committed creation. Private details require explicit access.
    Impact {
        id: Uuid,
        #[arg(long)]
        proposal: ContentHash,
        #[arg(long)]
        allow_private: bool,
    },
    /// Prepare an extraction plan from a committed creation's exact new scenes.
    Reextract {
        id: Uuid,
        #[arg(long)]
        proposal: ContentHash,
        #[command(flatten)]
        budget: ExtractionBudget,
    },
    /// Stop the active mock stream and keep its last checkpoint.
    Cancel { id: Uuid },
    /// Archive the partial text and restart the incomplete stage within the remaining budget.
    Restart { id: Uuid },
    /// Stage an exact creation diff for the next unaccepted completed stage.
    Review {
        id: Uuid,
        /// Stage the entire completed chapter before any scenes have been accepted.
        #[arg(long)]
        whole_chapter: bool,
    },
    /// Explicitly accept the creation proposal from the review.
    Apply {
        id: Uuid,
        #[arg(long)]
        proposal: ContentHash,
        #[arg(long, required = true)]
        accept: bool,
    },
}

pub(super) fn run(project: &Project, command: Command) -> Result<(), Box<dyn Error>> {
    match command {
        Command::Prepare {
            grant,
            brief,
            strategy,
            outline,
            read_scope,
            budget,
            context_window,
            output_cap,
            total_output,
        } => {
            let outline = outline
                .map(|path| read_json(project, path))
                .transpose()?
                .unwrap_or_default();
            let read_scope = read_scope
                .map(|path| read_json(project, path))
                .transpose()?
                .unwrap_or(ReadScope {
                    scenes: vec![],
                    audience: Audience::Reader,
                    cutoff: None,
                    story_time: None,
                    references: vec![],
                });
            let view = generation::prepare(
                project,
                Prepare {
                    grant,
                    brief: project.read_local_text(&brief)?,
                    strategy: match strategy {
                        Strategy::Direct => GenerationStrategy::Direct,
                        Strategy::PlanFirst => GenerationStrategy::PlanFirst,
                    },
                    outline,
                    read_scope,
                    budget: Budget {
                        input_cap: budget,
                        context_window,
                        output_reserve: output_cap,
                    },
                    total_output_units: total_output,
                },
            )?;
            print_json(&view)?;
        }
        Command::Preview { id } => print_json(&generation::preview(project, id)?)?,
        Command::RunMock { id, approve, from } => {
            let view = if from == std::path::Path::new("-") {
                generation::run_mock(project, id, &approve, io::stdin().lock())?
            } else {
                generation::run_mock(project, id, &approve, io::BufReader::new(File::open(from)?))?
            };
            print_json(&view)?;
        }
        Command::Inspect { id } => print_json(&generation::inspect(project, id)?)?,
        Command::Impact {
            id,
            proposal,
            allow_private,
        } => {
            let edit = generation::accepted_edit(project, id, &proposal)?;
            if allow_private {
                print_json(&edit.review(project)?)?;
            } else {
                print_json(&edit.summary(project)?)?;
            }
        }
        Command::Reextract {
            id,
            proposal,
            budget,
        } => print_json(
            &generation::accepted_edit(project, id, &proposal)?
                .prepare_extraction(project, budget.into())?,
        )?,
        Command::Cancel { id } => print_json(&generation::cancel(project, id)?)?,
        Command::Restart { id } => print_json(&generation::restart(project, id)?)?,
        Command::Review { id, whole_chapter } => {
            print_json(&generation::review(project, id, whole_chapter)?)?
        }
        Command::Apply {
            id,
            proposal,
            accept: true,
        } => print_json(&generation::apply(project, id, &proposal)?)?,
        Command::Apply { .. } => {
            return Err("use --accept to apply the reviewed generation proposal".into());
        }
    }
    Ok(())
}

fn read_json<T: serde::de::DeserializeOwned>(
    project: &Project,
    path: PathBuf,
) -> Result<T, Box<dyn Error>> {
    Ok(serde_json::from_str(&project.read_local_text(&path)?)?)
}
