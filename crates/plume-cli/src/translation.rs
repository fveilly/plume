mod pilot;

use crate::print_json;
use clap::{Args, Subcommand, ValueEnum};
use narrative_core::{ContentHash, Locale};
use narrative_project::{
    DraftRevision, GlossaryError, Project, RevisionBinding, TermRevision, TrackName,
    TranslationReference, TranslationTrack, knowledge::LiteraryRelation,
};
use narrative_translation::{alignment, calibration, context, drafting, facts, pilot::memory};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    error::Error,
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};
use uuid::Uuid;

#[derive(Subcommand)]
pub(super) enum TranslationCommand {
    /// Freeze an indexed source revision and write a chapter packet for a track.
    Intake {
        #[command(flatten)]
        track: Track,
        #[arg(long)]
        chapter: usize,
    },
    /// Preview a translation or bilingual audit request within a serialized byte budget.
    Context {
        #[command(flatten)]
        track: Track,
        #[command(flatten)]
        selection: ContextArgs,
    },
    /// Approve the exact current source revision for translation.
    ApproveSource {
        #[arg(long)]
        document: Uuid,
        #[arg(long)]
        revision: Uuid,
        #[arg(long)]
        sha256: ContentHash,
        #[arg(long)]
        actor: String,
        #[arg(long, required = true)]
        accept: bool,
    },
    /// Inspect glossary definitions, revision hashes and approval status.
    Terms {
        #[command(flatten)]
        track: Track,
    },
    /// Approve an exact glossary revision after reviewing its proposed forms.
    ApproveTerm {
        #[command(flatten)]
        track: Track,
        #[arg(long)]
        entry: Uuid,
        #[arg(long)]
        revision: Uuid,
        #[arg(long)]
        sha256: ContentHash,
        #[arg(long)]
        actor: String,
        #[arg(long, required = true)]
        accept: bool,
    },
    /// Import or inspect immutable target draft revisions.
    Draft {
        #[command(subcommand)]
        command: DraftCommand,
    },
    /// Validate and record ordered source-to-target block mappings.
    Align {
        #[command(subcommand)]
        command: AlignmentCommand,
    },
    /// Approve or retrieve bilingual calibration passages.
    Calibration {
        #[command(subcommand)]
        command: CalibrationCommand,
    },
    /// Search bilingual passages from approved published chapters.
    Memory {
        #[command(subcommand)]
        command: MemoryCommand,
    },
    /// Link an edition's words to approved facts and list the groups a change touches.
    Facts {
        #[command(subcommand)]
        command: FactsCommand,
    },
    /// Run the manual audit, repair and publication checkpoints for an exact chapter pair.
    Pilot {
        #[command(subcommand)]
        command: pilot::PilotCommand,
    },
}

#[derive(Args)]
pub(super) struct Track {
    #[arg(long)]
    target: Locale,
    /// Name of an independent edition for the target locale.
    #[arg(long)]
    track: Option<TrackName>,
}

impl From<Track> for TranslationTrack {
    fn from(args: Track) -> Self {
        Self {
            target: args.target,
            name: args.track,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum ContextMode {
    Draft,
    BilingualAudit,
}

#[derive(Args)]
pub(super) struct ContextArgs {
    #[arg(long, required_unless_present = "alignment", requires = "scene")]
    chapter: Option<usize>,
    #[arg(long, requires = "chapter")]
    scene: Option<usize>,
    /// Select one source block within the scene.
    #[arg(long, requires = "scene")]
    block: Option<Uuid>,
    #[arg(long, requires = "group", conflicts_with_all = ["chapter", "scene", "block"])]
    alignment: Option<ContentHash>,
    #[arg(long, requires = "alignment")]
    group: Option<Uuid>,
    #[arg(long, value_enum, default_value = "draft")]
    mode: ContextMode,
    /// Maximum compact JSON request size in UTF-8 bytes.
    #[arg(long)]
    budget: usize,
    /// Maximum number of relevant approved examples from earlier source passages.
    #[arg(long, default_value_t = 1)]
    examples: usize,
}

impl ContextArgs {
    fn into_spec(self) -> Result<context::Spec, Box<dyn Error>> {
        let selection = match (self.chapter.zip(self.scene), self.alignment.zip(self.group)) {
            (Some((chapter, scene)), None) => context::Selection::Scene {
                chapter,
                scene,
                block: self.block,
            },
            (None, Some((alignment, group_id))) => context::Selection::AlignedGroup {
                alignment,
                group_id,
            },
            _ => return Err("select a chapter and scene or an alignment and group".into()),
        };
        let mode = match self.mode {
            ContextMode::Draft => context::Mode::Draft,
            ContextMode::BilingualAudit => context::Mode::BilingualAudit,
        };
        Ok(context::Spec {
            mode,
            selection,
            input_cap: self.budget,
            max_examples: self.examples,
        })
    }
}

#[derive(Subcommand)]
pub(super) enum DraftCommand {
    /// Snapshot a UTF-8 target Markdown file for an exact indexed source revision.
    Import {
        file: PathBuf,
        #[command(flatten)]
        track: Track,
        #[arg(long)]
        document: Uuid,
        #[arg(long)]
        source_revision: Uuid,
        #[arg(long)]
        source_sha256: ContentHash,
        #[arg(long, requires = "base_sha256")]
        base: Option<Uuid>,
        #[arg(long, requires = "base")]
        base_sha256: Option<ContentHash>,
    },
    /// Show the current or a historical target snapshot and its ordered block IDs.
    Show {
        #[command(flatten)]
        track: Track,
        #[arg(long)]
        document: Uuid,
        #[arg(long)]
        revision: Option<Uuid>,
    },
    /// Stage a Markdown response and preview its change against an exact context request.
    Stage {
        file: PathBuf,
        #[command(flatten)]
        track: Track,
        /// JSON saved from translation context.
        #[arg(long)]
        context: PathBuf,
        /// SHA-256 of the reviewed drafting request.
        #[arg(long)]
        request: ContentHash,
    },
    /// Inspect a staged response and its target edit by proposal hash.
    Proposal {
        sha256: ContentHash,
        #[command(flatten)]
        track: Track,
    },
    /// Accept an exact proposal as a target revision or source-scoped fragment.
    Accept {
        sha256: ContentHash,
        #[command(flatten)]
        track: Track,
        #[arg(long)]
        actor: String,
        #[arg(long, required = true)]
        accept: bool,
    },
}

#[derive(Subcommand)]
pub(super) enum AlignmentCommand {
    /// Report mechanical issues and a review hash for a bilingual plan.
    Check {
        file: PathBuf,
        #[command(flatten)]
        track: Track,
    },
    /// Save a valid plan for its exact source and target revisions.
    Record {
        file: PathBuf,
        #[command(flatten)]
        track: Track,
        /// Supply the check result's review SHA-256 to explicitly approve target-only additions.
        #[arg(long, requires = "actor")]
        accept_additions: Option<ContentHash>,
        #[arg(long, requires = "accept_additions")]
        actor: Option<String>,
    },
    /// Inspect a saved plan and see whether its exact revisions are current.
    Show {
        sha256: ContentHash,
        #[command(flatten)]
        track: Track,
    },
}

#[derive(Subcommand)]
pub(super) enum CalibrationCommand {
    /// Approve an exact group as a curated bilingual example.
    Approve {
        #[command(flatten)]
        track: Track,
        #[arg(long)]
        alignment: ContentHash,
        #[arg(long)]
        group: Uuid,
        #[arg(long)]
        provenance: String,
        #[arg(long)]
        rights: String,
        #[arg(long)]
        tag: Vec<String>,
        #[arg(long)]
        actor: String,
        #[arg(long, required = true)]
        accept: bool,
    },
    /// Retrieve approved passages, optionally filtered by tag or including history.
    List {
        #[command(flatten)]
        track: Track,
        #[arg(long)]
        tag: Option<String>,
        /// Find exact or similar source text among approved examples.
        #[arg(long)]
        query: Option<String>,
        #[arg(long)]
        include_stale: bool,
    },
}

#[derive(Subcommand)]
pub(super) enum FactsCommand {
    /// List the groups a previewed change touches in each edition, or without one the groups that
    /// still rest on what a corrected fact said before.
    Impact {
        /// SHA-256 of a current change impact preview.
        #[arg(long)]
        change: Option<ContentHash>,
        /// Limit the report to one target locale.
        #[arg(long)]
        target: Option<Locale>,
        #[arg(long, requires = "target")]
        track: Option<TrackName>,
        #[arg(long, required = true)]
        allow_private: bool,
    },
    /// Show the facts recorded in each group of a current alignment.
    Show {
        #[command(flatten)]
        track: Track,
        #[arg(long)]
        alignment: ContentHash,
        #[arg(long, required = true)]
        allow_private: bool,
    },
    /// Link exact target words to an approved fact.
    Link {
        #[command(flatten)]
        track: Track,
        #[arg(long)]
        alignment: ContentHash,
        #[arg(long)]
        group: Uuid,
        /// JSON file with the approved assertion's exact reference.
        #[arg(long)]
        assertion: PathBuf,
        /// Words that appear once in the group's target text.
        #[arg(long)]
        quote: String,
        #[arg(long)]
        rationale: String,
        #[arg(long)]
        actor: String,
        #[arg(long, required = true)]
        accept: bool,
    },
    /// Withdraw a link. The record stays in the edition's history.
    Unlink {
        sha256: ContentHash,
        #[command(flatten)]
        track: Track,
        #[arg(long)]
        actor: String,
    },
}

#[derive(Subcommand)]
pub(super) enum MemoryCommand {
    /// Find exact, phrase and related source matches in published translations.
    Search {
        query: String,
        #[command(flatten)]
        track: Track,
        #[arg(long, default_value_t = 10)]
        limit: usize,
        /// Include historical publications and their stale reasons.
        #[arg(long)]
        include_stale: bool,
    },
}

pub(super) fn run(project: &Project, command: TranslationCommand) -> Result<(), Box<dyn Error>> {
    match command {
        TranslationCommand::Intake { track, chapter } => {
            print_json(&narrative_translation::intake(
                project,
                chapter,
                TranslationTrack::from(track),
            )?)?;
        }
        TranslationCommand::Context { track, selection } => {
            print_json(&context::build(
                project,
                &track.into(),
                selection.into_spec()?,
            )?)?;
        }
        TranslationCommand::ApproveSource {
            document,
            revision,
            sha256,
            actor,
            accept: _,
        } => {
            print_json(&project.approve_translation_source(document, revision, &sha256, &actor)?)?;
        }
        TranslationCommand::Terms { track } => {
            let track = TranslationTrack::from(track);
            let terms = project.translation_terms(&track)?.ok_or_else(|| {
                GlossaryError::Missing(track.reference_path(TranslationReference::Glossary))
            })?;
            print_json(&terms)?;
        }
        TranslationCommand::ApproveTerm {
            track,
            entry,
            revision,
            sha256,
            actor,
            accept: _,
        } => {
            let expected = TermRevision {
                id: revision,
                sha256,
            };
            print_json(&project.approve_translation_term(
                &track.into(),
                entry,
                &expected,
                &actor,
            )?)?;
        }
        TranslationCommand::Draft { command } => draft(project, command)?,
        TranslationCommand::Align { command } => align(project, command)?,
        TranslationCommand::Calibration { command } => calibrate(project, command)?,
        TranslationCommand::Memory {
            command:
                MemoryCommand::Search {
                    query,
                    track,
                    limit,
                    include_stale,
                },
        } => {
            print_json(&memory::search(
                project,
                &track.into(),
                &query,
                limit,
                include_stale,
            )?)?;
        }
        TranslationCommand::Facts { command } => link_facts(project, command)?,
        TranslationCommand::Pilot { command } => pilot::run(project, command)?,
    }
    Ok(())
}

fn link_facts(project: &Project, command: FactsCommand) -> Result<(), Box<dyn Error>> {
    match command {
        FactsCommand::Impact {
            change,
            target,
            track,
            allow_private: _,
        } => {
            let track = target.map(|target| TranslationTrack {
                target,
                name: track,
            });
            print_json(&facts::impact(project, change.as_ref(), track.as_ref())?)
        }
        FactsCommand::Show {
            track,
            alignment,
            allow_private: _,
        } => print_json(&facts::group_facts(project, &track.into(), &alignment)?),
        FactsCommand::Link {
            track,
            alignment,
            group,
            assertion,
            quote,
            rationale,
            actor,
            accept: _,
        } => print_json(&facts::link(
            project,
            &track.into(),
            facts::LinkRequest {
                alignment,
                group_id: group,
                assertion: read_input(&assertion)?,
                relation: LiteraryRelation::DependsOn,
                target: facts::TargetSpan::Quote(quote),
                rationale,
            },
            &actor,
        )?),
        FactsCommand::Unlink {
            sha256,
            track,
            actor,
        } => print_json(&facts::withdraw(project, &track.into(), &sha256, &actor)?),
    }
}

fn draft(project: &Project, command: DraftCommand) -> Result<(), Box<dyn Error>> {
    match command {
        DraftCommand::Import {
            file,
            track,
            document,
            source_revision,
            source_sha256,
            base,
            base_sha256,
        } => {
            let source = RevisionBinding {
                document_id: document,
                revision_id: source_revision,
                sha256: source_sha256,
            };
            print_json(&project.import_translation_draft(
                &track.into(),
                source,
                base.zip(base_sha256),
                &file,
            )?)?;
        }
        DraftCommand::Show {
            track,
            document,
            revision,
        } => {
            #[derive(Serialize)]
            struct DraftView {
                #[serde(flatten)]
                draft: DraftRevision,
                is_current: bool,
                text: String,
            }
            let (draft, is_current, text) =
                project.translation_draft(&track.into(), document, revision)?;
            print_json(&DraftView {
                draft,
                is_current,
                text,
            })?;
        }
        DraftCommand::Stage {
            file,
            track,
            context,
            request,
        } => {
            print_json(&drafting::stage(
                project,
                &track.into(),
                read_input(&context)?,
                &request,
                read_text(&file, 16 * 1024 * 1024)?,
            )?)?;
        }
        DraftCommand::Proposal { sha256, track } => {
            print_json(&drafting::proposal(project, &track.into(), &sha256)?)?;
        }
        DraftCommand::Accept {
            sha256,
            track,
            actor,
            accept: _,
        } => {
            print_json(&drafting::accept(project, &track.into(), sha256, &actor)?)?;
        }
    }
    Ok(())
}

fn align(project: &Project, command: AlignmentCommand) -> Result<(), Box<dyn Error>> {
    match command {
        AlignmentCommand::Check { file, track } => {
            print_json(&alignment::check(
                project,
                &track.into(),
                &read_input(&file)?,
            )?)?;
        }
        AlignmentCommand::Record {
            file,
            track,
            accept_additions,
            actor,
        } => {
            let authorization = accept_additions.zip(actor.as_deref());
            print_json(&alignment::record(
                project,
                &track.into(),
                read_input(&file)?,
                authorization,
            )?)?;
        }
        AlignmentCommand::Show { sha256, track } => {
            #[derive(Serialize)]
            struct AlignmentView {
                alignment: alignment::AlignmentRecord,
                review: alignment::AlignmentReview,
            }
            let track = track.into();
            let alignment = alignment::load(project, &track, &sha256)?;
            let mut review = alignment::check(project, &track, &alignment.plan)?;
            if alignment.additions_approval.is_some() {
                review.additions_requiring_approval.clear();
            }
            print_json(&AlignmentView { alignment, review })?;
        }
    }
    Ok(())
}

fn read_input<T: DeserializeOwned>(file: &Path) -> Result<T, Box<dyn Error>> {
    let contents = read_text(file, 64 * 1024 * 1024)?;
    Ok(serde_json::from_str(
        contents.strip_prefix('\u{feff}').unwrap_or(&contents),
    )?)
}

fn read_text(file: &Path, max_bytes: u64) -> Result<String, Box<dyn Error>> {
    let mut contents = String::new();
    File::open(file)?
        .take(max_bytes + 1)
        .read_to_string(&mut contents)?;
    if contents.len() as u64 > max_bytes {
        return Err(format!(
            "{} exceeds the {max_bytes}-byte translation input limit",
            file.display()
        )
        .into());
    }
    Ok(contents)
}

fn calibrate(project: &Project, command: CalibrationCommand) -> Result<(), Box<dyn Error>> {
    match command {
        CalibrationCommand::Approve {
            track,
            alignment,
            group,
            provenance,
            rights,
            tag,
            actor,
            accept: _,
        } => {
            let curation = calibration::Curation {
                provenance,
                rights,
                tags: tag,
                approved_by: actor,
            };
            print_json(&calibration::approve(
                project,
                &track.into(),
                alignment,
                group,
                curation,
            )?)?;
        }
        CalibrationCommand::List {
            track,
            tag,
            query,
            include_stale,
        } => {
            let examples =
                calibration::examples(project, &track.into(), tag.as_deref(), include_stale)?;
            let examples = match query {
                Some(query) => calibration::ranked(examples, &query),
                None => examples,
            };
            print_json(&examples)?;
        }
    }
    Ok(())
}
