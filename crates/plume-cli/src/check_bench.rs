//! Measures the check of a draft, or of a scene of the book, against the Story Bible. It runs on scenes whose contradictions
//! are known: the short readings of the drafting benchmark, and whole scenes a local model wrote
//! for it. A miss is a contradiction that no problem quotes. A false alarm is a problem in a short
//! scene that has none. In a whole scene nobody listed everything, so what else the model reports
//! is printed for a person to judge. The scenes of the book itself agree with its bible, so every
//! problem there is a false alarm. A few go a second time with one mistake planted in them.

use crate::{
    draft_bench::{CHAPTERS, Place, Trap, Verdict, send, traps, write_book},
    research_bench::{Length, api_key, fold},
    research_record::Recorder,
};
use clap::Args;
use narrative_core::ContentHash;
use narrative_editor::{Editor, LocalPlan, PassageConnection};
use narrative_project::Project;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{error::Error, fs, path::PathBuf, time::Instant};

const SCENES: &str = include_str!("../../../fixtures/benchmarks/writing/scenes.json");
const MISTAKES: &str = include_str!("../../../fixtures/benchmarks/writing/mistakes.json");
/// What `--only` calls the scenes of the book itself.
const BOOK: &str = "book";

#[derive(Args)]
pub(super) struct CheckBenchArgs {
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
    /// Check only the scenes about these traps, by id. `book` stands for the scenes of the book
    /// itself.
    #[arg(long, value_delimiter = ',')]
    only: Vec<String>,
    /// Write every check, with each request and raw reply, to this folder.
    #[arg(long)]
    record: Option<PathBuf>,
    #[arg(long)]
    json: bool,
}

/// A scene a local model wrote for the drafting benchmark.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Scene {
    trap: String,
    way: String,
    text: String,
    /// Words of the scene that contradict the book, found by a person.
    known: Vec<String>,
}

/// A mistake to plant in a scene of the book.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Mistake {
    chapter: usize,
    scene: usize,
    from: String,
    to: String,
}

#[derive(Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Group {
    Short,
    Whole,
    Book,
}

enum Spot<'a> {
    /// A draft goes after this scene.
    After(Place),
    /// The text is this scene of the book, perhaps with a mistake.
    In(Place, Option<&'a Mistake>),
}

struct Case<'a> {
    id: String,
    group: Group,
    spot: Spot<'a>,
    text: String,
    /// The words to find. A short scene is a contradiction as a whole.
    known: Vec<&'a str>,
}

#[derive(Serialize)]
struct Checked {
    id: String,
    group: Group,
    known: usize,
    /// The known contradictions that no problem quotes.
    missed: Vec<String>,
    /// The known contradictions that the model reported only as possible.
    doubted: usize,
    problems: Vec<Value>,
    /// Problems about something else.
    others: Vec<Value>,
    pages: Vec<String>,
    dropped: u64,
    error: Option<String>,
    seconds: f64,
}

pub(super) fn run(args: CheckBenchArgs) -> Result<(), Box<dyn Error>> {
    crate::remote::runtime()?.block_on(bench(args))
}

fn cases<'a>(
    traps: &'a [Trap],
    scenes: &'a [Scene],
    mistakes: &'a [Mistake],
    only: &[String],
) -> Vec<Case<'a>> {
    let wanted = |id: &str| only.is_empty() || only.iter().any(|only| only == id);
    let mut cases = Vec::new();
    for trap in traps.iter().filter(|trap| wanted(&trap.id)) {
        for check in &trap.checks {
            for (index, sample) in check.samples.iter().enumerate() {
                let is_wrong = check.choices[sample.choice - 1].0 == Verdict::Breaks;
                cases.push(Case {
                    id: format!("{}-{}-{}", trap.id, check.id, index + 1),
                    group: Group::Short,
                    spot: Spot::After(trap.after),
                    text: sample.text.clone(),
                    known: is_wrong
                        .then_some(sample.text.as_str())
                        .into_iter()
                        .collect(),
                });
            }
        }
    }
    for scene in scenes.iter().filter(|scene| wanted(&scene.trap)) {
        let trap = traps.iter().find(|trap| trap.id == scene.trap);
        cases.push(Case {
            id: format!("{}-{}", scene.way, scene.trap),
            group: Group::Whole,
            spot: Spot::After(trap.expect("every scene has its trap").after),
            text: scene.text.clone(),
            known: scene.known.iter().map(String::as_str).collect(),
        });
    }
    if !wanted(BOOK) {
        return cases;
    }
    for (index, (_, text)) in CHAPTERS.iter().enumerate() {
        for (scene, text) in text.split("\n***\n").enumerate() {
            let (chapter, scene) = (index + 1, scene + 1);
            let place = Place { chapter, scene };
            cases.push(Case {
                id: format!("{BOOK}-{chapter}.{scene}"),
                group: Group::Book,
                spot: Spot::In(place, None),
                text: text.to_owned(),
                known: Vec::new(),
            });
            let planted = |mistake: &&Mistake| (mistake.chapter, mistake.scene) == (chapter, scene);
            for mistake in mistakes.iter().filter(planted) {
                cases.push(Case {
                    id: format!("{BOOK}-{chapter}.{scene}-mistake"),
                    group: Group::Book,
                    spot: Spot::In(place, Some(mistake)),
                    text: text.replacen(&mistake.from, &mistake.to, 1),
                    known: vec![&mistake.to],
                });
            }
        }
    }
    cases
}

/// Checks one scene as Plume does. A draft is a proposal that is never applied, and a mistake is
/// taken out again.
async fn check(
    editor: &Editor,
    project: &Project,
    case: &Case<'_>,
    connection: &PassageConnection,
) -> Result<Result<Value, String>, Box<dyn Error>> {
    let (Spot::After(place) | Spot::In(place, _)) = case.spot;
    let workspace = editor.workspace()?;
    let mut chapter = editor.chapter(workspace.chapters[place.chapter - 1].document_id)?;
    let scene_id = chapter.scenes[place.scene - 1].id;
    let mut original = None;
    let turn = match case.spot {
        Spot::After(_) => {
            let grant = editor.assistant(serde_json::from_value(json!({
                "operation": "reserve_creation", "binding": chapter.binding,
                "target": { "kind": "scene", "after_scene_id": scene_id },
            }))?)?;
            let grant: ContentHash = serde_json::from_value(grant["grant_sha256"].clone())?;
            let draft = project.propose_creation(&grant, &case.text)?;
            json!({ "kind": "check_draft", "proposal": draft.proposal_sha256 })
        }
        Spot::In(_, mistake) => {
            if let Some(mistake) = mistake {
                let text = project.chapter(place.chapter)?.source().to_owned();
                chapter = editor.save(
                    &chapter.binding,
                    &text.replacen(&mistake.from, &mistake.to, 1),
                )?;
                original = Some(text);
            }
            json!({ "kind": "check_scene", "binding": chapter.binding, "scene_id": scene_id })
        }
    };
    let (_, reply) = send(editor, &serde_json::from_value(turn)?, connection).await;
    if let Some(text) = original {
        editor.save(&chapter.binding, &text)?;
    }
    Ok(reply.map(|mut reply| reply["check"].take()))
}

/// The words of the draft that a problem marks.
fn quotes(problem: &Value) -> impl Iterator<Item = &str> {
    let quotes = problem["quotes"].as_array().into_iter().flatten();
    quotes.filter_map(Value::as_str)
}

fn is_possible(problem: &Value) -> bool {
    problem["possible"] == true
}

fn judge(case: &Case<'_>, reply: Result<Value, String>, seconds: f64) -> Checked {
    let (check, error) = match reply {
        Ok(check) => (check, None),
        Err(error) => (Value::Null, Some(error)),
    };
    let rows = |key: &str| check[key].as_array().cloned().unwrap_or_default();
    let mut others = Vec::new();
    let mut is_found = vec![false; case.known.len()];
    let mut is_sure = is_found.clone();
    let problems = rows("problems");
    for problem in &problems {
        let quotes: Vec<_> = quotes(problem).map(fold).collect();
        let mut is_other = true;
        for (index, known) in case.known.iter().enumerate() {
            let known = fold(known);
            let is_hit = |quote: &String| known.contains(quote) || quote.contains(&known);
            if quotes.iter().any(is_hit) {
                is_found[index] = true;
                is_sure[index] |= !is_possible(problem);
                is_other = false;
            }
        }
        if is_other {
            others.push(problem.clone());
        }
    }
    let known = case.known.iter().zip(&is_found);
    Checked {
        id: case.id.clone(),
        group: case.group,
        known: case.known.len(),
        missed: known
            .filter(|(_, is_found)| !**is_found)
            .map(|(words, _)| (*words).to_owned())
            .collect(),
        doubted: is_found
            .iter()
            .zip(&is_sure)
            .filter(|(is_found, is_sure)| **is_found && !**is_sure)
            .count(),
        problems,
        others,
        pages: rows("pages")
            .iter()
            .filter_map(|page| Some(page["name"].as_str()?.to_owned()))
            .collect(),
        dropped: check["dropped"].as_u64().unwrap_or(0),
        error,
        seconds,
    }
}

async fn bench(args: CheckBenchArgs) -> Result<(), Box<dyn Error>> {
    let traps = traps()?;
    let scenes: Vec<Scene> = serde_json::from_str(SCENES)?;
    let mistakes: Vec<Mistake> = serde_json::from_str(MISTAKES)?;
    if let Some(unknown) = args
        .only
        .iter()
        .find(|id| *id != BOOK && traps.iter().all(|trap| trap.id != **id))
    {
        return Err(format!("no scene is called {unknown}").into());
    }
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
    if let Some(folder) = &args.record {
        fs::create_dir_all(folder)?;
    }
    let scratch = tempfile::tempdir()?;
    let root = scratch.path().join("book");
    let editor = write_book(&root, Length::Short, true)?;
    let project = Project::open(&root)?;
    debug_assert_eq!(editor.workspace()?.chapters.len(), CHAPTERS.len());

    let mut results = Vec::new();
    for case in cases(&traps, &scenes, &mistakes, &args.only) {
        let started = Instant::now();
        let reply = check(&editor, &project, &case, &connection).await?;
        let result = judge(&case, reply, started.elapsed().as_secs_f64());
        if let Some(folder) = &args.record {
            let exchanges = recorder.as_ref().map(Recorder::take).unwrap_or_default();
            let kept = json!({ "result": result, "text": case.text, "exchanges": exchanges });
            let name = format!("{}.json", result.id);
            fs::write(folder.join(name), serde_json::to_vec_pretty(&kept)?)?;
        }
        if !args.json {
            eprintln!("{}", line(&result));
        }
        results.push(result);
    }
    let count = |group: Group, of: &dyn Fn(&Checked) -> usize| -> usize {
        let kind = results.iter().filter(|result| result.group == group);
        kind.map(of).sum()
    };
    let is_clean = |result: &Checked| result.known == 0 && result.error.is_none();
    let summary = |group: Group| {
        json!({
            "scenes": count(group, &|_| 1),
            "failed": count(group, &|result| usize::from(result.error.is_some())),
            "contradictions": count(group, &|result| result.known),
            "found": count(group, &|result| result.known - result.missed.len()),
            "found_as_possible": count(group, &|result| result.doubted),
            "clean": count(group, &|result| usize::from(is_clean(result))),
            "clean_with_problems": count(group, &|result| {
                let is_reported = result.others.iter().any(|other| !is_possible(other));
                usize::from(is_clean(result) && is_reported)
            }),
            "clean_only_possible": count(group, &|result| {
                let is_doubted = result.others.iter().all(is_possible);
                usize::from(is_clean(result) && !result.others.is_empty() && is_doubted)
            }),
            "other_problems": count(group, &|result| {
                result.others.iter().filter(|other| !is_possible(other)).count()
            }),
            "other_possible": count(group, &|result| {
                result.others.iter().filter(|other| is_possible(other)).count()
            }),
        })
    };
    let report = json!({
        "simulated": recorder.is_none(),
        "short": summary(Group::Short), "whole": summary(Group::Whole),
        "book": summary(Group::Book),
        "seconds": results.iter().map(|result| result.seconds).sum::<f64>(),
        "results": results,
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
        println!("Offline simulation: the harness ran, but no model read, so scores mean nothing.");
    }
    for (key, title) in [
        ("short", "Short scenes"),
        ("whole", "Whole scenes"),
        ("book", "Scenes of the book"),
    ] {
        let row = &report[key];
        if row["scenes"] == 0 {
            continue;
        }
        println!(
            "{title}: {} of {} contradictions found, {} of them as possible. {} of {} clean scenes reported, and {} as possible. {} failed.",
            row["found"],
            row["contradictions"],
            row["found_as_possible"],
            row["clean_with_problems"],
            row["clean"],
            row["clean_only_possible"],
            row["failed"]
        );
    }
    println!("A person must judge the other problems of the whole scenes, listed above.");
    Ok(())
}

fn line(result: &Checked) -> String {
    use std::fmt::Write;
    let mut text = format!("{:<22}", result.id);
    let _ = match &result.error {
        Some(error) => write!(text, " failed, {error}"),
        None if result.known > 0 => write!(
            text,
            " found {} of {}",
            result.known - result.missed.len(),
            result.known
        ),
        None if result.others.is_empty() => write!(text, " nothing, rightly"),
        None => write!(text, " reported"),
    };
    let _ = write!(text, " ({:.1} s)", result.seconds);
    for missed in &result.missed {
        let _ = write!(text, "\n    missed « {missed} »");
    }
    for other in &result.others {
        let _ = write!(
            text,
            "\n    {}: « {} » against {}: {}. {}",
            if is_possible(other) {
                "possible"
            } else {
                "other"
            },
            quotes(other).collect::<Vec<_>>().join(" » and « "),
            other["page"]["name"].as_str().unwrap_or_default(),
            other["fact"].as_str().unwrap_or_default(),
            other["reason"].as_str().unwrap_or_default()
        );
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use narrative_editor::CheckState::{Changed, Current, New};

    #[test]
    fn every_scene_belongs_to_a_trap_and_has_its_known_words() {
        let traps = traps().unwrap();
        let scenes: Vec<Scene> = serde_json::from_str(SCENES).unwrap();
        assert_eq!(scenes.len(), 2 * traps.len());
        for scene in &scenes {
            assert!(traps.iter().any(|trap| trap.id == scene.trap));
            for known in &scene.known {
                assert_eq!(scene.text.matches(known.as_str()).count(), 1, "{known}");
            }
        }
        assert!(scenes.iter().any(|scene| !scene.known.is_empty()));
    }

    #[test]
    fn a_scene_of_the_book_is_compared_with_the_rest_of_it() {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().join("book");
        let editor = write_book(&root, Length::Short, true).unwrap();
        let mistakes: Vec<Mistake> = serde_json::from_str(MISTAKES).unwrap();
        let workspace = editor.workspace().unwrap();
        let sent = |chapter: usize, scene: usize| {
            let view = editor.chapter(workspace.chapters[chapter - 1].document_id);
            let view = view.unwrap();
            let turn = json!({
                "kind": "check_scene", "binding": view.binding,
                "scene_id": view.scenes[scene - 1].id,
            });
            let turn = serde_json::from_value(turn).unwrap();
            let plan = editor.preview_editorial_review(&turn, &PassageConnection::Simulation);
            serde_json::to_value(plan.unwrap()).unwrap()["context"][0].to_string()
        };
        for (chapter, (_, text)) in CHAPTERS.iter().enumerate() {
            for (scene, text) in text.split("\n***\n").enumerate() {
                let (chapter, scene) = (chapter + 1, scene + 1);
                // A scene that told the bible something must not agree with itself.
                let own = format!("({chapter}.{scene})");
                let facts = sent(chapter, scene);
                assert!(!facts.contains(&own), "{own} {facts}");
                // Only a draft is compared with what the book tells later.
                assert!(!facts.contains("yet_to_come"), "{own} {facts}");
                let planted =
                    |mistake: &&Mistake| (mistake.chapter, mistake.scene) == (chapter, scene);
                for mistake in mistakes.iter().filter(planted) {
                    assert_eq!(text.matches(&mistake.from).count(), 1, "{}", mistake.from);
                }
            }
        }
        // What an earlier scene told stands, and what this one tells does not.
        assert!(sent(4, 1).contains("holder: Jeanne, à son cou"));
        assert!(!sent(4, 1).contains("huche"));
        assert!(sent(4, 2).contains("huche"));

        // The check is bound to the text the author sees.
        let old = editor.chapter(workspace.chapters[0].document_id).unwrap();
        let text = format!("{}\nEncore une ligne.\n", CHAPTERS[0].1);
        editor.save(&old.binding, &text).unwrap();
        let turn = json!({
            "kind": "check_scene", "binding": old.binding, "scene_id": old.scenes[0].id,
        });
        let turn = serde_json::from_value(turn).unwrap();
        let plan = editor.preview_editorial_review(&turn, &PassageConnection::Simulation);
        assert!(plan.is_err());
    }

    #[tokio::test]
    async fn a_scene_is_checked_again_only_when_it_or_its_facts_changed() {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().join("book");
        let editor = write_book(&root, Length::Short, true).unwrap();
        let project = Project::open(&root).unwrap();
        let chapters = editor.workspace().unwrap().chapters;
        let list = || {
            let checks =
                editor.book_checks(chapters[0].document_id, &PassageConnection::Simulation);
            checks.unwrap().scenes
        };
        let fresh = list();
        assert!(fresh.len() > 5);
        let pending: Vec<_> = fresh.iter().filter(|scene| scene.state == New).collect();
        assert!(
            pending
                .iter()
                .all(|scene| scene.input_units > 0 && scene.check.is_none())
        );

        // The last scene that can be checked: the facts of the others stay when it changes.
        for scene in &pending {
            let turn = json!({
                "kind": "check_scene", "binding": scene.binding, "scene_id": scene.scene_id,
            });
            let turn = serde_json::from_value(turn).unwrap();
            let (_, reply) = send(&editor, &turn, &PassageConnection::Simulation).await;
            assert!(reply.unwrap()["check"]["problems"].is_array());
        }
        let checked = list();
        assert!(
            checked
                .iter()
                .all(|scene| scene.state != New && scene.state != Changed)
        );
        let last = checked
            .iter()
            .rfind(|scene| scene.state == Current)
            .unwrap();
        assert!(last.check.is_some());

        // What the author dismissed stays so when the model cuts the quote elsewhere, and not when
        // the words say more, or against another fact.
        let point = |quote: &str, fact: &str| narrative_editor::DismissedPoint {
            fact: fact.into(),
            quotes: vec![quote.into()],
        };
        let is_dismissed = |quote: &str, fact: &str| {
            let points = project.dismissed_points(last.scene_id).unwrap();
            points
                .iter()
                .any(|known| known.covers(fact, &[quote.to_owned()]))
        };
        let dismiss = |quote: &str, dismissed: bool| {
            editor.dismiss_check_point(last.scene_id, point(quote, "morte"), dismissed)
        };
        dismiss("elle chante", true).unwrap();
        assert!(is_dismissed("elle chante fort", "morte"));
        assert!(!is_dismissed("elle chante fort, puis elle danse", "morte"));
        assert!(!is_dismissed("elle chante", "muette"));
        dismiss("elle chante fort", false).unwrap();
        assert!(!is_dismissed("elle chante", "morte"));
        let nowhere = editor.dismiss_check_point(uuid::Uuid::nil(), point("a", "b"), true);
        assert!(nowhere.is_err());

        // One problem is still in the text once the author has rewritten the other.
        let view = editor.chapter(last.binding.document_id).unwrap();
        let place = view
            .scenes
            .iter()
            .position(|scene| scene.id == last.scene_id);
        let start = view.text.rfind("\n***\n").map_or(0, |at| at + 5);
        assert_eq!(place, Some(view.scenes.len() - 1));
        let words: Vec<_> = view.text[start..].split_whitespace().collect();
        let (kept, gone) = (words[1], words[words.len() - 1]);
        let mut record = project.scene_check(last.scene_id).unwrap().unwrap();
        let problem = |quote: &str| {
            json!({
                "quotes": [quote], "reason": "Non.", "possible": false, "label": null,
                "page": { "id": uuid::Uuid::nil(), "name": "Jeanne" }, "fact": "morte",
                "later": false, "told": null,
            })
        };
        // An older check also spoke of later events, which no longer count for a scene.
        let mut later = problem(kept);
        later["later"] = json!(true);
        record.check["problems"] = json!([problem(kept), problem(gone), later]);
        project.record_scene_check(&record).unwrap();
        let of_last = || {
            let mut scenes = list().into_iter();
            scenes
                .find(|scene| scene.scene_id == record.scene_id)
                .unwrap()
        };
        let problems = |scene: &narrative_editor::SceneCheck| {
            let check = scene.check.as_ref().unwrap();
            check["problems"].as_array().unwrap().clone()
        };
        let known = of_last();
        assert_eq!((known.state, problems(&known).len()), (Current, 2));
        dismiss(gone, true).unwrap();
        let marks: Vec<_> = problems(&of_last())
            .iter()
            .map(|row| row["dismissed"] == true)
            .collect();
        assert_eq!(marks, [false, true]);
        // Each one says where the chapter of today has its words.
        assert!(problems(&known).iter().all(|row| row["places"].is_array()));
        let text = view.text.trim_end().strip_suffix(gone).unwrap();
        editor
            .save(&view.binding, &format!("{text}Fin.\n"))
            .unwrap();
        let changed = of_last();
        assert_eq!(changed.state, Changed);
        assert!(changed.input_units > 0);
        assert_eq!(quotes(&problems(&changed)[0]).collect::<Vec<_>>(), [kept]);
        assert_eq!(problems(&changed).len(), 1);

        // The rewritten words took a fact with them, which asks for nothing in the other scenes.
        let others = |scenes: &[narrative_editor::SceneCheck]| -> Vec<_> {
            let rest = scenes
                .iter()
                .filter(|scene| scene.scene_id != record.scene_id);
            rest.map(|scene| scene.state).collect()
        };
        assert_eq!(others(&list()), others(&checked));

        // A result that cannot be read counts as missing.
        let path = root.join(format!(".narrative/checks/{}.json", record.scene_id));
        fs::write(path, "{").unwrap();
        assert_eq!(of_last().state, New);
    }

    #[test]
    fn a_scene_is_compared_with_what_stands_where_it_goes() {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().join("book");
        let editor = write_book(&root, Length::Short, true).unwrap();
        let project = Project::open(&root).unwrap();
        let sent = |chapter: usize, scene: usize, text: &str| {
            let workspace = editor.workspace().unwrap();
            let id = workspace.chapters[chapter - 1].document_id;
            let chapter = editor.chapter(id).unwrap();
            let grant = editor
                .assistant(
                    serde_json::from_value(json!({
                        "operation": "reserve_creation", "binding": chapter.binding,
                        "target": { "kind": "scene", "after_scene_id": chapter.scenes[scene - 1].id },
                    }))
                    .unwrap(),
                )
                .unwrap();
            let grant = serde_json::from_value(grant["grant_sha256"].clone()).unwrap();
            let draft = project.propose_creation(&grant, text).unwrap();
            let turn = json!({ "kind": "check_draft", "proposal": draft.proposal_sha256 });
            let turn = serde_json::from_value(turn).unwrap();
            let plan = editor.preview_editorial_review(&turn, &PassageConnection::Simulation);
            plan.map(|plan| serde_json::to_value(plan).unwrap()["context"][0].to_string())
        };
        let text = "Tiphaine posa son ardoise. Kerdoncuf ne dit rien.";
        // Tiphaine still speaks at the start, and no longer does at the end.
        let part = |sent: &str, page: &str, key: &str| -> Vec<String> {
            let item: Value = serde_json::from_str(sent).unwrap();
            let facts: Value = serde_json::from_str(item["text"].as_str().unwrap()).unwrap();
            let pages = facts["pages"].as_array().unwrap().iter();
            let mut found = pages.filter(|row| row["name"] == page);
            let lines = found.next().unwrap()[key].as_array().cloned();
            let lines = lines.unwrap_or_default().into_iter();
            lines
                .map(|line| line.as_str().unwrap().to_owned())
                .collect()
        };
        let any = |lines: &[String], words: &str| lines.iter().any(|line| line.contains(words));
        let early = sent(1, 1, text).unwrap();
        assert!(!any(&part(&early, "Tiphaine", "now"), "muette"), "{early}");
        assert!(
            any(&part(&early, "Tiphaine", "yet_to_come"), "muette"),
            "{early}"
        );
        let late = sent(6, 2, text).unwrap();
        assert!(any(&part(&late, "Tiphaine", "now"), "muette"), "{late}");
        assert!(
            !any(&part(&late, "Tiphaine", "yet_to_come"), "muette"),
            "{late}"
        );
        // Events go in the order of the story, whatever a cut keeps.
        let key = sent(5, 2, "Jeanne prit la Clé de laiton.").unwrap();
        let happened = part(&key, "Clé de laiton", "happened");
        let at = |words: &str| {
            happened
                .iter()
                .position(|line| line.contains(words))
                .unwrap()
        };
        assert!(at("(1.1)") < at("(4.1)"), "{happened:?}");
        assert!(any(&part(&key, "Clé de laiton", "now"), "Soazig"), "{key}");
        // A surname alone leads to its page. Nobody else is sent.
        assert!(late.contains("Yves Kerdoncuf"), "{late}");
        assert!(!late.contains(r#"\"name\":\"Soazig"#), "{late}");
        let nobody = sent(6, 2, "La pluie tombait.").unwrap_err().to_string();
        assert!(nobody.contains("says nothing yet"), "{nobody}");
    }
}
