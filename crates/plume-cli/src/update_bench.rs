//! Compares the two ways to read a scene that changed: only the paragraphs that did, or the
//! whole scene again. Each edit of a file is made in two copies of an analyzed project, one for
//! each way, and what is then known of the scene is scored against what the edit says.

use crate::{
    research_bench::{api_key, copy_project},
    research_record::Recorder,
};
use clap::Args;
use narrative_core::ByteRange;
use narrative_editor::{Editor, LocalPlan, PassageConnection, analysis::analysis_connection};
use narrative_project::{Project, analysis::SceneAnalysis, folded_words};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    error::Error,
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

#[derive(Args)]
pub(super) struct UpdateBenchArgs {
    /// The edits to make, as JSON.
    #[arg(long)]
    edits: PathBuf,
    /// An OpenAI-compatible local endpoint.
    #[arg(long)]
    endpoint: String,
    #[arg(long)]
    model: String,
    #[arg(long)]
    context_window: usize,
    /// The environment variable that holds the endpoint's key. The key is
    /// read for this run only and never written anywhere.
    #[arg(long)]
    api_key_env: Option<String>,
    /// Make only these edits, by id.
    #[arg(long, value_delimiter = ',')]
    only: Vec<String>,
    /// Read the edits one way only. Reading whole scenes takes most of the time.
    #[arg(long, value_enum)]
    way: Option<Way>,
    /// Write every reading, with its request and raw reply, to this folder.
    #[arg(long)]
    record: Option<PathBuf>,
    #[arg(long)]
    json: bool,
}

/// One change of the text, and what a reader would then know.
#[derive(Deserialize)]
struct Edit {
    id: String,
    /// The chapter by its one-based place.
    chapter: usize,
    /// Words the chapter has once.
    find: String,
    /// What takes their place, or none to add a paragraph instead.
    #[serde(default)]
    replace: Option<String>,
    /// A paragraph to add after the one that holds the words.
    #[serde(default)]
    add: Option<String>,
    /// Facts to find. Each is a list of groups, and one fact has to hold a word of every group.
    #[serde(default)]
    expect: Vec<Vec<Vec<String>>>,
    /// Facts that would be wrong, in the same form.
    #[serde(default)]
    wrong: Vec<Vec<Vec<String>>>,
}

impl Edit {
    /// The new text of the chapter, and where it changed.
    fn apply(&self, text: &str) -> Result<(String, usize), Box<dyn Error>> {
        let mut places = text.match_indices(&self.find);
        let (Some((at, _)), None) = (places.next(), places.next()) else {
            return Err(format!(
                "edit {}: chapter {} must have “{}” once",
                self.id, self.chapter, self.find
            )
            .into());
        };
        let end = at + self.find.len();
        match (&self.replace, &self.add) {
            (Some(new), None) => Ok(([&text[..at], new, &text[end..]].concat(), at)),
            (None, Some(new)) => {
                let end = text[end..]
                    .find("\n\n")
                    .map_or(text.trim_end().len(), |next| end + next);
                Ok(([&text[..end], "\n\n", new, &text[end..]].concat(), at))
            }
            _ => Err(format!("edit {} needs either `replace` or `add`", self.id).into()),
        }
    }
}

#[derive(Clone, Copy, Eq, PartialEq, Serialize, clap::ValueEnum)]
#[serde(rename_all = "snake_case")]
enum Way {
    /// The paragraphs that changed.
    Part,
    /// The whole scene.
    Whole,
}

/// One edit read one way.
#[derive(Serialize)]
struct Trial {
    edit: String,
    way: Way,
    /// Whether the model was asked at all.
    asked: bool,
    error: Option<String>,
    seconds: f64,
    input_tokens: u64,
    output_tokens: u64,
    found: usize,
    expected: usize,
    wrong: usize,
    /// Facts the edit gave, or that the other way does not have, for a person to judge.
    facts: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    unlike: Option<Vec<String>>,
}

/// A copy of the project in which one way reads every edit.
struct Copy {
    way: Way,
    root: PathBuf,
    editor: Editor,
    project: Project,
}

pub(super) fn run(project: &Path, args: UpdateBenchArgs) -> Result<(), Box<dyn Error>> {
    crate::remote::runtime()?.block_on(bench(project, args))
}

fn fold(text: &str) -> String {
    let words = folded_words(text).into_iter().map(|word| word.key);
    words.collect::<Vec<_>>().join(" ")
}

/// Each event and trait in one line, with the passage it comes from.
fn facts(analysis: &SceneAnalysis) -> Vec<(String, ByteRange)> {
    let events = analysis.events.iter().map(|event| {
        let changes = event.changes.iter().map(|change| {
            let value = change.value.as_deref().unwrap_or("-");
            format!("; {} {:?}: {value}", change.subject, change.kind)
        });
        let line = format!(
            "{} ({}, {:?}){}",
            event.title,
            event.who.join(", "),
            event.state,
            changes.collect::<String>()
        );
        (line, event.evidence)
    });
    let traits = analysis.traits.iter().map(|item| {
        (
            format!("{} {:?}: {}", item.subject, item.kind, item.value),
            item.evidence,
        )
    });
    events.chain(traits).collect()
}

/// Whether one fact holds a word of every group.
fn holds(facts: &[(String, ByteRange)], groups: &[Vec<String>]) -> bool {
    facts.iter().any(|(line, _)| {
        let line = fold(line);
        groups
            .iter()
            .all(|group| group.iter().any(|word| line.contains(&fold(word))))
    })
}

impl Copy {
    fn new(way: Way, from: &Path, root: PathBuf) -> Result<Self, Box<dyn Error>> {
        copy_project(from, &root)?;
        Ok(Self {
            way,
            editor: Editor::open(&root)?,
            project: Project::open(&root)?,
            root,
        })
    }

    fn save(&self, chapter: usize, text: &str) -> Result<(), Box<dyn Error>> {
        let base = self.project.chapter(chapter)?.revision().id;
        self.project.save_chapter(chapter, base, text)?;
        Ok(())
    }

    /// Makes the edit, reads the scene and puts the text back.
    async fn read(
        &self,
        edit: &Edit,
        connection: &PassageConnection,
    ) -> Result<(Trial, Option<SceneAnalysis>), Box<dyn Error>> {
        let before = self.project.chapter(edit.chapter)?.source().to_owned();
        let (after, at) = edit.apply(&before)?;
        self.save(edit.chapter, &after)?;
        let chapter = self.project.chapter(edit.chapter)?;
        let mut scenes = chapter.revision().scenes.iter();
        let scene = scenes
            .find(|scene| (scene.byte_range.start..scene.byte_range.end).contains(&at))
            .ok_or("the edit is in no scene")?;
        let again = (self.way == Way::Whole).then_some(scene.id);
        let plan = self.editor.preview_story_analysis(connection, again)?;
        let mut trial = Trial {
            edit: edit.id.clone(),
            way: self.way,
            asked: plan.scenes > 0,
            error: None,
            seconds: 0.0,
            input_tokens: 0,
            output_tokens: 0,
            found: 0,
            expected: edit.expect.len(),
            wrong: 0,
            facts: Vec::new(),
            unlike: None,
        };
        if self.way == Way::Part && plan.updated != plan.scenes {
            trial.error = Some("the whole scene had to be read".into());
        }
        if trial.asked {
            let started = Instant::now();
            let run =
                self.editor
                    .run_story_analysis(connection, again, plan.run_id, &plan.approval);
            tokio::pin!(run);
            // Only the reading is measured, not the comparison of names that comes after it.
            let outcome = loop {
                tokio::select! {
                    outcome = &mut run => break outcome.map(|run| run.failed > 0),
                    () = tokio::time::sleep(Duration::from_millis(20)) => {
                        let progress = self.editor.composer_run_progress(plan.run_id);
                        let is_over = progress.is_some_and(|progress| {
                            progress.tools.iter().any(|tool| tool.tool != "analyze_scene")
                        });
                        if is_over && trial.seconds == 0.0 {
                            trial.seconds = started.elapsed().as_secs_f64();
                            self.editor.stop_composer_run(plan.run_id);
                        }
                    }
                }
            };
            match outcome {
                Ok(true) => trial.error = Some("no usable reply".into()),
                // A run stopped after the reading has kept it.
                Err(error) if trial.seconds == 0.0 => trial.error = Some(error.to_string()),
                Ok(false) | Err(_) => {}
            }
            if trial.seconds == 0.0 {
                trial.seconds = started.elapsed().as_secs_f64();
            }
            let usage = self
                .root
                .join(format!(".narrative/usage/{}-1.json", plan.run_id));
            if let Ok(usage) = fs::read(usage) {
                let usage: Value = serde_json::from_slice(&usage)?;
                let observed = &usage["dispatch_budget"]["observed"];
                trial.input_tokens = observed["input_tokens"].as_u64().unwrap_or(0);
                trial.output_tokens = observed["output_tokens"].as_u64().unwrap_or(0);
            }
        }
        // Without a request, the reading of the text before the edit answers for the new one.
        let analysis = match self.project.scene_analysis(&scene.sha256)? {
            Some(analysis) => Some(analysis),
            None => self.editor.scene_reading(scene.id)?,
        };
        if let Some(analysis) = &analysis {
            let facts = facts(analysis);
            trial.found = edit
                .expect
                .iter()
                .filter(|groups| holds(&facts, groups))
                .count();
            trial.wrong = edit
                .wrong
                .iter()
                .filter(|groups| holds(&facts, groups))
                .count();
            trial.facts = facts.into_iter().map(|(line, _)| line).collect();
        }
        self.save(edit.chapter, &before)?;
        Ok((trial, analysis))
    }
}

/// The facts of one reading whose passage the other reading says nothing about.
fn unlike(these: &SceneAnalysis, others: &SceneAnalysis) -> Vec<String> {
    let others = facts(others);
    let is_told = |range: &ByteRange| {
        let mut others = others.iter();
        others.any(|(_, other)| other.start < range.end && range.start < other.end)
    };
    let these = facts(these).into_iter();
    these
        .filter(|(_, range)| !is_told(range))
        .map(|(line, _)| line)
        .collect()
}

async fn bench(project: &Path, args: UpdateBenchArgs) -> Result<(), Box<dyn Error>> {
    let edits: Vec<Edit> = {
        let text = fs::read_to_string(&args.edits)?;
        serde_json::from_str(text.trim_start_matches('\u{feff}'))?
    };
    let scratch = tempfile::tempdir()?;
    let copies = [
        Copy::new(Way::Part, project, scratch.path().join("part"))?,
        Copy::new(Way::Whole, project, scratch.path().join("whole"))?,
    ];
    for edit in &edits {
        edit.apply(copies[0].project.chapter(edit.chapter)?.source())?;
    }
    let api_key = api_key(args.api_key_env.as_deref())?;
    let recorder = Recorder::start(&args.endpoint)?;
    let connection = analysis_connection(PassageConnection::Local(LocalPlan {
        endpoint: recorder.origin.clone(),
        model: args.model.clone(),
        context_window: args.context_window,
        max_output_tokens: 2048,
        effort: None,
        api_key,
    }));
    if copies[0]
        .editor
        .preview_story_analysis(&connection, None)?
        .scenes
        > 0
    {
        return Err("analyze the whole project before this comparison".into());
    }
    if let Some(folder) = &args.record {
        fs::create_dir_all(folder)?;
    }
    let mut trials = Vec::new();
    for edit in &edits {
        if !args.only.is_empty() && !args.only.contains(&edit.id) {
            continue;
        }
        let mut pair = Vec::new();
        for copy in copies
            .iter()
            .filter(|copy| args.way.is_none_or(|way| way == copy.way))
        {
            recorder.take();
            let (mut trial, analysis) = copy.read(edit, &connection).await?;
            let exchanges = recorder.take();
            if trial.asked && exchanges.is_empty() {
                return Err(format!(
                    "{} stopped answering at edit {}; start it and run this again",
                    args.endpoint, edit.id
                )
                .into());
            }
            if let (Some(error), Some(status)) = (
                &mut trial.error,
                exchanges.last().and_then(|exchange| exchange.status),
            ) && status != 200
            {
                error.push_str(&format!(" (status {status})"));
            }
            if let Some(folder) = &args.record {
                let way = serde_json::to_value(copy.way)?;
                let name = format!("{}-{}.json", edit.id, way.as_str().unwrap_or_default());
                let kept = json!({"trial": trial, "analysis": analysis, "exchanges": exchanges});
                fs::write(folder.join(name), serde_json::to_vec_pretty(&kept)?)?;
            }
            pair.push((trial, analysis));
        }
        if let [(part, Some(a)), (whole, Some(b))] = &mut pair[..] {
            part.unlike = Some(unlike(a, b));
            whole.unlike = Some(unlike(b, a));
        }
        for (trial, _) in pair {
            if !args.json {
                eprintln!("{}", line(&trial));
            }
            trials.push(trial);
        }
    }
    let totals: Vec<_> = [Way::Part, Way::Whole]
        .into_iter()
        .filter(|way| args.way.is_none_or(|only| only == *way))
        .map(|way| total(&trials, way))
        .collect();
    if let Some(folder) = &args.record {
        let kept = json!({"totals": totals, "trials": trials});
        fs::write(
            folder.join("report.json"),
            serde_json::to_vec_pretty(&kept)?,
        )?;
    }
    if args.json {
        return crate::print_json(&json!({"totals": totals, "trials": trials}));
    }
    for total in &totals {
        println!("{total}");
    }
    Ok(())
}

fn line(trial: &Trial) -> String {
    let way = match trial.way {
        Way::Part => "part ",
        Way::Whole => "whole",
    };
    let more = trial
        .error
        .as_ref()
        .map_or(String::new(), |error| format!(", {error}"));
    format!(
        "{way} {}: {}/{} found, {} wrong, {:.1} s, {} in, {} out{more}",
        trial.edit,
        trial.found,
        trial.expected,
        trial.wrong,
        trial.seconds,
        trial.input_tokens,
        trial.output_tokens
    )
}

fn total(trials: &[Trial], way: Way) -> Value {
    let of = || trials.iter().filter(|trial| trial.way == way);
    json!({
        "way": way,
        "edits": of().count(),
        "requests": of().filter(|trial| trial.asked).count(),
        "errors": of().filter(|trial| trial.error.is_some()).count(),
        "found": of().map(|trial| trial.found).sum::<usize>(),
        "expected": of().map(|trial| trial.expected).sum::<usize>(),
        "wrong": of().map(|trial| trial.wrong).sum::<usize>(),
        "seconds": of().map(|trial| trial.seconds).sum::<f64>().round(),
        "input_tokens": of().map(|trial| trial.input_tokens).sum::<u64>(),
        "output_tokens": of().map(|trial| trial.output_tokens).sum::<u64>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_edit_replaces_words_or_adds_a_paragraph_and_refuses_an_unclear_place() {
        let edit = |more: Value| -> Edit {
            let mut edit = json!({"id": "a", "chapter": 1, "find": "la gare"});
            edit.as_object_mut()
                .unwrap()
                .extend(more.as_object().unwrap().clone());
            serde_json::from_value(edit).unwrap()
        };
        let text = "Nora quitte la gare tôt.\n\nIl pleut.\n";
        let (new, _) = edit(json!({"replace": "le quai"})).apply(text).unwrap();
        assert_eq!(new, "Nora quitte le quai tôt.\n\nIl pleut.\n");
        let (new, _) = edit(json!({"add": "Elle court."})).apply(text).unwrap();
        assert_eq!(
            new,
            "Nora quitte la gare tôt.\n\nElle court.\n\nIl pleut.\n"
        );
        assert!(
            edit(json!({"add": "Elle court."}))
                .apply("la gare, la gare")
                .is_err()
        );
        assert!(edit(json!({})).apply(text).is_err());
    }

    #[test]
    fn a_fact_counts_only_when_it_holds_every_group() {
        let facts = [(
            "Nora prend l'Épée (Nora, Occurred)".to_owned(),
            ByteRange { start: 0, end: 4 },
        )];
        let groups = |words: Value| serde_json::from_value::<Vec<Vec<String>>>(words).unwrap();
        assert!(holds(&facts, &groups(json!([["nora"], ["sabre", "epee"]]))));
        assert!(!holds(&facts, &groups(json!([["nora"], ["sabre"]]))));
    }
}
