use crate::print_json;
use clap::{Args, Subcommand};
use narrative_core::ContentHash;
use narrative_project::{DecisionRevision, Project};
use std::{error::Error, path::PathBuf};
use uuid::Uuid;

#[derive(Subcommand)]
pub(super) enum DecisionCommand {
    /// List active decisions. Include proposals and rejected decisions with --all.
    List {
        #[arg(long)]
        all: bool,
    },
    /// Read a decision, defaulting to its active revision if one exists.
    Show {
        id: Uuid,
        #[arg(long)]
        revision: Option<Uuid>,
    },
    /// Propose a JSON decision or an exact successor to a previous decision.
    Propose {
        file: PathBuf,
        #[arg(long)]
        decision: Option<Uuid>,
        #[arg(long, requires_all = ["decision", "base_sha256"])]
        base_revision: Option<Uuid>,
        #[arg(long, requires_all = ["decision", "base_revision"])]
        base_sha256: Option<ContentHash>,
        #[arg(long, default_value = "author")]
        actor: String,
    },
    /// Open a new candidate from the exact active decision revision.
    Reopen {
        id: Uuid,
        #[command(flatten)]
        review: AuthorReview,
    },
    /// Save a new immutable candidate revision.
    Revise {
        id: Uuid,
        file: PathBuf,
        #[command(flatten)]
        review: AuthorReview,
    },
    /// Mark a candidate provisional for deliberate review.
    Provisional {
        id: Uuid,
        #[command(flatten)]
        review: AuthorReview,
    },
    /// Preview direct explicit references against the open candidate.
    Impact {
        id: Uuid,
        #[command(flatten)]
        expected: ExpectedRevision,
    },
    /// Activate the exact reviewed candidate and supersede its approved base.
    Approve {
        id: Uuid,
        #[command(flatten)]
        review: AuthorReview,
        #[arg(long, required = true)]
        accept: bool,
    },
    /// Reject the exact reviewed candidate.
    Reject {
        id: Uuid,
        #[command(flatten)]
        review: AuthorReview,
    },
}

#[derive(Args)]
pub(super) struct ExpectedRevision {
    /// UUID of the decision revision being reviewed.
    #[arg(long)]
    revision: Uuid,
    /// SHA-256 of the decision definition being reviewed.
    #[arg(long)]
    sha256: ContentHash,
}

#[derive(Args)]
pub(super) struct AuthorReview {
    #[command(flatten)]
    expected: ExpectedRevision,
    /// Local author label recorded in decision history.
    #[arg(long, default_value = "author")]
    actor: String,
}

impl From<ExpectedRevision> for DecisionRevision {
    fn from(expected: ExpectedRevision) -> Self {
        Self {
            id: expected.revision,
            sha256: expected.sha256,
        }
    }
}

pub(super) fn run(project: &Project, command: DecisionCommand) -> Result<(), Box<dyn Error>> {
    match command {
        DecisionCommand::List { all } => print_json(&project.decisions(all)?),
        DecisionCommand::Show { id, revision } => print_json(&project.decision(id, revision)?),
        DecisionCommand::Propose {
            file,
            decision,
            base_revision,
            base_sha256,
            actor,
        } => {
            let base = base_revision
                .zip(base_sha256)
                .map(|(id, sha256)| DecisionRevision { id, sha256 });
            print_json(&project.propose_decision(&file, decision.map(|id| (id, base)), &actor)?)
        }
        DecisionCommand::Reopen { id, review } => {
            print_json(&project.reopen_decision(id, &review.expected.into(), &review.actor)?)
        }
        DecisionCommand::Revise { id, file, review } => print_json(&project.revise_decision(
            id,
            &review.expected.into(),
            &file,
            &review.actor,
        )?),
        DecisionCommand::Provisional { id, review } => print_json(
            &project.mark_decision_provisional(id, &review.expected.into(), &review.actor)?,
        ),
        DecisionCommand::Impact { id, expected } => {
            print_json(&project.preview_decision_impact(id, &expected.into())?)
        }
        DecisionCommand::Approve {
            id,
            review,
            accept: _,
        } => print_json(&project.approve_decision(id, &review.expected.into(), &review.actor)?),
        DecisionCommand::Reject { id, review } => {
            print_json(&project.reject_decision(id, &review.expected.into(), &review.actor)?)
        }
    }
}
