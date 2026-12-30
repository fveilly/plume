use narrative_core::{ByteRange, ContentHash};
use narrative_editor::{
    Editor, EditorialReviewRequest, EditorialTurn, OpenAiPlan, PassageConnection,
};
use narrative_project::{Project, RevisionBinding, SceneLayoutEdit};
use narrative_workflows::editorial_review::{Assessment, ReviewScope, Target};
use serde_json::{Value, json};
use std::{fs, path::PathBuf};
use uuid::Uuid;

const LONG_CHAPTER: &str = include_str!("../../../fixtures/desktop/the-lantern-watch.md");
const SCENES: &str = "\u{feff}# Gare\r\n\r\n🦊 Maëlle ferme le guichet.\r\n\r\n***\r\n\r\nLe porteur traverse la quai.\r\n\r\nLe vent vent tombe.\r\n";

struct Book {
    _scratch: tempfile::TempDir,
    root: PathBuf,
    document: Uuid,
}

impl Book {
    fn new(source: &str) -> Self {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().join("book");
        let project = Project::init(&root, "fr-FR".parse().unwrap(), "***".into()).unwrap();
        let file = scratch.path().join("chapter.md");
        fs::write(&file, source).unwrap();
        project.import(&file).unwrap();
        let document = project.chapter(1).unwrap().chapter().document_id;
        Self {
            _scratch: scratch,
            root,
            document,
        }
    }

    fn editor(&self) -> Editor {
        Editor::open(&self.root).unwrap()
    }
}

fn turn(binding: &narrative_editor::ChapterBinding, scope: Value, refresh: bool) -> EditorialTurn {
    serde_json::from_value(json!({"kind":"evaluate","binding": binding,
        "scope":scope, "focus":null, "refresh":refresh}))
    .unwrap()
}

fn preview(editor: &Editor, turn: &EditorialTurn, connection: &PassageConnection) -> Value {
    serde_json::to_value(editor.preview_editorial_review(turn, connection).unwrap()).unwrap()
}

async fn run(editor: &Editor, turn: &EditorialTurn, plan: &Value) -> Value {
    editor
        .run_editorial_review(
            turn,
            &PassageConnection::Simulation,
            serde_json::from_value(plan["run_id"].clone()).unwrap(),
            &serde_json::from_value(plan["approval"].clone()).unwrap(),
        )
        .await
        .unwrap()
}

#[tokio::test]
async fn chapter_review_preserves_bytes_and_reopens_a_cached_report_and_discussion() {
    let book = Book::new(LONG_CHAPTER);
    let editor = book.editor();
    let chapter = editor.chapter(book.document).unwrap();
    let evaluate = turn(&chapter.binding, json!({"kind":"chapter"}), false);
    let plan = preview(&editor, &evaluate, &PassageConnection::Simulation);
    assert!(plan["cached"].is_null());
    let result = run(&editor, &evaluate, &plan).await;
    let review = &result["review"];
    assert_eq!(review["assessment"]["global_score"], 76);
    assert_eq!(review["assessment"]["complete"], false);
    assert_eq!(review["scope"]["range"]["end"], LONG_CHAPTER.len());
    assert_eq!(review["configuration"]["route"]["provider"], "mock");
    let item = &review["assessment"]["recommendations"][0];
    let anchor: ByteRange =
        serde_json::from_value(item["references"][0]["source"]["byte_range"].clone()).unwrap();
    assert_eq!(
        anchor.slice(LONG_CHAPTER),
        item["references"][0]["quote"].as_str()
    );
    let question: EditorialTurn =
        serde_json::from_value(json!({"kind":"discuss", "review": review["id"],
        "recommendation": item["id"], "question": "Le rythme lent est intentionnel."}))
        .unwrap();
    let discussion = run(
        &editor,
        &question,
        &preview(&editor, &question, &PassageConnection::Simulation),
    )
    .await;
    assert_eq!(discussion["review"]["assessment"], review["assessment"]);
    assert_eq!(
        discussion["review"]["discussions"][0]["response"]["conclusion"],
        "reconsidered"
    );
    let reopened = book.editor();
    let cache = preview(&reopened, &evaluate, &PassageConnection::Simulation);
    assert_eq!(cache["cached"]["review"], discussion["review"]);
    assert_eq!(cache["cached"]["cached"], true);
    let history = reopened
        .editorial_review(EditorialReviewRequest::History {
            document_id: book.document,
        })
        .unwrap();
    assert_eq!(history.as_array().unwrap().len(), 1);
    assert_eq!(reopened.chapter(book.document).unwrap().text, LONG_CHAPTER);
    let refused = reopened
        .run_editorial_review(
            &evaluate,
            &PassageConnection::Simulation,
            serde_json::from_value(plan["run_id"].clone()).unwrap(),
            &serde_json::from_value(plan["approval"].clone()).unwrap(),
        )
        .await;
    assert!(refused.is_err(), "an approved run must dispatch only once");
}

#[tokio::test]
async fn exact_scope_revisions_comparison_and_route_approval() {
    let book = Book::new(SCENES);
    let editor = book.editor();
    let chapter = editor.chapter(book.document).unwrap();
    let whole = turn(&chapter.binding, json!({"kind":"chapter"}), false);
    let selection = turn(
        &chapter.binding,
        json!({
            "kind":"selection","scene_id":null,
            "selection_utf16":{"start":8,"end":36}
        }),
        false,
    );
    let selected = preview(&editor, &selection, &PassageConnection::Simulation);
    let selection_result = run(&editor, &selection, &selected).await;
    let scoped: ByteRange =
        serde_json::from_value(selection_result["review"]["scope"]["range"].clone()).unwrap();
    let visible = SCENES.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let expected = String::from_utf16(&visible.encode_utf16().collect::<Vec<_>>()[8..36]).unwrap();
    assert_eq!(
        scoped.slice(SCENES).unwrap().replace("\r\n", "\n"),
        expected
    );
    let scene = turn(
        &chapter.binding,
        json!({"kind":"scene","scene_id":chapter.scenes[1].id}),
        false,
    );
    let scene_plan = preview(&editor, &scene, &PassageConnection::Simulation);
    assert_eq!(
        scene_plan["context"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["role"] == "selection")
            .unwrap()["text"],
        chapter.scenes[1].byte_range.slice(SCENES).unwrap()
    );
    let metered = PassageConnection::OpenAi(OpenAiPlan {
        model: "test-model".into(),
        context_window: 8192,
        max_output_tokens: 1024,
        effort: None,
    });
    let paid_plan = preview(&editor, &whole, &metered);
    assert_eq!(paid_plan["route"]["billing_mode"], "metered_api");
    let paid_id = serde_json::from_value(paid_plan["run_id"].clone()).unwrap();
    let rejected = editor
        .run_editorial_review(
            &scene,
            &metered,
            paid_id,
            &serde_json::from_value(paid_plan["approval"].clone()).unwrap(),
        )
        .await;
    assert!(rejected.is_err());
    let project = Project::open(&book.root).unwrap();
    assert!(project.provider_attempt(paid_id, 1).unwrap().is_none());
    let first = run(
        &editor,
        &whole,
        &preview(&editor, &whole, &PassageConnection::Simulation),
    )
    .await;
    project
        .edit_scene_layout(
            1,
            chapter.binding.revision_id,
            SceneLayoutEdit::SplitBefore(chapter.scenes[1].blocks[1].id),
        )
        .unwrap();
    let next = editor.chapter(book.document).unwrap();
    let updated = turn(&next.binding, json!({"kind":"chapter"}), false);
    let next_plan = preview(&editor, &updated, &PassageConnection::Simulation);
    assert!(next_plan["cached"].is_null());
    let second = run(&editor, &updated, &next_plan).await;
    let id = |result: &Value| serde_json::from_value(result["review"]["id"].clone()).unwrap();
    let older = editor
        .editorial_review(EditorialReviewRequest::Show {
            id: id(&first),
            compare_to: None,
        })
        .unwrap();
    assert_eq!(older["current"], false);
    let comparison = |compare_to| {
        editor
            .editorial_review(EditorialReviewRequest::Show {
                id: id(&second),
                compare_to: Some(compare_to),
            })
            .unwrap()
    };
    assert_eq!(comparison(id(&first))["comparison"]["compatible"], true);
    assert_eq!(
        comparison(id(&selection_result))["comparison"]["compatible"],
        false
    );
    assert_eq!(
        next.binding.revision_sha256,
        chapter.binding.revision_sha256
    );
}

#[test]
fn rubric_rejects_malformed_scores_deduplicates_and_preserves_partial_coverage() {
    let book = Book::new(SCENES);
    let project = Project::open(&book.root).unwrap();
    let chapter = project.chapter(1).unwrap();
    let scope = ReviewScope {
        source: RevisionBinding::new(book.document, chapter.revision()),
        target: Target::Chapter,
        range: (0..SCENES.len()).into(),
    };
    let suggestion = |title, priority, detail, quotes: Vec<&str>| {
        json!({"title":title,"priority":priority,"category":"style",
        "summary":"Clarify the image.", "detail":detail, "direction":null, "quotes":quotes})
    };
    let mut reply = json!({"schema_version":1,"overall":"Partial opinion.","strengths":["Clear voice."],
        "categories":[{"category":"style","status":"evaluated","score":81,"reason":"Clear prose."},
            {"category":"dialogue","status":"not_applicable","reason":"No dialogue."},
            {"category":"character","status":"evaluated","score":62,"reason":"A visible point of view."}],
        "recommendations":[suggestion("Opening image","low","Another approach.",vec!["Le vent", "missing"]),
            suggestion("Clarify the image","high","The image sets expectations.",vec!["Maëlle ferme le guichet."])]});
    let assessment = Assessment::parse(&reply.to_string(), &scope, &chapter).unwrap();
    assert_eq!(assessment.global_score, Some(73));
    assert!(!assessment.complete);
    assert_eq!(assessment.categories.len(), 6);
    assert_eq!(assessment.recommendations.len(), 1);
    assert_eq!(assessment.recommendations[0].title, "Clarify the image");
    assert_eq!(
        assessment.recommendations[0].other_perspectives,
        ["Another approach."]
    );
    assert_eq!(assessment.recommendations[0].references.len(), 2);
    assert_eq!(assessment.recommendations[0].unverified_references, 1);
    reply["categories"][0]["recommendation_note"] = json!("Extra provider note.");
    reply["recommendations"][1]["note"] = json!("Extra provider note.");
    reply["model_comment"] = json!("Extra provider note.");
    let tolerant = Assessment::parse(&reply.to_string(), &scope, &chapter).unwrap();
    assert_eq!(tolerant.global_score, Some(73));
    assert_eq!(tolerant.recommendations.len(), 1);
    reply["global_score"] = json!(100);
    assert!(Assessment::parse(&reply.to_string(), &scope, &chapter).is_err());
    reply.as_object_mut().unwrap().remove("global_score");
    reply["categories"][1]["score"] = json!(40);
    assert!(Assessment::parse(&reply.to_string(), &scope, &chapter).is_err());
    reply["categories"] = json!([]);
    assert_eq!(
        Assessment::parse(&reply.to_string(), &scope, &chapter)
            .unwrap()
            .global_score,
        None
    );
}

#[tokio::test]
async fn missing_perspective_is_visible_and_invalid_or_stale_approval_does_not_dispatch() {
    let book = Book::new(SCENES);
    let dir = book.root.join("specialists");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("editorial.stylist.json"), "{}").unwrap();
    let editor = book.editor();
    let chapter = editor.chapter(book.document).unwrap();
    let evaluate = turn(&chapter.binding, json!({"kind":"chapter"}), false);
    let plan = preview(&editor, &evaluate, &PassageConnection::Simulation);
    let run_id = serde_json::from_value(plan["run_id"].clone()).unwrap();
    assert!(
        editor
            .run_editorial_review(
                &evaluate,
                &PassageConnection::Simulation,
                run_id,
                &ContentHash::of(b"wrong approval")
            )
            .await
            .is_err()
    );
    let project = Project::open(&book.root).unwrap();
    assert!(project.provider_attempt(run_id, 1).unwrap().is_none());
    let report = run(&editor, &evaluate, &plan).await;
    assert_eq!(
        report["review"]["configuration"]["unavailable_roles"],
        json!(["editorial.stylist"])
    );
    assert!(
        report["review"]["configuration"]["roles"]
            .as_array()
            .unwrap()
            .iter()
            .any(|role| role["id"] == "editorial.literary_editor")
    );
}

#[test]
fn opting_into_canon_only_discloses_approved_records_at_the_reader_cutoff() {
    let book = Book::new(SCENES);
    let project = Project::open(&book.root).unwrap();
    let chapter = project.chapter(1).unwrap();
    let revision = chapter.revision();
    let source = revision.source_ref(book.document, &revision.scenes[0].blocks[0]);
    let early = project.canon_scene(1, 1).unwrap();
    let late = project.canon_scene(1, 2).unwrap();
    let event =
        |name, visibility, approve| {
            let file = book.root.join("canon-test.json");
            fs::write(&file, json!({
            "schema_version": 1, "entry": {"kind": "event", "state": "occurred", "title": name},
            "authority": "manuscript", "story_time": {"kind": "exact", "tick": 1},
            "visibility": visibility, "evidence":[source],
        }).to_string()).unwrap();
            let candidate = project.propose_canon(&file, None, "Author").unwrap();
            if approve {
                project
                    .review_canon(candidate.id, &candidate.revision, "Author", true)
                    .unwrap();
            }
        };
    event(
        "Public fact",
        json!({"kind":"disclosed","reader_from":early}),
        true,
    );
    event("Secret note", json!({"kind":"author_only"}), true);
    event(
        "Later reveal",
        json!({"kind":"disclosed","reader_from":late}),
        true,
    );
    event(
        "Unapproved candidate",
        json!({"kind":"disclosed","reader_from":early}),
        false,
    );
    let editor = book.editor();
    let binding = editor.chapter(book.document).unwrap().binding;
    let default = turn(&binding, json!({"kind":"chapter"}), false);
    let plan = preview(&editor, &default, &PassageConnection::Simulation);
    assert!(!plan["context"].to_string().contains("Public fact"));
    let opt_in = serde_json::from_value(json!({"kind":"evaluate","binding": binding,
        "scope":{"kind":"chapter"}, "focus":null, "refresh":false,"include_canon":true}))
    .unwrap();
    let planned = preview(&editor, &opt_in, &PassageConnection::Simulation);
    let text = planned["context"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["role"] == "story_bible")
        .unwrap()["text"]
        .as_str()
        .unwrap();
    assert!(text.contains("Public fact"));
    assert!(!text.contains("Secret note"));
    assert!(!text.contains("Later reveal"));
    assert!(!text.contains("Unapproved candidate"));
}
