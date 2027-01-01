//! A reproducible measure of book research: fixed questions about a
//! synthetic book, each asked once per tool profile, scored against known
//! answers with the requests, tokens, tool results and time each took.
//! Without an endpoint the offline simulation runs, which checks the
//! harness but not a model. It can also ask an author's own questions about
//! a copy of an existing project.

use crate::research::{RunReport, read_execution, read_usage};
use crate::research_record::{Exchange, Recorder};
use clap::{Args, ValueEnum};
use narrative_editor::{
    Editor, EditorialTurn, LocalPlan, PassageConnection, research::ToolProfile,
};
use narrative_project::Project;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    error::Error,
    fs,
    path::{Path, PathBuf},
    time::Instant,
};
use uuid::Uuid;

const QUESTIONS: &str = include_str!("../../../fixtures/benchmarks/research/questions.json");
const CHAPTERS: [(&str, &str); 6] = [
    (
        "01-le-dernier-train.md",
        include_str!("../../../fixtures/benchmarks/research/chapters/01-le-dernier-train.md"),
    ),
    (
        "02-la-verriere.md",
        include_str!("../../../fixtures/benchmarks/research/chapters/02-la-verriere.md"),
    ),
    (
        "03-une-voyageuse.md",
        include_str!("../../../fixtures/benchmarks/research/chapters/03-une-voyageuse.md"),
    ),
    (
        "04-le-billet-bleu.md",
        include_str!("../../../fixtures/benchmarks/research/chapters/04-le-billet-bleu.md"),
    ),
    (
        "05-la-crue.md",
        include_str!("../../../fixtures/benchmarks/research/chapters/05-la-crue.md"),
    ),
    (
        "06-la-lettre.md",
        include_str!("../../../fixtures/benchmarks/research/chapters/06-la-lettre.md"),
    ),
];
const ENTITIES: [(&str, &str); 5] = [
    (
        "theodore-vasse.md",
        include_str!("../../../fixtures/benchmarks/research/catalog/theodore-vasse.md"),
    ),
    (
        "maelle-arnaud.md",
        include_str!("../../../fixtures/benchmarks/research/catalog/maelle-arnaud.md"),
    ),
    (
        "odile.md",
        include_str!("../../../fixtures/benchmarks/research/catalog/odile.md"),
    ),
    (
        "basile.md",
        include_str!("../../../fixtures/benchmarks/research/catalog/basile.md"),
    ),
    (
        "sainte-liane.md",
        include_str!("../../../fixtures/benchmarks/research/catalog/sainte-liane.md"),
    ),
];

#[derive(Args)]
pub(super) struct BenchArgs {
    /// An OpenAI-compatible local endpoint to ask. Without it the offline
    /// simulation runs and only the harness is checked.
    #[arg(long, requires_all = ["model", "context_window"])]
    endpoint: Option<String>,
    #[arg(long)]
    model: Option<String>,
    #[arg(long)]
    context_window: Option<usize>,
    #[arg(long, default_value_t = 2048)]
    max_output_tokens: usize,
    /// The reasoning effort to request, when the server takes one.
    #[arg(long)]
    effort: Option<String>,
    /// The model that writes the chapter summaries for the `summaries`
    /// profile, on the same endpoint; a cheaper one than `--model` will do.
    #[arg(long)]
    summary_model: Option<String>,
    /// The output limit of each summary request. A reasoning model thinks
    /// before it writes, so this is larger than an answer needs.
    #[arg(long, default_value_t = 8192)]
    summary_max_output_tokens: usize,
    /// The reasoning effort of each summary request: a summary needs
    /// little, and a long chain of thought can outrun the output limit.
    #[arg(long, default_value = "low")]
    summary_effort: String,
    /// The environment variable that holds the endpoint's key. The key is
    /// read for this run only and never written anywhere.
    #[arg(long)]
    api_key_env: Option<String>,
    /// The tool profiles to compare.
    #[arg(long, value_delimiter = ',', default_value = "book,tools,files")]
    profiles: Vec<Profile>,
    /// Ask only these questions, by id.
    #[arg(long, value_delimiter = ',')]
    only: Vec<String>,
    /// Ask each question this many times, to see how much results vary.
    #[arg(long, default_value_t = 1)]
    repeat: usize,
    /// Write every trial, with each request and raw reply, to this folder.
    #[arg(long)]
    record: Option<PathBuf>,
    /// The book to ask about: the short chapters as written, or the same
    /// chapters lengthened with neutral paragraphs to the size of a real
    /// novel's chapters.
    #[arg(long, value_enum, default_value_t = Length::Short, conflicts_with = "questions")]
    book: Length,
    /// Ask the questions of this file about a copy of the project instead. The project itself
    /// is only read.
    #[arg(long)]
    questions: Option<PathBuf>,
    #[arg(long)]
    json: bool,
}

#[derive(Clone, Copy, ValueEnum)]
pub(crate) enum Length {
    /// About 2.8 KB a chapter.
    Short,
    /// About 25 KB a chapter, the facts unchanged and spread out.
    Long,
}

/// Bytes a lengthened chapter reaches.
pub(crate) const LONG_CHAPTER_BYTES: usize = 25_000;

/// Inserts blocks of neutral paragraphs between a chapter's own, so the
/// chapter reaches `target` bytes while every fact keeps its order. The filler is
/// deterministic and names no character, place or object of the questions.
pub(crate) fn lengthen(text: &str, chapter: u64, target: usize) -> String {
    const SUBJECTS: [&str; 10] = [
        "Le vent",
        "La pluie fine",
        "Un nuage bas",
        "La lumière du soir",
        "Le brouillard",
        "Un merle",
        "La rivière",
        "Le froid",
        "Une odeur de fumée",
        "Le silence",
    ];
    const VERBS: [&str; 8] = [
        "passait sur",
        "s'attardait sur",
        "glissait le long de",
        "recouvrait",
        "traversait",
        "effleurait",
        "s'installait sur",
        "quittait",
    ];
    const PLACES: [&str; 10] = [
        "les toits de la ville",
        "les champs de l'autre rive",
        "la route du moulin",
        "les jardins ouvriers",
        "le clocher",
        "les haies du chemin",
        "la place du marché",
        "les entrepôts",
        "le pont de pierre",
        "la colline",
    ];
    const ENDINGS: [&str; 8] = [
        "sans que personne y prête attention.",
        "comme chaque jour à la même heure.",
        "avant de disparaître vers l'ouest.",
        "dans un calme presque complet.",
        "pendant que les heures s'écoulaient.",
        "et rien d'autre ne bougeait.",
        "tandis qu'au loin un chien aboyait.",
        "jusqu'à ce que le jour baisse.",
    ];
    let mut state = chapter.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut pick = |count: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % count as u64) as usize
    };
    let mut filler = || {
        (0..5)
            .map(|_| {
                format!(
                    "{} {} {} {}",
                    SUBJECTS[pick(SUBJECTS.len())],
                    VERBS[pick(VERBS.len())],
                    PLACES[pick(PLACES.len())],
                    ENDINGS[pick(ENDINGS.len())]
                )
            })
            .collect::<Vec<_>>()
            .join(" ")
    };
    let paragraphs = text.trim_end().split("\n\n").collect::<Vec<_>>();
    let mut added = Vec::new();
    let mut size = text.len();
    while size < target {
        let paragraph = filler();
        size += paragraph.len() + 2;
        added.push(paragraph);
    }
    // The filler goes in blocks, like a passage of description, at a few
    // breaks between two narrative paragraphs, at least `SPACING` of the
    // chapter's own paragraphs apart, and at the end. It never splits an
    // exchange of dialogue, so a fact given a few lines after its question
    // stays a few lines after it.
    const SPACING: usize = 5;
    let narrative = |paragraph: &str| {
        let paragraph = paragraph.trim_start();
        !paragraph.starts_with(['#', '—', '«', '-'])
    };
    let mut breaks = Vec::new();
    let mut since = 0;
    for index in 1..paragraphs.len().saturating_sub(1) {
        since += 1;
        if since >= SPACING && narrative(paragraphs[index]) && narrative(paragraphs[index + 1]) {
            breaks.push(index);
            since = 0;
        }
    }
    breaks.push(paragraphs.len() - 1);
    let total = added.len();
    let mut added = added.into_iter();
    let mut lengthened = String::new();
    let mut block = 0;
    for (index, paragraph) in paragraphs.iter().enumerate() {
        lengthened.push_str(paragraph);
        lengthened.push_str("\n\n");
        if breaks.contains(&index) {
            block += 1;
            for paragraph in added
                .by_ref()
                .take(total * block / breaks.len() - total * (block - 1) / breaks.len())
            {
                lengthened.push_str(&paragraph);
                lengthened.push_str("\n\n");
            }
        }
    }
    lengthened.truncate(lengthened.trim_end().len());
    lengthened.push('\n');
    lengthened
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
enum Profile {
    /// Plume as it runs: its book tools, and the whole book in the
    /// request when it fits.
    Book,
    /// Plume's book tools alone, the book never supplied whole.
    Tools,
    /// A generic harness's file tools: list, grep and read by lines.
    Files,
    /// As `book`, with chapter summaries written first: the chapters left
    /// out of the request come as their summaries.
    Summaries,
}

impl Profile {
    fn tools(self) -> ToolProfile {
        match self {
            Self::Book | Self::Tools | Self::Summaries => ToolProfile::Book,
            Self::Files => ToolProfile::Files,
        }
    }
}

#[derive(Deserialize)]
struct Question {
    id: String,
    question: String,
    expect: Expect,
    /// The chapters that hold the answer: how well the chapters supplied
    /// whole were chosen is the share of these among them.
    #[serde(default)]
    chapters: Vec<u64>,
    /// The chapter the author has open; the first one without it.
    #[serde(default)]
    open: Option<Place>,
    /// Where the text gives the answer.
    #[serde(default)]
    passages: Vec<Passage>,
}

/// A chapter by its one-based place in its volume. A project with one book has volume 1.
#[derive(Clone, Copy, Deserialize)]
struct Place {
    volume: usize,
    chapter: usize,
}

#[derive(Deserialize)]
struct Passage {
    #[serde(flatten)]
    at: Place,
    /// Words of the chapter, exactly as written.
    quote: String,
}

/// A number the answer must give first, groups of words of which the
/// answer must contain at least one each, and phrases it must not contain;
/// case and accents are ignored. An answer that says it cannot answer is
/// wrong whatever else it contains.
#[derive(Deserialize)]
struct Expect {
    number: Option<u64>,
    #[serde(default)]
    all: Vec<Vec<String>>,
    #[serde(default)]
    none: Vec<String>,
    /// The book never gives the answer, so saying that it cannot be given is right.
    #[serde(default)]
    unsaid: bool,
}

/// Phrases of an answer that gives up.
const GIVING_UP: [&str; 5] = [
    "permettant de repondre",
    "impossible de repondre",
    "ne peux pas repondre",
    "ne peux donc pas",
    "ne repond donc pas",
];

impl Expect {
    fn met(&self, answer: &str) -> bool {
        let answer = fold(answer);
        let first = answer
            .split(|ch: char| !ch.is_ascii_digit())
            .find_map(|part| part.parse::<u64>().ok());
        self.number.is_none_or(|number| first == Some(number))
            && self
                .all
                .iter()
                .all(|group| group.iter().any(|word| answer.contains(&fold(word))))
            && !self
                .none
                .iter()
                .map(String::as_str)
                .chain(GIVING_UP.into_iter().filter(|_| !self.unsaid))
                .any(|phrase| answer.contains(&fold(phrase)))
    }
}

pub(crate) fn fold(text: &str) -> String {
    narrative_project::folded_words(text)
        .into_iter()
        .map(|word| word.key)
        .collect::<Vec<_>>()
        .join(" ")
}

/// One question asked with one profile.
#[derive(Serialize)]
struct Trial {
    profile: Profile,
    question: String,
    correct: bool,
    /// The answer, which concerns only the synthetic book.
    answer: Option<String>,
    error: Option<String>,
    seconds: f64,
    run: Option<RunReport>,
    /// The share of the answer's chapters supplied whole, for the profile
    /// that supplies the book.
    #[serde(skip_serializing_if = "Option::is_none")]
    coverage: Option<f64>,
    /// The share of the answer's chapters supplied whole or as their
    /// summary, for the profile that supplies summaries.
    #[serde(skip_serializing_if = "Option::is_none")]
    reach: Option<f64>,
    /// The share of the answer's passages whose chapter the model had whole or looked into.
    #[serde(skip_serializing_if = "Option::is_none")]
    found: Option<f64>,
    /// The share of those passages whose words a request carried, when the requests are kept: a
    /// search can look into a chapter without showing the sentence that answers.
    #[serde(skip_serializing_if = "Option::is_none")]
    shown: Option<f64>,
    /// The requests and raw replies of a trial that failed or answered
    /// wrong, kept so it can be read afterwards.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    exchanges: Vec<Exchange>,
}

/// Every text the requests carried, folded, with those inside tool results.
pub(crate) fn sent_texts(exchanges: &[Exchange]) -> Vec<String> {
    fn collect(value: &Value, texts: &mut Vec<String>) {
        match value {
            // A tool result is JSON inside a text.
            Value::String(text) => match serde_json::from_str::<Value>(text) {
                Ok(inner @ (Value::Object(_) | Value::Array(_))) => collect(&inner, texts),
                _ => texts.push(fold(text)),
            },
            Value::Array(items) => items.iter().for_each(|item| collect(item, texts)),
            Value::Object(object) => object.values().for_each(|item| collect(item, texts)),
            _ => {}
        }
    }
    let mut texts = Vec::new();
    for exchange in exchanges {
        collect(&exchange.request, &mut texts);
    }
    texts
}

/// Reads the endpoint's key from the environment variable the author names.
pub(crate) fn api_key(
    variable: Option<&str>,
) -> Result<Option<narrative_providers::ApiKey>, Box<dyn Error>> {
    let Some(name) = variable else {
        return Ok(None);
    };
    let key = std::env::var(name).map_err(|_| format!("{name} is not set"))?;
    Ok(Some(narrative_providers::ApiKey::new(&key)?))
}

pub(super) fn run(project: &Path, args: BenchArgs) -> Result<(), Box<dyn Error>> {
    crate::remote::runtime()?.block_on(bench(project, args))
}

/// Writes the synthetic book of the bundled questions.
fn write_book(scratch: &Path, root: &Path, length: Length) -> Result<(), Box<dyn Error>> {
    let project = Project::init(root, "fr-FR".parse()?, "***".into())?;
    for (index, (name, text)) in CHAPTERS.into_iter().enumerate() {
        let path = scratch.join(name);
        match length {
            Length::Short => fs::write(&path, text)?,
            Length::Long => fs::write(&path, lengthen(text, index as u64 + 1, LONG_CHAPTER_BYTES))?,
        }
        project.import(&path)?;
    }
    for (name, text) in ENTITIES {
        let path = scratch.join(name);
        fs::write(&path, text)?;
        let candidate = project.propose_entity(&path, None)?;
        project.approve_entity_candidate(candidate.id, &candidate.revision)?;
    }
    Ok(())
}

/// Copies a project that another program may have open. Its lock and links stay behind.
pub(crate) fn copy_project(from: &Path, to: &Path) -> Result<(), Box<dyn Error>> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let (kind, target) = (entry.file_type()?, to.join(entry.file_name()));
        if kind.is_dir() {
            copy_project(&entry.path(), &target)?;
        } else if kind.is_file() && entry.file_name() != "write.lock" {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

/// The chapters of each volume, in reading order.
fn volumes(editor: &Editor) -> Result<Vec<Vec<Uuid>>, Box<dyn Error>> {
    let workspace = editor.workspace()?;
    let chapters = |book: Option<Uuid>| {
        let chapters = workspace.chapters.iter();
        chapters
            .filter(|chapter| chapter.book == book)
            .map(|chapter| chapter.document_id)
            .collect()
    };
    Ok(if workspace.books.is_empty() {
        vec![chapters(None)]
    } else {
        let books = workspace.books.iter();
        books.map(|book| chapters(Some(book.id))).collect()
    })
}

impl Place {
    fn chapter(self, volumes: &[Vec<Uuid>]) -> Result<Uuid, String> {
        let chapters = self.volume.checked_sub(1).and_then(|at| volumes.get(at));
        let chapter = self.chapter.checked_sub(1);
        chapters
            .and_then(|chapters| chapters.get(chapter?))
            .copied()
            .ok_or_else(|| format!("volume {} has no chapter {}", self.volume, self.chapter))
    }
}

impl Question {
    /// The share of the passages whose chapter came whole with the request or was read by a
    /// lookup, given the chapters of the open volume.
    fn found(&self, run: &RunReport, research: &Value, volumes: &[Vec<Uuid>]) -> Option<f64> {
        let open = self.open.map_or(1, |open| open.volume);
        let was_read = |id: Uuid| {
            ["sources", "other_sources"].iter().any(|key| {
                let mut sources = research[key].as_array().into_iter().flatten();
                sources.any(|source| source["document_id"] == json!(id))
            })
        };
        let found = self.passages.iter().filter(|passage| {
            let at = passage.at;
            at.volume == open
                && (run.supplied.contains(&(at.chapter as u64))
                    || self.open.is_some_and(|open| open.chapter == at.chapter))
                || at.chapter(volumes).is_ok_and(was_read)
        });
        (!self.passages.is_empty()).then(|| found.count() as f64 / self.passages.len() as f64)
    }

    /// The share of the passages whose words a request carried.
    fn shown(&self, exchanges: &[Exchange]) -> Option<f64> {
        let texts = sent_texts(exchanges);
        let shown = self.passages.iter().filter(|passage| {
            let quote = fold(&passage.quote);
            texts.iter().any(|text| text.contains(&quote))
        });
        (!self.passages.is_empty() && !exchanges.is_empty())
            .then(|| shown.count() as f64 / self.passages.len() as f64)
    }

    /// Refuses a question about a chapter the book does not have, or a passage it does not say.
    fn check(&self, editor: &Editor, volumes: &[Vec<Uuid>]) -> Result<(), Box<dyn Error>> {
        if self.expect.number.is_none() && self.expect.all.is_empty() {
            return Err(format!("question {} expects no answer", self.id).into());
        }
        let wrong = |error: String| format!("question {}: {error}", self.id);
        if let Some(open) = self.open {
            open.chapter(volumes).map_err(wrong)?;
        }
        for passage in &self.passages {
            let chapter = editor.chapter(passage.at.chapter(volumes).map_err(wrong)?)?;
            if !chapter.text.contains(&passage.quote) {
                let (Place { volume, chapter }, quote) = (passage.at, &passage.quote);
                return Err(wrong(format!(
                    "chapter {chapter} of volume {volume} does not say “{quote}”"
                ))
                .into());
            }
        }
        Ok(())
    }
}

async fn bench(project: &Path, args: BenchArgs) -> Result<(), Box<dyn Error>> {
    let scratch = tempfile::tempdir()?;
    let root = scratch.path().join("book");
    let questions: Vec<Question> = match &args.questions {
        Some(file) => {
            copy_project(project, &root)?;
            let text = fs::read_to_string(file)?;
            serde_json::from_str(text.trim_start_matches('\u{feff}'))?
        }
        None => {
            write_book(scratch.path(), &root, args.book)?;
            serde_json::from_str(QUESTIONS)?
        }
    };
    let editor = Editor::open(&root)?;
    let volumes = volumes(&editor)?;
    for question in &questions {
        question.check(&editor, &volumes)?;
    }
    let first = Place {
        volume: 1,
        chapter: 1,
    };
    let mut recorder = None;
    let mut summarizer = PassageConnection::Simulation;
    let connection = match (&args.endpoint, &args.model, args.context_window) {
        (Some(endpoint), Some(model), Some(context_window)) => {
            let api_key = api_key(args.api_key_env.as_deref())?;
            // Requests pass through a relay that keeps each exchange.
            let relay = Recorder::start(endpoint)?;
            let origin = relay.origin.clone();
            recorder = Some(relay);
            summarizer = PassageConnection::Local(LocalPlan {
                endpoint: origin.clone(),
                model: args.summary_model.clone().unwrap_or_else(|| model.clone()),
                context_window,
                max_output_tokens: args.summary_max_output_tokens,
                effort: Some(args.summary_effort.clone()),
                api_key: api_key.clone(),
            });
            PassageConnection::Local(LocalPlan {
                endpoint: origin,
                model: model.clone(),
                context_window,
                max_output_tokens: args.max_output_tokens,
                effort: args.effort.clone(),
                api_key,
            })
        }
        _ => PassageConnection::Simulation,
    };
    if let Some(folder) = &args.record {
        fs::create_dir_all(folder)?;
    }
    // The summaries are written once, before any question, and measured
    // apart: they are what the `summaries` profile pays in advance.
    let mut preprocessing = None;
    if args.profiles.contains(&Profile::Summaries) {
        let started = Instant::now();
        let preview = editor.preview_chapter_summaries(&summarizer, None, None)?;
        let run = editor
            .run_chapter_summaries(&summarizer, None, None, preview.run_id, &preview.approval)
            .await?;
        let seconds = started.elapsed().as_secs_f64();
        if !args.json {
            eprintln!(
                "summaries: {} chapter(s), {} failed, in {seconds:.1} s, {} input and {} output tokens",
                run.chapters.len(),
                run.failed.len(),
                run.input_tokens,
                run.output_tokens
            );
        }
        preprocessing = Some(json!({"model": preview.model, "seconds": seconds, "run": run}));
    }
    let mut trials = Vec::new();
    for profile in &args.profiles {
        for question in questions
            .iter()
            .filter(|question| args.only.is_empty() || args.only.contains(&question.id))
        {
            let opened = editor.chapter(question.open.unwrap_or(first).chapter(&volumes)?)?;
            for pass in 1..=args.repeat.max(1) {
                let turn: EditorialTurn = serde_json::from_value(json!({
                    "kind": "ask", "binding": opened.binding, "scope": {"kind": "chapter"},
                    "question": question.question, "book": true, "research": true,
                    "tools": profile.tools(),
                    "tools_only": matches!(profile, Profile::Tools),
                    "without_summaries": !matches!(profile, Profile::Summaries),
                }))?;
                // A plan Plume refuses, such as a window too small to
                // consult the book, is a failed trial, not a failed bench.
                let plan = match editor.preview_editorial_review(&turn, &connection) {
                    Ok(plan) => serde_json::to_value(plan)?,
                    Err(error) => {
                        let trial = Trial {
                            profile: *profile,
                            question: question.id.clone(),
                            correct: false,
                            answer: None,
                            error: Some(format!("refused before sending: {error}")),
                            seconds: 0.0,
                            run: None,
                            coverage: None,
                            reach: None,
                            found: None,
                            shown: None,
                            exchanges: Vec::new(),
                        };
                        if !args.json {
                            eprintln!("{} {} refused", profile_name(trial.profile), trial.question);
                        }
                        trials.push(trial);
                        continue;
                    }
                };
                let run_id: Uuid = serde_json::from_value(plan["run_id"].clone())?;
                let started = Instant::now();
                let outcome = editor
                    .run_editorial_review(
                        &turn,
                        &connection,
                        run_id,
                        &serde_json::from_value(plan["approval"].clone())?,
                    )
                    .await;
                let seconds = started.elapsed().as_secs_f64();
                let exchanges = recorder.as_ref().map(Recorder::take).unwrap_or_default();
                let mut trial = Trial {
                    profile: *profile,
                    question: question.id.clone(),
                    correct: false,
                    answer: None,
                    error: None,
                    seconds,
                    run: None,
                    coverage: None,
                    reach: None,
                    found: None,
                    shown: question.shown(&exchanges),
                    exchanges,
                };
                match outcome {
                    Ok(value) => {
                        let answer = value["answer"].as_str().unwrap_or_default().to_owned();
                        trial.correct = question.expect.met(&answer);
                        trial.answer = Some(answer);
                        trial.run = read_execution(&value["execution"], "bench", 0);
                        let research = &value["execution"]["receipt"]["research"];
                        trial.found = trial
                            .run
                            .as_ref()
                            .and_then(|run| question.found(run, research, &volumes));
                    }
                    Err(error) => {
                        // A failed run keeps no receipt research, but each
                        // request left its usage receipt.
                        trial.error = Some(error.to_string());
                        trial.run = read_usage(&root.join(".narrative"), &run_id.to_string());
                    }
                }
                if matches!(profile, Profile::Book | Profile::Summaries)
                    && !question.chapters.is_empty()
                {
                    let share = |found: &dyn Fn(&RunReport, &u64) -> bool| {
                        let found = question
                            .chapters
                            .iter()
                            .filter(|chapter| {
                                trial.run.as_ref().is_some_and(|run| found(run, chapter))
                            })
                            .count();
                        found as f64 / question.chapters.len() as f64
                    };
                    trial.coverage = Some(share(&|run, chapter| run.supplied.contains(chapter)));
                    if *profile == Profile::Summaries {
                        trial.reach = Some(share(&|run, chapter| {
                            run.supplied.contains(chapter) || run.summarized.contains(chapter)
                        }));
                    }
                }
                if let Some(folder) = &args.record {
                    let name = format!(
                        "{}-{}-{pass}.json",
                        profile_name(trial.profile),
                        trial.question
                    );
                    fs::write(folder.join(name), serde_json::to_vec_pretty(&trial)?)?;
                }
                if trial.correct {
                    trial.exchanges.clear();
                }
                if !args.json {
                    eprintln!(
                        "{} {} {}",
                        profile_name(trial.profile),
                        trial.question,
                        if trial.error.is_some() {
                            "failed"
                        } else if trial.correct {
                            "correct"
                        } else {
                            "wrong"
                        }
                    );
                }
                trials.push(trial);
            }
        }
    }
    let summary = summarize(&trials);
    let questions = per_question(&trials);
    if args.json {
        return crate::print_json(&json!({
            "simulated": matches!(connection, PassageConnection::Simulation),
            "book": match args.book {
                _ if args.questions.is_some() => "project",
                Length::Short => "short",
                Length::Long => "long",
            },
            "summary": summary,
            "questions": questions,
            "trials": trials,
            "summaries": preprocessing,
        }));
    }
    if matches!(connection, PassageConnection::Simulation) {
        println!(
            "Offline simulation: the harness ran, but no model answered, so scores mean nothing.\n"
        );
    }
    print!("{}", render(&summary, &questions, &trials));
    Ok(())
}

fn profile_name(profile: Profile) -> &'static str {
    match profile {
        Profile::Book => "book",
        Profile::Tools => "tools",
        Profile::Files => "files",
        Profile::Summaries => "summaries",
    }
}

/// The median, least and greatest of some measures.
#[derive(Debug, Default, PartialEq, Serialize)]
struct Spread {
    median: f64,
    min: f64,
    max: f64,
}

impl Spread {
    fn of(mut values: Vec<f64>) -> Self {
        if values.is_empty() {
            return Self::default();
        }
        values.sort_by(f64::total_cmp);
        let middle = values.len() / 2;
        let median = if values.len().is_multiple_of(2) {
            (values[middle - 1] + values[middle]) / 2.0
        } else {
            values[middle]
        };
        Self {
            median,
            min: values[0],
            max: values[values.len() - 1],
        }
    }
}

/// One question with one profile across its passes.
#[derive(Debug, Serialize)]
struct QuestionSummary {
    profile: Profile,
    question: String,
    trials: u64,
    correct: u64,
    failed: u64,
    input_tokens: Spread,
    requests: Spread,
    seconds: Spread,
}

fn per_question(trials: &[Trial]) -> Vec<QuestionSummary> {
    let mut keys: Vec<(Profile, &str)> = Vec::new();
    for trial in trials {
        if !keys.contains(&(trial.profile, trial.question.as_str())) {
            keys.push((trial.profile, &trial.question));
        }
    }
    keys.into_iter()
        .map(|(profile, question)| {
            let group = trials
                .iter()
                .filter(|trial| trial.profile == profile && trial.question == question)
                .collect::<Vec<_>>();
            let measured = |value: fn(&RunReport) -> u64| {
                Spread::of(
                    group
                        .iter()
                        .filter_map(|trial| trial.run.as_ref())
                        .map(|run| value(run) as f64)
                        .collect(),
                )
            };
            QuestionSummary {
                profile,
                question: question.to_owned(),
                trials: group.len() as u64,
                correct: group.iter().filter(|trial| trial.correct).count() as u64,
                failed: group.iter().filter(|trial| trial.error.is_some()).count() as u64,
                input_tokens: measured(|run| run.input_tokens),
                requests: measured(|run| run.requests),
                seconds: Spread::of(group.iter().map(|trial| trial.seconds).collect()),
            }
        })
        .collect()
}

/// The totals of one profile across its trials.
#[derive(Debug, Default, Serialize)]
struct ProfileSummary {
    profile: Option<Profile>,
    trials: u64,
    correct: u64,
    failed: u64,
    requests: u64,
    calls: u64,
    /// Searches that found nothing.
    empty_calls: u64,
    tool_result_bytes: u64,
    /// Bytes of every request, measured even when a server reports no usage.
    input_bytes: u64,
    input_tokens: u64,
    cached_input_tokens: u64,
    /// Requests that say nothing of the cache, so that the count above is not all of it.
    cache_unknown_requests: u64,
    output_tokens: u64,
    seconds: f64,
    /// The mean share of the answers' chapters supplied whole.
    #[serde(skip_serializing_if = "Option::is_none")]
    coverage: Option<f64>,
    #[serde(skip)]
    covered: Vec<f64>,
    /// The mean share supplied whole or as their summary.
    #[serde(skip_serializing_if = "Option::is_none")]
    reach: Option<f64>,
    #[serde(skip)]
    reached: Vec<f64>,
    /// The mean share of the answers' passages the model had or looked into.
    #[serde(skip_serializing_if = "Option::is_none")]
    found: Option<f64>,
    #[serde(skip)]
    finds: Vec<f64>,
    /// The mean share of those passages whose words a request carried.
    #[serde(skip_serializing_if = "Option::is_none")]
    shown: Option<f64>,
    #[serde(skip)]
    shows: Vec<f64>,
}

fn summarize(trials: &[Trial]) -> Vec<ProfileSummary> {
    let mut summaries: Vec<ProfileSummary> = Vec::new();
    for trial in trials {
        let index = match summaries
            .iter()
            .position(|summary| summary.profile == Some(trial.profile))
        {
            Some(index) => index,
            None => {
                summaries.push(ProfileSummary {
                    profile: Some(trial.profile),
                    ..ProfileSummary::default()
                });
                summaries.len() - 1
            }
        };
        let summary = &mut summaries[index];
        summary.trials += 1;
        summary.correct += u64::from(trial.correct);
        summary.failed += u64::from(trial.error.is_some());
        summary.seconds += trial.seconds;
        if let Some(coverage) = trial.coverage {
            summary.covered.push(coverage);
            summary.coverage =
                Some(summary.covered.iter().sum::<f64>() / summary.covered.len() as f64);
        }
        if let Some(reach) = trial.reach {
            summary.reached.push(reach);
            summary.reach =
                Some(summary.reached.iter().sum::<f64>() / summary.reached.len() as f64);
        }
        if let Some(found) = trial.found {
            summary.finds.push(found);
            summary.found = Some(summary.finds.iter().sum::<f64>() / summary.finds.len() as f64);
        }
        if let Some(shown) = trial.shown {
            summary.shows.push(shown);
            summary.shown = Some(summary.shows.iter().sum::<f64>() / summary.shows.len() as f64);
        }
        if let Some(run) = &trial.run {
            summary.requests += run.requests;
            summary.input_bytes += run.input_bytes.values().sum::<u64>();
            summary.input_tokens += run.input_tokens;
            summary.cached_input_tokens += run.cached_input_tokens;
            summary.cache_unknown_requests += run.cache_unknown_requests;
            summary.output_tokens += run.output_tokens;
            for totals in run.tools.values() {
                summary.calls += totals.calls;
                summary.empty_calls += totals.empty;
                summary.tool_result_bytes += totals.result_bytes;
            }
        }
    }
    summaries
}

fn render(summaries: &[ProfileSummary], questions: &[QuestionSummary], trials: &[Trial]) -> String {
    use std::fmt::Write;
    let mut text = String::new();
    let _ = writeln!(
        text,
        "{:<8} {:>9} {:>7} {:>9} {:>6} {:>6} {:>10} {:>11} {:>11} {:>10} {:>9} {:>14}",
        "profile",
        "correct",
        "failed",
        "requests",
        "calls",
        "empty",
        "tool B",
        "input B",
        "input tok",
        "output tok",
        "seconds",
        "Σ median tok"
    );
    for summary in summaries {
        let Some(profile) = summary.profile else {
            continue;
        };
        let medians = questions
            .iter()
            .filter(|question| question.profile == profile)
            .map(|question| question.input_tokens.median)
            .sum::<f64>();
        let _ = writeln!(
            text,
            "{:<8} {:>5}/{:<3} {:>7} {:>9} {:>6} {:>6} {:>10} {:>11} {:>11} {:>10} {:>9.1} {:>14.0}",
            profile_name(profile),
            summary.correct,
            summary.trials,
            summary.failed,
            summary.requests,
            summary.calls,
            summary.empty_calls,
            summary.tool_result_bytes,
            summary.input_bytes,
            summary.input_tokens,
            summary.output_tokens,
            summary.seconds,
            medians
        );
    }
    for summary in summaries {
        if let (Some(profile), Some(coverage)) = (summary.profile, summary.coverage) {
            let _ = writeln!(
                text,
                "{}: {:.0} % of the answers' chapters supplied whole{}",
                profile_name(profile),
                coverage * 100.0,
                summary.reach.map_or(String::new(), |reach| format!(
                    ", {:.0} % whole or as their summary",
                    reach * 100.0
                ))
            );
        }
    }
    for summary in summaries {
        if let (Some(profile), Some(found)) = (summary.profile, summary.found) {
            let _ = writeln!(
                text,
                "{}: {:.0} % of the answers' passages in a chapter the model had or looked into{}",
                profile_name(profile),
                found * 100.0,
                summary.shown.map_or(String::new(), |shown| format!(
                    ", {:.0} % with their words shown to it",
                    shown * 100.0
                ))
            );
        }
    }
    let _ = writeln!(
        text,
        "\n{:<20} {:<6} {:>7} {:>24} {:>12} {:>10}",
        "question", "tools", "correct", "input tok median [min-max]", "requests", "seconds"
    );
    // Each question's profiles side by side, in the order they were asked.
    let mut rows = questions.iter().collect::<Vec<_>>();
    let first = |id: &str| {
        questions
            .iter()
            .position(|question| question.question == id)
    };
    rows.sort_by_key(|question| first(&question.question));
    for question in rows {
        let _ = writeln!(
            text,
            "{:<20} {:<6} {:>4}/{:<2} {:>9.0} [{:>6.0}-{:<6.0}] {:>12.1} {:>10.1}",
            question.question,
            profile_name(question.profile),
            question.correct,
            question.trials,
            question.input_tokens.median,
            question.input_tokens.min,
            question.input_tokens.max,
            question.requests.median,
            question.seconds.median
        );
    }
    let failures = trials
        .iter()
        .filter(|trial| !trial.correct)
        .collect::<Vec<_>>();
    if !failures.is_empty() {
        let _ = writeln!(text, "\nnot correct:");
    }
    for trial in failures {
        let run = trial.run.as_ref();
        let _ = writeln!(
            text,
            "  {:<6} {:<20} {} request(s){}",
            profile_name(trial.profile),
            trial.question,
            run.map_or(0, |run| run.requests),
            match (&trial.error, run.map(|run| run.stages.join(" → "))) {
                (Some(error), Some(stages)) if !stages.is_empty() =>
                    format!(" · {stages} · {error}"),
                (Some(error), _) => format!(" · {error}"),
                (None, _) => " · wrong answer".to_owned(),
            }
        );
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_are_scored_without_case_or_accents() {
        let expect = |value: Value| serde_json::from_value::<Expect>(value).unwrap();
        let count = expect(json!({"number": 16}));
        assert!(count.met("Il est désigné 16 fois."));
        assert!(!count.met("Il est désigné 15 fois, dans 6 chapitres."));
        let words = expect(json!({"all": [["billet"], ["deux", "2"]]}));
        assert!(words.met("Le BILLET bleu, sur le quai numéro 2."));
        assert!(!words.met("Son billet, sur le quai un."));
        assert!(
            expect(json!({"all": [["minuit vingt"]]})).met("Attendre le train de Minuit Vingt.")
        );
        // The number must come first: a count that ends on the right
        // number after a wrong one is wrong.
        assert!(!count.met("15 fois, ou 16 avec le surnom."));
        // Phrases of the question's own and of giving up make it wrong.
        let lost = expect(json!({"all": [["billet"]], "none": ["ne perd aucun"]}));
        assert!(!lost.met("Elle ne perd aucun objet, seulement un billet de train."));
        assert!(!count.met("16 ? Le texte ne contient aucun élément permettant de répondre."));
        // What the book never says is the exception: there, saying so is the answer.
        let said = expect(json!({"all": [["aucun"]]}));
        let unsaid = expect(json!({"all": [["aucun"]], "unsaid": true}));
        let answer = "Aucun chapitre ne le dit : impossible de répondre.";
        assert!(!said.met(answer) && unsaid.met(answer));
    }

    #[test]
    fn a_passage_is_shown_when_a_request_carries_its_words() {
        let passage = |quote: &str| json!({"volume": 1, "chapter": 1, "quote": quote});
        let question: Question = serde_json::from_value(json!({
            "id": "shoes", "question": "Où ?", "expect": {"all": [["quai"]]},
            "passages": [passage("Il rend « les souliers »."), passage("Il part à l'aube.")],
        }))
        .unwrap();
        let result = json!({"hits": [{"text": "Hier.\nIl rend « les souliers »."}]});
        let exchange = Exchange {
            status: Some(200),
            request: json!({"messages": [{"role": "tool", "content": result.to_string()}]}),
            response: "Il part à l'aube.".into(),
        };
        // The words of the model's own reply were not shown to it.
        assert_eq!(question.shown(&[exchange]), Some(0.5));
        assert_eq!(question.shown(&[]), None);
    }

    #[test]
    fn a_spread_gives_the_median_and_the_extremes() {
        assert_eq!(
            Spread::of(vec![3.0, 1.0, 2.0]),
            Spread {
                median: 2.0,
                min: 1.0,
                max: 3.0
            }
        );
        assert_eq!(Spread::of(vec![4.0, 1.0]).median, 2.5);
        assert_eq!(Spread::of(Vec::new()), Spread::default());
    }

    #[test]
    fn a_long_book_keeps_every_fact_in_order_and_adds_none() {
        for (index, (_, text)) in CHAPTERS.into_iter().enumerate() {
            let long = lengthen(text, index as u64 + 1, LONG_CHAPTER_BYTES);
            assert!(long.len() >= LONG_CHAPTER_BYTES, "{} bytes", long.len());
            assert!(long.len() < LONG_CHAPTER_BYTES + 2_000);
            assert!(long.starts_with(text.lines().next().unwrap()));
            assert_eq!(long, lengthen(text, index as u64 + 1, LONG_CHAPTER_BYTES));
            // The chapter's own paragraphs keep their order, and a line of
            // dialogue stays next to the paragraphs around it.
            let mut rest = long.as_str();
            let own = text.trim_end().split("\n\n").collect::<Vec<_>>();
            for (index, paragraph) in own.iter().enumerate() {
                let at = rest.find(paragraph).expect("paragraph kept");
                let dialogue = |p: &str| p.starts_with('—');
                if index > 0 && (dialogue(paragraph) || dialogue(own[index - 1])) {
                    assert_eq!(at, 0, "dialogue split before {paragraph:.40}");
                }
                rest = &rest[at + paragraph.len()..];
                rest = rest.strip_prefix("\n\n").unwrap_or(rest);
            }
            // The filler comes in a few blocks, not between every paragraph.
            let blocks = long.matches("\n\n").count() - own.len() + 1;
            assert!(blocks > own.len(), "{blocks} filler paragraphs");
            // The filler adds no word a question depends on.
            let (folded, own) = (fold(&long), fold(text));
            let added = folded
                .split(' ')
                .filter(|word| !own.split(' ').any(|known| known == *word))
                .collect::<Vec<_>>();
            for word in [
                "basile", "theodore", "theo", "vasse", "odile", "maelle", "billet", "lettre",
                "verriere", "horloge", "crue", "minuit", "liste", "gare", "quai", "train",
                "porteur",
            ] {
                assert!(!added.contains(&word), "{word}");
            }
            assert!(!fold(&long).contains("basile") || fold(text).contains("basile"));
        }
        // Chapters differ, so a search cannot match the filler of one to another.
        assert_ne!(
            lengthen(CHAPTERS[0].1, 1, LONG_CHAPTER_BYTES)
                .lines()
                .nth(4),
            lengthen(CHAPTERS[1].1, 2, LONG_CHAPTER_BYTES)
                .lines()
                .nth(4)
        );
    }

    #[test]
    fn every_question_is_answerable_from_the_bundled_book() {
        let questions: Vec<Question> = serde_json::from_str(QUESTIONS).unwrap();
        assert_eq!(questions.len(), 8);
        assert!(
            questions
                .iter()
                .all(|q| q.expect.number.is_some() || !q.expect.all.is_empty())
        );
    }
}
