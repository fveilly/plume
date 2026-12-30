use super::*;

const SCENE: &str = "Le soir, Camille range l’horloge.\n\nNora entre. « Tu l'as gardée… »\n\nCamille ment. Nora entre dans le salon.";

fn scene() -> SceneText {
    let mut start = 0;
    let paragraphs = SCENE
        .split("\n\n")
        .map(|text| {
            let range = ByteRange {
                start,
                end: start + text.len(),
            };
            start = range.end + 2;
            range
        })
        .collect();
    SceneText {
        bare: OnceLock::new(),
        text: SCENE.into(),
        paragraphs,
    }
}

fn text(range: ByteRange) -> &'static str {
    range.slice(SCENE).unwrap()
}

#[test]
fn a_quote_is_found_despite_straightened_marks_and_never_guessed() {
    let scene = scene();
    let found = scene.locate(Some(1), "range l'horloge").unwrap();
    assert_eq!(text(found), "range l’horloge");
    let found = scene.locate(Some(2), "\"Tu l’as gardée...\"");
    assert_eq!(found, None, "the inner spaces differ");
    let found = scene.locate(Some(2), "Tu l’as gardée...").unwrap();
    assert_eq!(text(found), "Tu l'as gardée…");
    // The paragraph settles a repeated quote. Without it, neither place is chosen.
    let found = scene.locate(Some(3), "Nora entre").unwrap();
    assert!(found.start > SCENE.find("ment").unwrap());
    assert_eq!(scene.locate(None, "Nora entre"), None);
    assert_eq!(
        scene.locate(Some(9), "Camille ment").map(text),
        Some("Camille ment")
    );
    assert_eq!(scene.locate(Some(1), "Camille dort"), None);
    assert_eq!(scene.locate(Some(1), " … "), None);
    assert_eq!(scene.first("Cam"), None);
    assert_eq!(scene.first("nora"), None);
}

#[test]
fn a_quote_that_goes_wrong_on_the_way_keeps_its_beginning() {
    let line = "Camille quitta la salle sans serrer la main de personne, et Nora resta.";
    let scene = SceneText {
        bare: OnceLock::new(),
        text: format!("{line}\n\n{line}"),
        paragraphs: vec![
            ByteRange {
                start: 0,
                end: line.len(),
            },
            ByteRange {
                start: line.len() + 2,
                end: line.len() * 2 + 2,
            },
        ],
    };
    let said = |quote: &str, paragraph| {
        let found = scene.locate(paragraph, quote)?;
        found.slice(&scene.text).map(str::to_owned)
    };
    let garbled = "quitta la salle sans serrer la hand de personne";
    let kept = Some("quitta la salle sans serrer la".to_owned());
    assert_eq!(said(garbled, Some(1)), kept);
    // Nothing says which paragraph it is, or too little of it is right.
    assert_eq!(said(garbled, None), None);
    assert_eq!(said("quitta la salle avec Nora", Some(1)), None);
    let invented = "quitta la salle sans jamais dire à Nora pourquoi il partait";
    assert_eq!(said(invented, Some(1)), None);
}

#[test]
fn a_reply_keeps_what_the_scene_supports_and_drops_the_rest() {
    let reply = json!({
        "names": [
            { "name": "Camille", "kind": "character" },
            { "name": "camille", "kind": "robot" },
            { "name": "Odile", "kind": "character" },
            { "name": "l'horloge", "kind": "object" },
        ],
        "time": { "relation": "later", "amount": 2, "unit": "hour", "paragraph": 1, "quote": "Le soir" },
        "events": [
            { "title": "Camille range l’horloge", "state": "occurred", "who": ["Camille", "Odile", "l'horloge"],
              "after": [3], "paragraph": 1, "quote": "Camille range",
              "changes": [
                { "subject": "l'horloge", "kind": "condition", "value": "rangée", "believed_by": null },
                { "subject": "Odile", "kind": "condition", "value": "triste" },
                { "subject": "Nora", "kind": "condition", "value": true, "believed_by": "Nora" },
                { "subject": "la Nora", "kind": "knowledge", "value": null },
                { "subject": "Nora", "kind": "humeur", "value": "gaie" },
                { "subject": "Une horloge", "kind": "holder", "value": "camille" },
              ] },
            { "title": "Odile part", "state": "occurred", "paragraph": 1, "quote": "Odile part" },
            { "title": "Camille ment", "state": "occurred", "who": null, "after": [1, 2, 3],
              "paragraph": 3, "quote": "Camille ment", "changes": null },
        ],
    });
    let reply = format!("Voici :\n```json\n{reply}\n```");
    let found = read_reply(&reply, &scene(), &[]).unwrap();
    let names: Vec<_> = found.names.iter().map(|name| name.name.as_str()).collect();
    assert_eq!(names, ["Camille", "horloge"]);
    let time = found.time.unwrap();
    assert_eq!(text(time.evidence), "Le soir");
    assert_eq!(
        time.delay,
        Some(Delay {
            amount: 2,
            unit: TimeUnit::Hour
        })
    );
    let titles: Vec<_> = found
        .events
        .iter()
        .map(|event| event.title.as_str())
        .collect();
    assert_eq!(titles, ["Camille range l’horloge", "Camille ment"]);
    let first = &found.events[0];
    assert_eq!(first.who, ["Camille"]);
    // The third event of the reply is the second one kept, and the order never loops.
    assert_eq!(first.after, [1]);
    assert!(found.events[1].after.is_empty());
    let changes: Vec<_> = first
        .changes
        .iter()
        .map(|change| (change.subject.as_str(), change.value.as_deref()))
        .collect();
    assert_eq!(
        changes,
        [
            ("horloge", Some("rangée")),
            ("Nora", Some("true")),
            ("horloge", Some("Camille")),
        ]
    );
    assert_eq!(first.changes[1].believed_by.as_deref(), Some("Nora"));
    // Two names, two participants, three changes, one event and three order links.
    assert_eq!(found.dropped, 11);

    // A trait that calls its subject `name`, like the list of names, still says whose it is.
    let found = read_reply(
        r#"{"names":[{"name":"Camille","kind":"character"}],"traits":[{"name":"Camille",
            "kind":"temper","value":"range l'horloge","paragraph":1,"quote":"Camille range"}]}"#,
        &scene(),
        &[],
    )
    .unwrap();
    assert_eq!((found.traits.len(), found.dropped), (1, 0));

    // A page of the bible settles the spelling of a name the scene does not write.
    let known = ["Odile".to_owned()];
    let found = read_reply(
        r#"{"names":[{"name":"odile","kind":"character"}]}"#,
        &scene(),
        &known,
    )
    .unwrap();
    assert_eq!(found.names[0].name, "Odile");
    assert_eq!(found.names[0].evidence, None);
    // A thing written with a capital is the one the scene writes without. A person is not.
    let found = read_reply(
        r#"{"names":[{"name":"Salon","kind":"character"},{"name":"Horloge","kind":"object"}],
            "events":[{"title":"Camille range l'horloge","state":"occurred","who":["Camille"],
            "changes":[{"subject":"Horloge","kind":"condition","value":"rangée"}],
            "paragraph":1,"quote":"Camille range"}]}"#,
        &scene(),
        &[],
    )
    .unwrap();
    assert_eq!(found.names.len(), 1);
    assert_eq!(found.names[0].name, "horloge");
    assert_eq!(found.events[0].changes[0].subject, "horloge");
    // What a change is about is found again when the model gave it another name.
    let found = read_reply(
        r#"{"names":[{"name":"Camille","kind":"character"},{"name":"Nora","kind":"character"}],
            "events":[{"title":"Camille range l'horloge","state":"occurred",
            "changes":[
                {"subject":"horloge en or de Nora","kind":"holder","value":"Camille"},
                {"subject":"poignet de Camille","kind":"condition","value":"cassé"},
                {"subject":"Nora's wrist","kind":"condition","value":"broken"},
                {"subject":"lettre de Nora","kind":"holder","value":"Camille"},
                {"subject":"lettre perdue","kind":"condition","value":"brûlée"}],
            "paragraph":1,"quote":"Camille range"}]}"#,
        &scene(),
        &[],
    )
    .unwrap();
    let changes = found.events[0].changes.iter();
    let changes: Vec<_> = changes
        .map(|change| (change.subject.as_str(), change.value.as_deref()))
        .collect();
    assert_eq!(
        changes,
        [
            ("horloge", Some("Camille")),
            ("Camille", Some("poignet cassé")),
            ("Nora", Some("wrist broken")),
        ]
    );
    assert_eq!(found.dropped, 2);
    assert!(read_reply("Je ne peux pas.", &scene(), &[]).is_none());
    assert!(read_reply(r#"{"events": [{"title": "coupé"#, &scene(), &[]).is_none());
}

#[test]
fn an_article_never_makes_a_second_name() {
    for name in ["La pendule", "pendule", "une Pendule"] {
        assert_eq!(name_key(name), "pendule");
    }
    assert_eq!(name_key("L’orange amère"), name_key("l'orange amère"));
    assert_eq!(bare_name("l’orange amère"), "orange amère");
    // A capital after the article belongs to the name.
    assert_eq!(bare_name("La Rochelle"), "La Rochelle");
    assert_eq!(bare_name("Lucie"), "Lucie");
    assert_eq!(bare_name("La"), "La");
}
