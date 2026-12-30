//! What the author writes leaves as an EPUB, and comes back the same.

use narrative_editor::{
    Editor,
    book_export::{ExportOptions, ExportedBook},
    book_file::{BookFile, FileChapter, FileTarget},
};
use std::{fs, path::Path};

const PIXEL: &[u8] = b"\x89PNG\r\n\x1a\nnot much of a picture";

/// A project of one book with these chapters.
fn book(root: &Path, chapters: &[(&str, &str)]) -> Editor {
    let editor = Editor::create(root, "fr-FR".parse().unwrap()).unwrap();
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
    editor
}

/// The files of the book, in their order.
fn files(book: &ExportedBook) -> Vec<(String, Vec<u8>)> {
    let bytes = &book.bytes;
    let long = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
    let (mut at, mut files) = (0, Vec::new());
    while bytes[at..].starts_with(b"PK\x03\x04") {
        let (packed, length) = (long(at + 18), usize::from(bytes[at + 26]));
        let start = at + 30 + length;
        let name = String::from_utf8(bytes[at + 30..start].to_vec()).unwrap();
        let own = &bytes[start..start + packed];
        let own = match bytes[at + 8] {
            0 => own.to_vec(),
            _ => miniz_oxide::inflate::decompress_to_vec(own).unwrap(),
        };
        assert_eq!(crc32fast::hash(&own), long(at + 14) as u32);
        assert_eq!(own.len(), long(at + 22));
        files.push((name, own));
        at = start + packed;
    }
    files
}

fn part(book: &ExportedBook, name: &str) -> String {
    let files = files(book);
    let (_, own) = files
        .iter()
        .find(|(it, _)| it == name)
        .unwrap_or_else(|| panic!("no {name}"));
    String::from_utf8(own.clone()).unwrap()
}

/// What a page holds below its first lines, which are the same everywhere.
fn body(book: &ExportedBook, name: &str) -> String {
    let page = part(book, name);
    let (_, own) = page.split_once("\">\n").unwrap();
    let (_, own) = own.split_once("epub:type=").unwrap();
    let (_, own) = own.split_once(">\n").unwrap();
    let (own, _) = own.rsplit_once("\n</section>\n</body>").unwrap();
    own.trim().to_owned()
}

#[test]
fn a_book_becomes_one_page_for_each_chapter() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().join("Le phare & moi");
    let editor = book(
        &root,
        &[
            (
                "01-Le quai.md",
                "\u{feff}# Le *quai*\r\n\r\nIl pleut.\r\nEncore.\r\n\r\n***\r\n\r\n— Viens & vois\u{a0}!\r\n\r\n### Plus tard\r\n\r\nNuit.\r\n",
            ),
            (
                "02-la_mer.md",
                "Un texte sans titre.\n\n## Une partie\n\nFin.\n",
            ),
        ],
    );
    let exported = editor.export_epub(None, ExportOptions::default()).unwrap();
    assert_eq!(exported.title, "Le phare & moi");
    assert_eq!(exported.file_name, "Le phare & moi.epub");
    assert_eq!((exported.chapters, exported.images), (2, 0));
    // A reader knows the format by the first bytes, which nothing may compress.
    assert_eq!(&exported.bytes[8..10], [0, 0]);
    assert!(exported.bytes[30..].starts_with(b"mimetypeapplication/epub+zipPK"));
    assert_eq!(
        body(&exported, "EPUB/chapter-1.xhtml"),
        "<h1>Le <em>quai</em></h1>\n<p>Il pleut.\nEncore.</p>\n<hr />\n<p>— Viens &amp; vois\u{a0}!</p>\n<h3>Plus tard</h3>\n<p>Nuit.</p>"
    );
    // Without a title it takes the name of the chapter list.
    assert_eq!(
        body(&exported, "EPUB/chapter-2.xhtml"),
        "<h1>La mer</h1>\n<p>Un texte sans titre.</p>\n<h2>Une partie</h2>\n<p>Fin.</p>"
    );
    let package = part(&exported, "EPUB/package.opf");
    assert!(package.contains("<dc:title>Le phare &amp; moi</dc:title>"));
    assert!(package.contains("<dc:language>fr-FR</dc:language>"));
    assert!(package.contains(&format!("urn:uuid:{}<", editor.project_id())));
    let contents = part(&exported, "EPUB/contents.xhtml");
    assert!(contents.contains(r#"<li><a href="chapter-1.xhtml">Le quai</a></li>"#));
    assert!(contents.contains(r#"<li><a href="chapter-2.xhtml">La mer</a></li>"#));
    // Every file is declared, and every declared file is there.
    let files = files(&exported);
    let own: Vec<_> = files
        .iter()
        .filter_map(|(name, _)| name.strip_prefix("EPUB/"))
        .filter(|name| *name != "package.opf")
        .collect();
    assert_eq!(package.matches("<item ").count(), own.len());
    for name in own {
        assert!(package.contains(&format!(r#"href="{name}""#)), "{name}");
    }
    // The same text gives the same file.
    assert_eq!(
        editor
            .export_epub(None, ExportOptions::default())
            .unwrap()
            .bytes,
        exported.bytes
    );
}

#[test]
fn the_marks_of_the_text_become_those_of_a_page() {
    let text = "# Un\n\n***très***, ~~non~~, `a<b`\\\nFin\u{1}.\n\n> Une lettre.\n\n\
        3. trois\n4. quatre\n\n```rust\"x\na  b\n```\n\n| A |\n|--:|\n| 1 |\n\n\
        [lien](https://example.org/a?b=1&c=é \"titre\") [ici](autre.md) <a@example.org> [non](javascript:x)\n\n\
        <br>\n<b>\n\nDu <i>vent\n\n- [x] fait\n";
    let scratch = tempfile::tempdir().unwrap();
    let editor = book(&scratch.path().join("Livre"), &[("01.md", text)]);
    let exported = editor.export_epub(None, ExportOptions::default()).unwrap();
    let expected = "<h1>Un</h1>\n<p><em><strong>très</strong></em>, <del>non</del>, <code>a&lt;b</code><br />\nFin.</p>\n\
        <blockquote>\n<p>Une lettre.</p>\n</blockquote>\n<ol start=\"3\">\n<li>trois</li>\n<li>quatre</li>\n</ol>\n\
        <pre><code>a  b\n</code></pre>\n\
        <table><thead><tr><th style=\"text-align: right\">A</th></tr></thead><tbody>\n<tr><td style=\"text-align: right\">1</td></tr>\n</tbody></table>\n\
        <p><a href=\"https://example.org/a?b=1&amp;c=%C3%A9\">lien</a> ici <a href=\"mailto:a@example.org\">a@example.org</a> non</p>\n\
        <p>&lt;br&gt;<br />\n&lt;b&gt;</p>\n<p>Du &lt;i&gt;vent</p>\n<ul>\n<li>☑ fait</li>\n</ul>";
    assert_eq!(body(&exported, "EPUB/chapter-1.xhtml"), expected);
}

#[test]
fn notes_stand_after_the_chapter_and_lead_back() {
    let text = "# Un[^b]\n\nIl part[^a], puis[^b] revient[^C].\n\n\
        [^a]: Une *note*.\n\n    Suite.\n\n[^b]: - Liste[^a].\n\n[^c]: Fin.\n\n[^d]: Oubliée.\n";
    let scratch = tempfile::tempdir().unwrap();
    let editor = book(&scratch.path().join("Livre"), &[("01.md", text)]);
    let exported = editor.export_epub(None, ExportOptions::default()).unwrap();
    let page = body(&exported, "EPUB/chapter-1.xhtml");
    let (text, notes) = page.split_once("<section").unwrap();
    let call = |number, id: &str| {
        format!(
            r##"<sup{id}><a epub:type="noteref" role="doc-noteref" href="#note-{number}">{number}</a></sup>"##
        )
    };
    assert_eq!(
        text,
        format!(
            "<h1>Un{}</h1>\n<p>Il part{}, puis{} revient{}.</p>\n<p>Oubliée.</p>\n",
            call(1, r#" id="call-1""#),
            call(2, r#" id="call-2""#),
            call(1, ""),
            call(3, r#" id="call-3""#)
        )
    );
    let back = |number| {
        format!(
            r##"<a epub:type="backlink" role="doc-backlink" href="#call-{number}">{number}.</a> "##
        )
    };
    let note = |number, own: &str| {
        format!(
            r#"<aside epub:type="footnote" role="doc-footnote" id="note-{number}">{own}</aside>"#
        )
    };
    let notes: String = notes
        .split_once('\n')
        .unwrap()
        .1
        .replace('\n', "")
        .replace("</section>", "");
    let expected = [
        note(
            1,
            &format!("<p>{}</p><ul><li>Liste[^a].</li></ul>", back(1)),
        ),
        note(
            2,
            &format!("<p>{}Une <em>note</em>.</p><p>Suite.</p>", back(2)),
        ),
        note(3, &format!("<p>{}Fin.</p>", back(3))),
    ];
    assert_eq!(notes, expected.concat());
    // The number of a note is no part of the title.
    assert!(part(&exported, "EPUB/contents.xhtml").contains(">Un</a>"));
}

#[test]
fn pictures_beside_the_chapters_come_along() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().join("Livre");
    let text = "# Un\n\n![Le \"phare\"](images/le%20phare.png)\n\n![Le même](images/copie.png)\n\n\
        ![Perdu](perdu.png)\n\n![Dehors](../../secret.png) ![Loin](https://example.org/a.png) fin\n";
    let editor = book(&root, &[("01.md", text)]);
    fs::write(scratch.path().join("secret.png"), PIXEL).unwrap();
    fs::create_dir_all(root.join("manuscript/images")).unwrap();
    for name in ["le phare.png", "copie.png"] {
        fs::write(root.join("manuscript/images").join(name), PIXEL).unwrap();
    }
    let exported = editor.export_epub(None, ExportOptions::default()).unwrap();
    assert_eq!(exported.images, 3);
    assert_eq!(
        body(&exported, "EPUB/chapter-1.xhtml")
            .split("<section")
            .next()
            .unwrap()
            .trim(),
        "<h1>Un</h1>\n<p><img src=\"images/1.png\" alt=\"Le &quot;phare&quot;\" /></p>\n<p><img src=\"images/1.png\" alt=\"Le même\" /></p>\n<p>  fin</p>"
    );
    let files = files(&exported);
    let pictures: Vec<_> = files
        .iter()
        .filter(|(name, _)| name.starts_with("EPUB/images"))
        .collect();
    assert_eq!(
        pictures,
        [&("EPUB/images/1.png".to_owned(), PIXEL.to_vec())]
    );
    let package = part(&exported, "EPUB/package.opf");
    assert!(package.contains(r#"href="images/1.png" media-type="image/png""#));
}

#[test]
fn a_saga_is_written_whole_or_by_volume() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().join("Saga");
    let editor = book(
        &root,
        &[("01.md", "# Un\n\nA.\n"), ("02.md", "# Deux\n\nB.\n")],
    );
    let third = scratch.path().join("trois.md");
    fs::write(&third, "# Trois\n\n![](mer.png)\n").unwrap();
    let saga = editor.add_book("La mer", "Le quai").unwrap();
    let two = saga.books[1].id;
    assert!(
        editor
            .export_epub(Some(two), ExportOptions::default())
            .is_err()
    );
    editor.import(Some(two), &[third]).unwrap();
    fs::write(root.join("manuscript/La mer/mer.png"), PIXEL).unwrap();
    let whole = editor.export_epub(None, ExportOptions::default()).unwrap();
    assert_eq!(
        (whole.title.as_str(), whole.chapters, whole.images),
        ("Saga", 3, 0)
    );
    let contents = part(&whole, "EPUB/contents.xhtml").replace('\n', "");
    assert!(contents.contains(concat!(
        r#"<ol><li><a href="volume-1.xhtml">Le quai</a><ol><li><a href="chapter-1.xhtml">Un</a></li><li><a href="chapter-2.xhtml">Deux</a></li></ol></li>"#,
        r#"<li><a href="volume-2.xhtml">La mer</a><ol><li><a href="chapter-3.xhtml">Trois</a></li></ol></li></ol>"#
    )));
    let old = part(&whole, "EPUB/contents.ncx");
    assert_eq!(old.matches("<navPoint").count(), 5);
    assert_eq!(old.matches("</navPoint>").count(), 5);
    let volume = editor
        .export_epub(Some(two), ExportOptions::default())
        .unwrap();
    assert_eq!(
        (volume.title.as_str(), volume.chapters, volume.images),
        ("La mer", 1, 0)
    );
    assert!(part(&volume, "EPUB/package.opf").contains(&format!("urn:uuid:{two}<")));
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
    let exported = editor.export_epub(None, ExportOptions::default()).unwrap();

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
        // The import numbers the notes through the whole book.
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
    let exported = editor.export_epub(None, options).unwrap();
    assert_eq!(
        body(&exported, "EPUB/chapter-1.xhtml"),
        "<p>Il pleut.</p>\n<hr class=\"blank\" />\n<p>Nuit.</p>"
    );
    assert_eq!(
        body(&exported, "EPUB/chapter-2.xhtml"),
        "<p>Sans titre.</p>"
    );
    // The table of contents still names them.
    let contents = part(&exported, "EPUB/contents.xhtml");
    assert!(contents.contains(">Le quai</a>") && contents.contains(">Mer</a>"));
}
