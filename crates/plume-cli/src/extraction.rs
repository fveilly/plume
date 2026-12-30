use crate::print_json;
use clap::{Args, Subcommand};
use narrative_context::extraction::{Limits, bootstrap, prepare, run_mock};
use narrative_core::ContentHash;
use narrative_project::{Project, extraction::Finding};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{error::Error, fs, path::PathBuf};
use uuid::Uuid;

const EMPTY_REPLY: &str = r#"{"schema_version":1,"candidates":[]}"#;
const FIXTURE: &str = include_str!("../../../fixtures/extraction/m2-baseline.md");
const CASES: &str = include_str!("../../../fixtures/extraction/m2-baseline.json");
const OUTPUT_CAP: usize = 4000;

#[derive(Args)]
pub(super) struct Scope {
    #[arg(long)]
    chapter: usize,
    #[arg(long)]
    scene: usize,
    #[arg(long, default_value_t = 6000)]
    budget: usize,
    #[arg(long, default_value_t = OUTPUT_CAP)]
    output_cap: usize,
}

impl Scope {
    fn limits(&self) -> Limits {
        Limits {
            input_cap: self.budget,
            output_cap: self.output_cap,
        }
    }
}

#[derive(Args)]
pub(super) struct PlanArgs {
    /// Repeat to select chapters. Omit for the whole manuscript.
    #[arg(long)]
    chapter: Vec<usize>,
    #[arg(long, default_value_t = 6000)]
    budget: usize,
    #[arg(long, default_value_t = OUTPUT_CAP)]
    output_cap: usize,
}

impl PlanArgs {
    fn save(self, project: &Project) -> Result<bootstrap::View, bootstrap::Error> {
        bootstrap::prepare(
            project,
            &self.chapter,
            Limits {
                input_cap: self.budget,
                output_cap: self.output_cap,
            },
        )
    }
}

#[derive(Subcommand)]
pub(super) enum ExtractionCommand {
    /// Generate a scoped preflight plan for an offline extraction run.
    Generate(PlanArgs),
    /// Prepare a successor run against the current source.
    Update { id: Uuid },
    /// Read reconciled evidence and author review status for one run.
    Reconcile { id: Uuid },
    /// Submit an evidence-backed canon successor for staged refactoring.
    RefactorPropose {
        id: Uuid,
        #[arg(long)]
        spec: PathBuf,
        #[arg(long, required = true)]
        allow_private: bool,
    },
    /// Verify current and historical candidate evidence against exact snapshots.
    Validate { id: Uuid },
    /// Show progress and remaining budget for one run.
    Coverage { id: Uuid },
    /// Open a candidate with snippets from its exact manuscript revision.
    Candidate { id: Uuid, sha256: ContentHash },
    /// Preview or record explicit author dispositions for a selected group.
    Review {
        #[command(subcommand)]
        command: ReviewCommand,
    },
    /// Prepare and resume a local candidate bible across chapters.
    Bootstrap {
        #[command(subcommand)]
        command: BootstrapCommand,
    },
    /// Check whether an exact saved scene result needs fresh evidence work.
    Status {
        #[arg(long)]
        chapter: usize,
        #[arg(long)]
        scene: usize,
        /// Dependency fingerprint from a previous scene extraction result.
        #[arg(long)]
        previous: ContentHash,
    },
    /// Preview the exact local extraction packet for a scene.
    Prepare {
        #[command(flatten)]
        scope: Scope,
    },
    /// Validate and cache an offline fixture reply for the previewed scene.
    RunMock {
        #[command(flatten)]
        scope: Scope,
        #[arg(long)]
        request: ContentHash,
        /// Local JSON reply. Omit it to run only deterministic mention matching.
        #[arg(long)]
        reply: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
pub(super) enum BootstrapCommand {
    /// Save a scene plan and preview its input and output limits.
    Prepare(PlanArgs),
    /// Inspect coverage and candidate groups without running extraction.
    Inspect { id: Uuid },
    /// Process remaining scenes and checkpoint each result.
    RunMock {
        id: Uuid,
        #[arg(long)]
        approve: ContentHash,
        /// JSON object keyed by planned scene UUID, with a fixture reply for each scene.
        #[arg(long)]
        replies: Option<PathBuf>,
        #[arg(long)]
        max_scenes: Option<usize>,
    },
    /// Stage a local schema v2 fixture reply with exact block-relative byte ranges.
    StageAddressedMock {
        id: Uuid,
        #[arg(long)]
        scene: Uuid,
        #[arg(long)]
        request: ContentHash,
        #[arg(long)]
        reply: PathBuf,
    },
    /// Create a successor plan against current source and reuse exact checkpoints.
    Refresh { id: Uuid },
    /// Record the author's choice for one exact unresolved mention.
    ReviewIdentity {
        id: Uuid,
        #[arg(long)]
        candidate: ContentHash,
        #[arg(
            long,
            required_unless_present = "keep_separate",
            conflicts_with = "keep_separate"
        )]
        link_to: Option<Uuid>,
        #[arg(long)]
        keep_separate: bool,
    },
}

#[derive(Subcommand)]
pub(super) enum ReviewCommand {
    Preview {
        id: Uuid,
        #[arg(long)]
        spec: PathBuf,
    },
    Apply {
        id: Uuid,
        #[arg(long)]
        spec: PathBuf,
        #[arg(long)]
        approve: ContentHash,
    },
    History {
        id: Uuid,
    },
}

pub(super) fn run(project: &Project, command: ExtractionCommand) -> Result<(), Box<dyn Error>> {
    match command {
        ExtractionCommand::Generate(args) => print_json(&args.save(project)?)?,
        ExtractionCommand::Update { id } => print_json(&bootstrap::refresh(project, id)?)?,
        ExtractionCommand::Reconcile { id } => print_json(&bootstrap::inspect(project, id)?)?,
        ExtractionCommand::RefactorPropose { id, spec, .. } => {
            print_json(&bootstrap::review::refactor::propose(
                project,
                id,
                serde_json::from_str(&project.read_local_text(&spec)?)?,
            )?)?
        }
        ExtractionCommand::Validate { id } => {
            print_json(&bootstrap::review::validate(project, id)?)?
        }
        ExtractionCommand::Coverage { id } => print_json(&bootstrap::coverage(project, id)?)?,
        ExtractionCommand::Candidate { id, sha256 } => {
            print_json(&bootstrap::review::show(project, id, &sha256)?)?
        }
        ExtractionCommand::Review { command } => match command {
            ReviewCommand::Preview { id, spec } => print_json(&bootstrap::review::preview(
                project,
                id,
                serde_json::from_str(&project.read_local_text(&spec)?)?,
            )?)?,
            ReviewCommand::Apply { id, spec, approve } => print_json(&bootstrap::review::apply(
                project,
                id,
                &approve,
                serde_json::from_str(&project.read_local_text(&spec)?)?,
            )?)?,
            ReviewCommand::History { id } => print_json(&bootstrap::review::history(project, id)?)?,
        },
        ExtractionCommand::Bootstrap { command } => {
            let view = match command {
                BootstrapCommand::Prepare(args) => args.save(project)?,
                BootstrapCommand::Inspect { id } => bootstrap::inspect(project, id)?,
                BootstrapCommand::Refresh { id } => bootstrap::refresh(project, id)?,
                BootstrapCommand::ReviewIdentity {
                    id,
                    candidate,
                    link_to,
                    ..
                } => bootstrap::review_identity(project, id, &candidate, link_to)?,
                BootstrapCommand::RunMock {
                    id,
                    approve,
                    replies,
                    max_scenes,
                } => {
                    let replies = replies
                        .as_deref()
                        .map(|path| project.read_local_text(path))
                        .transpose()?;
                    let replies = serde_json::from_str(replies.as_deref().unwrap_or("{}"))?;
                    bootstrap::resume_mock(
                        project,
                        id,
                        &approve,
                        &replies,
                        max_scenes.unwrap_or(usize::MAX),
                    )?
                }
                BootstrapCommand::StageAddressedMock {
                    id,
                    scene,
                    request,
                    reply,
                } => {
                    let reply = project.read_local_text(&reply)?;
                    return print_json(&bootstrap::stage_addressed_mock(
                        project, id, scene, &request, &reply,
                    )?);
                }
            };
            print_json(&view)?;
        }
        ExtractionCommand::Status {
            chapter,
            scene,
            previous,
        } => {
            let scene = project.canon_scene(chapter, scene)?;
            print_json(&project.scene_extraction_status(&scene, &previous)?)?;
        }
        ExtractionCommand::Prepare { scope } => {
            let scene = project.canon_scene(scope.chapter, scope.scene)?;
            print_json(&prepare(project, &scene, scope.limits())?)?;
        }
        ExtractionCommand::RunMock {
            scope,
            request,
            reply,
        } => {
            let scene = project.canon_scene(scope.chapter, scope.scene)?;
            let reply = reply
                .as_deref()
                .map(|path| project.read_local_text(path))
                .transpose()?;
            print_json(&run_mock(
                project,
                &scene,
                scope.limits(),
                &request,
                reply.as_deref().unwrap_or(EMPTY_REPLY),
            )?)?;
        }
    }
    Ok(())
}

#[derive(Deserialize)]
struct Case {
    id: String,
    scene: usize,
    reply: Value,
    expected: Vec<Value>,
}

pub(super) fn benchmark(budget: usize) -> Result<(), Box<dyn Error>> {
    let scratch = tempfile::tempdir()?;
    let manuscript = scratch.path().join("extraction.md");
    fs::write(&manuscript, FIXTURE)?;
    let project = Project::init(&scratch.path().join("book"), "fr-FR".parse()?, "***".into())?;
    project.import(&manuscript)?;
    let frozen = project.chapter(1)?;
    let limits = Limits {
        input_cap: budget,
        output_cap: OUTPUT_CAP,
    };
    let mut cases = Vec::new();
    for case in serde_json::from_str::<Vec<Case>>(CASES)? {
        let scene = project.canon_scene(1, case.scene)?;
        let packet = prepare(&project, &scene, limits)?;
        let reply = serde_json::to_string(&case.reply)?;
        let cold = run_mock(&project, &scene, limits, &packet.request_sha256, &reply)?;
        let warm = run_mock(&project, &scene, limits, &packet.request_sha256, &reply)?;
        let signals = cold
            .artifact
            .candidates
            .iter()
            .map(|candidate| {
                let supports = candidate
                    .supports
                    .iter()
                    .map(|support| {
                        let quote = support
                            .source
                            .byte_range
                            .slice(frozen.source())
                            .ok_or("invalid fixture span")?;
                        if ContentHash::of(quote.as_bytes()) != support.span_sha256 {
                            return Err("fixture evidence checksum does not match");
                        }
                        Ok(json!({"quote": quote, "attribution": support.attribution}))
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                let mut signal = json!({
                    "category": candidate.category,
                    "finding": candidate.finding,
                    "epistemic_status": candidate.epistemic_status,
                    "evidence": supports,
                });
                if let Finding::Event { .. } = candidate.finding {
                    signal["story_time"] = json!(candidate.story_time);
                    signal["time_qualification"] = json!(candidate.time_qualification);
                }
                Ok::<_, &str>(signal)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let cache_reused =
            !cold.cache_hit && warm.cache_hit && cold.artifact.result.id == warm.artifact.result.id;
        cases.push(json!({
            "id": case.id,
            "passed": cache_reused && signals == case.expected,
            "input_estimate": packet.estimate,
            "candidate_count": signals.len(),
            "unresolved_identity_count": cold.artifact.coverage.issues.len(),
            "cache_reused": cache_reused,
            "signals": signals,
            "expected": case.expected,
        }));
    }
    let passed = cases.iter().all(|case| case["passed"] == true);
    if project.chapter(1)?.source() != FIXTURE || !project.extraction_catalog()?.is_empty() {
        return Err("extraction benchmark changed the manuscript or catalog".into());
    }
    print_json(&json!({
        "schema_version": 1,
        "suite": "extraction",
        "run_mode": "offline_fixture",
        "manuscript_sha256": ContentHash::of(FIXTURE.as_bytes()),
        "passed": passed,
        "cases": cases,
    }))?;
    if !passed {
        return Err("extraction baseline differed from the annotated expectations".into());
    }
    Ok(())
}
