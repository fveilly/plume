//! Makes a synthetic project with many notes through the API of the project, and times the notebook.
//!
//! `notebook_cases make <seeds> <project>` reads the `chapter.md` and `seeds.jsonl` of a folder of
//! synthetic seeds. `notebook_cases time <project> [repeats]` prints one line of JSON. Never point
//! it at a real book: `make` wants a folder that does not exist, and `time` adds one note.

use narrative_core::ByteRange;
use narrative_project::{
    Project, RangeBuffer, RevisionBinding,
    notebook::{NoteDraft, NoteScopeDraft},
};
use serde_json::{Value, json};
use std::{error::Error, fs, path::Path, time::Instant};
use uuid::Uuid;

type Done<T = ()> = Result<T, Box<dyn Error>>;

fn main() -> Done {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    match arguments.as_slice() {
        ["make", seeds, project] => make(Path::new(seeds), Path::new(project)),
        ["time", project] => time(Path::new(project), 30),
        ["time", project, repeats] => time(Path::new(project), repeats.parse()?),
        _ => Err("usage: notebook_cases make <seeds> <project> | time <project> [repeats]".into()),
    }
}

fn buffer(project: &Project) -> Done<RangeBuffer> {
    let frozen = project.chapter(1)?;
    Ok(RangeBuffer {
        saved: RevisionBinding::new(frozen.chapter().document_id, frozen.revision()),
        scene_id: None,
        text: frozen.source().into(),
    })
}

fn make(seeds: &Path, root: &Path) -> Done {
    if root.exists() {
        return Err("choose a folder that does not exist".into());
    }
    let project = Project::init(root, "fr-FR".parse()?, "***".into())?;
    project.import(&seeds.join("chapter.md"))?;
    let chapter = project.chapter(1)?.chapter().document_id;
    let sentence = "Le registre était vide.";
    let started = Instant::now();
    let lines = fs::read_to_string(seeds.join("seeds.jsonl"))?;
    for line in lines.lines() {
        let seed: Value = serde_json::from_str(line)?;
        let draft: NoteDraft = serde_json::from_value(json!({
            "title": seed["title"], "body": seed["body"], "kind": seed["kind"],
            "state": seed["state"], "reveal": seed["reveal"], "ai": seed["ai"],
        }))?;
        let scope = match seed["scope_hint"].as_str() {
            Some("chapter") => NoteScopeDraft::Chapter {
                document_id: chapter,
            },
            Some("book") => NoteScopeDraft::Book { book_id: None },
            Some("second_sentence_match") => {
                let buffer = buffer(&project)?;
                let at = buffer.text.rfind(sentence).ok_or("no sentence")?;
                let start = buffer.text[..at].encode_utf16().count();
                let end = start + sentence.encode_utf16().count();
                NoteScopeDraft::Passage {
                    buffer,
                    selection_utf16: ByteRange { start, end },
                }
            }
            _ => NoteScopeDraft::Free,
        };
        project.create_note(
            Uuid::new_v4(),
            NoteDraft {
                scope: Some(scope),
                ..draft
            },
        )?;
    }
    let notes = lines.lines().count();
    println!(
        "{}",
        json!({"notes": notes, "seconds": started.elapsed().as_secs_f64()})
    );
    Ok(())
}

/// The middle and the 95th of 100 times, in milliseconds.
fn spread(mut times: Vec<f64>) -> Value {
    times.sort_by(f64::total_cmp);
    let at = |part: f64| times[((times.len() - 1) as f64 * part).round() as usize];
    json!({"p50": at(0.5), "p95": at(0.95)})
}

fn time(root: &Path, repeats: usize) -> Done {
    let timed = |run: &mut dyn FnMut() -> Done| -> Done<f64> {
        let started = Instant::now();
        run()?;
        Ok(started.elapsed().as_secs_f64() * 1000.0)
    };
    let many = |run: &mut dyn FnMut() -> Done| -> Done<Value> {
        let times = (0..repeats.max(1)).map(|_| timed(run));
        Ok(spread(times.collect::<Done<_>>()?))
    };
    let project = Project::open(root)?;
    let mut bytes = 0;
    let mut list = || -> Done {
        bytes = serde_json::to_vec(&project.notebook()?)?.len();
        Ok(())
    };
    let first = timed(&mut list)?;
    let listed = many(&mut list)?;
    let open = buffer(&project)?;
    let place = many(&mut || Ok(project.place_notes(&open).map(drop)?))?;
    let draft = |body: String| -> Done<NoteDraft> {
        Ok(serde_json::from_value(
            json!({"body": body, "scope": {"kind": "free"}}),
        )?)
    };
    let mut note = project.create_note(Uuid::new_v4(), draft("Mesure.".into())?)?;
    let mut turn = 0;
    let update = many(&mut || {
        turn += 1;
        note = project.update_note(&note.reference(), draft(format!("Mesure {turn}."))?)?;
        Ok(())
    })?;
    project.delete_note(&note.reference())?;
    println!(
        "{}",
        json!({"repeats": repeats, "list_first_ms": first, "list_ms": listed, "list_bytes": bytes, "place_ms": place, "update_ms": update})
    );
    Ok(())
}
