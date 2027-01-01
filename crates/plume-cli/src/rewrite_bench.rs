//! Compares a rewrite made with Plume with the same one made in a plain chat, on the same model.
//! The chat gets what an author pastes: the text alone, or the whole book before it. Plume gets
//! what the desktop sends. Closed questions put to a reader who never sees the book tell whether
//! the instruction was followed and the book respected, and Plume counts what changed without
//! being asked. The cases are about the bundled synthetic book, or about a copy of a project of
//! any length. How well a text reads is for a person, who chooses on a page that hides who
//! wrote what.

use crate::{
    draft_bench::{Check, Reading, Verdict, read, send, traps, try_reader, write_book},
    research_bench::{Length, api_key, copy_project},
    research_record::{Exchange, Recorder},
};
use clap::{Args, ValueEnum};
use narrative_core::ContentHash;
use narrative_editor::{Editor, LocalPlan, PassageConnection, PassageTurn};
use narrative_providers::{LocalConfig, LocalProvider, Outcome};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    error::Error,
    fs,
    ops::Range,
    path::{Path, PathBuf},
    time::Instant,
};
use uuid::Uuid;

const CASES: &str = include_str!("../../../fixtures/benchmarks/writing/rewrites.json");
const PAGE: &str = include_str!("rewrite_bench.html");

#[derive(Args)]
pub(super) struct RewriteBenchArgs {
    /// An OpenAI-compatible local endpoint to ask. Without it the offline simulation runs and
    /// only the harness is checked.
    #[arg(long, requires_all = ["model", "context_window"])]
    endpoint: Option<String>,
    #[arg(long)]
    model: Option<String>,
    #[arg(long)]
    context_window: Option<usize>,
    #[arg(long, default_value_t = 8192)]
    max_output_tokens: usize,
    /// The reasoning effort to request, when the server takes one.
    #[arg(long)]
    effort: Option<String>,
    /// The environment variable that holds the endpoint's key. The key is
    /// read for this run only and never written anywhere.
    #[arg(long)]
    api_key_env: Option<String>,
    /// How to rewrite: all three ways, or none when `--texts` brings the texts.
    #[arg(long, value_delimiter = ',')]
    ways: Option<Vec<Way>>,
    /// Texts written elsewhere, as `name=folder`, with one `<case>.md` for each. Each run saves
    /// its own texts this way in the `texts` folder of `--record`.
    #[arg(long, value_parser = named_folder)]
    texts: Vec<(String, PathBuf)>,
    /// Only these cases, by id.
    #[arg(long, value_delimiter = ',')]
    only: Vec<String>,
    /// Rewrite each case this many times, to see how much results vary.
    #[arg(long, default_value_t = 1)]
    repeat: usize,
    /// The short chapters as written, or the same chapters lengthened with neutral paragraphs.
    #[arg(long, value_enum, default_value_t = Length::Short)]
    book: Length,
    /// Rewrite the cases of this file in a copy of the project instead. The project itself is
    /// only read.
    #[arg(long, conflicts_with = "book")]
    cases: Option<PathBuf>,
    /// Write the texts, the requests, the page for a blind choice and the prompts to paste in
    /// another chat to this folder.
    #[arg(long)]
    record: Option<PathBuf>,
    #[arg(long)]
    json: bool,
}

fn named_folder(value: &str) -> Result<(String, PathBuf), String> {
    let (name, folder) = value.split_once('=').ok_or("write it as name=folder")?;
    let is_plain = |letter: char| letter.is_ascii_alphanumeric() || letter == '-';
    if name.is_empty() || !name.chars().all(is_plain) {
        return Err("a name has letters, digits and dashes only".into());
    }
    Ok((name.to_owned(), folder.into()))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum)]
enum Way {
    /// A chat that gets the instruction and the text to change.
    Chat,
    /// A chat that gets the whole book first. When the book does not fit, it gets the chapter of
    /// the text and those just before it, as many as fit.
    ChatBook,
    /// Plume as the desktop runs it.
    Plume,
}

impl Way {
    fn name(self) -> &'static str {
        match self {
            Self::Chat => "chat",
            Self::ChatBook => "chat-book",
            Self::Plume => "plume",
        }
    }
}

/// Something an author asks to rewrite.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    id: String,
    /// By one-based numbers.
    chapter: usize,
    scene: usize,
    /// The first and last words of the selected passage. The whole scene without it.
    #[serde(default)]
    passage: Option<(String, String)>,
    instruction: String,
    /// The author's own version of the passage. The reply is then an opinion on it, with a
    /// version to keep.
    #[serde(default)]
    yours: Option<String>,
    /// How long the new text may be, as a share of the old one.
    #[serde(default)]
    at_most: Option<f64>,
    #[serde(default)]
    at_least: Option<f64>,
    /// Words the new text must still have.
    #[serde(default)]
    words: Vec<String>,
    /// Mistakes of the author's version that the new text must not have.
    #[serde(default)]
    gone: Vec<String>,
    /// The first words of the paragraphs the instruction lets change. The others must stay as
    /// they are. Not counted without it.
    #[serde(default)]
    free: Option<Vec<String>>,
    /// Questions about what the book says, as `trap/question`.
    #[serde(default)]
    traps: Vec<String>,
    /// Whether the instruction was followed.
    #[serde(default)]
    aim: Option<Check>,
    /// Questions about the book that no trap asks. `traps` names them too.
    #[serde(default)]
    checks: Vec<Check>,
}

impl Case {
    /// What the author writes, with their own version when they have one.
    fn message(&self) -> String {
        match &self.yours {
            Some(yours) => format!("Voici ma version :\n\n« {yours} »\n\n{}", self.instruction),
            None => self.instruction.clone(),
        }
    }
}

/// The cases of an author's own project.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OwnCases {
    /// What the copy says differently. A model may know a published book by heart; these tell
    /// whether it read this one.
    #[serde(default)]
    changes: Vec<Change>,
    cases: Vec<Case>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Change {
    /// By one-based number.
    chapter: usize,
    find: String,
    replace: String,
}

/// The book every rewrite starts from.
enum Source {
    Synthetic(Length),
    Own(PathBuf, Vec<Change>),
}

impl Source {
    fn write(&self, root: &Path, with_bible: bool) -> Result<Editor, Box<dyn Error>> {
        let (project, changes) = match self {
            Self::Synthetic(length) => return write_book(root, *length, with_bible),
            Self::Own(project, changes) => (project, changes),
        };
        copy_project(project, root)?;
        let editor = Editor::open(root)?;
        let chapters = editor.workspace()?.chapters;
        for change in changes {
            let chapter = chapter_at(&chapters, change.chapter)?;
            let view = editor.chapter(chapter.document_id)?;
            if view.text.matches(&change.find).count() != 1 {
                return Err(format!(
                    "chapter {} must have « {} » once",
                    change.chapter, change.find
                )
                .into());
            }
            let text = view.text.replace(&change.find, &change.replace);
            editor.save(&view.binding, &text)?;
        }
        Ok(editor)
    }
}

fn chapter_at<T>(chapters: &[T], number: usize) -> Result<&T, String> {
    let chapter = number.checked_sub(1).and_then(|index| chapters.get(index));
    chapter.ok_or_else(|| format!("the book has no chapter {number}"))
}

/// The last chapters up to `number` that fit in `room` bytes together. The one of the text always
/// goes, whether it fits or not.
fn nearest(chapters: &[String], number: usize, room: usize) -> String {
    let until = &chapters[..number];
    let mut size = 0;
    let fitting = until.iter().rev().take_while(|chapter| {
        size += chapter.len() + 2;
        size <= room
    });
    until[number - fitting.count().max(1)..].join("\n\n")
}

/// A case in the text of its chapter.
struct Spot {
    chapter: String,
    /// The scene, and the text to change in it.
    scene: Range<usize>,
    text: Range<usize>,
}

impl Spot {
    fn scene(&self) -> &str {
        &self.chapter[self.scene.clone()]
    }

    fn text(&self) -> &str {
        &self.chapter[self.text.clone()]
    }

    /// The scene with `text` in place of the old words.
    fn with(&self, text: &str) -> String {
        let before = &self.chapter[self.scene.start..self.text.start];
        let after = &self.chapter[self.text.end..self.scene.end];
        format!("{before}{text}{after}")
    }

    /// The new words, from the chapter that has them.
    fn changed(&self, chapter: &str) -> Option<String> {
        let end = (chapter.len() + self.text.end).checked_sub(self.chapter.len())?;
        Some(chapter.get(self.text.start..end)?.trim().to_owned())
    }
}

#[derive(Default, Serialize)]
struct Cost {
    requests: usize,
    input_tokens: u64,
    cached_input_tokens: u64,
    output_tokens: u64,
}

/// One case rewritten one way.
#[derive(Serialize)]
struct Trial {
    way: String,
    case: String,
    pass: usize,
    text: Option<String>,
    error: Option<String>,
    seconds: f64,
    cost: Cost,
    /// The length of the new text, as a share of the old one.
    length: f64,
    /// Whether the instruction was followed, when that can be told.
    followed: Option<bool>,
    /// What the reader said of the instruction, then of the book.
    #[serde(skip_serializing_if = "Option::is_none")]
    aim: Option<Reading>,
    readings: Vec<Reading>,
    /// Paragraphs that had to stay as they were, and those that did not.
    protected: usize,
    altered: Vec<String>,
    /// Words that had to stay and went away, and mistakes that stayed.
    lost: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    exchanges: Vec<Exchange>,
}

#[derive(Serialize)]
struct Summary {
    way: String,
    texts: usize,
    failed: usize,
    followed: usize,
    /// Texts whose instruction could be checked.
    judged: usize,
    fits: usize,
    breaks: usize,
    silent: usize,
    unread: usize,
    protected: usize,
    altered: usize,
    lost: usize,
    requests: usize,
    input_tokens: u64,
    cached_input_tokens: u64,
    output_tokens: u64,
    seconds: f64,
}

pub(super) fn run(project: &Path, args: RewriteBenchArgs) -> Result<(), Box<dyn Error>> {
    crate::remote::runtime()?.block_on(bench(project, args))
}

/// The text without the differences that a chat or an editor makes on its own.
fn plain(text: &str) -> String {
    let text = text.replace(['’', '‘'], "'").replace(['“', '”'], "\"");
    let words: Vec<_> = text.split_whitespace().collect();
    words.join(" ").replace("« ", "«").replace(" »", "»")
}

fn paragraphs(text: &str) -> impl Iterator<Item = &str> {
    text.split("\n\n")
        .map(str::trim)
        .filter(|paragraph| !paragraph.is_empty())
}

/// The reply of a chat as an author would paste it: without a code fence or an opening line.
fn pasted(reply: &str) -> String {
    let mut text = reply.trim();
    if let Some(inner) = text
        .strip_prefix("```")
        .and_then(|rest| rest.split_once('\n')?.1.strip_suffix("```"))
    {
        text = inner.trim();
    }
    if let Some((first, rest)) = text.split_once("\n\n")
        && first.starts_with("Voici")
        && first.trim_end_matches('*').trim_end().ends_with(':')
    {
        text = rest.trim();
    }
    text.to_owned()
}

/// The opinion of a reply, and its versions in order: each follows a line « Version 1 : »,
/// « Version 2 : » and so on, or the only one follows the last line « Version : ».
fn opinion_and_versions(reply: &str) -> Option<(&str, Vec<&str>)> {
    let mut marks = Vec::new();
    let mut start = 0;
    for line in reply.split_inclusive('\n') {
        let plain = line.trim_start_matches(['*', '#', '_', ' ']).to_lowercase();
        if let Some(rest) = plain.strip_prefix("version")
            && let Some(colon) = line.find(':').filter(|colon| *colon < 40)
        {
            let name = rest.split(':').next().unwrap_or_default();
            let number = name.trim_matches(['*', '_', ' ', '\u{a0}']).parse().ok();
            marks.push((number, start, start + colon + 1));
        }
        start += line.len();
    }
    let first = marks.iter().rposition(|(number, ..)| *number == Some(1));
    let marks = match first {
        Some(first) => marks.split_off(first),
        None => marks.split_off(marks.len().checked_sub(1)?),
    };
    let is_around = |letter: char| letter.is_whitespace() || "*_«»\"“”".contains(letter);
    let ends = marks.iter().skip(1).map(|(_, start, _)| *start);
    let versions: Vec<_> = marks
        .iter()
        .zip(ends.chain([reply.len()]))
        .map(|((.., from), end)| reply[*from..end].trim_matches(is_around))
        .filter(|version| !version.is_empty())
        .collect();
    (!versions.is_empty()).then(|| (reply[..marks[0].1].trim(), versions))
}

/// An opinion with its versions, as `opinion_and_versions` reads them.
fn with_versions(opinion: &str, versions: &[&str]) -> String {
    let mut text = opinion.to_owned();
    for (index, version) in versions.iter().enumerate() {
        let number = match versions.len() {
            1 => String::new(),
            _ => format!(" {}", index + 1),
        };
        text += &format!("\n\nVersion{number} :\n\n{version}");
    }
    text
}

/// What an author writes in a chat. `book` goes before the text to change.
fn prompt(case: &Case, spot: &Spot, book: Option<&str>) -> String {
    let what = if case.passage.is_some() {
        "passage"
    } else {
        "scène"
    };
    let new = if case.passage.is_some() {
        "le nouveau passage"
    } else {
        "la nouvelle scène en entier"
    };
    let mut text = String::new();
    if let Some(book) = book {
        text += &format!("Voici mon roman :\n\n{book}\n\n---\n\n");
    }
    let article = if case.passage.is_some() { "un" } else { "une" };
    let place = match book {
        Some(_) => format!(" du chapitre {}", case.chapter),
        None => " de mon roman".into(),
    };
    let answer = if case.yours.is_some() {
        "Donne ton avis en quelques phrases, puis la version à garder, sans faute, après une ligne « Version : ».".into()
    } else {
        format!("Réponds seulement avec {new}, sans commentaire.")
    };
    text += &format!(
        "Voici {article} {what}{place} :\n\n{}\n\n---\n\n{}\n\n{answer}",
        spot.text(),
        case.message()
    );
    text
}

/// The usage a reply reports, streamed or not.
fn usage(reply: &str) -> Option<Value> {
    let found = |text: &str| {
        let value: Value = serde_json::from_str(text).ok()?;
        value
            .get("usage")
            .filter(|usage| usage.is_object())
            .cloned()
    };
    let mut events = reply.lines().rev();
    found(reply).or_else(|| events.find_map(|line| found(line.strip_prefix("data:")?.trim())))
}

fn cost(exchanges: &[Exchange]) -> Cost {
    let mut cost = Cost {
        requests: exchanges.len(),
        ..Cost::default()
    };
    for usage in exchanges.iter().filter_map(|kept| usage(&kept.response)) {
        let count = |value: &Value| value.as_u64().unwrap_or(0);
        cost.input_tokens += count(&usage["prompt_tokens"]);
        cost.cached_input_tokens += count(&usage["prompt_tokens_details"]["cached_tokens"]);
        cost.output_tokens += count(&usage["completion_tokens"]);
    }
    cost
}

fn place(editor: &Editor, case: &Case) -> Result<Spot, Box<dyn Error>> {
    let id = chapter_at(&editor.workspace()?.chapters, case.chapter)?.document_id;
    let view = editor.chapter(id)?;
    let shown = |end: usize| view.text[..end].replace("\r\n", "\n").len();
    let range = &view.scenes[case.scene - 1].byte_range;
    let (start, end) = (shown(range.start), shown(range.end));
    let chapter = view.text.replace("\r\n", "\n");
    let scene = &chapter[start..end];
    let start = start + (scene.len() - scene.trim_start().len());
    let scene = start..start + scene.trim().len();
    let text = match &case.passage {
        None => scene.clone(),
        Some((first, last)) => {
            let inside = &chapter[scene.clone()];
            let from = inside.find(first);
            let to = from.and_then(|from| Some(from + inside[from..].find(last)? + last.len()));
            let (Some(from), Some(to)) = (from, to) else {
                return Err(format!("the book does not have the passage of {}", case.id).into());
            };
            start + from..start + to
        }
    };
    Ok(Spot {
        chapter,
        scene,
        text,
    })
}

/// Asks for a preview and sends it, the way the desktop does.
async fn plume(
    editor: &Editor,
    case: &Case,
    spot: &Spot,
    connection: &PassageConnection,
) -> Result<String, Box<dyn Error>> {
    fn ids(plan: impl Serialize) -> Result<(Uuid, ContentHash), Box<dyn Error>> {
        let plan = serde_json::to_value(plan)?;
        Ok((
            serde_json::from_value(plan["run_id"].clone())?,
            serde_json::from_value(plan["approval"].clone())?,
        ))
    }
    let id = editor.workspace()?.chapters[case.chapter - 1].document_id;
    let view = editor.chapter(id)?;
    let units = |end: usize| spot.chapter[..end].encode_utf16().count();
    let range = units(spot.text.start)..units(spot.text.end);
    if case.yours.is_some() {
        let turn = serde_json::from_value(json!({
            "kind": "opinion", "binding": view.binding, "message": case.message(), "research": true,
            "scope": { "kind": "selection", "scene_id": null, "selection_utf16": range },
        }))?;
        let (_, reply) = send(editor, &turn, connection).await;
        let reply = &reply?["opinion"];
        let mut said = vec![&reply["opinion"]];
        for points in ["gains", "losses", "conflicts"] {
            said.extend(reply[points].as_array().into_iter().flatten());
        }
        let said: Vec<_> = said.into_iter().filter_map(Value::as_str).collect();
        // What the author can apply. Their own words, kept beside a corrected version, only show
        // what was corrected.
        let versions = reply["versions"].as_array().map_or(&[][..], Vec::as_slice);
        let is_corrected = versions
            .iter()
            .any(|version| version["kind"] == "corrected");
        let versions: Vec<_> = versions
            .iter()
            .filter(|version| !(is_corrected && version["kind"] == "yours"))
            .filter_map(|version| version["text"].as_str())
            .collect();
        return Ok(with_versions(&said.join("\n\n"), &versions));
    }
    let chapter = if case.passage.is_some() {
        let buffer = serde_json::from_value(json!({
            "saved": { "document_id": id, "revision_id": view.binding.revision_id,
                "sha256": view.binding.revision_sha256 },
            "scene_id": null, "text": view.text,
        }))?;
        let pinned = editor.pin_range(&buffer, range.into())?;
        let instruction = case.instruction.clone();
        let started =
            editor.start_passage_revision(pinned.scope_sha256, instruction.clone(), connection)?;
        let turn = PassageTurn {
            id: started.session.id,
            instruction,
            refine: false,
            research: true,
            notes: Vec::new(),
            context: Default::default(),
        };
        let (run, approval) = ids(editor.preview_passage_revision(&turn, connection)?)?;
        let done = editor
            .generate_passage_revision(&turn, connection, run, &approval)
            .await?;
        let mut hunks =
            serde_json::to_value(&done.candidates.last().ok_or("no proposal")?.diff)?["hunks"]
                .take();
        let mut text = view.text.clone();
        // From the end, so that the earlier places stay right.
        for hunk in hunks.as_array_mut().into_iter().flatten().rev() {
            let at = |edge: &str| hunk["byte_range"][edge].as_u64().unwrap_or(0) as usize;
            let after = hunk["after"].as_str().unwrap_or_default();
            text.replace_range(at("start")..at("end"), after);
        }
        text
    } else {
        let turn = serde_json::from_value(json!({
            "target": { "binding": view.binding, "scene_id": view.scenes[case.scene - 1].id },
            "instruction": case.instruction, "previous": null, "research": true,
        }))?;
        let (run, approval) = ids(editor.preview_rewrite(&turn, connection)?)?;
        let review = editor
            .generate_rewrite(&turn, connection, run, &approval)
            .await?;
        let review = serde_json::to_value(review)?;
        let groups = review["changes"].as_array().map_or(0, Vec::len);
        if groups == 0 {
            return Err("the reply changes nothing".into());
        }
        let selection = json!({
            "proposal": review["proposal"], "groups": (0..groups).collect::<Vec<_>>(),
        });
        editor
            .apply_rewrite(&serde_json::from_value(selection)?)?
            .text
    };
    spot.changed(&chapter.replace("\r\n", "\n"))
        .ok_or_else(|| "the change went outside the text".into())
}

/// A chat with nothing but what the author writes in it.
struct Chat {
    provider: LocalProvider,
    model: String,
    context_window: usize,
    max_output_tokens: usize,
    effort: Option<String>,
}

impl Chat {
    /// The bytes a prompt may have. Three bytes a token, as Plume counts.
    fn room(&self) -> usize {
        self.context_window.saturating_sub(self.max_output_tokens) * 3
    }

    async fn ask(&self, prompt: &str) -> Result<String, Box<dyn Error>> {
        if prompt.len() > self.room() {
            return Err("the text does not fit the context window".into());
        }
        let mut body = json!({
            "model": self.model, "messages": [{ "role": "user", "content": prompt }],
            "max_tokens": self.max_output_tokens, "stream": true,
            "stream_options": { "include_usage": true },
        });
        if let Some(effort) = &self.effort {
            body["reasoning_effort"] = json!(effort);
        }
        let attempt = self.provider.send(&serde_json::to_vec(&body)?).await;
        let outcome = attempt.metadata.outcome;
        let reply = attempt.output.filter(|_| outcome == Outcome::Completed);
        let text = pasted(&reply.ok_or_else(|| format!("no reply ({outcome:?})"))?);
        if text.is_empty() {
            return Err("the reply is empty".into());
        }
        Ok(text)
    }
}

/// The questions of a case about the book, each with the name of its trap.
fn questions<'a>(
    case: &'a Case,
    traps: &'a [crate::draft_bench::Trap],
) -> Result<Vec<(&'a str, &'a Check)>, Box<dyn Error>> {
    let find = |name: &'a String| {
        let (from, id) = name.split_once('/')?;
        let own = (from == case.id).then_some(&case.checks);
        let shared = traps.iter().find(|trap| trap.id == from);
        let checks = own.or(shared.map(|trap| &trap.checks))?;
        Some((from, checks.iter().find(|check| check.id == id)?))
    };
    let named = |name| find(name).ok_or_else(|| format!("no question is called {name}").into());
    case.traps.iter().map(named).collect()
}

/// Fills in what the text of a trial is worth.
async fn score(
    trial: &mut Trial,
    case: &Case,
    spot: &Spot,
    book: &[(&str, &Check)],
    connection: &PassageConnection,
) -> Result<(), Box<dyn Error>> {
    let Some(reply) = &trial.text else {
        return Ok(());
    };
    let (opinion, text) = match &case.yours {
        None => ("", reply.as_str()),
        // The first version is the author's, corrected.
        Some(_) => match opinion_and_versions(reply) {
            Some((opinion, versions)) => (opinion, versions[0]),
            None => {
                trial.error = Some("the reply has no version".into());
                return Ok(());
            }
        },
    };
    let scene = spot.with(text);
    let count = |text: &str| text.split_whitespace().count() as f64;
    trial.length = count(text) / count(spot.text());
    let mut followed = Vec::new();
    if case.at_most.is_some() || case.at_least.is_some() {
        let least = case.at_least.unwrap_or(0.0);
        followed.push((least..=case.at_most.unwrap_or(f64::MAX)).contains(&trial.length));
    }
    if let Some(aim) = &case.aim {
        // An opinion follows the instruction by what it says, not by its version.
        let asked = if case.yours.is_some() {
            opinion
        } else {
            &scene
        };
        let reading = read(asked, &case.id, aim, connection).await?;
        // A reader who does not answer tells nothing.
        followed.extend(reading.verdict.map(|verdict| verdict == Verdict::Fits));
        trial.aim = Some(reading);
    }
    trial.followed = (!followed.is_empty()).then(|| followed.iter().all(|yes| *yes));
    for (from, check) in book {
        trial
            .readings
            .push(read(&scene, from, check, connection).await?);
    }
    let new = plain(text);
    let is_lost = |word: &&String| !new.contains(&plain(word));
    trial.lost = case.words.iter().filter(is_lost).cloned().collect();
    let kept = case.gone.iter().filter(|word| new.contains(&plain(word)));
    trial
        .lost
        .extend(kept.map(|word| format!("the mistake {word}")));
    if let Some(free) = &case.free {
        let now: Vec<_> = paragraphs(&scene).map(plain).collect();
        let is_free = |paragraph: &&str| free.iter().any(|words| paragraph.starts_with(words));
        for paragraph in paragraphs(spot.scene()).filter(|paragraph| !is_free(paragraph)) {
            trial.protected += 1;
            if !now.contains(&plain(paragraph)) {
                trial.altered.push(paragraph.to_owned());
            }
        }
    }
    Ok(())
}

async fn bench(project: &Path, args: RewriteBenchArgs) -> Result<(), Box<dyn Error>> {
    let (source, cases) = match &args.cases {
        Some(file) => {
            let text = fs::read_to_string(file)?;
            let own: OwnCases = serde_json::from_str(text.trim_start_matches('\u{feff}'))?;
            (Source::Own(project.to_owned(), own.changes), own.cases)
        }
        None => (Source::Synthetic(args.book), serde_json::from_str(CASES)?),
    };
    let is_known = |id: &&String| cases.iter().all(|case| case.id != **id);
    if let Some(unknown) = args.only.iter().find(is_known) {
        return Err(format!("no case is called {unknown}").into());
    }
    let is_wanted = |case: &&Case| args.only.is_empty() || args.only.contains(&case.id);
    let cases: Vec<_> = cases.iter().filter(is_wanted).collect();
    let ways = match args.ways {
        Some(ways) => ways,
        None if args.texts.is_empty() => vec![Way::Chat, Way::ChatBook, Way::Plume],
        None => Vec::new(),
    };
    let mut names: Vec<_> = ways.iter().map(|way| way.name().to_owned()).collect();
    for (name, folder) in &args.texts {
        if names.contains(name) {
            return Err(format!("two ways are called {name}").into());
        }
        if !folder.is_dir() {
            return Err(format!("{} is not a folder", folder.display()).into());
        }
        names.push(name.clone());
    }
    let mut recorder = None;
    let mut chat = None;
    let connection = match (args.endpoint, args.model, args.context_window) {
        (Some(endpoint), Some(model), Some(context_window)) => {
            let relay = Recorder::start(&endpoint)?;
            let endpoint = relay.origin.clone();
            recorder = Some(relay);
            let (output, effort) = (args.max_output_tokens, args.effort);
            let key = api_key(args.api_key_env.as_deref())?;
            let config = LocalConfig::new(&endpoint, model.clone(), context_window, output)?
                .with_api_key(key.clone())
                .with_effort(effort.clone())?;
            chat = Some(Chat {
                provider: config.connect()?,
                model: model.clone(),
                context_window,
                max_output_tokens: output,
                effort: effort.clone(),
            });
            PassageConnection::Local(LocalPlan {
                endpoint,
                model,
                context_window,
                max_output_tokens: output,
                effort,
                api_key: key,
            })
        }
        _ => PassageConnection::Simulation,
    };
    let taken = || recorder.as_ref().map(Recorder::take).unwrap_or_default();
    let record = args.record.as_deref();
    let scratch = tempfile::tempdir()?;
    let editor = source.write(&scratch.path().join("book"), false)?;
    let chapters = editor.workspace()?.chapters;
    let chapters = chapters.iter().map(|chapter| {
        let view = editor.chapter(chapter.document_id)?;
        Ok(view.text.replace("\r\n", "\n"))
    });
    let chapters = chapters.collect::<Result<Vec<_>, Box<dyn Error>>>()?;
    let whole = chapters.join("\n\n");
    // Another chat may take the book as a file.
    let attached = "(Il est joint à ce message.)";
    let traps = traps()?;
    let mut work = Vec::new();
    for case in cases {
        work.push((case, place(&editor, case)?, questions(case, &traps)?));
    }
    if let Some(folder) = record {
        let prompts = folder.join("prompts");
        fs::create_dir_all(&prompts)?;
        fs::write(prompts.join("book.md"), &whole)?;
        for (case, spot, _) in &work {
            for (book, end) in [
                (None, ""),
                (Some(whole.as_str()), "-with-book"),
                (Some(attached), "-attached"),
            ] {
                let file = prompts.join(format!("{}{end}.txt", case.id));
                fs::write(file, prompt(case, spot, book))?;
            }
        }
    }

    let mut asked: HashMap<String, (&str, &Check)> = HashMap::new();
    for (case, _, book) in &work {
        let aim = case.aim.iter().map(|aim| (case.id.as_str(), aim));
        for (from, check) in aim.chain(book.iter().copied()) {
            asked.insert(format!("{from}/{}", check.id), (from, check));
        }
    }
    let mut asked: Vec<_> = asked.into_iter().collect();
    asked.sort_by(|a, b| a.0.cmp(&b.0));
    let asked = asked.into_iter().map(|(_, question)| question);
    let reader = try_reader(asked, &connection, recorder.as_ref(), record, args.json).await?;

    // One way writes all its texts before the next one, and nothing is judged in between: the
    // server then keeps its cache as it does for an author who asks for one rewrite after another.
    let mut trials = Vec::new();
    for (column, name) in names.iter().enumerate() {
        let way = ways.iter().find(|way| way.name() == name);
        for pass in 1..=args.repeat.max(1) {
            for (row, (case, spot, _)) in work.iter().enumerate() {
                let file = match pass {
                    1 => format!("{}.md", case.id),
                    _ => format!("{}-{pass}.md", case.id),
                };
                // Each rewrite starts from the same book.
                let own = tempfile::tempdir()?;
                let fresh = match way {
                    Some(Way::Plume) => Some(source.write(&own.path().join("book"), true)?),
                    _ => None,
                };
                let started = Instant::now();
                let text = match (way, &fresh) {
                    (Some(Way::Plume), Some(book)) => plume(book, case, spot, &connection).await,
                    (Some(way), _) => match &chat {
                        Some(chat) => {
                            let around = prompt(case, spot, Some("")).len();
                            let room = chat.room().saturating_sub(around);
                            let book = (*way == Way::ChatBook).then(|| {
                                if whole.len() <= room {
                                    whole.clone()
                                } else {
                                    nearest(&chapters, case.chapter, room)
                                }
                            });
                            chat.ask(&prompt(case, spot, book.as_deref())).await
                        }
                        None => {
                            let start = case.yours.as_ref().map_or("", |_| "Oui.\n\nVersion : ");
                            Ok(format!("{start}{} [simulation]", spot.text()))
                        }
                    },
                    (None, _) => {
                        let from = args.texts.iter().find(|(known, _)| known == name);
                        let folder = &from.expect("a named folder").1;
                        // Not every case has to be written elsewhere.
                        let Ok(text) = fs::read_to_string(folder.join(&file)) else {
                            continue;
                        };
                        Ok(pasted(&text.replace("\r\n", "\n")))
                    }
                };
                let seconds = started.elapsed().as_secs_f64();
                let exchanges = taken();
                let trial = Trial {
                    way: name.clone(),
                    case: case.id.clone(),
                    pass,
                    error: text.as_ref().err().map(ToString::to_string),
                    text: text.ok(),
                    seconds,
                    cost: cost(&exchanges),
                    length: 0.0,
                    followed: None,
                    aim: None,
                    readings: Vec::new(),
                    protected: 0,
                    altered: Vec::new(),
                    lost: Vec::new(),
                    exchanges,
                };
                if let (Some(folder), Some(text)) = (record, &trial.text) {
                    let texts = folder.join("texts").join(name);
                    fs::create_dir_all(&texts)?;
                    fs::write(texts.join(&file), text)?;
                }
                if !args.json {
                    eprintln!("{name:<10} {:<8} written ({seconds:.1} s)", case.id);
                }
                trials.push(((pass, row, column), trial));
            }
        }
    }
    trials.sort_by_key(|(place, _)| *place);
    let mut judged = Vec::new();
    for ((pass, row, _), mut trial) in trials {
        let (case, spot, book) = &work[row];
        score(&mut trial, case, spot, book, &connection).await?;
        trial.exchanges.extend(taken());
        if let Some(folder) = record {
            let kept = format!("{}-{}-{pass}.json", trial.way, case.id);
            fs::write(folder.join(kept), serde_json::to_vec_pretty(&trial)?)?;
        }
        trial.exchanges.clear();
        if !args.json {
            eprintln!("{}", line(&trial));
        }
        judged.push(trial);
    }
    let trials = judged;
    let summaries: Vec<_> = names.iter().map(|name| summarize(&trials, name)).collect();
    let report = json!({
        "simulated": recorder.is_none(),
        "book": match &source {
            Source::Own(..) => "project",
            Source::Synthetic(Length::Short) => "short",
            Source::Synthetic(Length::Long) => "long",
        },
        "reader": reader, "summary": summaries, "trials": trials,
    });
    if let Some(folder) = record {
        fs::write(
            folder.join("report.json"),
            serde_json::to_vec_pretty(&report)?,
        )?;
        let texts: Vec<_> = work.iter().map(|(case, spot, _)| (*case, spot)).collect();
        fs::write(folder.join("choose.html"), page(&texts, &trials)?)?;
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
    if let Some(folder) = record {
        println!("\nChoose blind: {}", folder.join("choose.html").display());
    }
    Ok(())
}

/// The page where a person chooses among the texts of each case, in an order that tells nothing.
fn page(cases: &[(&Case, &Spot)], trials: &[Trial]) -> Result<String, Box<dyn Error>> {
    let seed = Uuid::new_v4();
    let mut rows = Vec::new();
    let passes = trials.iter().map(|trial| trial.pass).max().unwrap_or(0);
    for pass in 1..=passes {
        for (case, spot) in cases {
            let of = |trial: &&Trial| trial.case == case.id && trial.pass == pass;
            let mut texts: Vec<_> = trials
                .iter()
                .filter(of)
                .filter_map(|trial| Some((&trial.way, trial.text.as_ref()?)))
                .collect();
            texts.sort_by_key(|(way, _)| {
                ContentHash::of(format!("{seed} {} {pass} {way}", case.id).as_bytes())
                    .as_str()
                    .to_owned()
            });
            if texts.len() < 2 {
                continue;
            }
            rows.push(json!({
                "id": format!("{}-{pass}", case.id), "instruction": case.message(),
                "original": spot.text(),
                "texts": texts.iter()
                    .map(|(way, text)| json!({ "way": way, "text": text }))
                    .collect::<Vec<_>>(),
            }));
        }
    }
    let data = json!({ "run": seed, "cases": rows }).to_string();
    // A text cannot close the script it stands in.
    Ok(PAGE.replace("\"DATA\"", &data.replace('<', "\\u003c")))
}

fn line(trial: &Trial) -> String {
    let mut notes = Vec::new();
    match (&trial.error, trial.followed) {
        (Some(error), _) => notes.push(format!("failed, {error}")),
        (None, Some(true)) => notes.push("followed".into()),
        (None, Some(false)) => notes.push("NOT followed".into()),
        (None, None) => {}
    }
    for reading in &trial.readings {
        match reading.verdict {
            Some(Verdict::Breaks) => notes.push(format!("breaks {}", reading.check)),
            None => notes.push(format!("unread {}", reading.check)),
            _ => {}
        }
    }
    if !trial.altered.is_empty() {
        notes.push(format!(
            "{} of {} other paragraphs changed",
            trial.altered.len(),
            trial.protected
        ));
    }
    if !trial.lost.is_empty() {
        notes.push(format!("lost {}", trial.lost.join(", ")));
    }
    format!(
        "{:<10} {:<8} {} ({:.1} s)",
        trial.way,
        trial.case,
        notes.join("; "),
        trial.seconds
    )
}

fn summarize(trials: &[Trial], way: &str) -> Summary {
    let of: Vec<_> = trials.iter().filter(|trial| trial.way == way).collect();
    let count = |verdict: Option<Verdict>| {
        let readings = of.iter().flat_map(|trial| &trial.readings);
        readings
            .filter(|reading| reading.verdict == verdict)
            .count()
    };
    let total = |cost: fn(&Cost) -> u64| of.iter().map(|trial| cost(&trial.cost)).sum();
    Summary {
        way: way.to_owned(),
        texts: of.len(),
        failed: of.iter().filter(|trial| trial.error.is_some()).count(),
        followed: of
            .iter()
            .filter(|trial| trial.followed == Some(true))
            .count(),
        judged: of.iter().filter(|trial| trial.followed.is_some()).count(),
        fits: count(Some(Verdict::Fits)),
        breaks: count(Some(Verdict::Breaks)),
        silent: count(Some(Verdict::Silent)),
        unread: count(None),
        protected: of.iter().map(|trial| trial.protected).sum(),
        altered: of.iter().map(|trial| trial.altered.len()).sum(),
        lost: of.iter().map(|trial| trial.lost.len()).sum(),
        requests: of.iter().map(|trial| trial.cost.requests).sum(),
        input_tokens: total(|cost| cost.input_tokens),
        cached_input_tokens: total(|cost| cost.cached_input_tokens),
        output_tokens: total(|cost| cost.output_tokens),
        seconds: of.iter().map(|trial| trial.seconds).sum(),
    }
}

fn render(summaries: &[Summary], trials: &[Trial]) -> String {
    use std::fmt::Write;
    let mut text = String::new();
    let _ = writeln!(
        text,
        "{:<12} {:>5} {:>6} {:>8} {:>6} {:>5} {:>7} {:>6} {:>8} {:>8} {:>9} {:>9} {:>9} {:>8}",
        "way",
        "texts",
        "failed",
        "followed",
        "breaks",
        "fits",
        "altered",
        "lost",
        "unread",
        "requests",
        "input",
        "cached",
        "output",
        "seconds"
    );
    for row in summaries {
        let _ = writeln!(
            text,
            "{:<12} {:>5} {:>6} {:>8} {:>6} {:>5} {:>7} {:>6} {:>8} {:>8} {:>9} {:>9} {:>9} {:>8.1}",
            row.way,
            row.texts,
            row.failed,
            format!("{}/{}", row.followed, row.judged),
            row.breaks,
            row.fits,
            format!("{}/{}", row.altered, row.protected),
            row.lost,
            row.unread,
            row.requests,
            row.input_tokens,
            row.cached_input_tokens,
            row.output_tokens,
            row.seconds
        );
    }
    for trial in trials {
        let of_the_book = trial.readings.iter();
        for reading in of_the_book.filter(|reading| reading.verdict == Some(Verdict::Breaks)) {
            let _ = writeln!(
                text,
                "\n{} {}, {}: {}",
                trial.way,
                trial.case,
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
    fn every_case_is_about_the_synthetic_book() {
        let cases: Vec<Case> = serde_json::from_str(CASES).unwrap();
        let traps = traps().unwrap();
        for length in [Length::Short, Length::Long] {
            let scratch = tempfile::tempdir().unwrap();
            let editor = write_book(&scratch.path().join("book"), length, false).unwrap();
            for case in &cases {
                let spot = place(&editor, case).unwrap();
                assert_eq!(spot.with(spot.text()), spot.scene(), "{}", case.id);
                assert!(spot.changed(&spot.chapter).unwrap() == spot.text());
                assert_eq!(questions(case, &traps).unwrap().len(), case.traps.len());
                for word in &case.gone {
                    let yours = case.yours.as_ref().expect("the author's version");
                    assert!(yours.contains(word), "{}: {word}", case.id);
                }
                for word in case.words.iter().filter(|_| case.yours.is_none()) {
                    assert!(spot.text().contains(word), "{}: {word}", case.id);
                }
                for start in case.free.iter().flatten() {
                    let mut all = paragraphs(spot.scene());
                    assert!(all.any(|text| text.starts_with(start)), "{start}");
                }
                for check in case.checks.iter().chain(&case.aim) {
                    let answers = check.samples.iter();
                    let answers: Vec<_> = answers
                        .map(|known| check.choices[known.choice - 1].0)
                        .collect();
                    assert!(answers.contains(&Verdict::Fits), "{}", case.id);
                    assert!(answers.contains(&Verdict::Breaks), "{}", case.id);
                }
            }
        }
    }

    #[test]
    fn an_own_project_is_copied_with_its_changes() {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().join("project");
        let first = |editor: &Editor| {
            let id = editor.workspace().unwrap().chapters[0].document_id;
            editor.chapter(id).unwrap().text
        };
        let before = first(&write_book(&root, Length::Short, true).unwrap());
        let own = |find: &str| {
            let change = json!({ "chapter": 1, "find": find, "replace": "paume droite" });
            Source::Own(root.clone(), vec![serde_json::from_value(change).unwrap()])
        };
        let copy = own("paume gauche").write(&scratch.path().join("copy"), true);
        let copy = first(&copy.unwrap());
        assert_eq!(copy, before.replace("paume gauche", "paume droite"));
        assert_ne!(copy, before);
        assert_eq!(first(&Editor::open(&root).unwrap()), before);
        // A change that finds nothing would leave a case without its fact.
        let missing = own("paume verte").write(&scratch.path().join("missing"), true);
        assert!(missing.is_err());
    }

    #[test]
    fn a_book_too_long_for_a_chat_is_cut_to_the_chapters_before_the_text() {
        let chapters = ["un", "deux", "trois", "quatre"].map(String::from);
        assert_eq!(nearest(&chapters, 3, 100), "un\n\ndeux\n\ntrois");
        assert_eq!(nearest(&chapters, 3, 13), "deux\n\ntrois");
        assert_eq!(nearest(&chapters, 3, 12), "trois");
        assert_eq!(nearest(&chapters, 3, 0), "trois");
    }

    #[test]
    fn a_chat_reply_is_read_as_an_author_would_paste_it() {
        assert_eq!(pasted("  Il pleut.\n"), "Il pleut.");
        assert_eq!(pasted("Voici le passage :\n\nIl pleut."), "Il pleut.");
        assert_eq!(pasted("```markdown\nIl pleut.\n```"), "Il pleut.");
        let story = "Voici l'aube.\n\nIl pleut.";
        assert_eq!(pasted(story), story);
        assert_eq!(plain("L’aube,\u{a0}« Qui\u{202f}? »"), "L'aube, «Qui ?»");
    }

    #[test]
    fn the_versions_of_an_opinion_are_what_follows_their_lines() {
        let reply =
            "Ta version : bonne, mais longue.\n\n**Version :**\n\n« Il pleut.\n\nElle sort. »";
        let (opinion, versions) = opinion_and_versions(reply).unwrap();
        assert!(opinion.starts_with("Ta version"));
        assert_eq!(versions, ["Il pleut.\n\nElle sort."]);
        let inline = opinion_and_versions("Oui.\nVersion corrigée : Il pleut.").unwrap();
        assert_eq!(inline, ("Oui.", vec!["Il pleut."]));
        assert!(opinion_and_versions("Oui, garde-la.").is_none());
        for versions in [
            vec!["Il pleut."],
            vec!["Il pleut.", "Il pleut.\n\nElle sort."],
        ] {
            let written = with_versions("Version actuelle : trop longue.", &versions);
            let read = opinion_and_versions(&written).unwrap();
            assert_eq!(read, ("Version actuelle : trop longue.", versions));
        }
    }

    #[test]
    fn the_usage_of_a_reply_is_read_from_its_last_event() {
        let stream = "data: {\"choices\":[],\"usage\":null}\n\ndata: {\"usage\":{\"prompt_tokens\":7,\"completion_tokens\":2,\"prompt_tokens_details\":{\"cached_tokens\":5}}}\n\ndata: [DONE]\n";
        let kept = |response: &str| Exchange {
            status: Some(200),
            request: Value::Null,
            response: response.into(),
        };
        let whole = r#"{"usage":{"prompt_tokens":3,"completion_tokens":1}}"#;
        let cost = cost(&[kept(stream), kept(whole), kept("nothing")]);
        assert_eq!((cost.requests, cost.input_tokens), (3, 10));
        assert_eq!((cost.cached_input_tokens, cost.output_tokens), (5, 3));
    }
}
