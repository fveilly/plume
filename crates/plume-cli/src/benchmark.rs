use crate::{print_json, remote};
use clap::{Subcommand, ValueEnum};
use narrative_context::{
    CharacterStateInput, TaskProfile, TaskSelection, TaskSpec, build_task_packet,
};
use narrative_core::{ByteRange, ContentHash, SCHEMA_VERSION};
use narrative_index::EarlierScenes;
use narrative_project::{FrozenChapter, Project};
use narrative_providers::{
    AttemptMetadata, EditorialRequest, EvidenceRole, MockProvider, ModelProvider, OpenAiConfig,
    OpenAiProvider, Outcome, RequestEvidence, TokenEstimate,
};
use serde::Serialize;
use std::{error::Error, fs, time::Instant};
use uuid::Uuid;

const FIXTURE: &str = include_str!("../../../fixtures/benchmarks/editorial.md");
const STYLE: &str = "Gardez la narration à la troisième personne. Respectez la typographie française et gardez le registre retenu.\n";
const BIBLE: &str = "Maëlle porte un billet bleu et une lettre scellée. Mina observe l'horloge. Les deux signaux sont distincts.\n";
const CHAPTER: usize = 1;
const SCENE: usize = 4;
const LEXICAL_QUERY: &str = "Maëlle";
const LEXICAL_LIMIT: usize = 5;

#[derive(Clone, Copy, ValueEnum)]
pub(super) enum Suite {
    Editorial,
    Extraction,
}

#[derive(Subcommand)]
pub(super) enum BenchmarkCommand {
    /// Run the selected synthetic benchmark suite.
    Run {
        #[arg(long)]
        suite: Suite,
        #[arg(long, default_value_t = 6000)]
        budget: usize,
        /// Send the bundled synthetic cases to OpenAI using OPENAI_API_KEY.
        #[arg(long, requires_all = ["model", "context_window"])]
        live: bool,
        #[arg(long, requires = "live")]
        model: Option<String>,
        #[arg(long, requires = "live")]
        context_window: Option<usize>,
        #[arg(long, requires = "live")]
        max_output_tokens: Option<usize>,
        #[arg(long)]
        json: bool,
    },
}

pub(super) fn run(project: &Project, command: BenchmarkCommand) -> Result<(), Box<dyn Error>> {
    let BenchmarkCommand::Run {
        suite,
        budget,
        live,
        model,
        context_window,
        max_output_tokens,
        json: _,
    } = command;
    if matches!(suite, Suite::Extraction) {
        if live {
            return Err("the extraction benchmark uses offline fixtures only".into());
        }
        return crate::extraction::benchmark(budget);
    }
    let config = match (model, context_window) {
        (Some(model), Some(window)) => Some(OpenAiConfig::new(
            model,
            window,
            max_output_tokens.unwrap_or(1024),
        )?),
        _ => None,
    };
    let transport = if live {
        Some(remote::provider_from_env()?)
    } else {
        None
    };
    let backend = match (&config, &transport) {
        (Some(config), Some(transport)) => Backend::Live { config, transport },
        _ => Backend::Offline,
    };
    let runtime = remote::runtime()?;
    let report = runtime.block_on(run_suite(project, backend, budget))?;
    print_json(&report)?;
    if report
        .cases
        .iter()
        .flat_map(|case| &case.variants)
        .any(|row| matches!(row.status, "failed" | "cancelled"))
    {
        return Err(
            "a live benchmark call failed or was cancelled; see the report and usage ledger".into(),
        );
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum Backend<'a> {
    Offline,
    Live {
        config: &'a OpenAiConfig,
        transport: &'a OpenAiProvider,
    },
}

#[derive(Serialize)]
struct Report {
    schema_version: u32,
    suite: &'static str,
    run_mode: &'static str,
    model: String,
    input_cap: usize,
    max_output_tokens: Option<usize>,
    manuscript_sha256: ContentHash,
    style_sha256: ContentHash,
    bible_sha256: ContentHash,
    cases: Vec<Case>,
}

#[derive(Serialize)]
struct Case {
    task: TaskProfile,
    check: &'static str,
    selection: TaskSelection,
    variants: Vec<Row>,
}

#[derive(Serialize)]
struct Row {
    baseline: &'static str,
    context_byte_ranges: Vec<ByteRange>,
    estimate: TokenEstimate,
    status: &'static str,
    run_id: Option<Uuid>,
    final_attempt: Option<AttemptMetadata>,
    output: Option<String>,
    elapsed_ms: Option<u64>,
}

async fn run_suite(
    project: &Project,
    backend: Backend<'_>,
    budget: usize,
) -> Result<Report, Box<dyn Error>> {
    let scratch = tempfile::tempdir()?;
    let manuscript = scratch.path().join("editorial.md");
    fs::write(&manuscript, FIXTURE)?;
    let work_dir = scratch.path().join("project");
    let work = Project::init(&work_dir, "fr-FR".parse()?, "***".into())?;
    work.import(&manuscript)?;
    fs::write(work_dir.join("STYLE.md"), STYLE)?;
    let frozen = work.chapter(CHAPTER)?;
    let revision = frozen.revision();
    let document = frozen.chapter().document_id;
    let scene = &revision.scenes[SCENE - 1];
    let block = scene
        .blocks
        .last()
        .ok_or("benchmark selection is missing")?;
    let locked = &scene.blocks[2];
    work.set_passage_lock(CHAPTER, locked.id, true)?;
    let state_path = scratch.path().join("state.json");
    fs::write(
        &state_path,
        serde_json::to_vec(&serde_json::json!({
            "schema_version": SCHEMA_VERSION,
            "document_id": document,
            "revision_id": revision.id,
            "revision_sha256": revision.sha256,
            "scene_id": scene.id,
            "characters": [{ "name": "Maëlle", "state": "Elle connaît le premier signal, attend le second et n'a pas ouvert la lettre." }]
        }))?,
    )?;
    let lexical: Vec<_> = narrative_index::search_earlier_scenes(
        &work,
        EarlierScenes {
            document_id: document,
            revision_id: revision.id,
            revision_sha256: &revision.sha256,
            before_scene: SCENE,
        },
        LEXICAL_QUERY,
        LEXICAL_LIMIT,
    )?
    .hits
    .into_iter()
    .map(|hit| hit.source_ref.byte_range)
    .collect();

    let (mode, model, cap, output_cap, estimator): (_, _, _, _, &dyn ModelProvider) = match backend
    {
        Backend::Offline => (
            "offline_estimate",
            MockProvider.model_id(),
            budget,
            None,
            &MockProvider,
        ),
        Backend::Live { config, .. } => (
            "live",
            config.model_id(),
            budget.min(config.input_cap()),
            Some(config.max_output_tokens()),
            config,
        ),
    };
    let mut cases = Vec::new();
    let mut stopped = false;
    let mut stop = std::pin::pin!(remote::cancelled());
    for (task, blocks, state, selection_range, check) in [
        (
            TaskProfile::Proofread,
            &[block.id][..],
            None,
            block.byte_range,
            "Correct ‘Les voyageur’ while preserving meaning and voice.",
        ),
        (
            TaskProfile::RewriteScene,
            &[][..],
            Some(state_path.as_path()),
            scene.byte_range,
            "Keep the locked dialogue exact and keep the letter sealed while Maëlle waits for the second signal.",
        ),
    ] {
        let spec = TaskSpec {
            task,
            chapter: CHAPTER,
            scene: SCENE,
            blocks,
            pins: &[],
            excludes: &[],
            query: None,
            character_state: state.map(CharacterStateInput::File),
            input_cap: usize::MAX,
        };
        let packet = match backend {
            Backend::Offline => build_task_packet(&work, spec, &MockProvider)?,
            Backend::Live { config, .. } => build_task_packet(&work, spec, config)?,
        };
        let mut common = packet.request;
        let required = common
            .evidence
            .into_iter()
            .zip(&packet.items)
            .filter_map(|(payload, item)| item.required.then_some(payload))
            .collect();
        common.evidence = required;
        common.evidence.push(RequestEvidence {
            role: EvidenceRole::StoryBible,
            text: BIBLE.into(),
        });
        let rolling_start = revision.scenes[SCENE - 2].byte_range.start;
        let baselines = [
            ("B0", vec![(0..selection_range.start).into()]),
            ("B1", vec![(rolling_start..selection_range.start).into()]),
            ("B2", lexical.clone()),
        ];
        let mut variants = Vec::new();
        let task_name = task.to_string();
        for (baseline, context_byte_ranges) in baselines {
            let request = with_context(&common, &frozen, &context_byte_ranges)?;
            let estimate = estimator.estimate_editorial_tokens(&request)?;
            let mut row = Row {
                baseline,
                context_byte_ranges,
                estimate,
                status: "estimated",
                run_id: None,
                final_attempt: None,
                output: None,
                elapsed_ms: None,
            };
            if estimate.input_tokens > cap {
                row.status = "overflow";
            } else if stopped {
                row.status = "not_run_after_failure";
            } else if let Backend::Live { config, transport } = backend {
                let body = config.encode(&request)?;
                let execution = remote::Run::new(
                    config.model_id(),
                    config.max_output_tokens(),
                    &packet.selection,
                    ContentHash::of(&body),
                    estimate,
                    &task_name,
                    remote::Purpose::Benchmark { baseline },
                );
                let started = Instant::now();
                let result = execution
                    .execute(project, || transport.send(&body), stop.as_mut())
                    .await?;
                row.status = match result.metadata.outcome {
                    Outcome::Completed => "completed",
                    Outcome::Cancelled => "cancelled",
                    _ => "failed",
                };
                stopped = row.status != "completed";
                row.run_id = Some(execution.id);
                row.final_attempt = Some(result.metadata);
                row.output = result.output;
                row.elapsed_ms = u64::try_from(started.elapsed().as_millis()).ok();
            }
            variants.push(row);
        }
        cases.push(Case {
            task,
            check,
            selection: packet.selection,
            variants,
        });
    }
    Ok(Report {
        schema_version: SCHEMA_VERSION,
        suite: "editorial",
        run_mode: mode,
        model: model.to_owned(),
        input_cap: cap,
        max_output_tokens: output_cap,
        manuscript_sha256: revision.sha256.clone(),
        style_sha256: ContentHash::of(STYLE.as_bytes()),
        bible_sha256: ContentHash::of(BIBLE.as_bytes()),
        cases,
    })
}

fn with_context(
    common: &EditorialRequest,
    frozen: &FrozenChapter,
    ranges: &[ByteRange],
) -> Result<EditorialRequest, Box<dyn Error>> {
    let mut request = common.clone();
    for range in ranges {
        let text = range
            .slice(frozen.source())
            .ok_or("benchmark range is outside the frozen fixture")?;
        request.evidence.push(RequestEvidence {
            role: EvidenceRole::SupportingExcerpt,
            text: text.to_owned(),
        });
    }
    Ok(request)
}
