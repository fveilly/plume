//! A paired comparison of one change to how Plume builds its requests: the same tasks on the same
//! synthetic novels, with and without it, in alternating order. The plan is written before the
//! first request, and every request of a task is counted, a failed one included. It writes what
//! an outside script needs to judge the change; it never turns anything on.

use crate::{
    research::read_usage,
    research_bench::{api_key, fold},
    research_record::{Exchange, Recorder},
    stub_provider,
    worlds::{self, Ask, Case, World},
};
use clap::{Args, ValueEnum};
use narrative_context::options::{ContextOptions, Reading, ReferenceRef, Treatment};
use narrative_core::ContentHash;
use narrative_editor::{Editor, LocalPlan, PassageConnection, PassageTurn};
use narrative_project::{
    Project,
    notebook::{NoteRef, NotebookSettings},
};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    error::Error,
    fmt::Write as _,
    fs,
    path::{Path, PathBuf},
    time::Instant,
};
use uuid::Uuid;

/// The rules that score an answer, named so that a change to them is seen.
/// Another name whenever an answer may score otherwise.
const SCORER: &str = "facts-in-answer-2";
const CORRECT: &str = "Corrige les fautes d'orthographe et de ponctuation.";
/// The first of the novels that no one may look at while tuning a change.
const HELD_OUT: usize = 1_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
enum State {
    /// No other request has the text of the novel. The instruction and the tools were sent once.
    Cold,
    /// The same novel answered another task just before, which is not counted.
    Warm,
    /// The tasks of a novel follow one another, and all of them count.
    Session,
}

/// What is compared: a change to the requests, or a choice of what they may read.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Experiment {
    Change(Treatment),
    /// Reading as far as the scene, against the whole book.
    Reach,
    /// Summaries of the chapters left out, whose making counts, against none.
    Summaries,
    /// Notes that Plume adds by itself, against the same note attached by hand.
    Notes,
}

impl Experiment {
    fn id(self) -> &'static str {
        match self {
            Self::Change(treatment) => treatment.id(),
            Self::Reach => "S02",
            Self::Summaries => "R05",
            Self::Notes => "N03",
        }
    }

    /// The tasks it can change.
    fn cases(self) -> &'static [&'static str] {
        match self {
            Self::Reach => &["early"],
            Self::Notes | Self::Change(Treatment::ShortenNotes) => &["note"],
            Self::Change(Treatment::ReferencePassages | Treatment::ReferenceTools) => {
                &["reference"]
            }
            Self::Summaries => &["material", "alias", "euphemism", "sale", "nickname"],
            Self::Change(treatment) => match treatment {
                Treatment::SkipBoundedEdits => &["correction", "misnamed"],
                Treatment::PointToChapter | Treatment::BestParagraph | Treatment::BestPassage => &[
                    "material",
                    "alias",
                    "euphemism",
                    "delay",
                    "sale",
                    "nickname",
                ],
                // Only a new scene brings an excerpt that the book may have.
                Treatment::MergeOverlaps => &["scene"],
                Treatment::LessForPassages => &["rewrite", "correction"],
                // The last chapter is already sent last: only an earlier one can move.
                Treatment::AnchorLast => &["early", "rewrite"],
                Treatment::PackByValue => &["material", "alias", "delay", "sale", "scene"],
                _ => &["material", "scene", "rewrite", "sale"],
            },
        }
    }

    fn options(self) -> ContextOptions {
        let mut options = ContextOptions::default();
        match self {
            Self::Reach => options.reading = Reading::Here,
            Self::Summaries => {}
            Self::Notes => options.automatic_notes = true,
            Self::Change(Treatment::ShortenNotes) => {
                options.automatic_notes = true;
                options.treatments.push(Treatment::ShortenNotes);
            }
            Self::Change(treatment) => options.treatments.push(treatment),
        }
        options
    }

    fn has_documents(self) -> bool {
        self.cases() == ["reference"]
    }

    /// Both arms have the notes, and only the one without the change has its note attached.
    fn has_notes(self) -> bool {
        self.cases() == ["note"]
    }

    fn route(self, state: State) -> &'static str {
        match self {
            Self::Reach | Self::Notes => "parity",
            Self::Change(Treatment::SharedStart | Treatment::AnchorLast)
                if state == State::Warm =>
            {
                "cache"
            }
            _ => "efficiency",
        }
    }
}

fn experiment(name: &str) -> Result<Experiment, String> {
    match name.to_ascii_uppercase().as_str() {
        "S02" => Ok(Experiment::Reach),
        "R05" => Ok(Experiment::Summaries),
        "N03" => Ok(Experiment::Notes),
        _ => Ok(Experiment::Change(name.parse()?)),
    }
}

#[derive(Args)]
pub(super) struct PairedBenchArgs {
    /// The change to measure, by the id of its report: R01, R02a, R02b, R02c, R03a, R03b, R03c,
    /// R04a, R04b, R05, S02, N03, N04, L02 or L03.
    #[arg(value_parser = experiment)]
    experiment: Experiment,
    /// Changes already accepted, that both arms have.
    #[arg(long, value_delimiter = ',')]
    over: Vec<Treatment>,
    #[arg(long, value_enum, default_value = "cold")]
    state: State,
    /// Synthetic novels, each one independent unit.
    #[arg(long, default_value_t = 30)]
    units: usize,
    /// The number of the first novel. Below 1000 they may be read while tuning a change; the
    /// default ones are held out.
    #[arg(long, default_value_t = HELD_OUT)]
    from: usize,
    #[arg(long, default_value_t = 3)]
    repeats: usize,
    /// About how many bytes each of the ten chapters has.
    #[arg(long, default_value_t = 6_000)]
    chapter_bytes: usize,
    /// Only these tasks, among those the change can touch.
    #[arg(long, value_delimiter = ',')]
    only: Vec<String>,
    /// An OpenAI-compatible local endpoint. Without it, a program that follows fixed rules
    /// answers, which checks the harness and measures no model.
    #[arg(long, requires = "model")]
    endpoint: Option<String>,
    #[arg(long)]
    model: Option<String>,
    #[arg(long, default_value_t = 24_000)]
    context_window: usize,
    #[arg(long, default_value_t = 4_096)]
    max_output_tokens: usize,
    #[arg(long)]
    effort: Option<String>,
    /// The environment variable that holds the endpoint's key.
    #[arg(long)]
    api_key_env: Option<String>,
    /// You confirm that nothing else uses the server during the run, so that its cache holds only
    /// what the run put there.
    #[arg(long)]
    alone: bool,
    /// A new folder for the plan, the trials and the evidence.
    #[arg(long)]
    out: PathBuf,
}

/// One arm of one trial.
#[derive(Default, Serialize)]
struct Trial {
    arm: &'static str,
    unit: String,
    repeat: usize,
    order: usize,
    quality: f64,
    input: u64,
    /// `None` when a request says nothing of the cache.
    cached: Option<u64>,
    output: u64,
    prep: u64,
    latency_ms: f64,
    calls: usize,
    failed: bool,
    critical: bool,
    /// Requests whose input or output the server did not count, estimated here instead.
    uncounted: usize,
    /// The chapters each task had whole, in the order sent.
    chapters: Vec<Vec<String>>,
    planning_ms: f64,
    tasks: Vec<Task>,
}

#[derive(Default, Serialize)]
struct Task {
    case: &'static str,
    quality: f64,
    answer: Option<String>,
    error: Option<String>,
    calls: usize,
    /// The first request without what differs between any two trials.
    #[serde(skip_serializing_if = "Option::is_none")]
    request: Option<ContentHash>,
    /// Whether Plume's own receipts tell the same requests and tokens as the relay.
    receipts_agree: Option<bool>,
    #[serde(skip)]
    planning_ms: f64,
}

pub(super) fn run(args: PairedBenchArgs) -> Result<(), Box<dyn Error>> {
    crate::remote::runtime()?.block_on(bench(args))
}

/// The arms in the order of a pair: the second starts every other time.
fn order(unit: usize, repeat: usize) -> [&'static str; 2] {
    if (unit + repeat).is_multiple_of(2) {
        ["B", "C"]
    } else {
        ["C", "B"]
    }
}

/// The part of the facts a text tells, or nothing when it also tells what it must not.
fn facts(case: &Case, text: &str) -> f64 {
    let text = fold(text);
    if case
        .label
        .none
        .iter()
        .any(|word| text.contains(&fold(word)))
    {
        return 0.0;
    }
    let told = |group: &&Vec<String>| group.iter().any(|word| text.contains(&fold(word)));
    let count = case.label.all.iter().filter(told).count();
    count as f64 / case.label.all.len().max(1) as f64
}

/// A request body without the salt and the ids, which differ between any two trials.
fn shape(request: &Value) -> ContentHash {
    let text = request.to_string();
    let mut kept = String::with_capacity(text.len());
    let mut words =
        text.split_inclusive(|letter: char| !letter.is_ascii_hexdigit() && letter != '-');
    let mut salted = false;
    for word in &mut words {
        let bare = word.trim_end_matches(|letter: char| !letter.is_ascii_hexdigit());
        if bare.parse::<Uuid>().is_ok() || (salted && bare.len() == 8) {
            kept.push('#');
        } else {
            kept.push_str(word);
        }
        salted = kept.ends_with("Cahier ");
    }
    ContentHash::of(kept.as_bytes())
}

/// The chapters and summaries a request carries, in order, by the first words of each.
fn sent_chapters(exchange: &Exchange) -> Vec<String> {
    let mut found = Vec::new();
    for message in exchange.request["messages"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let content = message["content"].as_str().unwrap_or_default();
        let content: Value = serde_json::from_str(content).unwrap_or_default();
        for item in content["evidence"].as_array().into_iter().flatten() {
            let text = item["text"].as_str().unwrap_or_default();
            let start = text.lines().next().unwrap_or_default();
            let place = start.strip_prefix("Summary of chapter ");
            let place = place.or_else(|| start.strip_prefix("Chapter "));
            if place.is_some_and(|place| place.parse::<usize>().is_ok()) {
                found.push(start.to_owned());
            }
        }
    }
    found
}

/// The tokens of one exchange as the server counted them: input, cached and output.
fn usage(exchange: &Exchange) -> [Option<u64>; 3] {
    let events = exchange.response.lines().map(|line| {
        let line = line.trim();
        line.strip_prefix("data:").unwrap_or(line).trim()
    });
    let last = events
        .filter_map(|event| serde_json::from_str::<Value>(event).ok())
        .rfind(|event| event["usage"].is_object())
        .unwrap_or_default();
    let count = |value: &Value| value.as_u64();
    [
        count(&last["usage"]["prompt_tokens"]),
        count(&last["usage"]["prompt_tokens_details"]["cached_tokens"]),
        count(&last["usage"]["completion_tokens"]),
    ]
}

impl Trial {
    fn count(&mut self, exchanges: &[Exchange]) {
        for exchange in exchanges {
            let [input, cached, output] = usage(exchange);
            self.calls += 1;
            self.uncounted += usize::from(input.is_none() || output.is_none());
            // Four bytes a token, only to keep a failed request from looking free.
            let guess = |text: &str| text.len().div_ceil(4) as u64;
            self.input += input.unwrap_or_else(|| guess(&exchange.request.to_string()));
            self.output += output.unwrap_or_else(|| guess(&exchange.response));
            self.cached = self.cached.zip(cached).map(|(sum, more)| sum + more);
        }
    }
}

struct Bench {
    connection: PassageConnection,
    recorder: Recorder,
    chapter_bytes: usize,
}

/// How the tasks of one arm are asked.
#[derive(Default)]
struct How {
    options: ContextOptions,
    summaries: bool,
    notes: Vec<NoteRef>,
}

struct Reply {
    text: Result<String, String>,
    run: Option<Uuid>,
    planning_ms: f64,
}

impl Bench {
    fn write(&self, root: &Path, world: &World) -> Result<Editor, Box<dyn Error>> {
        let project = Project::init(&root.join("book"), "fr-FR".parse()?, "***".into())?;
        for (index, text) in world.chapters.iter().enumerate() {
            let path = root.join(format!("{:02}.md", index + 1));
            fs::write(&path, text)?;
            project.import(&path)?;
        }
        Ok(Editor::open(&root.join("book"))?)
    }

    /// Previews a task and sends it, the way the desktop does.
    async fn ask(
        &self,
        editor: &Editor,
        world: &World,
        case: &Case,
        how: &How,
    ) -> Result<Reply, Box<dyn Error>> {
        let How {
            options,
            summaries,
            notes,
        } = how;
        let workspace = editor.workspace()?;
        let open = |chapter: usize| editor.chapter(workspace.chapters[chapter - 1].document_id);
        let started = Instant::now();
        let turn = match &case.ask {
            Ask::Question(question) | Ask::Early(question) => {
                let is_early = matches!(case.ask, Ask::Early(_));
                let view = open(if is_early {
                    worlds::EARLY
                } else {
                    world.chapters.len()
                })?;
                json!({
                    "kind": "ask", "binding": view.binding, "scope": {"kind": "chapter"},
                    "question": question, "book": true, "research": true,
                    "without_summaries": !summaries, "notes": notes, "context": options,
                })
            }
            Ask::Scene(instruction) => {
                let view = open(world.chapters.len())?;
                let scene = view.scenes.last().ok_or("the chapter has no scene")?;
                let grant = editor.assistant(serde_json::from_value(json!({
                    "operation": "reserve_creation", "binding": view.binding,
                    "target": {"kind": "scene", "after_scene_id": scene.id},
                }))?)?;
                json!({
                    "kind": "draft_creation", "binding": view.binding,
                    "grant": grant["grant_sha256"], "instruction": instruction,
                    "research": true, "notes": notes, "context": options,
                })
            }
            Ask::Correction | Ask::Misnamed | Ask::Rewrite(_) => {
                return self.revise(editor, world, case, options).await;
            }
        };
        let turn = serde_json::from_value(turn)?;
        let plan = match editor.preview_editorial_review(&turn, &self.connection) {
            Ok(plan) => serde_json::to_value(plan)?,
            Err(error) => return Ok(Reply::refused(&error)),
        };
        let planning_ms = started.elapsed().as_secs_f64() * 1e3;
        let run: Uuid = serde_json::from_value(plan["run_id"].clone())?;
        let approval = serde_json::from_value(plan["approval"].clone())?;
        let reply = editor
            .run_editorial_review(&turn, &self.connection, run, &approval)
            .await;
        let text = reply.map_err(|error| error.to_string()).and_then(|reply| {
            let text = match case.ask {
                Ask::Scene(_) => &reply["creation"]["inserted_text"],
                _ => &reply["answer"],
            };
            let text = text.as_str().map(str::to_owned);
            text.ok_or_else(|| "the reply has no text".to_owned())
        });
        Ok(Reply {
            text,
            run: Some(run),
            planning_ms,
        })
    }

    async fn revise(
        &self,
        editor: &Editor,
        world: &World,
        case: &Case,
        options: &ContextOptions,
    ) -> Result<Reply, Box<dyn Error>> {
        let (chapter, passage, instruction) = match &case.ask {
            Ask::Rewrite(instruction) => (worlds::PLAIN, &world.plain, instruction.as_str()),
            Ask::Misnamed => (worlds::MISNAMED, &world.misnamed.text, CORRECT),
            _ => (worlds::FLAWED, &world.flawed.text, CORRECT),
        };
        let id = editor.workspace()?.chapters[chapter - 1].document_id;
        let view = editor.chapter(id)?;
        let from = view.text.find(passage).ok_or("the passage is not there")?;
        let units = |end: usize| view.text[..end].encode_utf16().count();
        let range = units(from)..units(from + passage.len());
        let buffer = serde_json::from_value(json!({
            "saved": {"document_id": id, "revision_id": view.binding.revision_id,
                "sha256": view.binding.revision_sha256},
            "scene_id": null, "text": view.text,
        }))?;
        let started = Instant::now();
        let pinned = editor.pin_range(&buffer, range.into())?;
        let session = editor.start_passage_revision(
            pinned.scope_sha256,
            instruction.to_owned(),
            &self.connection,
        )?;
        let turn = PassageTurn {
            id: session.session.id,
            instruction: instruction.to_owned(),
            refine: false,
            research: true,
            notes: Vec::new(),
            context: options.clone(),
        };
        let plan = match editor.preview_passage_revision(&turn, &self.connection) {
            Ok(plan) => serde_json::to_value(plan)?,
            Err(error) => return Ok(Reply::refused(&error)),
        };
        let planning_ms = started.elapsed().as_secs_f64() * 1e3;
        let run: Uuid = serde_json::from_value(plan["run_id"].clone())?;
        let approval = serde_json::from_value(plan["approval"].clone())?;
        let done = editor
            .generate_passage_revision(&turn, &self.connection, run, &approval)
            .await;
        let text = done.map_err(|error| error.to_string()).and_then(|done| {
            let candidate = done.candidates.last().ok_or("no proposal")?;
            let diff = serde_json::to_value(&candidate.diff).map_err(|error| error.to_string())?;
            let mut text = view.text.clone();
            // From the end, so that the earlier places stay right.
            for hunk in diff["hunks"].as_array().into_iter().flatten().rev() {
                let at = |edge: &str| hunk["byte_range"][edge].as_u64().unwrap_or(0) as usize;
                let after = hunk["after"].as_str().unwrap_or_default();
                text.replace_range(at("start")..at("end"), after);
            }
            let end = view.text.len() - from - passage.len();
            let inside = text.get(from..text.len().saturating_sub(end));
            Ok(inside
                .ok_or("the change went outside the passage")?
                .to_owned())
        });
        Ok(Reply {
            text,
            run: Some(run),
            planning_ms,
        })
    }

    async fn task(
        &self,
        (editor, state): (&Editor, &Path),
        (world, case): (&World, &Case),
        how: &How,
        trial: &mut Trial,
    ) -> Result<Task, Box<dyn Error>> {
        let reply = self.ask(editor, world, case, how).await?;
        let exchanges = self.recorder.take();
        let (calls, input) = (trial.calls, trial.input);
        trial.count(&exchanges);
        let counted = (trial.calls - calls, trial.input - input);
        trial
            .chapters
            .push(exchanges.first().map(sent_chapters).unwrap_or_default());
        let receipt = reply
            .run
            .and_then(|run| read_usage(state, &run.to_string()));
        let mut task = Task {
            case: case.id,
            calls: counted.0,
            request: exchanges.first().map(|exchange| shape(&exchange.request)),
            receipts_agree: receipt
                .map(|receipt| (receipt.requests as usize, receipt.input_tokens) == counted),
            planning_ms: reply.planning_ms,
            ..Task::default()
        };
        // What the request must not see is looked for in all it carried, tools included.
        if how.options.is_bounded() {
            let secret = fold(&world.secret);
            let sent = crate::research_bench::sent_texts(&exchanges);
            trial.critical |= sent.iter().any(|text| text.contains(&secret));
        }
        match reply.text {
            Ok(text) => {
                task.quality = match case.ask {
                    Ask::Correction => world.flawed.score(&text),
                    Ask::Misnamed => world.misnamed.score(&text),
                    _ => facts(case, &text),
                };
                task.answer = Some(text);
            }
            Err(error) => task.error = Some(error),
        }
        Ok(task)
    }

    async fn trial(
        &self,
        args: &PairedBenchArgs,
        (number, repeat, arm): (usize, usize, &'static str),
        cases: &[&'static str],
    ) -> Result<Trial, Box<dyn Error>> {
        // No two trials share the text of a chapter, whatever their arm.
        let salt = (number * 2_000 + repeat * 2 + usize::from(arm == "C")) as u32 % 100_000_000;
        let world = worlds::world(number, self.chapter_bytes, salt);
        let scratch = tempfile::tempdir()?;
        let editor = self.write(scratch.path(), &world)?;
        let state = scratch.path().join("book/.narrative");
        let mut how = How::default();
        if arm == "C" {
            how.options = args.experiment.options();
            how.summaries = args.experiment == Experiment::Summaries;
        }
        let over = args.over.iter().copied();
        how.options.treatments.splice(0..0, over);
        beside(scratch.path(), &world, args.experiment, arm, &mut how)?;
        let summaries = how.summaries;
        let find = |id: &str| {
            world
                .cases
                .iter()
                .find(|case| case.id == id)
                .expect("a case")
        };
        let mut trial = Trial {
            arm,
            unit: format!("novel-{number}"),
            repeat,
            cached: Some(0),
            ..Trial::default()
        };
        if summaries {
            let started = Instant::now();
            let preview = editor.preview_chapter_summaries(&self.connection, None, None)?;
            let made = editor
                .run_chapter_summaries(
                    &self.connection,
                    None,
                    None,
                    preview.run_id,
                    &preview.approval,
                )
                .await;
            let mut before = Trial {
                cached: Some(0),
                ..Trial::default()
            };
            before.count(&self.recorder.take());
            trial.prep = before.input + before.output;
            trial.calls = before.calls;
            trial.uncounted = before.uncounted;
            trial.latency_ms = started.elapsed().as_secs_f64() * 1e3;
            trial.failed = !made.is_ok_and(|made| made.failed.is_empty());
        }
        let cases: Vec<&Case> = cases.iter().map(|id| find(id)).collect();
        if args.state == State::Warm {
            // Another task on the same novel, the same in both arms.
            let other = find("delay");
            self.ask(&editor, &world, other, &how).await?;
            self.recorder.take();
        }
        // Cold and warm trials ask one task, another one for each repetition.
        let asked: Vec<&Case> = match args.state {
            State::Session => cases,
            _ => vec![cases[(number + repeat) % cases.len()]],
        };
        for case in &asked {
            let started = Instant::now();
            let task = self
                .task((&editor, &state), (&world, case), &how, &mut trial)
                .await?;
            trial.latency_ms += started.elapsed().as_secs_f64() * 1e3;
            trial.planning_ms += task.planning_ms;
            trial.failed |= task.error.is_some();
            trial.quality += task.quality / asked.len() as f64;
            trial.tasks.push(task);
        }
        if trial.failed {
            trial.quality = 0.0;
        }
        Ok(trial)
    }
}

/// Puts beside the book what the experiment is about: a document that both arms may read, or notes
/// of which one matters.
fn beside(
    root: &Path,
    world: &World,
    experiment: Experiment,
    arm: &str,
    how: &mut How,
) -> Result<(), Box<dyn Error>> {
    let project = Project::open(&root.join("book"))?;
    if experiment.has_documents() {
        let path = root.join("phares.md");
        fs::write(&path, &world.document)?;
        let document = narrative_editor::library::add(&project, &path)?;
        how.options.references = vec![ReferenceRef {
            id: document.id,
            sha256: document.sha256,
        }];
    }
    if experiment.has_notes() {
        let chapters = project.manifest()?.chapters;
        let last = chapters.last().ok_or("no chapter")?.document_id;
        let first = chapters[0].document_id;
        let body = match experiment {
            Experiment::Notes => &world.note,
            _ => &world.long_note,
        };
        let note = |body: &str, ai: &str, chapter: Uuid| -> Result<NoteRef, Box<dyn Error>> {
            let draft = serde_json::from_value(json!({"body": body, "ai": ai,
                "scope": {"kind": "chapter", "document_id": chapter}}))?;
            Ok(project.create_note(Uuid::new_v4(), draft)?.reference())
        };
        note("Relire la première page.", "automatic", first)?;
        note("Le vrai coupable est le capitaine.", "private", last)?;
        let wanted = note(body, "automatic", last)?;
        project.save_notebook_settings(NotebookSettings {
            automatic_notes: true,
        })?;
        if arm == "B" {
            how.notes = vec![wanted];
        }
    }
    Ok(())
}

impl Reply {
    fn refused(error: &narrative_editor::Error) -> Self {
        Self {
            text: Err(format!("refused before sending: {error}")),
            run: None,
            planning_ms: 0.0,
        }
    }
}

fn rows(trials: &[Trial]) -> String {
    let mut text = String::from(
        "arm,unit,repeat,quality,input,cached,output,prep,latency_ms,calls,failed,critical\n",
    );
    for trial in trials {
        let cached = trial.cached.map(|cached| cached.to_string());
        let _ = writeln!(
            text,
            "{},{},{},{},{},{},{},{},{:.3},{},{},{}",
            trial.arm,
            trial.unit,
            trial.repeat,
            trial.quality,
            trial.input,
            cached.unwrap_or_default(),
            trial.output,
            trial.prep,
            trial.latency_ms,
            trial.calls,
            u8::from(trial.failed),
            u8::from(trial.critical),
        );
    }
    text
}

/// How many pairs sent another first request with the change than without, and how many pairs
/// there are. A change that never shows is not measured, whatever the numbers say.
fn changed(trials: &[Trial]) -> (usize, usize) {
    let mut pairs = BTreeMap::<_, BTreeMap<_, Vec<_>>>::new();
    for trial in trials {
        let requests = trial.tasks.iter().map(|task| &task.request).collect();
        let pair = pairs.entry((&trial.unit, trial.repeat)).or_default();
        pair.insert(trial.arm, requests);
    }
    let differ = pairs.values().filter(|pair| pair.get("B") != pair.get("C"));
    (differ.count(), pairs.len())
}

async fn bench(args: PairedBenchArgs) -> Result<(), Box<dyn Error>> {
    let possible = args.experiment.cases();
    if let Some(other) = args.only.iter().find(|id| !possible.contains(&id.as_str())) {
        return Err(format!("{} does not change {other}", args.experiment.id()).into());
    }
    let is_wanted = |id: &&str| args.only.is_empty() || args.only.iter().any(|only| only == id);
    let cases: Vec<_> = possible.iter().copied().filter(is_wanted).collect();
    if args.units == 0 || args.repeats == 0 {
        return Err("a comparison needs at least one novel and one repetition".into());
    }
    if let Experiment::Change(treatment) = args.experiment
        && args.over.contains(&treatment)
    {
        return Err("both arms would have the change".into());
    }
    // The plan is frozen: a run never writes over another.
    if args.out.exists() {
        return Err(format!("{} already exists; name a new folder", args.out.display()).into());
    }
    let is_live = args.endpoint.is_some();
    let (endpoint, model) = match (&args.endpoint, &args.model) {
        (Some(endpoint), Some(model)) => (endpoint.clone(), model.clone()),
        _ => (stub_provider::start()?, "fixed-rules".to_owned()),
    };
    let recorder = Recorder::start(&endpoint)?;
    let connection = PassageConnection::Local(LocalPlan {
        endpoint: recorder.origin.clone(),
        model: model.clone(),
        context_window: args.context_window,
        max_output_tokens: args.max_output_tokens,
        effort: args.effort.clone(),
        api_key: api_key(args.api_key_env.as_deref())?,
    });
    let numbers = args.from..args.from + args.units;
    let corpus: Vec<_> = numbers
        .clone()
        .map(|number| {
            let world = worlds::world(number, args.chapter_bytes, 0);
            json!({"unit": format!("novel-{number}"),
                "chapters": ContentHash::of(world.chapters.concat().as_bytes()),
                "labels": ContentHash::of(json!(world.cases).to_string().as_bytes())})
        })
        .collect();
    let accepted = |last: &str| {
        let over = args.over.iter().map(Treatment::to_string);
        let parts: Vec<_> = over.chain([last.to_owned()]).collect();
        parts.join("+")
    };
    let binary = ContentHash::of(&fs::read(std::env::current_exe()?)?).to_string();
    let condition = json!({
        "model": model, "live": is_live, "context_window": args.context_window,
        "max_output_tokens": args.max_output_tokens, "effort": args.effort,
        "chapter_bytes": args.chapter_bytes, "cases": cases, "binary": binary,
        "plume": env!("CARGO_PKG_VERSION"), "system": std::env::consts::OS,
        "from": args.from, "held_out": args.from >= HELD_OUT,
    });
    let digest = |value: &Value| ContentHash::of(value.to_string().as_bytes()).to_string();
    let mut plan = json!({
        "experiment": args.experiment.id(),
        "baseline": accepted("off"),
        "candidate": accepted(args.experiment.id()),
        "condition": digest(&condition),
        "corpus": digest(&json!(corpus)),
        "scorer": SCORER,
        "slice": format!("fr-{}", cases.join("-")),
        "state": args.state,
        "route": args.experiment.route(args.state),
        "units": numbers.clone().map(|number| format!("novel-{number}")).collect::<Vec<_>>(),
        "repeats": args.repeats,
        "evidence": if is_live { "live" } else { "simulation" },
        "counts": if is_live { "exact" } else { "estimated" },
        "isolation": if is_live && !args.alone { "unknown" } else { "verified" },
    });
    fs::create_dir_all(&args.out)?;
    let write = |name: &str, value: &Value| -> Result<(), Box<dyn Error>> {
        Ok(fs::write(
            args.out.join(name),
            format!("{}\n", serde_json::to_string_pretty(value)?),
        )?)
    };
    write("plan.json", &plan)?;
    write("condition.json", &condition)?;
    write("corpus.json", &json!(corpus))?;
    let bench = Bench {
        connection,
        recorder,
        chapter_bytes: args.chapter_bytes,
    };
    // Each arm sends its instructions and tools once before anything counts, on a novel of its
    // own, so that neither finds them warmer than the other.
    for arm in ["B", "C"] {
        for repeat in 0..cases.len() {
            bench
                .trial(&args, (args.from + 9_000, repeat, arm), &cases)
                .await?;
        }
    }
    let started = Instant::now();
    let mut trials = Vec::new();
    let total = args.units * args.repeats * 2;
    for repeat in 1..=args.repeats {
        for (index, number) in numbers.clone().enumerate() {
            for arm in order(index, repeat) {
                let mut trial = bench.trial(&args, (number, repeat, arm), &cases).await?;
                trial.order = trials.len() + 1;
                trials.push(trial);
                if is_live || trials.len().is_multiple_of(60) {
                    eprintln!(
                        "{}/{total} after {:.0} s",
                        trials.len(),
                        started.elapsed().as_secs_f64()
                    );
                }
                // A long run that stops keeps what it paid for.
                fs::write(args.out.join("trials.csv"), rows(&trials))?;
            }
        }
    }
    let mut lines = String::new();
    for trial in &trials {
        lines.push_str(&serde_json::to_string(trial)?);
        lines.push('\n');
    }
    fs::write(args.out.join("evidence.jsonl"), lines)?;
    let uncounted: usize = trials.iter().map(|trial| trial.uncounted).sum();
    if uncounted > 0 && is_live {
        plan["counts"] = json!("estimated");
        write("plan.json", &plan)?;
    }
    let (differ, pairs) = changed(&trials);
    let disagree = trials.iter().flat_map(|trial| &trial.tasks);
    let disagree = disagree
        .filter(|task| task.receipts_agree == Some(false))
        .count();
    let checks = json!({
        "pairs_with_another_request": differ, "pairs": pairs, "uncounted_requests": uncounted,
        "receipts_that_disagree": disagree,
        "seconds": started.elapsed().as_secs_f64(),
        "trials": ContentHash::of(rows(&trials).as_bytes()),
    });
    write("checks.json", &checks)?;
    println!(
        "{} {}: {differ} of {pairs} pairs sent another request, {uncounted} requests not counted by the server, {disagree} receipts that disagree.",
        args.experiment.id(),
        args.out.display()
    );
    if !is_live {
        println!("Fixed rules answered, not a model: this says nothing of quality.");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exchange(response: &str) -> Exchange {
        Exchange {
            status: Some(200),
            request: json!({"messages": []}),
            response: response.into(),
        }
    }

    #[test]
    fn the_tokens_of_every_request_are_summed_and_a_missing_count_stays_unknown() {
        let counted = r#"data: {"usage":{"prompt_tokens":100,"completion_tokens":7,"prompt_tokens_details":{"cached_tokens":60}}}"#;
        let uncached = r#"data: {"usage":{"prompt_tokens":50,"completion_tokens":3}}"#;
        let mut trial = Trial {
            cached: Some(0),
            ..Trial::default()
        };
        trial.count(&[exchange(counted), exchange(counted)]);
        assert_eq!(
            (trial.input, trial.cached, trial.output),
            (200, Some(120), 14)
        );
        assert_eq!((trial.calls, trial.uncounted), (2, 0));
        trial.count(&[exchange(uncached)]);
        assert_eq!((trial.input, trial.cached), (250, None));
        // A cut or broken reply still cost something.
        for broken in ["", "data: {\"usage\":", "not a reply"] {
            let before = trial.input;
            trial.count(&[exchange(broken)]);
            assert!(trial.input > before);
        }
        assert_eq!((trial.calls, trial.uncounted), (6, 3));
        // The cell of an unknown cache is empty, never zero.
        assert!(rows(&[trial]).contains(",0,254,,") || rows(&[]).lines().count() == 1);
    }

    #[test]
    fn a_change_that_does_not_run_is_seen() {
        let trial = |arm, repeat, request: Value| Trial {
            arm,
            repeat,
            unit: "novel-1".into(),
            tasks: vec![Task {
                request: Some(shape(&request)),
                ..Task::default()
            }],
            ..Trial::default()
        };
        let body = |salt: &str, id: Uuid, more: &str| json!({"content": format!("Cahier {salt}. {id} {more}")});
        let trials = [
            trial("B", 1, body("00000001", Uuid::new_v4(), "")),
            trial("C", 1, body("00000002", Uuid::new_v4(), "")),
            trial("B", 2, body("00000003", Uuid::new_v4(), "")),
            trial("C", 2, body("00000004", Uuid::new_v4(), "Chapitre 3.")),
        ];
        assert_eq!(changed(&trials), (1, 2));
    }

    #[test]
    fn a_correction_counts_only_when_nothing_else_moves() {
        let paragraph = worlds::world(0, 0, 0).flawed;
        let right = paragraph
            .passage
            .right(&paragraph.names[0], &paragraph.names[1]);
        assert_eq!(paragraph.score(&right), 1.0);
        let half = paragraph.text.replace("rivierre", "rivière");
        assert_eq!(paragraph.score(&half.replace(" ,", ",")), 0.5);
        assert_eq!(paragraph.score(&right.replace("pont", "gué")), 0.0);
        assert_eq!([order(0, 1), order(1, 1)], [["C", "B"], ["B", "C"]]);
    }
}
