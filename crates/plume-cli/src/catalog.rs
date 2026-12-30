use crate::print_json;
use clap::{Args, Subcommand};
use narrative_core::{ContentHash, Locale};
use narrative_project::{CatalogRevision, Project};
use std::{error::Error, path::PathBuf};
use uuid::Uuid;

#[derive(Subcommand)]
pub(super) enum CatalogCommand {
    /// List approved entries, optionally filtering by a name or alias.
    List {
        #[arg(long)]
        query: Option<String>,
    },
    /// Inspect an approved entity or an exact historical revision.
    Show {
        id: Uuid,
        #[arg(long)]
        revision: Option<Uuid>,
    },
    /// Find exact name and alias matches and report ambiguous identities.
    Resolve {
        name: String,
        #[arg(long)]
        locale: Option<Locale>,
    },
    /// Add a Markdown record to the candidate inbox.
    Propose {
        file: PathBuf,
        /// Target an existing entity. Omit to propose a new entity.
        #[arg(long, requires_all = ["base_revision", "base_sha256"])]
        entity: Option<Uuid>,
        #[arg(long, requires = "entity")]
        base_revision: Option<Uuid>,
        #[arg(long, requires = "entity")]
        base_sha256: Option<ContentHash>,
    },
    /// List candidate records and their review status.
    Candidates,
    /// Inspect a candidate or a historical version of its Markdown.
    Candidate {
        id: Uuid,
        #[arg(long)]
        revision: Option<Uuid>,
    },
    /// Save a new revision of a candidate before approval.
    Revise {
        id: Uuid,
        file: PathBuf,
        #[command(flatten)]
        expected: ExpectedRevision,
    },
    /// Make the reviewed candidate active for its entity.
    Approve {
        id: Uuid,
        #[command(flatten)]
        expected: ExpectedRevision,
        #[arg(long, required = true)]
        accept: bool,
    },
    /// Defer review of the current candidate revision.
    Defer {
        id: Uuid,
        #[command(flatten)]
        expected: ExpectedRevision,
    },
    /// Record the author's rejection of the current candidate revision.
    Reject {
        id: Uuid,
        #[command(flatten)]
        expected: ExpectedRevision,
    },
}

#[derive(Args)]
pub(super) struct ExpectedRevision {
    /// UUID of the candidate revision being reviewed.
    #[arg(long)]
    revision: Uuid,
    /// SHA-256 of the candidate Markdown being reviewed.
    #[arg(long)]
    sha256: ContentHash,
}

impl From<ExpectedRevision> for CatalogRevision {
    fn from(expected: ExpectedRevision) -> Self {
        Self {
            id: expected.revision,
            sha256: expected.sha256,
        }
    }
}

pub(super) fn run(project: &Project, command: CatalogCommand) -> Result<(), Box<dyn Error>> {
    match command {
        CatalogCommand::List { query } => print_json(&project.catalog_entities(query.as_deref())?),
        CatalogCommand::Show { id, revision } => print_json(&project.catalog_entity(id, revision)?),
        CatalogCommand::Resolve { name, locale } => {
            print_json(&project.catalog_resolve(&name, locale.as_ref())?)
        }
        CatalogCommand::Propose {
            file,
            entity,
            base_revision,
            base_sha256,
        } => {
            let update = entity
                .zip(base_revision)
                .zip(base_sha256)
                .map(|((entity, id), sha256)| (entity, CatalogRevision { id, sha256 }));
            print_json(&project.propose_entity(&file, update)?)
        }
        CatalogCommand::Candidates => print_json(&project.catalog_candidates()?),
        CatalogCommand::Candidate { id, revision } => {
            print_json(&project.catalog_candidate(id, revision)?)
        }
        CatalogCommand::Revise { id, file, expected } => {
            print_json(&project.revise_entity_candidate(id, &expected.into(), &file)?)
        }
        CatalogCommand::Approve {
            id,
            expected,
            accept: _,
        } => print_json(&project.approve_entity_candidate(id, &expected.into())?),
        CatalogCommand::Defer { id, expected } => {
            print_json(&project.defer_entity_candidate(id, &expected.into())?)
        }
        CatalogCommand::Reject { id, expected } => {
            print_json(&project.reject_entity_candidate(id, &expected.into())?)
        }
    }
}
