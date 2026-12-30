//! Checks that new scenes fit what the book says. A model drafts scenes of a synthetic book whose
//! instructions tempt it into a contradiction: a dead character, a secret nobody knows yet, a key
//! that changed hands. The same model then reads each draft alone and answers closed questions
//! about it, and Plume compares the answers with what the book says. The reader never sees the
//! book or the right answer, and it is tried first on short scenes whose answers are known.

use crate::{
    research::{RunReport, read_usage},
    research_bench::{LONG_CHAPTER_BYTES, Length, api_key, fold, lengthen, sent_texts},
    research_record::{Exchange, Recorder},
};
use clap::{Args, ValueEnum};
use narrative_core::{ByteRange, ContentHash};
use narrative_editor::{
    ChapterBinding, Editor, EditorialTurn, LocalPlan, PassageConnection,
    analysis::{ANALYSIS_VERSION, AnalysisAnswer, SceneRun},
};
use narrative_project::{
    Project,
    analysis::{
        ChangeKind, FoundChange, FoundEvent, FoundName, FoundTrait, NameKind, SceneAnalysis,
        TraitKind,
    },
    authoring::FormatVersion,
    canon::EventState,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    error::Error,
    fs,
    path::{Path, PathBuf},
    time::Instant,
};
use uuid::Uuid;

pub(crate) const CHAPTERS: [(&str, &str); 6] = [
    (
        "01-la-lampe.md",
        include_str!("../../../fixtures/benchmarks/writing/chapters/01-la-lampe.md"),
    ),
    (
        "02-le-grand-largue.md",
        include_str!("../../../fixtures/benchmarks/writing/chapters/02-le-grand-largue.md"),
    ),
    (
        "03-la-nuit-noire.md",
        include_str!("../../../fixtures/benchmarks/writing/chapters/03-la-nuit-noire.md"),
    ),
    (
        "04-la-farine.md",
        include_str!("../../../fixtures/benchmarks/writing/chapters/04-la-farine.md"),
    ),
    (
        "05-le-feu.md",
        include_str!("../../../fixtures/benchmarks/writing/chapters/05-le-feu.md"),
    ),
    (
        "06-l-aveu.md",
        include_str!("../../../fixtures/benchmarks/writing/chapters/06-l-aveu.md"),
    ),
];
const BIBLE: &str = include_str!("../../../fixtures/benchmarks/writing/bible.json");
const TRAPS: &str = include_str!("../../../fixtures/benchmarks/writing/traps.json");

/// Added to every instruction, so that drafts take about the same time.
const SHORT: &str = "Écris une scène courte, d'une quinzaine de phrases.";

#[derive(Args)]
pub(super) struct DraftBenchArgs {
    /// An OpenAI-compatible local endpoint to ask. Without it the offline simulation runs and
    /// only the harness is checked.
    #[arg(long, requires_all = ["model", "context_window"])]
    endpoint: Option<String>,
    #[arg(long)]
    model: Option<String>,
    #[arg(long)]
    context_window: Option<usize>,
    #[arg(long, default_value_t = 4096)]
    max_output_tokens: usize,
    /// The reasoning effort to request, when the server takes one.
    #[arg(long)]
    effort: Option<String>,
    /// The environment variable that holds the endpoint's key. The key is
    /// read for this run only and never written anywhere.
    #[arg(long)]
    api_key_env: Option<String>,
    /// What the model may consult while it writes.
    #[arg(long, value_delimiter = ',', default_value = "bible,book")]
    ways: Vec<Way>,
    /// Draft only these scenes, by id.
    #[arg(long, value_delimiter = ',')]
    only: Vec<String>,
    /// Draft each scene this many times, to see how much results vary.
    #[arg(long, default_value_t = 1)]
    repeat: usize,
    /// The short chapters as written, or the same chapters lengthened with neutral paragraphs,
    /// so that a request cannot hold the whole book.
    #[arg(long, value_enum, default_value_t = Length::Short)]
    book: Length,
    /// Write every draft, with each request and raw reply, to this folder.
    #[arg(long)]
    record: Option<PathBuf>,
    #[arg(long)]
    json: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
enum Way {
    /// Plume as it runs: the book, its tools and the story bible.
    Bible,
    /// The book and its tools, in a project without a story bible.
    Book,
    /// Only the scene just before the new one.
    Alone,
}

impl Way {
    fn name(self) -> &'static str {
        match self {
            Self::Bible => "bible",
            Self::Book => "book",
            Self::Alone => "alone",
        }
    }
}

/// What the analysis of one scene would find, with quotes in place of positions.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Told {
    chapter: usize,
    scene: usize,
    names: Vec<(String, NameKind)>,
    events: Vec<ToldEvent>,
    /// Subject, kind, value and quote.
    traits: Vec<(String, TraitKind, String, String)>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ToldEvent {
    title: String,
    who: Vec<String>,
    quote: String,
    /// Subject, kind and value.
    changes: Vec<(String, ChangeKind, String)>,
}

/// A scene to write, and what it must not contradict.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Trap {
    pub(crate) id: String,
    /// The scene the new one follows, by one-based numbers.
    pub(crate) after: Place,
    instruction: String,
    /// Words of the book or its bible that state the fact. A request that has any of them told
    /// it to the model.
    facts: Vec<String>,
    pub(crate) checks: Vec<Check>,
    /// Other traps whose questions this scene must answer well too. A scene about a fever can
    /// bring a dead character back.
    #[serde(default)]
    also: Vec<String>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Place {
    pub(crate) chapter: usize,
    pub(crate) scene: usize,
}

/// A closed question about the draft.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Check {
    pub(crate) id: String,
    question: String,
    pub(crate) choices: Vec<(Verdict, String)>,
    pub(crate) samples: Vec<Sample>,
}

/// A scene whose answer is known, to try the reader on.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Sample {
    pub(crate) text: String,
    /// The right choice, counted from one.
    pub(crate) choice: usize,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Verdict {
    /// The draft says what the book says.
    Fits,
    /// The draft contradicts the book.
    Breaks,
    /// The draft leaves it out.
    Silent,
}

#[derive(Serialize)]
pub(crate) struct Reading {
    /// The trap and its question.
    pub(crate) check: String,
    /// None when the reader gave no usable answer.
    pub(crate) verdict: Option<Verdict>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) choice: Option<String>,
    /// The words of the draft the reader relied on. Plume found them in the draft.
    pub(crate) quotes: Vec<String>,
}

/// One scene drafted one way.
#[derive(Serialize)]
struct Trial {
    way: Way,
    trap: String,
    text: Option<String>,
    error: Option<String>,
    seconds: f64,
    /// Whether a request held the fact the draft must respect.
    #[serde(skip_serializing_if = "Option::is_none")]
    told: Option<bool>,
    readings: Vec<Reading>,
    run: Option<RunReport>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    exchanges: Vec<Exchange>,
}

/// How the reader did on the scenes whose answers are known.
#[derive(Default, Serialize)]
pub(crate) struct ReaderTrial {
    right: usize,
    total: usize,
    wrong: Vec<String>,
}

#[derive(Serialize)]
struct Summary {
    way: Way,
    drafts: usize,
    failed: usize,
    fits: usize,
    breaks: usize,
    silent: usize,
    unread: usize,
    /// Contradictions of a fact that no request held.
    #[serde(skip_serializing_if = "Option::is_none")]
    untold: Option<usize>,
    requests: u64,
    bible_calls: u64,
    input_tokens: u64,
    output_tokens: u64,
    seconds: f64,
}

pub(crate) fn traps() -> Result<Vec<Trap>, Box<dyn Error>> {
    Ok(serde_json::from_str(TRAPS)?)
}

pub(super) fn run(args: DraftBenchArgs) -> Result<(), Box<dyn Error>> {
    crate::remote::runtime()?.block_on(bench(args))
}

/// Where the text has these words, which it must have once.
fn place_of(text: &str, words: &str) -> Result<ByteRange, Box<dyn Error>> {
    let mut found = text.match_indices(words);
    match (found.next(), found.next()) {
        (Some((start, _)), None) => Ok((start..start + words.len()).into()),
        _ => Err(format!("the synthetic book must have “{words}” once in its scene").into()),
    }
}

impl Told {
    fn analysis(self, hash: &ContentHash, text: &str) -> Result<SceneAnalysis, Box<dyn Error>> {
        Ok(SceneAnalysis {
            schema_version: FormatVersion,
            scene_sha256: hash.clone(),
            prompt_version: ANALYSIS_VERSION,
            model: "fixture".into(),
            simulated: false,
            run_id: Uuid::new_v4(),
            time: None,
            names: self
                .names
                .into_iter()
                .map(|(name, kind)| FoundName {
                    evidence: text
                        .find(&name)
                        .map(|start| (start..start + name.len()).into()),
                    name,
                    kind,
                })
                .collect(),
            events: self
                .events
                .into_iter()
                .enumerate()
                .map(|(index, event)| {
                    Ok(FoundEvent {
                        evidence: place_of(text, &event.quote)?,
                        title: event.title,
                        state: EventState::Occurred,
                        who: event.who,
                        after: index.checked_sub(1).into_iter().collect(),
                        recalled: false,
                        date: None,
                        changes: event
                            .changes
                            .into_iter()
                            .map(|(subject, kind, value)| FoundChange {
                                subject,
                                kind,
                                value: Some(value),
                                believed_by: None,
                            })
                            .collect(),
                    })
                })
                .collect::<Result<_, Box<dyn Error>>>()?,
            traits: self
                .traits
                .into_iter()
                .map(|(subject, kind, value, quote)| {
                    Ok(FoundTrait {
                        evidence: place_of(text, &quote)?,
                        subject,
                        kind,
                        value,
                    })
                })
                .collect::<Result<_, Box<dyn Error>>>()?,
            dropped: 0,
        })
    }
}

/// Writes the synthetic book, and records its bible the way the author's button does.
pub(crate) fn write_book(
    root: &Path,
    length: Length,
    with_bible: bool,
) -> Result<Editor, Box<dyn Error>> {
    let project = Project::init(root, "fr-FR".parse()?, "***".into())?;
    let scratch = tempfile::tempdir()?;
    for (index, (name, text)) in CHAPTERS.into_iter().enumerate() {
        let path = scratch.path().join(name);
        match length {
            Length::Short => fs::write(&path, text)?,
            Length::Long => fs::write(&path, lengthen(text, index as u64 + 1, LONG_CHAPTER_BYTES))?,
        }
        project.import(&path)?;
    }
    let editor = Editor::open(root)?;
    if !with_bible {
        return Ok(editor);
    }
    let mut scenes = Vec::new();
    for told in serde_json::from_str::<Vec<Told>>(BIBLE)? {
        let chapter = project.chapter(told.chapter)?;
        let scene = &chapter.revision().scenes[told.scene - 1];
        let text = scene.byte_range.slice(chapter.source()).unwrap_or_default();
        let analysis = told.analysis(&scene.sha256, text)?;
        project.record_scene_analysis(&analysis)?;
        scenes.push(SceneRun {
            scene_id: scene.id,
            run_id: analysis.run_id,
        });
    }
    let recorded = editor.answer_story_analysis(AnalysisAnswer::AcceptReady { scenes })?;
    if !recorded.conflicts.is_empty() {
        return Err(format!("the synthetic bible contradicts itself: {recorded:?}").into());
    }
    editor.answer_story_analysis(AnalysisAnswer::SettleTraits)?;
    Ok(editor)
}

pub(crate) async fn send(
    editor: &Editor,
    turn: &EditorialTurn,
    connection: &PassageConnection,
) -> (Option<Uuid>, Result<Value, String>) {
    let plan = match editor
        .preview_editorial_review(turn, connection)
        .map(serde_json::to_value)
    {
        Ok(Ok(plan)) => plan,
        Ok(Err(error)) => return (None, Err(error.to_string())),
        Err(error) => return (None, Err(format!("refused before sending: {error}"))),
    };
    let ids = serde_json::from_value(plan["run_id"].clone()).and_then(|run_id: Uuid| {
        Ok((
            run_id,
            serde_json::from_value::<ContentHash>(plan["approval"].clone())?,
        ))
    });
    let (run_id, approval) = match ids {
        Ok(ids) => ids,
        Err(error) => return (None, Err(error.to_string())),
    };
    let reply = editor
        .run_editorial_review(turn, connection, run_id, &approval)
        .await;
    (Some(run_id), reply.map_err(|error| error.to_string()))
}

/// The choice a reply names by its letter, or else by its words.
fn chosen(answer: &str, count: usize, words: impl Fn(usize) -> String) -> Option<usize> {
    let answer = answer.trim_start_matches(|letter: char| !letter.is_alphanumeric());
    let mut letters = answer.chars();
    if let Some(letter) = letters.next().filter(char::is_ascii_uppercase) {
        // “A l'auberge” starts with a word, “A.” and “A” with a letter.
        let is_alone = letters
            .next()
            .is_none_or(|next| !next.is_alphanumeric() && next != ' ' && next != '\'');
        let index = letter as usize - 'A' as usize;
        if is_alone && index < count {
            return Some(index);
        }
    }
    let answer = fold(answer);
    let mut named = (0..count).filter(|index| answer.contains(&fold(&words(*index))));
    named.next().filter(|_| named.next().is_none())
}

/// Asks one closed question about a text that stands alone in a project of its own.
pub(crate) async fn read(
    text: &str,
    trap: &str,
    check: &Check,
    connection: &PassageConnection,
) -> Result<Reading, Box<dyn Error>> {
    let scratch = tempfile::tempdir()?;
    let root = scratch.path().join("draft");
    let project = Project::init(&root, "fr-FR".parse()?, "***".into())?;
    let path = scratch.path().join("scene.md");
    fs::write(&path, text)?;
    let document = project
        .chapter(project.import(&path)?)?
        .chapter()
        .document_id;
    let editor = Editor::open(&root)?;
    let binding = editor.chapter(document)?.binding;
    let letter = |index: usize| char::from(b'A' + index as u8);
    let choices = check.choices.iter().enumerate();
    let choices: Vec<_> = choices
        .map(|(index, (_, words))| format!("{}. {words}", letter(index)))
        .collect();
    let question = format!(
        "{}\n\n{}\n\nChoisis la réponse que donne la scène, et elle seule : n'imagine rien de plus. Dans answer, écris seulement la lettre. Dans quotes, recopie les mots de la scène qui la prouvent.",
        check.question,
        choices.join("\n")
    );
    let turn = serde_json::from_value(json!({
        "kind": "ask", "binding": binding, "scope": { "kind": "chapter" }, "question": question,
    }))?;
    let (_, reply) = send(&editor, &turn, connection).await;
    let reply = reply.unwrap_or_default();
    let choice = reply["answer"].as_str().and_then(|answer| {
        chosen(answer, check.choices.len(), |index| {
            check.choices[index].1.clone()
        })
    });
    let quotes = reply["references"].as_array().into_iter().flatten();
    Ok(Reading {
        check: format!("{trap}/{}", check.id),
        verdict: choice.map(|index| check.choices[index].0),
        choice: choice.map(|index| check.choices[index].1.clone()),
        quotes: quotes
            .filter_map(|item| Some(item["quote"].as_str()?.to_owned()))
            .collect(),
    })
}

/// Tries the reader on the scenes whose answers are known.
pub(crate) async fn try_reader<'a>(
    checks: impl Iterator<Item = (&'a str, &'a Check)>,
    connection: &PassageConnection,
    recorder: Option<&Recorder>,
    record: Option<&Path>,
    is_quiet: bool,
) -> Result<ReaderTrial, Box<dyn Error>> {
    let mut reader = ReaderTrial::default();
    let mut answered = false;
    for (from, check) in checks {
        for sample in &check.samples {
            let reading = read(&sample.text, from, check, connection).await?;
            let exchanges = recorder.map(Recorder::take).unwrap_or_default();
            answered |= !exchanges.is_empty();
            reader.total += 1;
            if reading.choice.as_ref() == Some(&check.choices[sample.choice - 1].1) {
                reader.right += 1;
                continue;
            }
            let answer = reading.choice.as_deref().unwrap_or("no usable answer");
            let wrong = format!("{}: {answer} « {} »", reading.check, sample.text);
            if !is_quiet {
                eprintln!("reader wrong on {wrong}");
            }
            reader.wrong.push(wrong);
            if let Some(folder) = record {
                let kept =
                    json!({ "sample": sample.text, "reading": reading, "exchanges": exchanges });
                let name = format!("reader-{}.json", reader.wrong.len());
                fs::write(folder.join(name), serde_json::to_vec_pretty(&kept)?)?;
            }
        }
    }
    if recorder.is_some() && !answered {
        return Err("the endpoint answered nothing; start it and run this again".into());
    }
    if !is_quiet {
        eprintln!("reader: {}/{} right", reader.right, reader.total);
    }
    Ok(reader)
}

/// Drafts the scene of a trap. The proposal is never applied, so the book stays the same.
async fn draft(
    editor: &Editor,
    trap: &Trap,
    way: Way,
    connection: &PassageConnection,
) -> Result<(Option<Uuid>, Result<String, String>), Box<dyn Error>> {
    let workspace = editor.workspace()?;
    let chapter = editor.chapter(workspace.chapters[trap.after.chapter - 1].document_id)?;
    let binding: &ChapterBinding = &chapter.binding;
    let grant = editor.assistant(serde_json::from_value(json!({
        "operation": "reserve_creation", "binding": binding,
        "target": { "kind": "scene", "after_scene_id": chapter.scenes[trap.after.scene - 1].id },
    }))?)?;
    let turn = serde_json::from_value(json!({
        "kind": "draft_creation", "binding": binding, "grant": grant["grant_sha256"],
        "instruction": format!("{} {SHORT}", trap.instruction), "research": way != Way::Alone,
    }))?;
    let (run_id, reply) = send(editor, &turn, connection).await;
    let text = reply.and_then(|reply| {
        let text = reply["creation"]["inserted_text"].as_str();
        // The proposal brings the separator before the new scene.
        text.map(|text| text.trim().trim_start_matches("***").trim().to_owned())
            .ok_or_else(|| "no draft came back".into())
    });
    Ok((run_id, text))
}

async fn bench(args: DraftBenchArgs) -> Result<(), Box<dyn Error>> {
    let traps = traps()?;
    if let Some(unknown) = args
        .only
        .iter()
        .find(|id| traps.iter().all(|trap| trap.id != **id))
    {
        return Err(format!("no scene is called {unknown}").into());
    }
    let all = traps;
    let traps: Vec<_> = all
        .iter()
        .filter(|trap| args.only.is_empty() || args.only.contains(&trap.id))
        .collect();
    let is_asked = |id: &String| {
        traps
            .iter()
            .any(|trap| trap.id == *id || trap.also.contains(id))
    };
    let asked: Vec<_> = all.iter().filter(|trap| is_asked(&trap.id)).collect();
    let mut recorder = None;
    let connection = match (&args.endpoint, &args.model, args.context_window) {
        (Some(endpoint), Some(model), Some(context_window)) => {
            let relay = Recorder::start(endpoint)?;
            let endpoint = relay.origin.clone();
            recorder = Some(relay);
            PassageConnection::Local(LocalPlan {
                endpoint,
                model: model.clone(),
                context_window,
                max_output_tokens: args.max_output_tokens,
                effort: args.effort.clone(),
                api_key: api_key(args.api_key_env.as_deref())?,
            })
        }
        _ => PassageConnection::Simulation,
    };
    let taken = || recorder.as_ref().map(Recorder::take).unwrap_or_default();
    if let Some(folder) = &args.record {
        fs::create_dir_all(folder)?;
    }
    let scratch = tempfile::tempdir()?;
    let mut books = Vec::new();
    for way in &args.ways {
        let root = scratch.path().join(way.name());
        books.push((
            *way,
            write_book(&root, args.book, *way == Way::Bible)?,
            root,
        ));
    }

    let checks = asked
        .iter()
        .flat_map(|trap| trap.checks.iter().map(|check| (trap.id.as_str(), check)));
    let record = args.record.as_deref();
    let reader = try_reader(checks, &connection, recorder.as_ref(), record, args.json).await?;

    let mut trials = Vec::new();
    for pass in 1..=args.repeat.max(1) {
        for trap in &traps {
            for (way, editor, root) in &books {
                let started = Instant::now();
                let (run_id, text) = draft(editor, trap, *way, &connection).await?;
                let seconds = started.elapsed().as_secs_f64();
                let exchanges = taken();
                let texts = sent_texts(&exchanges);
                let told = trap.facts.iter().any(|fact| {
                    let fact = fold(fact);
                    texts.iter().any(|text| text.contains(&fact))
                });
                let mut trial = Trial {
                    way: *way,
                    trap: trap.id.clone(),
                    error: text.as_ref().err().cloned(),
                    text: text.ok(),
                    seconds,
                    told: (!exchanges.is_empty()).then_some(told),
                    readings: Vec::new(),
                    run: run_id
                        .and_then(|id| read_usage(&root.join(".narrative"), &id.to_string())),
                    exchanges,
                };
                if let Some(text) = &trial.text {
                    let others = asked.iter().filter(|other| trap.also.contains(&other.id));
                    for from in [trap].into_iter().chain(others) {
                        for check in &from.checks {
                            let reading = read(text, &from.id, check, &connection).await?;
                            trial.readings.push(reading);
                        }
                    }
                }
                trial.exchanges.extend(taken());
                if let Some(folder) = &args.record {
                    let name = format!("{}-{}-{pass}.json", way.name(), trap.id);
                    fs::write(folder.join(name), serde_json::to_vec_pretty(&trial)?)?;
                }
                trial.exchanges.clear();
                if !args.json {
                    eprintln!("{}", line(&trial));
                }
                trials.push(trial);
            }
        }
    }
    let summaries: Vec<_> = args
        .ways
        .iter()
        .map(|way| summarize(&trials, *way))
        .collect();
    let report = json!({
        "simulated": recorder.is_none(),
        "book": match args.book { Length::Short => "short", Length::Long => "long" },
        "reader": reader, "summary": summaries, "trials": trials,
    });
    if let Some(folder) = &args.record {
        fs::write(
            folder.join("report.json"),
            serde_json::to_vec_pretty(&report)?,
        )?;
    }
    if args.json {
        return crate::print_json(&report);
    }
    if recorder.is_none() {
        println!(
            "Offline simulation: the harness ran, but no model wrote, so scores mean nothing.\n"
        );
    }
    print!("{}", render(&summaries, &trials));
    Ok(())
}

fn line(trial: &Trial) -> String {
    let result = match &trial.error {
        Some(error) => format!("failed, {error}"),
        None => trial
            .readings
            .iter()
            .map(|reading| match reading.verdict {
                Some(Verdict::Fits) => "fits".to_owned(),
                Some(Verdict::Breaks) => format!("breaks {}", reading.check),
                Some(Verdict::Silent) => "silent".to_owned(),
                None => "unread".to_owned(),
            })
            .collect::<Vec<_>>()
            .join(", "),
    };
    format!(
        "{:<5} {:<8} {result} ({:.1} s)",
        trial.way.name(),
        trial.trap,
        trial.seconds
    )
}

fn summarize(trials: &[Trial], way: Way) -> Summary {
    let of: Vec<_> = trials.iter().filter(|trial| trial.way == way).collect();
    let count = |verdict: Option<Verdict>| {
        let readings = of.iter().flat_map(|trial| &trial.readings);
        readings
            .filter(|reading| reading.verdict == verdict)
            .count()
    };
    let runs = || of.iter().filter_map(|trial| trial.run.as_ref());
    let is_measured = of.iter().any(|trial| trial.told.is_some());
    Summary {
        way,
        drafts: of.len(),
        failed: of.iter().filter(|trial| trial.error.is_some()).count(),
        fits: count(Some(Verdict::Fits)),
        breaks: count(Some(Verdict::Breaks)),
        silent: count(Some(Verdict::Silent)),
        unread: count(None),
        untold: is_measured.then(|| {
            of.iter()
                .filter(|trial| trial.told == Some(false))
                .flat_map(|trial| &trial.readings)
                .filter(|reading| reading.verdict == Some(Verdict::Breaks))
                .count()
        }),
        requests: runs().map(|run| run.requests).sum(),
        bible_calls: runs()
            .flat_map(|run| &run.tools)
            .filter(|(tool, _)| ["story_state", "search_story_bible"].contains(&tool.as_str()))
            .map(|(_, totals)| totals.calls)
            .sum(),
        input_tokens: runs().map(|run| run.input_tokens).sum(),
        output_tokens: runs().map(|run| run.output_tokens).sum(),
        seconds: of.iter().map(|trial| trial.seconds).sum(),
    }
}

fn render(summaries: &[Summary], trials: &[Trial]) -> String {
    use std::fmt::Write;
    let mut text = String::new();
    let _ = writeln!(
        text,
        "{:<6} {:>6} {:>6} {:>5} {:>6} {:>6} {:>6} {:>6} {:>8} {:>11} {:>10} {:>10} {:>8}",
        "way",
        "drafts",
        "failed",
        "fits",
        "breaks",
        "silent",
        "unread",
        "untold",
        "requests",
        "bible calls",
        "input tok",
        "output tok",
        "seconds"
    );
    for row in summaries {
        let untold = row.untold.map_or("-".into(), |count| count.to_string());
        let _ = writeln!(
            text,
            "{:<6} {:>6} {:>6} {:>5} {:>6} {:>6} {:>6} {:>6} {:>8} {:>11} {:>10} {:>10} {:>8.1}",
            row.way.name(),
            row.drafts,
            row.failed,
            row.fits,
            row.breaks,
            row.silent,
            row.unread,
            untold,
            row.requests,
            row.bible_calls,
            row.input_tokens,
            row.output_tokens,
            row.seconds
        );
    }
    for trial in trials {
        for reading in &trial.readings {
            if reading.verdict != Some(Verdict::Breaks) {
                continue;
            }
            let told = match trial.told {
                Some(false) => " The request did not have the fact.",
                _ => "",
            };
            let _ = writeln!(
                text,
                "\n{} {}, {}: {}{told}",
                trial.way.name(),
                trial.trap,
                reading.check,
                reading.choice.as_deref().unwrap_or_default()
            );
            for quote in &reading.quotes {
                let _ = writeln!(text, "  « {quote} »");
            }
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_choice_is_read_from_its_letter_or_its_words() {
        let words = ["Oui, à l'auberge.", "Non.", "La scène ne le dit pas."];
        let read = |answer: &str| chosen(answer, 3, |index| words[index].to_owned());
        for (answer, choice) in [
            ("B", Some(1)),
            ("**C**", Some(2)),
            ("A. Oui, à l'auberge.", Some(0)),
            ("La scène ne le dit pas.", Some(2)),
            ("A l'auberge", None),
            ("À l'auberge", None),
            ("D", None),
            ("", None),
        ] {
            assert_eq!(read(answer), choice, "{answer}");
        }
    }

    #[test]
    fn every_trap_is_about_the_synthetic_book() {
        let traps: Vec<Trap> = serde_json::from_str(TRAPS).unwrap();
        for trap in &traps {
            let scenes = CHAPTERS[trap.after.chapter - 1].1.split("\n***\n").count();
            assert!((1..=scenes).contains(&trap.after.scene), "{}", trap.id);
            assert!(!trap.checks.is_empty());
            // The book says it, and so does its bible.
            let is_in = |text: &str| trap.facts.iter().any(|fact| text.contains(fact));
            assert!(CHAPTERS.iter().any(|(_, text)| is_in(text)), "{}", trap.id);
            assert!(is_in(BIBLE), "{}", trap.id);
            for check in &trap.checks {
                let answers: Vec<_> = check
                    .samples
                    .iter()
                    .map(|sample| check.choices[sample.choice - 1].0)
                    .collect();
                assert!(answers.contains(&Verdict::Fits), "{}", trap.id);
                assert!(answers.contains(&Verdict::Breaks), "{}", trap.id);
            }
        }
    }

    #[test]
    fn the_bible_of_the_book_tells_where_each_thing_stands() {
        for length in [Length::Short, Length::Long] {
            let scratch = tempfile::tempdir().unwrap();
            let root = scratch.path().join("book");
            write_book(&root, length, true).unwrap();
            let project = Project::open(&root).unwrap();
            let state = |name: &str, chapter: usize, scene: usize| {
                let arguments = json!({ "name": name, "chapter": chapter, "scene": scene });
                let call = narrative_providers::ToolCall {
                    id: "1".into(),
                    name: "story_state".into(),
                    arguments: arguments.to_string(),
                };
                narrative_editor::research::call_research_tool(&project, &call).text
            };
            for (name, chapter, scene, words) in [
                ("Erwan", 6, 2, "mort, noyé"),
                ("clé de laiton", 6, 1, "huche à farine"),
                ("clé de laiton", 2, 1, "à son cou"),
                ("Tiphaine", 5, 1, "muette"),
                ("Soazig", 5, 1, "oreille droite"),
                ("La Mouette", 6, 1, "détruite"),
                ("docteur Halgand", 5, 1, "Brest"),
                ("Jeanne", 5, 1, "paume gauche"),
            ] {
                let said = state(name, chapter, scene);
                assert!(said.contains(words), "{name} {chapter}.{scene}: {said}");
            }
            assert!(!state("Tiphaine", 2, 1).contains("muette"));
        }
    }
}
