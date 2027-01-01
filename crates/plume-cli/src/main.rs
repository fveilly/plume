use clap::{Args, Parser, Subcommand};
use narrative_context::{
    CharacterStateInput, TaskProfile, TaskSpec, build_scene_preview, build_task_packet,
};
use narrative_core::{ByteRange, ContentHash, Locale};
use narrative_project::{
    ChapterPlacement, ChapterWrite, IdentityDiagnostic, PatchOperation, PatchReview, Project,
    RangeBuffer, RevisionBinding, SceneLayoutEdit,
};
use narrative_providers::MockProvider;
use serde::Serialize;
use std::{
    error::Error,
    io,
    path::{Path, PathBuf},
    process::ExitCode,
};
use uuid::Uuid;

#[derive(Parser)]
#[command(
    name = "plume",
    version,
    about = "Plume, a local-first Markdown manuscript toolkit"
)]
struct Cli {
    /// Path to an existing project.
    #[arg(long, global = true, default_value = ".")]
    project: PathBuf,
    /// The book of a saga to work in, by its number in reading order. Its
    /// chapters then count from 1.
    #[arg(long, global = true)]
    saga_book: Option<usize>,
    #[command(subcommand)]
    command: Command,
}

fn open_project(root: &Path, book: Option<usize>) -> narrative_project::Result<Project> {
    let project = Project::open(root)?;
    let Some(number) = book else {
        return Ok(project);
    };
    let id = number
        .checked_sub(1)
        .and_then(|index| project.books().get(index))
        .ok_or(narrative_project::Error::UnknownBookNumber(number))?
        .id;
    project.book(id)
}

#[derive(Subcommand)]
enum Command {
    /// Create a manuscript project.
    Init {
        path: PathBuf,
        #[arg(long)]
        source: Locale,
        #[arg(long, default_value = "***")]
        scene_separator: String,
    },
    /// Import one or more Markdown chapters in the supplied order.
    Import {
        #[arg(required = true)]
        files: Vec<PathBuf>,
        /// Display the chapter and scene preview as JSON without importing.
        #[arg(long, conflicts_with = "approve_preview")]
        dry_run: bool,
        /// Import only if the preview still matches this SHA-256.
        #[arg(long)]
        approve_preview: Option<ContentHash>,
    },
    /// Record external changes and refresh the manuscript search index.
    Index,
    /// Record settled edits to imported chapters while this command runs.
    Watch {
        /// Time between scans, in milliseconds.
        #[arg(long, default_value_t = 500, value_parser = clap::value_parser!(u64).range(1..))]
        interval_ms: u64,
    },
    /// Find a phrase in recorded manuscript revisions.
    Search {
        query: String,
        #[arg(long, default_value_t = narrative_index::DEFAULT_LIMIT)]
        limit: usize,
        #[arg(long)]
        json: bool,
    },
    /// List current chapters, scenes, blocks and reconciliation diagnostics.
    Inspect {
        #[arg(long)]
        json: bool,
    },
    /// Keep documents about the subject of the book beside it.
    Library {
        #[command(subcommand)]
        command: library::LibraryCommand,
    },
    /// Organize imported chapters using their stable document IDs.
    Chapter {
        #[command(subcommand)]
        command: ChapterCommand,
    },
    /// Organize scenes without modifying the manuscript.
    Scene {
        #[command(subcommand)]
        command: SceneCommand,
    },
    /// Save a UTF-8 manuscript file against a chapter's current revision.
    Save {
        #[command(flatten)]
        target: ChapterBase,
        #[arg(long)]
        from: PathBuf,
    },
    /// Restore a historical chapter revision as a new working revision.
    Restore {
        #[command(flatten)]
        target: ChapterBase,
        #[arg(long)]
        revision: Uuid,
        #[arg(long, required = true)]
        accept: bool,
    },
    /// Undo the current chapter revision by restoring its parent.
    Undo {
        #[command(flatten)]
        target: ChapterBase,
        #[arg(long, required = true)]
        accept: bool,
    },
    /// Reconcile an interrupted single-chapter manuscript write.
    Recover {
        #[arg(long)]
        json: bool,
    },
    /// Review and explicitly apply a scoped manuscript patch.
    Patch {
        #[command(subcommand)]
        command: PatchCommand,
    },
    /// Stage, inspect or apply a manuscript chapter or scene creation.
    Create {
        #[command(subcommand)]
        command: creation::CreationCommand,
    },
    /// Prepare, stream and review staged generation from a brief.
    Generate {
        #[command(subcommand)]
        command: generation::Command,
    },
    /// Save, refine and compare revision-bound selection or continuation drafts.
    Author {
        #[command(subcommand)]
        command: authoring::Command,
    },
    /// Preview the exact input and budget of a scoped operation.
    Context {
        #[command(subcommand)]
        command: ContextCommand,
    },
    /// Run one offline specialist review and manage its author decisions and repairs.
    Specialist {
        #[command(subcommand)]
        command: specialist::Command,
    },
    /// Prepare, run, inspect or cancel a persisted editorial workflow.
    Workflow {
        #[command(subcommand)]
        command: workflow::WorkflowCommand,
    },
    /// Search approved worldbuilding entries and review new candidates.
    Catalog {
        #[command(subcommand)]
        command: catalog::CatalogCommand,
    },
    /// Review versioned worldbuilding decisions and their explicit references.
    Decision {
        #[command(subcommand)]
        command: decision::DecisionCommand,
    },
    /// Review evidence-linked canon and inspect story knowledge at a scene.
    Canon {
        #[command(subcommand)]
        command: canon::CanonCommand,
    },
    /// Save, review or query portable knowledge locally.
    Knowledge {
        #[command(subcommand)]
        command: knowledge::Command,
    },
    /// Preview local change impact from exact worldbuilding candidates.
    ChangeImpact {
        #[command(subcommand)]
        command: change_impact::ChangeImpactCommand,
    },
    /// Preview a scene extraction packet or validate an offline response.
    Extract {
        #[command(subcommand)]
        command: extraction::ExtractionCommand,
    },
    /// Run bundled synthetic editorial or extraction baselines.
    Benchmark {
        #[command(subcommand)]
        command: benchmark::BenchmarkCommand,
    },
    /// Plan, run and inspect an editorial council on an exact scene.
    Council {
        #[command(subcommand)]
        command: council::CouncilCommand,
    },
    /// Measure how runs consult the book, and benchmark tool profiles.
    Research {
        #[command(subcommand)]
        command: research::ResearchCommand,
    },
    /// Serve explicitly scoped project evidence to a local MCP client.
    Mcp {
        #[command(subcommand)]
        command: mcp::McpCommand,
    },
    /// Prepare a chapter for literary translation.
    Translation {
        #[command(subcommand)]
        command: translation::TranslationCommand,
    },
}

#[derive(Args)]
struct ChapterBase {
    #[arg(long)]
    chapter: usize,
    /// UUID of the current chapter revision.
    #[arg(long)]
    base: Uuid,
    #[arg(long)]
    json: bool,
}

#[derive(Subcommand)]
enum ContextCommand {
    /// Preview one specialist's evidence and effective permissions.
    Specialist(specialist::Args),
    /// Compile an offline authoring packet from a versioned local specification.
    Author {
        #[arg(long)]
        spec: PathBuf,
        #[arg(long, required = true)]
        dry_run: bool,
    },
    /// Render a local JSON packet without generating a response.
    #[command(group(clap::ArgGroup::new("editorial_evidence")
        .args(["blocks", "pins", "excludes", "query", "character_state"])
        .multiple(true)
        .requires("task")))]
    Build {
        /// Editorial profile (proofread, literary_review, or rewrite_scene).
        #[arg(long)]
        task: Option<TaskProfile>,
        #[command(flatten)]
        scope: ContextScope,
        /// Build the packet without dispatching a request.
        #[arg(long)]
        dry_run: bool,
    },
    /// Preview or explicitly approve a request to the OpenAI Responses API.
    Run {
        #[arg(long)]
        task: TaskProfile,
        #[command(flatten)]
        scope: ContextScope,
        #[command(flatten)]
        model: remote::ModelArgs,
        /// Approval hash printed by this command's local preview.
        #[arg(long, conflicts_with = "dry_run")]
        approve_request: Option<ContentHash>,
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Args)]
struct ContextScope {
    #[arg(long)]
    chapter: usize,
    #[arg(long)]
    scene: usize,
    /// A block ID in the selected scene. Repeat for proofreading multiple blocks.
    #[arg(long = "block")]
    blocks: Vec<Uuid>,
    /// Include an exact block from the selected chapter as required evidence.
    #[arg(long = "pin")]
    pins: Vec<Uuid>,
    /// Exclude an optional block.
    #[arg(long = "exclude")]
    excludes: Vec<Uuid>,
    /// Find a literal phrase in earlier scenes for review or rewrite.
    #[arg(long)]
    query: Option<String>,
    /// Author-supplied JSON bound to the exact scene revision for rewrite_scene.
    #[arg(long)]
    character_state: Option<PathBuf>,
    /// Maximum estimated input tokens.
    #[arg(long)]
    budget: usize,
}

impl ContextScope {
    fn spec(&self, task: TaskProfile, input_cap: usize) -> TaskSpec<'_> {
        TaskSpec {
            task,
            chapter: self.chapter,
            scene: self.scene,
            blocks: &self.blocks,
            pins: &self.pins,
            excludes: &self.excludes,
            query: self.query.as_deref(),
            character_state: self
                .character_state
                .as_deref()
                .map(CharacterStateInput::File),
            input_cap,
        }
    }
}

#[derive(Subcommand)]
enum PatchCommand {
    /// Pin a UTF-16 selection or caret in a chapter or scene view.
    PinRange {
        #[arg(long)]
        chapter: usize,
        #[arg(long)]
        scene: Option<usize>,
        #[arg(long)]
        start_utf16: usize,
        #[arg(long)]
        end_utf16: usize,
        /// Exact local working buffer for the selected chapter or scene view.
        #[arg(long)]
        buffer: Option<PathBuf>,
    },
    /// Stage replacement Markdown for an exact range grant.
    ProposeRange {
        #[arg(long)]
        scope: ContentHash,
        #[arg(long)]
        range: Uuid,
        #[arg(long)]
        from: PathBuf,
    },
    /// Validate a JSON proposal and save its review against an authorized scope.
    Propose {
        file: PathBuf,
        #[arg(long)]
        chapter: usize,
        #[arg(
            long,
            required_unless_present = "whole_document",
            conflicts_with = "whole_document"
        )]
        scene: Option<usize>,
        /// Explicitly allow a replacement of the entire selected document.
        #[arg(long)]
        whole_document: bool,
        #[arg(long)]
        json: bool,
    },
    /// Show the exact before and after text for each edit.
    Inspect {
        patch_id: ContentHash,
        #[arg(long)]
        json: bool,
    },
    /// Accept a proposed patch and record a new source revision.
    Apply {
        patch_id: ContentHash,
        #[arg(long, required = true)]
        accept: bool,
        #[arg(long)]
        json: bool,
    },
    /// Protect a current manuscript block against patches.
    Lock {
        #[arg(long)]
        chapter: usize,
        #[arg(long)]
        block: Uuid,
    },
    /// Remove protection from a block, including a stale lock.
    Unlock {
        #[arg(long)]
        chapter: usize,
        #[arg(long)]
        block: Uuid,
    },
}

#[derive(Subcommand)]
enum ChapterCommand {
    /// Rename the Markdown file for an imported chapter.
    Rename {
        document_id: Uuid,
        #[arg(long)]
        to: String,
        /// Register a file already renamed externally.
        #[arg(long)]
        adopt: bool,
        #[arg(long)]
        json: bool,
    },
    /// Move a chapter to its new one-based position in manuscript order.
    Move {
        document_id: Uuid,
        #[arg(long)]
        to: usize,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
enum SceneCommand {
    /// Start a scene before a Markdown block.
    Split {
        #[command(flatten)]
        target: ChapterBase,
        #[arg(long)]
        before: Uuid,
    },
    /// Join the selected scene with the one before it.
    Join {
        #[command(flatten)]
        target: ChapterBase,
        #[arg(long)]
        scene: usize,
    },
    /// Restore automatic scene detection.
    Reset {
        #[command(flatten)]
        target: ChapterBase,
    },
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<(), Box<dyn Error>> {
    if let Command::Init {
        path,
        source,
        scene_separator,
    } = cli.command
    {
        Project::init(&path, source, scene_separator)?;
        println!("Initialized {}", path.display());
        return Ok(());
    }
    // The benchmark works on a synthetic project or on a copy, and the report
    // only reads receipts, so both run while the desktop app holds the project.
    let command = match cli.command {
        Command::Research {
            command: research::ResearchCommand::Bench(args),
        } => return research_bench::run(&cli.project, *args),
        Command::Research {
            command: research::ResearchCommand::Report { hours, json },
        } => return research::report(&cli.project, hours, json),
        Command::Research {
            command: research::ResearchCommand::Updates(args),
        } => return update_bench::run(&cli.project, *args),
        Command::Research {
            command: research::ResearchCommand::Drafts(args),
        } => return draft_bench::run(*args),
        Command::Research {
            command: research::ResearchCommand::Check(args),
        } => return check_bench::run(*args),
        Command::Research {
            command: research::ResearchCommand::Rewrites(args),
        } => return rewrite_bench::run(&cli.project, *args),
        Command::Research {
            command: research::ResearchCommand::Paired(args),
        } => return paired_bench::run(*args),
        Command::Research {
            command: research::ResearchCommand::Retrieval(args),
        } => return retrieval_bench::run(&args),
        Command::Research {
            command: research::ResearchCommand::Summarize(args),
        } => return research::summarize(&cli.project, cli.saga_book, *args),
        Command::Council { command } => return council::run(&cli.project, command),
        command => command,
    };
    let cli = Cli { command, ..cli };

    let project = open_project(&cli.project, cli.saga_book)?;
    match cli.command {
        Command::Init { .. } => unreachable!("init handled before opening project"),
        Command::Import {
            files,
            dry_run: true,
            ..
        } => print_json(&project.preview_import(&files)?)?,
        Command::Import {
            files,
            approve_preview: Some(approval),
            ..
        } => {
            let chapters = project.import_reviewed(&files, &approval)?;
            for (file, ordinal) in files.iter().zip(chapters) {
                println!("Chapter {ordinal}  {}", file.display());
            }
        }
        Command::Import { files, .. } => {
            for file in files {
                let ordinal = project.import(&file)?;
                println!("Chapter {ordinal}  {}", file.display());
            }
        }
        Command::Library { command } => library::run(&project, command)?,
        Command::Index => {
            println!(
                "Recorded revisions for {} chapter(s)",
                project.index_changed()?
            );
            println!(
                "Refreshed search for {} chapter(s)",
                narrative_index::refresh(&project)?
            );
        }
        Command::Watch { interval_ms } => {
            watch::run(&project, std::time::Duration::from_millis(interval_ms));
        }
        Command::Search { query, limit, json } => {
            let results = narrative_index::search(&project, &query, limit)?;
            if json {
                print_json(&results)?;
            } else if results.hits.is_empty() {
                println!("No matches in recorded manuscript revisions.");
            } else {
                for hit in results.hits {
                    let layout_note = if hit.scene_layout_resolved {
                        ""
                    } else {
                        "  (automatic fallback, scene layout unresolved)"
                    };
                    println!(
                        "{}  chapter {}, scene {}, block {}{}\n  {}{}",
                        hit.file_name,
                        hit.chapter,
                        hit.scene,
                        hit.block,
                        layout_note,
                        hit.preview.trim_end().escape_debug(),
                        if hit.preview_truncated { "…" } else { "" },
                    );
                }
            }
        }
        Command::Inspect { json } => {
            let manifest = project.manifest()?;
            if json {
                print_json(&manifest)?;
            } else {
                println!("{} chapter(s)", manifest.chapters.len());
                for (index, chapter) in manifest.chapters.iter().enumerate() {
                    let revision = chapter.latest().ok_or_else(|| {
                        narrative_project::Error::MissingRevision(chapter.file_name.clone())
                    })?;
                    let blocks: usize =
                        revision.scenes.iter().map(|scene| scene.blocks.len()).sum();
                    println!(
                        "{}  {}  {} scene(s), {} block(s), {} identity diagnostic(s)",
                        index + 1,
                        chapter.file_name,
                        revision.scenes.len(),
                        blocks,
                        revision.identity_diagnostics.len(),
                    );
                    for (scene_index, scene) in revision.scenes.iter().enumerate() {
                        println!(
                            "   Scene {}  {} block(s)",
                            scene_index + 1,
                            scene.blocks.len()
                        );
                    }
                    for entry in &revision.identity_diagnostics {
                        match entry {
                            IdentityDiagnostic::UnresolvedSceneStart { block_id } => {
                                println!(
                                    "   Unresolved manual scene start before block {block_id}"
                                );
                            }
                            IdentityDiagnostic::AmbiguousEditedBlock {
                                new_block_id,
                                candidate_block_ids,
                                ..
                            } => {
                                let candidates = candidate_block_ids
                                    .iter()
                                    .map(Uuid::to_string)
                                    .collect::<Vec<_>>()
                                    .join(", ");
                                println!(
                                    "   Ambiguous edited block {new_block_id}  candidate previous IDs {candidates}"
                                );
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
        Command::Save { target, from } => {
            let result = project.save_chapter_from(target.chapter, target.base, &from)?;
            print_chapter_write(&result, target.json)?;
        }
        Command::Chapter { command } => match command {
            ChapterCommand::Rename {
                document_id,
                to,
                adopt,
                json,
            } => {
                let placement = if adopt {
                    project.adopt_chapter_rename(document_id, &to)?
                } else {
                    project.rename_chapter(document_id, &to)?
                };
                print_chapter_placement(&placement, json)?;
            }
            ChapterCommand::Move {
                document_id,
                to,
                json,
            } => {
                let placement = project.move_chapter(document_id, to)?;
                print_chapter_placement(&placement, json)?;
            }
        },
        Command::Scene { command } => {
            let (target, edit) = match command {
                SceneCommand::Split { target, before } => {
                    (target, SceneLayoutEdit::SplitBefore(before))
                }
                SceneCommand::Join { target, scene } => {
                    (target, SceneLayoutEdit::JoinWithPrevious(scene))
                }
                SceneCommand::Reset { target } => (target, SceneLayoutEdit::Reset),
            };
            let result = project.edit_scene_layout(target.chapter, target.base, edit)?;
            print_chapter_write(&result, target.json)?;
        }
        Command::Restore {
            target,
            revision,
            accept: _,
        } => {
            let result = project.restore_chapter(target.chapter, target.base, revision)?;
            print_chapter_write(&result, target.json)?;
        }
        Command::Undo { target, accept: _ } => {
            let result = project.undo_chapter(target.chapter, target.base)?;
            print_chapter_write(&result, target.json)?;
        }
        Command::Recover { json } => {
            if let Some(recovered) = project.recover_repair_transaction()? {
                if json {
                    print_json(&recovered)?;
                } else {
                    println!(
                        "Recovered grouped repair transaction {}",
                        recovered.transaction.transaction_id
                    );
                }
            } else if let Some(renamed) = project.recover_chapter_rename()? {
                if json {
                    print_json(&renamed)?;
                } else {
                    println!("Recovered rename to {}", renamed.file_name);
                }
            } else {
                let recovered = project.recover_manuscript_write()?;
                if json {
                    print_json(&recovered)?;
                } else if let Some(result) = recovered {
                    println!("Recovered revision {}", result.revision_id);
                } else {
                    println!("No manuscript changes to recover.");
                }
            }
        }
        Command::Patch { command } => match command {
            PatchCommand::PinRange {
                chapter,
                scene,
                start_utf16,
                end_utf16,
                buffer,
            } => {
                let frozen = project.chapter(chapter)?;
                let selected = scene
                    .map(|number| {
                        number
                            .checked_sub(1)
                            .and_then(|index| frozen.revision().scenes.get(index))
                            .ok_or(narrative_project::PatchError::UnknownScene(number))
                    })
                    .transpose()?;
                let text = if let Some(path) = buffer {
                    project.read_local_text(&path)?
                } else if let Some(scene) = selected {
                    scene
                        .byte_range
                        .slice(frozen.source())
                        .ok_or(narrative_project::PatchError::InvalidRange)?
                        .to_owned()
                } else {
                    frozen.source().to_owned()
                };
                let buffer = RangeBuffer {
                    saved: RevisionBinding::new(frozen.chapter().document_id, frozen.revision()),
                    scene_id: selected.map(|scene| scene.id),
                    text,
                };
                print_json(&project.pin_range(
                    &buffer,
                    ByteRange {
                        start: start_utf16,
                        end: end_utf16,
                    },
                )?)?;
            }
            PatchCommand::ProposeRange { scope, range, from } => {
                print_json(&project.propose_range(
                    &scope,
                    range,
                    project.read_local_text(&from)?,
                )?)?;
            }
            PatchCommand::Propose {
                file,
                chapter,
                scene,
                whole_document: _,
                json,
            } => {
                let review = if let Some(scene) = scene {
                    project.propose_patch(chapter, scene, &file)?
                } else {
                    project.propose_document_patch(chapter, &file)?
                };
                print_patch(&review, json)?;
            }
            PatchCommand::Inspect { patch_id, json } => {
                print_patch(&project.inspect_patch(&patch_id)?, json)?;
            }
            PatchCommand::Apply {
                patch_id,
                accept: _,
                json,
            } => {
                let result = project.apply_patch(&patch_id)?;
                if json {
                    print_json(&result)?;
                } else {
                    println!(
                        "Applied {} as revision {}",
                        result.patch_id, result.revision_id
                    );
                }
            }
            PatchCommand::Lock { chapter, block } => {
                project.set_passage_lock(chapter, block, true)?;
                println!("Locked block {block}");
            }
            PatchCommand::Unlock { chapter, block } => {
                project.set_passage_lock(chapter, block, false)?;
                println!("Unlocked block {block}");
            }
        },
        Command::Context {
            command:
                ContextCommand::Author {
                    spec,
                    dry_run: true,
                },
        } => {
            let spec = serde_json::from_str(&project.read_local_text(&spec)?)?;
            print_json(&narrative_context::authoring::compile(&project, &spec)?)?;
        }
        Command::Context {
            command: ContextCommand::Specialist(args),
        } => specialist::preview(&project, args)?,
        Command::Context {
            command: ContextCommand::Author { .. },
        } => {
            return Err("use --dry-run to compile authoring context".into());
        }
        Command::Context {
            command:
                ContextCommand::Build {
                    task,
                    scope,
                    dry_run: _,
                },
        } => {
            if let Some(task) = task {
                let spec = scope.spec(task, scope.budget);
                print_json(&build_task_packet(&project, spec, &MockProvider)?)?;
            } else {
                let frozen = project.chapter(scope.chapter)?;
                let packet = build_scene_preview(
                    &frozen,
                    &project.config().source_locale,
                    scope.scene,
                    scope.budget,
                    &MockProvider,
                )?;
                print_json(&packet)?;
            }
        }
        Command::Context {
            command:
                ContextCommand::Run {
                    task,
                    scope,
                    model,
                    approve_request,
                    dry_run: _,
                },
        } => remote::run_context(&project, task, &scope, model, approve_request)?,
        Command::Create { command } => creation::run(&project, command)?,
        Command::Generate { command } => generation::run(&project, command)?,
        Command::Author { command } => authoring::run(&project, command)?,
        Command::Specialist { command } => specialist::run(&project, command)?,
        Command::Benchmark { command } => benchmark::run(&project, command)?,
        Command::Research { .. } | Command::Council { .. } => {
            unreachable!("research and council commands run before opening a project")
        }
        Command::Extract { command } => extraction::run(&project, command)?,
        Command::Mcp { command } => mcp::run(&project, command)?,
        Command::Workflow { command } => workflow::run(&project, command)?,
        Command::Catalog { command } => catalog::run(&project, command)?,
        Command::Decision { command } => decision::run(&project, command)?,
        Command::Canon { command } => canon::run(&project, command)?,
        Command::Knowledge { command } => knowledge::run(&project, command)?,
        Command::ChangeImpact { command } => change_impact::run(&project, command)?,
        Command::Translation { command } => translation::run(&project, command)?,
    }
    Ok(())
}

fn print_chapter_placement(placement: &ChapterPlacement, json: bool) -> Result<(), Box<dyn Error>> {
    if json {
        return print_json(placement);
    }
    println!("Chapter {}  {}", placement.chapter, placement.file_name);
    Ok(())
}

fn print_chapter_write(result: &ChapterWrite, json: bool) -> Result<(), Box<dyn Error>> {
    if json {
        return print_json(result);
    }
    if result.changed {
        println!("Recorded revision {}", result.revision_id);
    } else {
        println!("Chapter already matches revision {}", result.revision_id);
    }
    Ok(())
}

fn print_patch(review: &PatchReview, json: bool) -> Result<(), Box<dyn Error>> {
    if json {
        return print_json(review);
    }
    println!("Patch {}  {}", review.patch_id, review.file_name);
    for hunk in &review.hunks {
        let range = hunk.byte_range;
        let label = match hunk.operation {
            PatchOperation::ReplaceBlock => "Replace block",
            PatchOperation::InsertBefore => "Insert before block",
            PatchOperation::InsertAfter => "Insert after block",
            PatchOperation::DeleteBlock => "Delete block",
            PatchOperation::ReplaceScene => "Replace scene",
            PatchOperation::ReplaceDocument => "Replace document",
            PatchOperation::ReplaceRange => "Replace range",
        };
        if let Some(reference) = &hunk.source_ref {
            println!(
                "{label} {}  bytes {}–{}",
                reference.block_id, range.start, range.end
            );
        } else {
            println!("{label}  bytes {}–{}", range.start, range.end);
        }
        print_diff_side('-', &hunk.before);
        print_diff_side('+', &hunk.after);
    }
    Ok(())
}

fn print_diff_side(prefix: char, text: &str) {
    for line in text.split_inclusive('\n') {
        println!("{prefix} {}", line.trim_end_matches('\n').escape_debug());
    }
    if !text.is_empty() && !text.ends_with('\n') {
        println!("\\ No final newline in this block");
    }
}

fn print_json(value: &impl Serialize) -> Result<(), Box<dyn Error>> {
    use std::io::Write;
    let mut output = io::stdout().lock();
    serde_json::to_writer_pretty(&mut output, value)?;
    writeln!(output)?;
    Ok(())
}
mod authoring;
mod benchmark;
mod canon;
mod catalog;
mod change_impact;
mod check_bench;
mod council;
mod creation;
mod decision;
mod draft_bench;
mod extraction;
mod generation;
mod knowledge;
mod library;
mod mcp;
mod paired_bench;
mod passages_to_correct;
mod remote;
mod research;
mod research_bench;
mod research_record;
mod retrieval_bench;
mod rewrite_bench;
mod specialist;
mod stub_provider;
mod translation;
mod update_bench;
mod watch;
mod workflow;
mod worlds;

#[cfg(test)]
mod book_tests {
    use super::*;

    #[test]
    fn a_book_number_opens_that_book_of_a_saga() {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().join("Saga");
        let titles = ["Un".to_owned(), "Deux".to_owned()];
        Project::init_saga(&root, "fr-FR".parse().unwrap(), "***".into(), &titles).unwrap();
        let cli = Cli::try_parse_from(["plume", "import", "01.md", "--saga-book", "2"]).unwrap();
        let input = scratch.path().join("01.md");
        std::fs::write(&input, "Deux.\n").unwrap();
        let second = open_project(&root, cli.saga_book).unwrap();
        second.import(&input).unwrap();
        assert_eq!(second.chapter(1).unwrap().chapter().file_name, "Deux/01.md");
        for wrong in [0, 3] {
            assert!(open_project(&root, Some(wrong)).is_err());
        }
        assert!(open_project(&root, None).unwrap().current_book().is_none());
    }
}
