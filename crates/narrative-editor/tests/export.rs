//! What the author writes leaves as a Word document, and comes back the same.

use narrative_editor::{
    Editor,
    book_export::{ExportOptions, ExportedBook},
    book_file::{BookFile, FileChapter, FileTarget},
};
use std::{fs, path::Path};

/// A project of one book with these chapters.
fn book(root: &Path, chapters: &[(&str, &str)]) -> Editor {
    let editor = Editor::create(root, "fr-FR".parse().unwrap()).unwrap();
    add(&editor, root, chapters);
    editor
}

fn add(editor: &Editor, root: &Path, chapters: &[(&str, &str)]) {
    let folder = tempfile::tempdir_in(root.parent().unwrap()).unwrap();
    let paths: Vec<_> = chapters
        .iter()
        .map(|(name, text)| {
            let path = folder.path().join(name);
            fs::write(&path, text).unwrap();
            path
        })
        .collect();
    editor.import(None, &paths).unwrap();
}

/// A file of the document.
fn part(book: &ExportedBook, name: &str) -> String {
    let bytes = &book.bytes;
    let long = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
    let mut at = 0;
    while bytes[at..].starts_with(b"PK\x03\x04") {
        let (packed, length) = (long(at + 18), usize::from(bytes[at + 26]));
        let start = at + 30 + length;
        if &bytes[at + 30..start] == name.as_bytes() {
            let text = miniz_oxide::inflate::decompress_to_vec(&bytes[start..start + packed]);
            let text = text.unwrap();
            assert_eq!(crc32fast::hash(&text), long(at + 14) as u32);
            return String::from_utf8(text).unwrap();
        }
        at = start + packed;
    }
    panic!("no {name}");
}

/// The paragraphs, each with its style and its words.
fn paragraphs(xml: &str) -> Vec<(String, String)> {
    xml.split("<w:p>")
        .skip(1)
        .map(|own| {
            let own = own.split("</w:p>").next().unwrap();
            let style = own
                .split_once(r#"<w:pStyle w:val=""#)
                .map_or("", |(_, it)| it.split('"').next().unwrap());
            let words = own.split("<w:t").skip(1).filter_map(|it| {
                let (_, text) = it.split_once('>')?;
                Some(text.split("</w:t>").next().unwrap())
            });
            (style.to_owned(), words.collect())
        })
        .collect()
}

fn expect(xml: &str, expected: &[(&str, &str)]) {
    let found = paragraphs(xml);
    let found: Vec<_> = found
        .iter()
        .map(|(style, text)| (style.as_str(), text.as_str()))
        .collect();
    assert_eq!(found, expected);
}

#[test]
fn a_book_becomes_one_document() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().join("Le phare");
    let editor = book(
        &root,
        &[
            (
                "01-Le quai.md",
                "\u{feff}# Le *quai*\r\n\r\nIl pleut.\r\nEncore.\r\n\r\n***\r\n\r\n— Viens & vois\u{a0}!\r\n\r\n## Plus tard\r\n\r\nNuit.\r\n",
            ),
            (
                "02-la_mer.md",
                "Un texte sans titre.\n\n## Une partie\n\nFin.\n",
            ),
            ("03.md", "### Trois\n\nUn.\n"),
        ],
    );
    let exported = editor.export_docx(None, ExportOptions::default()).unwrap();
    assert_eq!(exported.title, "Le phare");
    assert_eq!(exported.file_name, "Le phare.docx");
    assert_eq!((exported.chapters, exported.images), (3, 0));
    let xml = part(&exported, "word/document.xml");
    expect(
        &xml,
        &[
            ("Title", "Le phare"),
            ("Heading1", "Le quai"),
            ("BodyText", "Il pleut. Encore."),
            ("SceneBreak", "* * *"),
            ("BodyText", "— Viens &amp; vois\u{a0}!"),
            ("Heading2", "Plus tard"),
            ("BodyText", "Nuit."),
            // Without a title it takes the name of the chapter list.
            ("Heading1", "La mer"),
            ("BodyText", "Un texte sans titre."),
            ("Heading2", "Une partie"),
            ("BodyText", "Fin."),
            ("Heading1", "Trois"),
            ("BodyText", "Un."),
        ],
    );
    assert!(part(&exported, "word/styles.xml").contains(r#"<w:lang w:val="fr-FR""#));
    assert!(part(&exported, "docProps/core.xml").contains("<dc:title>Le phare</dc:title>"));
    // The same text gives the same file.
    assert_eq!(
        editor
            .export_docx(None, ExportOptions::default())
            .unwrap()
            .bytes,
        exported.bytes
    );
}

#[test]
fn the_marks_of_the_text_become_those_of_word() {
    let text = "# Un\n\nDu *vent*, **fort**, ***très***, ~~non~~, `code` et 3 \\* 4.\\\nFin\u{1}.\n\n\
        > Une lettre.\n>\n> Suite.\n\n\
        - un\n- deux\n  1. dedans\n\n  après\n\n3. trois\n4. quatre\n\n\
        ```\na  b\n\nc\n```\n\n| A | B |\n|---|---|\n| 1 |  |\n\n\
        ![Le phare](phare.png)\n\n[lien](https://example.org/a?b=1&c=é) [ici](autre.md) <a@example.org> [non](http://)\n\n\
        <br>\n\n- [x] fait\n";
    let scratch = tempfile::tempdir().unwrap();
    let editor = book(&scratch.path().join("Livre"), &[("01.md", text)]);
    let exported = editor.export_docx(None, ExportOptions::default()).unwrap();
    assert_eq!(exported.images, 1);
    let xml = part(&exported, "word/document.xml");
    let found = paragraphs(&xml);
    let found: Vec<_> = found
        .iter()
        .map(|(style, text)| (style.as_str(), text.as_str()))
        .skip(2)
        .collect();
    assert_eq!(
        found,
        [
            ("BodyText", "Du vent, fort, très, non, code et 3 * 4.Fin."),
            ("Quote", "Une lettre."),
            ("Quote", "Suite."),
            ("ListParagraph", "un"),
            ("ListParagraph", "deux"),
            ("ListParagraph", "dedans"),
            ("ListParagraph", "après"),
            ("ListParagraph", "trois"),
            ("ListParagraph", "quatre"),
            ("CodeBlock", "a  bc"),
            ("TableText", "A"),
            ("TableText", "B"),
            ("TableText", "1"),
            ("TableText", ""),
            ("BodyText", "lien ici a@example.org non"),
            ("BodyText", "&lt;br&gt;"),
            ("ListParagraph", "☑ fait"),
        ]
    );
    for run in [
        "<w:rPr><w:i/></w:rPr><w:t xml:space=\"preserve\">vent<",
        "<w:rPr><w:b/></w:rPr><w:t xml:space=\"preserve\">fort<",
        "<w:rPr><w:b/><w:i/></w:rPr><w:t xml:space=\"preserve\">très<",
        "<w:rPr><w:strike/></w:rPr><w:t xml:space=\"preserve\">non<",
        "<w:r><w:br/></w:r>",
        "</w:tbl><w:p/>",
    ] {
        assert!(xml.contains(run), "{run}");
    }
    // The second numbered list starts at its own number, and the one inside at its own level.
    let numbering = part(&exported, "word/numbering.xml");
    assert!(numbering.contains(r#"<w:lvlOverride w:ilvl="1"><w:startOverride w:val="1"/>"#));
    assert!(numbering.contains(r#"<w:lvlOverride w:ilvl="0"><w:startOverride w:val="3"/>"#));
    // Word opens no document with a bad address, so only good ones are links.
    assert_eq!(xml.matches("<w:hyperlink").count(), 2);
    let links = part(&exported, "word/_rels/document.xml.rels");
    assert!(links.contains(r#"Target="https://example.org/a?b=1&amp;c=%C3%A9""#));
    assert!(links.contains(r#"Target="mailto:a@example.org""#));
}

#[test]
fn notes_stand_at_the_foot_of_the_page() {
    let text = "# Un\n\nIl part[^a] puis revient[^b], encore[^a].\n\n\
        [^a]: Une *note*.\n\n    Suite.\n\n[^b]: Deux[^a].\n\n[^c]: Oubliée.\n\nFin.\n";
    let scratch = tempfile::tempdir().unwrap();
    let editor = book(
        &scratch.path().join("Livre"),
        &[
            ("01.md", text),
            ("02.md", "# Deux\n\nIl[^a].\n\n[^a]: Autre.\n"),
        ],
    );
    let exported = editor.export_docx(None, ExportOptions::default()).unwrap();
    let xml = part(&exported, "word/document.xml");
    expect(
        &xml,
        &[
            ("Title", "Livre"),
            ("Heading1", "Un"),
            ("BodyText", "Il part puis revient, encore."),
            // Nothing calls it, and it is not lost.
            ("BodyText", "Oubliée."),
            ("BodyText", "Fin."),
            ("Heading1", "Deux"),
            ("BodyText", "Il."),
        ],
    );
    for id in 1..=4 {
        let call = format!(r#"<w:footnoteReference w:id="{id}"/>"#);
        assert_eq!(xml.matches(&call).count(), 1, "{id}");
    }
    let notes = part(&exported, "word/footnotes.xml");
    let words: Vec<_> = paragraphs(&notes)
        .into_iter()
        .filter(|(style, _)| style == "FootnoteText")
        .map(|(_, text)| text)
        .collect();
    let expected = [
        " Une note.",
        "Suite.",
        " Deux[^a].",
        " Une note.",
        "Suite.",
        " Autre.",
    ];
    assert_eq!(words, expected);
    assert_eq!(notes.matches("<w:footnoteRef/>").count(), 4);
}

#[test]
fn a_saga_is_written_whole_or_by_volume() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().join("Saga");
    let editor = book(&root, &[("01.md", "# Un\n\nA.\n\n## Scène\n\nB.\n")]);
    let first = scratch.path().join("deux.md");
    fs::write(&first, "# Deux\n\nC.\n").unwrap();
    let saga = editor.add_book("La mer", "Le quai").unwrap();
    let (one, two) = (saga.books[0].id, saga.books[1].id);
    // A volume without chapters is left out.
    let whole = editor.export_docx(None, ExportOptions::default()).unwrap();
    assert_eq!((whole.title.as_str(), whole.chapters), ("Saga", 1));
    assert!(
        editor
            .export_docx(Some(two), ExportOptions::default())
            .is_err()
    );
    editor.import(Some(two), &[first]).unwrap();
    let whole = editor.export_docx(None, ExportOptions::default()).unwrap();
    expect(
        &part(&whole, "word/document.xml"),
        &[
            ("Title", "Saga"),
            ("Heading1", "Le quai"),
            ("Heading2", "Un"),
            ("BodyText", "A."),
            ("Heading3", "Scène"),
            ("BodyText", "B."),
            ("Heading1", "La mer"),
            ("Heading2", "Deux"),
            ("BodyText", "C."),
        ],
    );
    let volume = editor
        .export_docx(Some(two), ExportOptions::default())
        .unwrap();
    assert_eq!((volume.title.as_str(), volume.chapters), ("La mer", 1));
    expect(
        &part(&volume, "word/document.xml"),
        &[
            ("Title", "La mer"),
            ("Heading1", "Deux"),
            ("BodyText", "C."),
        ],
    );
    // A chapter whose file is missing is not in the list, nor in the document.
    fs::remove_file(root.join("manuscript/Le quai/01.md")).unwrap();
    assert!(
        editor
            .export_docx(Some(one), ExportOptions::default())
            .is_err()
    );
    assert_eq!(
        editor
            .export_docx(None, ExportOptions::default())
            .unwrap()
            .chapters,
        1
    );
}

#[test]
fn what_is_exported_comes_back() {
    let words = "Le vent tournait autour du phare et personne ne voulait sortir. ".repeat(8);
    let words = words.trim();
    let chapters: Vec<_> = (1..=3)
        .map(|number| {
            let text = format!(
                "# Chapitre {number}\n\n{words}\n\n*Il* pleut[^1]\u{a0}: **fort**.\n\n***\n\n— Non, dit-il.\n\n{words}\n\n[^1]: Une *note*.\n"
            );
            (format!("0{number}.md"), text)
        })
        .collect();
    let files: Vec<_> = chapters
        .iter()
        .map(|(name, text)| (name.as_str(), text.as_str()))
        .collect();
    let scratch = tempfile::tempdir().unwrap();
    let editor = book(&scratch.path().join("Le phare"), &files);
    let exported = editor.export_docx(None, ExportOptions::default()).unwrap();

    let file = BookFile::read(exported.bytes).unwrap();
    let preview = serde_json::to_value(file.preview()).unwrap();
    assert_eq!(preview["title"], "Le phare");
    let found: Vec<FileChapter> = serde_json::from_value(preview["chapters"].clone()).unwrap();
    let root = scratch.path().join("Retour");
    let back = Editor::create(&root, "fr-FR".parse().unwrap()).unwrap();
    let workspace = back
        .import_book_file(&file, &found, FileTarget::Append(None))
        .unwrap();
    assert_eq!(workspace.chapters.len(), 3);
    for (chapter, (_, text)) in workspace.chapters.iter().zip(&chapters) {
        let own = back.chapter(chapter.document_id).unwrap().text;
        // Notes are numbered through the whole book.
        let own = own.replace("[^2]", "[^1]").replace("[^3]", "[^1]");
        assert_eq!(&own, text);
    }
}

#[test]
fn titles_and_scene_marks_can_stay_out() {
    let root = tempfile::tempdir().unwrap();
    let chapters = [
        ("01-quai.md", "# Le quai\n\nIl pleut.\n\n***\n\nNuit.\n"),
        ("02-mer.md", "Sans titre.\n"),
    ];
    let editor = book(&root.path().join("Le phare"), &chapters);
    let options = ExportOptions {
        chapter_titles: false,
        scene_marks: false,
    };
    let exported = editor.export_docx(None, options).unwrap();
    let document = part(&exported, "word/document.xml");
    let own = paragraphs(&document);
    let own: Vec<_> = own.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    assert_eq!(
        own,
        [
            ("Title", "Le phare"),
            ("BodyText", "Il pleut."),
            ("SceneBreak", ""),
            ("BodyText", "Nuit."),
            ("BodyText", "Sans titre."),
        ]
    );
    // Each chapter still starts a page, right where the format wants to read it.
    let page = r#"<w:pStyle w:val="BodyText"/><w:pageBreakBefore/>"#;
    assert_eq!(document.matches(page).count(), 2);
}
