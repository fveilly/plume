use super::*;
use crate::analysis::{FoundName, FoundTrait, NameKind, TraitKind};
use narrative_project::canon::EventState;
use std::sync::OnceLock;

fn scene(text: &str) -> SceneText {
    let mut start = 0;
    let paragraphs = text.split("\n\n").map(|text| {
        let end = start + text.len();
        let range = ByteRange { start, end };
        start = end + 2;
        range
    });
    SceneText {
        bare: OnceLock::new(),
        paragraphs: paragraphs.collect(),
        text: text.into(),
    }
}

fn found(scene: &SceneText, quote: &str) -> ByteRange {
    scene.locate(None, quote).unwrap()
}

fn event(scene: &SceneText, title: &str, quote: &str, after: &[usize]) -> FoundEvent {
    FoundEvent {
        title: title.into(),
        state: EventState::Occurred,
        who: vec!["Nora".into()],
        after: after.to_vec(),
        recalled: false,
        date: None,
        changes: Vec::new(),
        evidence: found(scene, quote),
    }
}

const BEFORE: &str = "Nora entre dans la gare avec sa valise, et personne ne la remarque.\n\nElle prend le registre.\n\nLe chef de gare dort sur sa chaise depuis le départ du dernier train.\n\nElle sort par la porte du fond, qui donne sur les voies.\n\nIl pleut sur les quais, et la nuit tombe déjà.";

fn known(scene: &SceneText) -> SceneAnalysis {
    SceneAnalysis {
        schema_version: Default::default(),
        scene_sha256: ContentHash::of(b"before"),
        prompt_version: 6,
        model: "fixture".into(),
        simulated: false,
        run_id: uuid::Uuid::new_v4(),
        time: None,
        names: ["Nora", "registre", "valise"]
            .map(|name| FoundName {
                name: name.into(),
                kind: NameKind::Object,
                evidence: scene.first(name),
            })
            .into(),
        events: vec![
            event(scene, "Nora entre", "Nora entre", &[]),
            event(scene, "Nora prend le registre", "prend le registre", &[0]),
            event(scene, "Nora sort", "Elle sort par la porte", &[1]),
        ],
        traits: vec![FoundTrait {
            subject: "chef de gare".into(),
            kind: TraitKind::Temper,
            value: "gros dormeur".into(),
            evidence: found(scene, "dort sur sa chaise"),
        }],
        dropped: 0,
    }
}

fn update(now: &SceneText) -> Option<Carried> {
    let before = scene(BEFORE);
    carry(&known(&before), &before, now, &ContentHash::of(b"now"))
}

fn titles(events: &[FoundEvent]) -> Vec<(&str, &[usize])> {
    let events = events.iter();
    events
        .map(|it| (it.title.as_str(), &it.after[..]))
        .collect()
}

#[test]
fn a_change_of_marks_alone_keeps_everything_in_place() {
    let now = scene(&BEFORE.replace(
        "Elle sort par la porte du fond",
        "— Élle  sort, par la *porte* du fond",
    ));
    let carried = update(&now).unwrap();
    assert!(carried.changed.is_empty());
    assert_eq!(carried.kept.scene_sha256, ContentHash::of(b"now"));
    assert_eq!(carried.kept.names.len(), 3);
    let quote = carried.kept.events[2].evidence.slice(&now.text);
    assert_eq!(quote, Some("Élle  sort, par la *porte"));
}

#[test]
fn only_a_changed_paragraph_is_read_with_what_comes_before_it() {
    let now = BEFORE.replace("Elle prend le registre.", "Elle laisse la valise à Odile.");
    let now = scene(&format!("Un mot de plus.\n\n{now}"));
    let carried = update(&now).unwrap();
    assert_eq!(carried.changed, BTreeSet::from([0, 2]));
    // What was found in the old paragraph is gone, and the order goes around it.
    assert_eq!(
        titles(&carried.kept.events),
        [("Nora entre", &[][..]), ("Nora sort", &[0])]
    );
    assert_eq!(
        carried.kept.events[1].evidence.slice(&now.text),
        Some("Elle sort par la porte")
    );
    let names: Vec<_> = carried.kept.names.iter().map(|it| &it.name).collect();
    assert_eq!(names, ["Nora", "valise"]);

    let known = ["Odile Marchand".to_owned(), "Basile".to_owned()];
    let prompt = carried.prompt(&now, &known);
    let lines: Vec<_> = prompt.lines().collect();
    assert_eq!(lines[0], "Known names: Nora; valise; Odile Marchand");
    assert_eq!(lines[2], "[1] Un mot de plus.");
    assert!(lines[3].starts_with("[2] (context) Nora entre"));
    assert_eq!(lines[4], "[3] Elle laisse la valise à Odile.");
    assert!(lines[5].starts_with("[4] (context) Le chef de gare"));
    assert_eq!(lines[7], "Report only what these say: [1], [3]");
    assert_eq!(lines.len(), 8);
}

#[test]
fn what_the_changed_paragraph_says_takes_its_place_among_the_rest() {
    let now = scene(&BEFORE.replace("Elle prend le registre.", "Elle laisse la valise à Odile."));
    let carried = update(&now).unwrap();
    let found = Found {
        time: None,
        names: ["Odile", "gare"]
            .map(|name| FoundName {
                name: name.into(),
                kind: NameKind::Character,
                evidence: now.first(name),
            })
            .into(),
        events: vec![
            // The context around the paragraph is not read again.
            event(&now, "Nora arrive", "entre dans la gare", &[]),
            event(&now, "Nora laisse la valise", "laisse la valise", &[0]),
        ],
        traits: Vec::new(),
        dropped: 1,
    };
    let analysis = carried.complete(found, &now);
    assert_eq!(
        titles(&analysis.events),
        [
            ("Nora entre", &[][..]),
            ("Nora laisse la valise", &[0]),
            ("Nora sort", &[0, 1]),
        ]
    );
    let names: Vec<_> = analysis.names.iter().map(|it| &it.name).collect();
    assert_eq!(names, ["Nora", "valise", "Odile"]);
    assert_eq!((analysis.traits.len(), analysis.dropped), (1, 1));
}

#[test]
fn a_paragraph_taken_out_needs_no_reading_and_a_rewritten_scene_needs_a_whole_one() {
    let carried = update(&scene(&BEFORE.replace("Elle prend le registre.\n\n", ""))).unwrap();
    assert!(carried.changed.is_empty());
    assert_eq!(carried.kept.events.len(), 2);
    let half = BEFORE.replace(
        "sort par la porte du fond",
        "saute par la fenêtre du bureau",
    );
    let half = half.replace("dort sur sa chaise", "ronfle sur son banc");
    assert!(update(&scene(&half)).is_none());
}
