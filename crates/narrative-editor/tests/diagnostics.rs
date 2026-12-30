use narrative_editor::diagnostics::{Observation, ParagraphInput, Provider, Tier, spelling_prose};
use narrative_editor::{ChapterView, Editor, Error};
use narrative_project::{Project, RangeBuffer, SceneLayoutEdit};
use serde_json::{Value, json};
use std::{fs, path::PathBuf, time::Instant};
use uuid::Uuid;

const SOURCE: &str = "\u{feff}# Le quai\r\n\r\n🦊 Maëlle dit vite vite. Puis elle attend.\r\n\r\nLe port ferme ses grilles !\r\n\r\n***\r\n\r\nLe vent vent faiblit. `code code`\r\n";

struct Book {
    _temp: tempfile::TempDir,
    root: PathBuf,
    editor: Editor,
    id: Uuid,
}

impl Book {
    fn new(source: &str, locale: &str) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("station");
        let input = temp.path().join("Night.md");
        fs::write(&input, source).unwrap();
        let editor = Editor::create(&root, locale.parse().unwrap()).unwrap();
        let book = editor.import(None, &[input]).unwrap();
        Self {
            _temp: temp,
            root,
            editor,
            id: book.chapters[0].document_id,
        }
    }

    fn chapter(&self) -> ChapterView {
        self.editor.chapter(self.id).unwrap()
    }

    fn call(&self, input: Value) -> Result<Value, Error> {
        self.editor
            .diagnostics(serde_json::from_value(input).unwrap())
    }

    fn draft(&self, chapter: &ChapterView, text: &str) -> (Value, Value) {
        let buffer = buffer(chapter, text, None);
        let report = self
            .call(json!({"operation":"analyze", "input":{"source":"draft","buffer":buffer}}))
            .unwrap();
        (buffer, report)
    }

    fn scan(&self, scene: Option<Uuid>) -> Value {
        self.call(json!({"operation":"analyze","input":{"source":"saved","document_id":self.id,"scene_id":scene}})).unwrap()
    }
}

fn buffer(chapter: &ChapterView, text: &str, scene: Option<Uuid>) -> Value {
    json!({"saved":{"document_id":chapter.binding.document_id,"revision_id":chapter.binding.revision_id,
        "sha256":chapter.binding.revision_sha256},"scene_id":scene,"text":text})
}

fn find<'a>(report: &'a Value, rule: &str, original: &str) -> &'a Value {
    report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["rule"] == rule && item["original"] == original)
        .unwrap()
}

fn check_edit(
    book: &Book,
    operation: &str,
    buffer: &Value,
    report: &Value,
    finding: &Value,
) -> Result<Value, Error> {
    book.call(json!({"operation":operation,"buffer":buffer,"finding":finding["id"],"source_hash":report["source_hash"]}))
}

#[test]
fn spelling_dictionary_is_manuscript_local_and_survives_reopen() {
    let book = Book::new(SOURCE, "fr-FR");
    for word in ["Thaumique", "thaumique"] {
        book.call(json!({"operation":"add_spelling_word", "word":word}))
            .unwrap();
    }
    assert!(
        book.call(json!({"operation":"add_spelling_word", "word":"two words"}))
            .is_err()
    );
    let query = || serde_json::from_value(json!({"operation":"spelling_vocabulary"})).unwrap();
    let reopened = Editor::open(&book.root).unwrap();
    assert_eq!(
        reopened.diagnostics(query()).unwrap()["words"],
        json!(["Thaumique"])
    );
    assert_eq!(
        Book::new(SOURCE, "fr-FR")
            .editor
            .diagnostics(query())
            .unwrap()["words"],
        json!([])
    );
    assert_eq!(reopened.chapter(book.id).unwrap().text, SOURCE);
}

#[test]
fn spelling_reads_exact_markdown_prose_including_footnotes() {
    let source = "# Élyse\r\n\r\n🦊 **Brindelune** lit [ici](https://exemple.fr) [^ref]. `code`\r\n\r\n[^ref]: Une précision.\r\n\r\n```\r\nMasqué\r\n```";
    let words: Vec<_> = spelling_prose(source)
        .into_iter()
        .map(|range| &source[range])
        .collect();
    assert_eq!(
        words,
        [
            "Élyse",
            "🦊 ",
            "Brindelune",
            " lit ",
            "ici",
            " ",
            ". ",
            "Une précision."
        ]
    );
}

#[test]
fn spelling_uses_approved_bible_names_and_aliases() {
    let book = Book::new(SOURCE, "fr-FR");
    let project = Project::open(&book.root).unwrap();
    let source = book._temp.path().join("character.md");
    fs::write(
        &source,
        "+++\nschema_version = 1\nkind = 'character'\nname = 'Élyse'\naliases = ['Lys']\n+++\n",
    )
    .unwrap();
    let candidate = project.propose_entity(&source, None).unwrap();
    let query = || {
        book.call(json!({"operation":"spelling_vocabulary"}))
            .unwrap()
    };
    assert_eq!(query()["names"], json!([]));
    project
        .approve_entity_candidate(candidate.id, &candidate.revision)
        .unwrap();
    assert_eq!(query()["names"], json!(["Élyse"]));
    assert_eq!(query()["aliases"], json!(["Lys"]));
}

#[test]
fn diagnostic_updates_only_changed_paragraphs_and_rebases_utf16() {
    let book = Book::new(SOURCE, "fr-FR");
    let chapter = book.chapter();
    let first = book.scan(None);
    assert_eq!(first["analyzed_paragraphs"], 3);
    assert_eq!(first["findings"].as_array().unwrap().len(), 3);
    assert!(first["complete"].as_bool().unwrap());
    assert_eq!(
        find(&first, "french-spacing", " !")["replacement"],
        "\u{202f}!"
    );
    let opened = book.scan(Some(chapter.scenes[1].id));
    assert_eq!(opened["analyzed_paragraphs"], 0);
    assert_eq!(opened["reused_paragraphs"], 1);
    assert_eq!(
        find(&opened, "adjacent", "vent vent")["id"],
        find(&first, "adjacent", "vent vent")["id"]
    );
    let edited = SOURCE.replace("🦊 Maëlle dit vite vite.", "🦊 🐈 Maëlle sourit.");
    let (_, second) = book.draft(&chapter, &edited);
    assert_eq!(second["analyzed_paragraphs"], 1);
    assert_eq!(second["reused_paragraphs"], 2);
    assert_eq!(second["findings"].as_array().unwrap().len(), 2);
    let actual = find(&second, "adjacent", "vent vent");
    let prefix = edited.split_once("vent vent").unwrap().0;
    let offset = prefix
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .encode_utf16()
        .count();
    assert_eq!(actual["utf16"], json!({"start":offset,"end":offset+9}));
    assert_eq!(actual["range"]["start"], prefix.len());
    assert_eq!(
        fs::read(book.root.join("manuscript/Night.md")).unwrap(),
        SOURCE.as_bytes()
    );
}

#[test]
fn preview_and_correction_are_exact_with_undo_and_redo() {
    let book = Book::new(SOURCE, "fr-FR");
    let first = book.chapter();
    let (buffer, report) = book.draft(&first, SOURCE);
    let issue = find(&report, "adjacent", "vite vite");
    let review = check_edit(&book, "preview", &buffer, &report, issue).unwrap();
    assert_eq!(review["review"]["hunks"][0]["before"], "vite vite");
    assert_eq!(review["review"]["hunks"][0]["after"], "vite");
    assert_eq!(book.chapter().text, SOURCE);
    let patch = serde_json::from_value(review["review"]["patch_id"].clone()).unwrap();
    let hash = serde_json::from_value(review["review"]["result_sha256"].clone()).unwrap();
    let mut stale: RangeBuffer = serde_json::from_value(buffer.clone()).unwrap();
    stale.text.push_str("Autre texte.");
    assert!(book.editor.apply_range(&patch, &hash, &stale).is_err());
    let applied = book
        .editor
        .apply_range(&patch, &hash, &serde_json::from_value(buffer).unwrap())
        .unwrap();
    assert_eq!(applied.text, SOURCE.replace("vite vite", "vite"));
    assert_eq!(
        fs::read(book.root.join("manuscript/Night.md")).unwrap(),
        applied.text.as_bytes()
    );
    assert_eq!(book.scan(None)["findings"].as_array().unwrap().len(), 2);
    let undone = book
        .call(json!({"operation":"undo","binding":applied.binding}))
        .unwrap();
    assert_eq!(undone["text"], SOURCE);
    let redone = book
        .call(json!({"operation":"undo","binding":undone["binding"]}))
        .unwrap();
    assert_eq!(redone["text"], applied.text);
}

#[test]
fn decisions_remain_scoped_and_ignore_byte_identical_revision_replays() {
    let book = Book::new(SOURCE, "fr-FR");
    let chapter = book.chapter();
    let (buffer, report) = book.draft(&chapter, SOURCE);
    let issue = find(&report, "adjacent", "vite vite");
    check_edit(&book, "keep", &buffer, &report, issue).unwrap();
    let newer = book
        .editor
        .save(
            &chapter.binding,
            &SOURCE.replace("Le port", "Derrière les bateaux, le port"),
        )
        .unwrap();
    let reopened = Editor::open(&book.root).unwrap();
    let spec = json!({"operation":"analyze","input":{"source":"saved","document_id":book.id,"scene_id":null}});
    let after = reopened
        .diagnostics(serde_json::from_value(spec).unwrap())
        .unwrap();
    assert!(
        !after["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["original"] == "vite vite")
    );
    find(&after, "adjacent", "vent vent");
    let (bound, report) = book.draft(&newer, &newer.text);
    let issue = find(&report, "adjacent", "vent vent");
    Project::open(&book.root)
        .unwrap()
        .edit_scene_layout(
            1,
            newer.binding.revision_id,
            SceneLayoutEdit::SplitBefore(newer.scenes[0].blocks[2].id),
        )
        .unwrap();
    let successor = book.chapter();
    assert_eq!(
        newer.binding.revision_sha256,
        successor.binding.revision_sha256
    );
    assert!(check_edit(&book, "preview", &bound, &report, issue).is_err());
    assert!(check_edit(&book, "keep", &bound, &report, issue).is_err());
}

#[test]
fn rule_settings_use_the_book_language_and_author_vocabulary() {
    let book = Book::new(
        "Éclatis éclaire le quai. On distingue ensuite Éclatis très bien !",
        "en-GB",
    );
    assert_eq!(book.scan(None)["findings"].as_array().unwrap().len(), 1);
    let default = book
        .call(json!({"operation":"preferences", "document_id":null}))
        .unwrap();
    book.call(
        json!({"operation":"save_preferences","document_id":null, "expected":default,
        "rules":{"disabled":[],"patterns":["quai"],"vocabulary":["Éclatis"]}}),
    )
    .unwrap();
    let report = book.scan(None);
    assert_eq!(report["findings"].as_array().unwrap().len(), 1);
    find(&report, "pattern", "quai");
    let default = book
        .call(json!({"operation":"preferences", "document_id":book.id}))
        .unwrap();
    book.call(
        json!({"operation":"save_preferences","document_id":book.id,"expected":default,
        "rules":{"disabled":["pattern"],"patterns":[],"vocabulary":[]}}),
    )
    .unwrap();
    assert_eq!(book.scan(None)["findings"].as_array().unwrap().len(), 0);
}

#[test]
fn language_and_semantic_providers_are_never_dispatched_by_typing() {
    struct ExplicitProvider(&'static str, Tier);
    impl Provider for ExplicitProvider {
        fn source(&self) -> &'static str {
            self.0
        }
        fn tier(&self) -> Tier {
            self.1
        }
        fn analyze(&self, _: &ParagraphInput<'_>, _: &mut Vec<Observation>) {
            panic!("a provider requiring explicit dispatch ran during a local check");
        }
    }

    let book = Book::new(SOURCE, "fr-FR");
    for (name, tier) in [
        ("test-linguistic", Tier::Linguistic),
        ("test-semantic", Tier::Semantic),
    ] {
        assert!(
            book.editor
                .register_diagnostic_provider(Box::new(ExplicitProvider(name, tier)))
                .unwrap()
        );
        assert!(
            !book
                .editor
                .register_diagnostic_provider(Box::new(ExplicitProvider(name, tier)))
                .unwrap()
        );
    }
    assert_eq!(book.scan(None)["findings"].as_array().unwrap().len(), 3);
}

#[test]
fn manuscript_scale_scan_reuses_every_unchanged_prose_paragraph() {
    let scene = include_str!("../../../fixtures/desktop/the-lantern-watch.md");
    let source = (0..40)
        .map(|index| {
            format!(
                "# Watch {index}\n\n{}\n\n",
                scene.replace("At eleven", &format!("On watch {index}, at eleven"))
            )
        })
        .collect::<String>();
    let book = Book::new(&source, "en-GB");
    let chapter = book.chapter();
    let start = Instant::now();
    let fresh = book.scan(None);
    let elapsed = start.elapsed();
    assert!(fresh["complete"].as_bool().unwrap());
    let paragraphs = fresh["analyzed_paragraphs"].as_u64().unwrap()
        + fresh["reused_paragraphs"].as_u64().unwrap();
    assert!(paragraphs > 750);
    let start = Instant::now();
    let (_, next) = book.draft(&chapter, &source.replacen("At dusk", "At dawn", 1));
    let incremental = start.elapsed();
    assert_eq!(next["analyzed_paragraphs"], 1);
    assert_eq!(next["reused_paragraphs"], paragraphs - 1);
    eprintln!(
        "{} bytes / {paragraphs} paragraphs: initial {elapsed:?}; edited {incremental:?}",
        source.len()
    );
}
