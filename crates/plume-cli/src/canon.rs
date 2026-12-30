use crate::print_json;
use clap::{Args, Subcommand, ValueEnum};
use narrative_core::ContentHash;
use narrative_project::{
    Project,
    canon::{Audience, CanonQuery, CanonRevision, TimeWindow},
};
use std::{error::Error, path::PathBuf};
use uuid::Uuid;

#[derive(Subcommand)]
pub(super) enum CanonCommand {
    /// List current canon heads and open candidates.
    List,
    /// Inspect an exact canon version as the project author.
    Show {
        id: Uuid,
        #[arg(long)]
        revision: Option<Uuid>,
    },
    /// Propose a claim or event from a JSON definition.
    Propose {
        file: PathBuf,
        #[arg(long, requires_all = ["base_revision", "base_sha256"])]
        id: Option<Uuid>,
        #[arg(long, requires = "id")]
        base_revision: Option<Uuid>,
        #[arg(long, requires = "id")]
        base_sha256: Option<ContentHash>,
        #[arg(long, default_value = "author")]
        actor: String,
    },
    /// Activate the exact reviewed candidate when it passes the canon checks.
    Approve {
        id: Uuid,
        #[command(flatten)]
        revision: ExactRevision,
        #[arg(long, default_value = "author")]
        actor: String,
        #[arg(long, required = true)]
        accept: bool,
    },
    /// Reject the exact reviewed candidate.
    Reject {
        id: Uuid,
        #[command(flatten)]
        revision: ExactRevision,
        #[arg(long, default_value = "author")]
        actor: String,
    },
    /// Read only the canon disclosed to the selected audience at a current scene.
    Query {
        #[arg(long)]
        chapter: usize,
        #[arg(long)]
        scene: usize,
        #[arg(long, value_enum, default_value = "reader")]
        audience: AudienceArg,
        #[arg(long, required_if_eq("audience", "character"))]
        character: Option<Uuid>,
        #[arg(long, requires = "through", allow_negative_numbers = true)]
        from: Option<i64>,
        #[arg(long, requires = "from", allow_negative_numbers = true)]
        through: Option<i64>,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    /// Run a restricted local continuity check and return spoiler-safe guidance.
    Audit {
        id: Uuid,
        #[command(flatten)]
        revision: ExactRevision,
        #[arg(long, required = true)]
        allow_private: bool,
    },
    /// Open a restricted audit report as the project author.
    AuditShow {
        sha256: ContentHash,
        #[arg(long, required = true)]
        allow_private: bool,
    },
}

#[derive(Clone, Copy, ValueEnum)]
pub(super) enum AudienceArg {
    Reader,
    Narrator,
    Character,
}

#[derive(Args)]
pub(super) struct ExactRevision {
    #[arg(long)]
    revision: Uuid,
    #[arg(long)]
    sha256: ContentHash,
}

impl From<ExactRevision> for CanonRevision {
    fn from(args: ExactRevision) -> Self {
        Self {
            id: args.revision,
            sha256: args.sha256,
        }
    }
}

pub(super) fn run(project: &Project, command: CanonCommand) -> Result<(), Box<dyn Error>> {
    match command {
        CanonCommand::List => print_json(&project.canon_records()?)?,
        CanonCommand::Show { id, revision } => print_json(&project.canon_record(id, revision)?)?,
        CanonCommand::Propose {
            file,
            id,
            base_revision,
            base_sha256,
            actor,
        } => {
            let update = id
                .zip(base_revision.zip(base_sha256))
                .map(|(id, (base, hash))| {
                    (
                        id,
                        CanonRevision {
                            id: base,
                            sha256: hash,
                        },
                    )
                });
            print_json(&project.propose_canon(&file, update, &actor)?)?;
        }
        CanonCommand::Approve {
            id,
            revision,
            actor,
            accept: _,
        } => print_json(&project.review_canon(id, &revision.into(), &actor, true)?)?,
        CanonCommand::Reject {
            id,
            revision,
            actor,
        } => print_json(&project.review_canon(id, &revision.into(), &actor, false)?)?,
        CanonCommand::Query {
            chapter,
            scene,
            audience,
            character,
            from,
            through,
            limit,
        } => {
            let audience = match (audience, character) {
                (AudienceArg::Reader, None) => Audience::Reader,
                (AudienceArg::Narrator, None) => Audience::Narrator,
                (AudienceArg::Character, Some(entity_id)) => Audience::Character { entity_id },
                _ => return Err("--character is required for character queries and applies only to that audience".into()),
            };
            let at = project.canon_scene(chapter, scene)?;
            let during = from
                .zip(through)
                .map(|(start, end)| TimeWindow { start, end });
            print_json(&project.query_canon(CanonQuery {
                audience,
                at,
                during,
                limit,
            })?)?;
        }
        CanonCommand::Audit {
            id,
            revision,
            allow_private: _,
        } => print_json(&project.audit_canon(id, &revision.into())?)?,
        CanonCommand::AuditShow {
            sha256,
            allow_private: _,
        } => print_json(&project.restricted_canon_audit(&sha256)?)?,
    }
    Ok(())
}
