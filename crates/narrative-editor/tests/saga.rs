//! A saga in the editor: one Story Bible, several books that each count from one.

use narrative_editor::{
    Editor, EditorialReviewRequest, PassageConnection,
    research::{available_tools, call_research_tool},
};
use narrative_project::Project;
use narrative_providers::ToolCall;
use serde_json::{Value, json};
use std::{fs, path::PathBuf};
use uuid::Uuid;

struct Saga {
    scratch: tempfile::TempDir,
    editor: Editor,
    books: Vec<Uuid>,
}

impl Saga {
    fn new() -> Self {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().join("Les Écluses");
        Project::init_saga(
            &root,
            "fr-FR".parse().unwrap(),
            "***".into(),
            &["L'arrivée".into(), "La crue".into(), "Le large".into()],
        )
        .unwrap();
        let editor = Editor::open(&root).unwrap();
        let books = editor
            .workspace()
            .unwrap()
            .books
            .iter()
            .map(|book| book.id)
            .collect();
        let saga = Self {
            scratch,
            editor,
            books,
        };
        saga.import(0, "01.md", "# Le quai\n\nMaëlle attend le passeur.\n");
        saga.import(0, "02.md", "# La nuit\n\nLe passeur dort.\n");
        saga.import(1, "01.md", "# La pluie\n\nMaëlle rame seule.\n");
        saga.import(2, "01.md", "# La mer\n\nLe passeur appelle Maëlle.\n");
        saga
    }

    fn root(&self) -> PathBuf {
        self.scratch.path().join("Les Écluses")
    }

    fn import(&self, book: usize, name: &str, text: &str) {
        let path = self.scratch.path().join(name);
        fs::write(&path, text).unwrap();
        self.editor.import(Some(self.books[book]), &[path]).unwrap();
    }

    fn view(&self, book: usize) -> Project {
        Project::open(&self.root())
            .unwrap()
            .book(self.books[book])
            .unwrap()
    }
}

fn call(project: &Project, name: &str, arguments: Value) -> Value {
    let result = call_research_tool(
        project,
        &ToolCall {
            id: "call".into(),
            name: name.into(),
            arguments: arguments.to_string(),
        },
    );
    serde_json::from_str(&result.text).unwrap()
}

#[test]
fn each_book_has_its_chapters_its_counts_and_its_summaries() {
    let saga = Saga::new();
    let workspace = serde_json::to_value(saga.editor.workspace().unwrap()).unwrap();
    assert_eq!(workspace["books"][1]["title"], "La crue");
    assert_eq!(workspace["chapters"][2]["book"], json!(saga.books[1]));
    assert_eq!(workspace["chapters"][2]["file_name"], "La crue/01.md");

    let words = |book| {
        let counts = saga.editor.manuscript_statistics(book, None).unwrap();
        (counts.chapter_count, counts.book.words)
    };
    let each: Vec<_> = saga.books.iter().map(|book| words(Some(*book))).collect();
    assert_eq!(
        each.iter().map(|count| count.0).collect::<Vec<_>>(),
        [2, 1, 1]
    );
    let total = words(None);
    assert_eq!(total.0, 4);
    assert_eq!(total.1, each.iter().map(|count| count.1).sum::<usize>());

    let simulation = PassageConnection::Simulation;
    let plan = |chapter| {
        saga.editor
            .preview_chapter_summaries(&simulation, Some(saga.books[1]), chapter)
    };
    assert_eq!(plan(None).unwrap().chapters, [1]);
    assert!(plan(Some(2)).is_err());

    // A new book is there at once, and a chapter goes where the author asked.
    let workspace = saga.editor.add_book("L'hiver", "").unwrap();
    let added = workspace.books[3].id;
    let id = Uuid::new_v4();
    let chapter = saga
        .editor
        .create_blank_chapter(Some(added), id, "01.md")
        .unwrap();
    assert_eq!(chapter.file_name, "L'hiver/01.md");
    let saved = saga
        .editor
        .save(&chapter.binding, "Maëlle dort.\n")
        .unwrap();
    let renamed = saga
        .editor
        .rename_chapter(&saved.binding, "L'hiver/01.md", "Le gel.md")
        .unwrap();
    assert_eq!(renamed.file_name, "L'hiver/Le gel.md");
    assert!(
        saga.editor
            .create_blank_chapter(None, Uuid::new_v4(), "05.md")
            .is_err()
    );

    let workspace = saga.editor.rename_book(added, "L'hiver", "Le gel").unwrap();
    assert_eq!(workspace.books[3].title, "Le gel");
    let workspace = saga.editor.move_book(added, 1).unwrap();
    assert_eq!(workspace.books[0].id, added);
    assert_eq!(workspace.chapters[0].document_id, id);
}

/// Reading as far as a scene takes the books before it, and none after.
#[test]
fn a_request_kept_to_its_scene_never_reads_a_later_book() {
    let saga = Saga::new();
    let chapters = saga.editor.workspace().unwrap().chapters;
    let chapter = saga.editor.chapter(chapters[2].document_id).unwrap();
    let ask = |context: Value| {
        let turn = serde_json::from_value(json!({"kind": "ask", "binding": chapter.binding,
            "scope": {"kind": "chapter"}, "question": "Qui rame ?", "book": true,
            "research": true, "context": context}))
        .unwrap();
        let plan = saga
            .editor
            .preview_editorial_review(&turn, &PassageConnection::Simulation);
        serde_json::to_value(plan.unwrap()).unwrap()
    };
    let titles = |plan: &Value| -> Vec<String> {
        let books = plan["research"]["books"].as_array().unwrap().iter();
        books
            .map(|book| book["title"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(
        titles(&ask(json!({}))),
        ["L'arrivée", "La crue", "Le large"]
    );
    let here = ask(json!({"reading": "here"}));
    assert_eq!(titles(&here), ["L'arrivée", "La crue"]);
    assert!(!here.to_string().contains("Le large"));
}

#[test]
fn a_second_book_leaves_the_open_chapter_of_the_first_as_it_was() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().join("Seul");
    let editor = Editor::create(&root, "fr-FR".parse().unwrap()).unwrap();
    let path = scratch.path().join("01.md");
    fs::write(&path, "Maëlle attend.\n").unwrap();
    let workspace = editor.import(None, &[path]).unwrap();
    assert!(workspace.books.is_empty());
    let id = workspace.chapters[0].document_id;
    let open = editor.chapter(id).unwrap();
    editor.watch_disk(None, None).unwrap();

    let workspace = editor.add_book("Tome 2", "Tome 1").unwrap();
    let titles: Vec<_> = workspace.books.iter().map(|book| &book.title).collect();
    assert_eq!(titles, ["Tome 1", "Tome 2"]);
    assert_eq!(workspace.chapters[0].file_name, "Tome 1/01.md");
    assert_eq!(workspace.chapters[0].document_id, id);
    // What was typed meanwhile is saved where the chapter is now.
    editor.save(&open.binding, "Maëlle part.\n").unwrap();
    let saved = fs::read_to_string(root.join("manuscript/Tome 1/01.md")).unwrap();
    assert_eq!(saved, "Maëlle part.\n");
    assert!(!root.join("manuscript/01.md").exists());
    // The files in the folder of the new book are found at once.
    fs::write(root.join("manuscript/Tome 2/01.md"), "Maëlle revient.\n").unwrap();
    editor.watch_disk(None, None).unwrap();
    editor.watch_disk(None, None).unwrap();
    assert_eq!(editor.workspace().unwrap().chapters.len(), 2);
}

#[test]
fn an_image_is_looked_up_beside_its_chapter() {
    let saga = Saga::new();
    let png = b"\x89PNG\r\n\x1a\n0000";
    fs::write(saga.root().join("manuscript/La crue/plan.png"), png).unwrap();
    let chapters = saga.editor.workspace().unwrap().chapters;
    let shown = |chapter: usize| {
        saga.editor
            .markdown_preview(Some(chapters[chapter].document_id), "![Plan](plan.png)")
            .unwrap()
            .contains("data:image/png")
    };
    assert!(shown(2));
    assert!(!shown(0));
}

#[test]
fn the_tools_read_the_open_book_and_any_other_by_its_number() {
    let saga = Saga::new();
    let open = saga.view(1);
    assert!(
        available_tools(&open)
            .iter()
            .all(|tool| tool.parameters["properties"]["book"]["maximum"] == 3)
    );
    let outline = call(&open, "list_chapters", json!({}));
    assert_eq!(
        outline["chapters"],
        json!([{"chapter": 1, "title": "La pluie", "scenes": [{"scene": 1, "title": "La pluie"}]}])
    );
    // Its own number means the open book too.
    assert_eq!(call(&open, "list_chapters", json!({"book": 2})), outline);
    let last = call(
        &open,
        "read_scene",
        json!({"chapter": 1, "scene": 1, "book": 3}),
    );
    assert!(last["text"].as_str().unwrap().contains("appelle Maëlle"));

    let found = call(&open, "search_manuscript", json!({"query": "maëlle"}));
    assert_eq!(found["occurrences"], 1);
    assert_eq!(found["hits"][0]["chapter"], 1);
    assert_eq!(
        found["other_books"],
        json!([{"book": 1, "occurrences": 1}, {"book": 3, "occurrences": 1}])
    );
    // What only another book says comes at once, from the open book or from one it names.
    for arguments in [
        json!({"query": "appelle"}),
        json!({"query": "appelle", "book": 1}),
    ] {
        let found = call(&open, "search_manuscript", arguments);
        assert_eq!(found["occurrences"], 0);
        assert_eq!(
            found["other_books"],
            json!([{"book": 3, "occurrences": 1, "by_chapter": [{"chapter": 1, "count": 1}]}])
        );
        assert_eq!(
            (&found["hits"][0]["book"], &found["hits"][0]["chapter"]),
            (&json!(3), &json!(1))
        );
    }
    let near = call(
        &open,
        "search_manuscript",
        json!({"query": "les passeurs qui dorment"}),
    );
    assert_eq!(
        (&near["near"][0]["book"], &near["near"][0]["chapter"]),
        (&json!(1), &json!(2))
    );
    // The books share one index: reading one leaves the others in it.
    let first = saga.view(0);
    let found = call(
        &first,
        "search_manuscript",
        json!({"query": "passeur dort"}),
    );
    assert_eq!(
        (&found["hits"][0]["chapter"], &found["occurrences"]),
        (&json!(2), &json!(1))
    );
    let whole = Project::open(&saga.root()).unwrap();
    assert_eq!(narrative_index::refresh(&whole).unwrap(), 0);
    let hits = narrative_index::search(&whole, "appelle", 5).unwrap().hits;
    assert_eq!(hits[0].chapter, 4);

    // Without an open book, chapter numbers would mean nothing.
    let refused = call(&whole, "list_chapters", json!({}));
    assert!(refused["error"].as_str().unwrap().contains("from 1 to 3"));
    let named = call(&whole, "list_chapters", json!({"book": 1}));
    assert_eq!(named["chapters"].as_array().unwrap().len(), 2);
}

#[test]
fn a_request_works_in_the_book_of_its_chapter() {
    let saga = Saga::new();
    let chapters = saga.editor.workspace().unwrap().chapters;
    let binding = saga
        .editor
        .chapter(chapters[2].document_id)
        .unwrap()
        .binding;
    let preview = |turn: Value| -> Value {
        let turn = serde_json::from_value(turn).unwrap();
        let preview = saga
            .editor
            .preview_editorial_review(&turn, &PassageConnection::Simulation)
            .unwrap();
        serde_json::to_value(preview).unwrap()
    };
    let asked = preview(json!({
        "kind": "ask", "binding": binding, "scope": {"kind": "chapter"},
        "question": "Où est le passeur ?", "book": true, "research": true,
    }));
    let plan = &asked["research"];
    assert_eq!(plan["supplied"], json!([1]));
    assert_eq!(plan["books"][1]["title"], "La crue");
    assert_eq!(plan["books"][1]["open"], true);
    assert!(plan["books"][0].get("open").is_none());

    let read = preview(json!({
        "kind": "interpret", "binding": binding, "scope": {"kind": "chapter"},
        "instruction": "Relis ce chapitre",
    }));
    let context = read["context"].to_string();
    assert!(context.contains("Open chapter: 1 of 1"), "{context}");
    assert!(!context.contains("La crue/"));

    let history = saga
        .editor
        .editorial_review(
            serde_json::from_value::<EditorialReviewRequest>(
                json!({"operation": "history", "document_id": binding.document_id}),
            )
            .unwrap(),
        )
        .unwrap();
    assert_eq!(history, json!([]));
}
