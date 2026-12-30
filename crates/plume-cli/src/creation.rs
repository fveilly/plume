use clap::{Args, Subcommand};
use narrative_core::ContentHash;
use narrative_project::{CreationPlacement, Project, RevisionBinding};
use std::{error::Error, path::PathBuf};
use uuid::Uuid;

#[derive(Subcommand)]
pub(super) enum CreationCommand {
    /// Reserve a new chapter position, with optional Markdown to stage.
    Chapter {
        #[arg(long)]
        file_name: String,
        #[command(flatten)]
        position: Position,
        #[arg(long)]
        from: Option<PathBuf>,
    },
    /// Reserve a scene insertion against the exact saved chapter revision.
    Scene {
        #[arg(long)]
        document: Uuid,
        #[arg(long)]
        revision: Uuid,
        #[arg(long)]
        sha256: ContentHash,
        #[command(flatten)]
        position: Position,
        #[arg(long)]
        from: Option<PathBuf>,
    },
    /// Stage Markdown against a previously reserved creation grant.
    Propose {
        #[arg(long)]
        grant: ContentHash,
        #[arg(long)]
        from: PathBuf,
    },
    /// Reopen a creation proposal and verify that it is still current.
    Inspect { proposal: ContentHash },
    /// Explicitly accept the reviewed proposal by its exact digest.
    Apply {
        proposal: ContentHash,
        #[arg(long, required = true)]
        accept: bool,
    },
}

#[derive(Args)]
pub(super) struct Position {
    /// Insert before the first chapter or scene.
    #[arg(long, required_unless_present = "after", conflicts_with = "after")]
    first: bool,
    /// Insert after this chapter or scene UUID.
    #[arg(long)]
    after: Option<Uuid>,
}

pub(super) fn run(project: &Project, command: CreationCommand) -> Result<(), Box<dyn Error>> {
    let (placement, source) = match command {
        CreationCommand::Chapter {
            file_name,
            position,
            from,
        } => (
            CreationPlacement::Chapter {
                file_name,
                after_document_id: position.after,
            },
            from,
        ),
        CreationCommand::Scene {
            document,
            revision,
            sha256,
            position,
            from,
        } => (
            CreationPlacement::Scene {
                base: RevisionBinding {
                    document_id: document,
                    revision_id: revision,
                    sha256,
                },
                after_scene_id: position.after,
            },
            from,
        ),
        CreationCommand::Propose { grant, from } => {
            return super::print_json(&project.propose_creation_from(&grant, &from)?);
        }
        CreationCommand::Inspect { proposal } => {
            return super::print_json(&project.inspect_creation(&proposal)?);
        }
        CreationCommand::Apply {
            proposal,
            accept: true,
        } => return super::print_json(&project.apply_creation(&proposal)?),
        CreationCommand::Apply { .. } => {
            return Err("use --accept to apply the reviewed creation proposal".into());
        }
    };
    let grant = project.reserve_creation(placement)?;
    if let Some(source) = source {
        super::print_json(&project.propose_creation_from(&grant.grant_sha256, &source)?)
    } else {
        super::print_json(&grant)
    }
}
