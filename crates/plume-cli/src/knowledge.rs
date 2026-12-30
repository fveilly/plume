use crate::print_json;
use clap::{ArgGroup, Args, Subcommand, ValueEnum};
use narrative_core::{ContentHash, SourceRef};
use narrative_index::knowledge::{self, ReaderGrant, Scope, Target};
use narrative_project::{
    Project,
    canon::SceneRef,
    knowledge::{
        AssertionRef, Branch, Disposition, EventPair, NarrativeScope, Records, ReviewBinding,
        SceneBoundary, StateQuery, StateView, TimelineQuery,
    },
};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::json;
use std::{error::Error, path::PathBuf};
use uuid::Uuid;

#[derive(Subcommand)]
pub(super) enum Command {
    /// Save a complete draft knowledge document with the existing records preserved.
    Draft {
        #[arg(long)]
        file: PathBuf,
        /// Required when a document already exists. Use the SHA-256 of its saved bytes.
        #[arg(long)]
        expected: Option<ContentHash>,
    },
    /// Get the exact reader cutoff for a current chapter and scene.
    Scene {
        #[arg(long)]
        chapter: usize,
        #[arg(long)]
        scene: usize,
    },
    /// Print the immutable binding for a record the author intends to review.
    #[command(group(ArgGroup::new("review_target").required(true).args(["assertion_revision", "usage"])))]
    ReviewBinding {
        #[arg(long)]
        assertion_revision: Option<Uuid>,
        #[arg(long)]
        usage: Option<Uuid>,
    },
    /// Record the author's explicit disposition for a saved review binding.
    Review {
        #[arg(long)]
        binding: PathBuf,
        #[arg(long, value_enum)]
        disposition: ReviewDisposition,
        #[arg(long, default_value = "author")]
        actor: String,
    },
    /// Find exact references in the local author view, reader preview or approval grant.
    References(References),
    /// List the unchanged passages that rest on what an approved fact said before.
    Outdated,
    /// List reviewed events with their authored times and direct precedence links.
    Events {
        #[arg(long)]
        character: Option<Uuid>,
        #[arg(long, default_value_t = narrative_index::DEFAULT_LIMIT)]
        limit: usize,
    },
    /// Check that the dates, order and delays recorded on reviewed events can all hold.
    Chronology {
        /// Also say how two events are placed.
        #[arg(long, num_args = 2, value_names = ["FIRST", "SECOND"])]
        between: Option<Vec<Uuid>>,
    },
    /// Inspect a character at an exact saved scene boundary or a cited event.
    State {
        #[arg(long)]
        character: Uuid,
        #[arg(long)]
        at_scene: PathBuf,
        #[arg(long, value_enum, conflicts_with = "event")]
        boundary: Option<Boundary>,
        #[arg(long)]
        event: Option<Uuid>,
        #[arg(long)]
        history: bool,
        /// Also count passages placed after this scene in the manuscript.
        #[arg(long)]
        later_passages: bool,
        /// Preview the state as if every pending fact were approved.
        #[arg(long, conflicts_with = "alternative")]
        proposed: bool,
        /// Limit the preview to one pending fact revision. Repeat it for several.
        #[arg(long, conflicts_with_all = ["proposed", "alternative"])]
        proposal: Vec<Uuid>,
        /// Preview an unpublished alternative.
        #[arg(long)]
        alternative: Option<Uuid>,
        #[arg(long, default_value_t = narrative_index::DEFAULT_LIMIT)]
        limit: usize,
    },
}

#[derive(Clone, Copy, ValueEnum)]
pub(super) enum Boundary {
    Start,
    End,
}

#[derive(Clone, Copy, ValueEnum)]
pub(super) enum ReviewDisposition {
    Approve,
    Reject,
    Withdraw,
}

#[derive(Args)]
#[command(group(ArgGroup::new("reference_target").required(true).args(["property", "assertion", "passage"])))]
pub(super) struct References {
    /// Property UUID.
    #[arg(long)]
    property: Option<Uuid>,
    /// JSON file containing an exact AssertionRef.
    #[arg(long)]
    assertion: Option<PathBuf>,
    /// JSON file containing a SourceRef for a passage.
    #[arg(long)]
    passage: Option<PathBuf>,
    /// Inspect historical and withdrawn links as the local author.
    #[arg(long, conflicts_with_all = ["at_scene", "grant"])]
    history: bool,
    /// Inspect an alternative branch as the local author. Defaults to the main branch.
    #[arg(long, conflicts_with_all = ["at_scene", "grant"])]
    branch: Option<Uuid>,
    /// JSON scene binding for the local author preview, which includes draft labels.
    #[arg(long, conflicts_with = "grant")]
    at_scene: Option<PathBuf>,
    /// JSON grant with the project ID, exact scene and explicit review receipt IDs.
    #[arg(long)]
    grant: Option<PathBuf>,
    #[arg(long, default_value_t = narrative_index::DEFAULT_LIMIT)]
    limit: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LocalGrant {
    project_id: Uuid,
    at: SceneRef,
    approval_ids: Vec<Uuid>,
}

pub(super) fn run(project: &Project, command: Command) -> Result<(), Box<dyn Error>> {
    match command {
        Command::Draft { file, expected } => {
            let records: Records = read_json(project, file)?;
            let sha256 = project.save_knowledge_draft(expected.as_ref(), &records)?;
            print_json(&json!({"sha256": sha256}))?;
        }
        Command::Scene { chapter, scene } => print_json(&project.canon_scene(chapter, scene)?)?,
        Command::ReviewBinding {
            assertion_revision,
            usage,
        } => {
            let snapshot = project
                .load_knowledge()?
                .ok_or("no knowledge document has been saved")?;
            let binding = match (assertion_revision, usage) {
                (Some(id), None) => snapshot.records.assertion_review_binding(id)?,
                (None, Some(id)) => snapshot.records.usage_review_binding(id)?,
                _ => return Err("select exactly one knowledge record to review".into()),
            };
            print_json(&binding)?;
        }
        Command::Review {
            binding,
            disposition,
            actor,
        } => {
            let binding: ReviewBinding = read_json(project, binding)?;
            let disposition = match disposition {
                ReviewDisposition::Approve => Disposition::Approved,
                ReviewDisposition::Reject => Disposition::Rejected,
                ReviewDisposition::Withdraw => Disposition::Withdrawn,
            };
            print_json(&project.review_knowledge(&binding, disposition, &actor)?)?;
        }
        Command::Outdated => print_json(&project.approved_facts()?.outdated())?,
        Command::References(args) => references(project, args)?,
        Command::Events { character, limit } => print_json(&project.story_events(
            TimelineQuery {
                at: None,
                character_id: character,
                limit,
            },
            NarrativeScope::Author,
        )?)?,
        Command::Chronology { between } => {
            let between = between.as_deref().and_then(|ids| match ids {
                &[first, second] => Some(EventPair { first, second }),
                _ => None,
            });
            print_json(&project.check_chronology(None, between, NarrativeScope::Author)?)?;
        }
        Command::State {
            character,
            at_scene,
            boundary,
            event,
            history,
            later_passages,
            proposed,
            proposal,
            alternative,
            limit,
        } => {
            let boundary = match (event, boundary) {
                (Some(event_id), _) => SceneBoundary::Event { event_id },
                (_, Some(Boundary::Start)) => SceneBoundary::Start,
                _ => SceneBoundary::End,
            };
            let view = match alternative {
                Some(id) => StateView::Alternative { id },
                None if proposed => StateView::Proposed { revisions: None },
                None if !proposal.is_empty() => StateView::Proposed {
                    revisions: Some(proposal.into_iter().collect()),
                },
                None => StateView::Approved,
            };
            print_json(&project.character_state_at(
                StateQuery {
                    at: read_json(project, at_scene)?,
                    character_id: character,
                    boundary,
                    history,
                    later_passages,
                    view,
                    limit,
                },
                NarrativeScope::Author,
            )?)?;
        }
    }
    Ok(())
}

fn references(project: &Project, args: References) -> Result<(), Box<dyn Error>> {
    let assertion: Option<AssertionRef> = args
        .assertion
        .map(|path| read_json(project, path))
        .transpose()?;
    let passage: Option<SourceRef> = args
        .passage
        .map(|path| read_json(project, path))
        .transpose()?;
    let target = match (args.property, assertion.as_ref(), passage.as_ref()) {
        (Some(id), None, None) => Target::Property(id),
        (None, Some(assertion), None) => Target::Assertion(assertion),
        (None, None, Some(passage)) => Target::Passage(passage),
        _ => return Err("select exactly one knowledge reference target".into()),
    };
    let result = if let Some(grant) = args.grant {
        let grant: LocalGrant = read_json(project, grant)?;
        knowledge::approved_references(
            project,
            target,
            ReaderGrant {
                project_id: grant.project_id,
                at: &grant.at,
                approval_ids: &grant.approval_ids,
            },
            args.limit,
        )?
    } else {
        let at: Option<SceneRef> = args
            .at_scene
            .map(|path| read_json(project, path))
            .transpose()?;
        let scope = match &at {
            Some(at) => Scope::ReaderPreview { at },
            None => Scope::Author {
                branch: args
                    .branch
                    .map_or(Branch::Main, |id| Branch::Alternative { id }),
                include_history: args.history,
            },
        };
        knowledge::author_references(project, target, scope, args.limit)?
    };
    print_json(&result)
}

fn read_json<T: DeserializeOwned>(project: &Project, path: PathBuf) -> Result<T, Box<dyn Error>> {
    Ok(serde_json::from_str(&project.read_local_text(&path)?)?)
}
