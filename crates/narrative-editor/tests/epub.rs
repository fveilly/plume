//! Books in EPUB files, as different programs write them, taken into a project.

mod archive;

use archive::zip;
use narrative_editor::{
    Editor,
    book_file::{BookFile, BookFileError, FileChapter, FileTarget},
};
use narrative_project::Project;
use serde_json::Value;
use std::{fs, path::Path};

/// A book whose text files are `pages`, in reading order, with other files beside them.
fn book(pages: &[(&str, &str)], others: &[(&str, &str)]) -> Vec<u8> {
    let mut items = String::new();
    let mut order = String::new();
    let mut files = vec![(
        "META-INF/container.xml".to_owned(),
        r#"<?xml version="1.0"?><container><rootfiles><rootfile full-path="OEBPS/book.opf"/></rootfiles></container>"#.to_owned(),
    )];
    for (index, (name, body)) in pages.iter().enumerate() {
        items +=
            &format!(r#"<item id="p{index}" href="{name}" media-type="application/xhtml+xml"/>"#);
        order += &format!(r#"<itemref idref="p{index}"/>"#);
        let page = format!(
            r#"<?xml version="1.0" encoding="utf-8"?><!DOCTYPE html><html xmlns:epub="x"><head><title>Hidden</title><style>p {{ }}</style></head>{body}</html>"#
        );
        files.push((format!("OEBPS/{}", name.replace("%20", " ")), page));
    }
    for (name, text) in others {
        let kind = match name.rsplit('.').next() {
            Some("css") => r#"media-type="text/css""#,
            Some("ncx") => r#"media-type="application/x-dtbncx+xml""#,
            _ => r#"properties="nav""#,
        };
        items += &format!(r#"<item id="{name}" href="{name}" {kind}/>"#);
        files.push((format!("OEBPS/{name}"), (*text).to_owned()));
    }
    files.push((
        "OEBPS/book.opf".into(),
        format!(
            r#"<?xml version="1.0"?><opf:package xmlns:dc="d"><metadata><dc:title>Les Écluses</dc:title><dc:language>fr</dc:language></metadata><manifest>{items}</manifest><spine>{order}</spine></opf:package>"#
        ),
    ));
    let files: Vec<_> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    zip(&files)
}

fn chapters(epub: &BookFile) -> Vec<FileChapter> {
    serde_json::from_value(preview(epub)["chapters"].clone()).unwrap()
}

fn preview(epub: &BookFile) -> Value {
    serde_json::to_value(epub.preview()).unwrap()
}

fn titles(epub: &BookFile) -> Vec<(String, bool)> {
    let chapters = chapters(epub).into_iter();
    chapters.map(|it| (it.title, it.included)).collect()
}

fn titled(titles: &[(&str, bool)]) -> Vec<(String, bool)> {
    let titles = titles.iter();
    titles
        .map(|(title, kept)| ((*title).to_owned(), *kept))
        .collect()
}

/// The chapter files that taking the book into an empty project writes.
fn import(epub: &BookFile) -> Vec<(String, String)> {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().join("Projet");
    let editor = Editor::create(&root, "fr-FR".parse().unwrap()).unwrap();
    editor
        .import_book_file(epub, &chapters(epub), FileTarget::Append(None))
        .unwrap();
    texts(&root.join("manuscript"))
}

fn texts(folder: &Path) -> Vec<(String, String)> {
    let mut files: Vec<_> = fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.is_file())
        .map(|path| {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            (name, fs::read_to_string(&path).unwrap())
        })
        .collect();
    files.sort();
    files
}

const PROSE: &str = "<p>Maëlle regarde l’eau monter contre la porte.</p>";

#[test]
fn the_text_keeps_its_marks_and_loses_its_markup() {
    let body = r##"<body><h1>Le <em>départ</em></h1>
      <p class="first">  Maëlle dit&nbsp;: <i>« Non&#8239;! »</i>
         et ferme la <b>por</b><b>te</b>.<br/>Puis elle <span class="it">rame</span>, <span style="font-weight:700">vite</span>.</p>
      <p>- Bonjour * 2_000 &lt;b&gt; &amp;amp; fin</p>
      <p>1. Un</p><p># dièse</p>
      <blockquote><p>Une lettre</p><p>signée</p></blockquote>
      <ol><li>premier</li><li><p>second</p></li></ol>
      <p>Une<span hidden="hidden">cachée</span> co&shy;lonne<script>if (a < b) {}</script></p>
      <p><img src="d.png" alt="L"/>a nuit.</p><p>Un <br/><br/> deux</p></body>"##;
    let css =
        "/* .x { font-style: italic } */ @media all { p.it, .other p { font-style: italic; } }";
    let epub = BookFile::read(book(&[("un%20deux.xhtml", body)], &[("s.css", css)])).unwrap();
    let files = import(&epub);
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].0, "01-Le départ.md");
    let expected = "# Le départ\n\n\
        Maëlle dit\u{a0}: *« Non\u{202f}! »* et ferme la **porte**.  \nPuis elle rame, **vite**.\n\n\
        \\- Bonjour \\* 2_000 \\<b> \\&amp; fin\n\n1\\. Un\n\n\\# dièse\n\n\
        > Une lettre\n\n> signée\n\n1. premier\n\n2. second\n\nUne colonne\n\nLa nuit.\n\nUn\n\ndeux\n";
    let italic = expected.replace("elle rame", "elle *rame*");
    assert_eq!(files[0].1, italic);
}

#[test]
fn chapters_follow_the_table_of_contents() {
    let long = format!("<p>{}</p>", "mot ".repeat(120));
    let nav = r##"<html><body><nav epub:type="landmarks"><ol><li><a href="titre.xhtml">x</a></li></ol></nav>
      <nav epub:type="toc"><ol>
        <li><a href="partie.xhtml">Première partie</a><ol>
          <li><a href="corps.xhtml#c1">Chapitre 1 : Le quai</a></li>
          <li><a href="corps.xhtml#c2">2</a><ol><li><a href="corps.xhtml#c2b">Section</a></li></ol></li></ol></li>
        <li><a href="fin.xhtml">Sans titre dans le texte</a></li>
        <li><a href="merci.xhtml">Merci</a></li>
      </ol></nav></body></html>"##;
    let body = format!(
        r#"<body><div id="c1"><h2>Chapitre 1</h2><h3>Le quai</h3>{PROSE}</div>
        <h2 id="c2">La crue</h2>{long}<h3 id="c2b">Section</h3>{PROSE}</body>"#
    );
    let end = format!("<body>{PROSE}</body>");
    let thanks = r#"<body epub:type="acknowledgments"><h1>Merci</h1><p>À tous.</p></body>"#;
    let pages = [
        (
            "titre.xhtml",
            "<body><h1>Les Écluses</h1><p>Éditions du Quai</p></body>",
        ),
        ("partie.xhtml", "<body><h1>Première partie</h1></body>"),
        ("corps.xhtml", &body),
        ("fin.xhtml", &end),
        ("merci.xhtml", thanks),
    ];
    let epub = BookFile::read(book(&pages, &[("nav.xhtml", nav)])).unwrap();
    assert_eq!(
        titles(&epub),
        titled(&[
            ("Les Écluses", false),
            ("Première partie — Chapitre 1 — Le quai", true),
            ("La crue", true),
            ("Sans titre dans le texte", true),
            ("Merci", false),
        ])
    );
    let shown = preview(&epub);
    assert_eq!(
        (&shown["title"], &shown["language"]),
        (&"Les Écluses".into(), &"fr".into())
    );
    let files = import(&epub);
    let names: Vec<_> = files.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(
        names,
        [
            "01-Première partie — Chapitre 1 — Le quai.md",
            "02-La crue.md",
            "03-Sans titre dans le texte.md"
        ]
    );
    assert_eq!(
        files[0].1,
        "# Première partie — Chapitre 1 — Le quai\n\nMaëlle regarde l’eau monter contre la porte.\n"
    );
    assert!(files[1].1.contains("\n\n### Section\n\n"));
    assert!(
        files[2]
            .1
            .starts_with("# Sans titre dans le texte\n\nMaëlle")
    );
}

#[test]
fn a_license_is_left_out_by_its_title() {
    let page = |title: &str| format!("<body><h2>{title}</h2>{PROSE}</body>");
    let (one, two, end) = (page("Le quai"), page("La crue"), page("Licence"));
    let pages = [("a.xhtml", &*one), ("b.xhtml", &*two), ("c.xhtml", &*end)];
    let expected = [("Le quai", true), ("La crue", true), ("Licence", false)];

    let untold = BookFile::read(book(&pages, &[])).unwrap();
    assert_eq!(titles(&untold), titled(&expected));

    let ncx = r#"<ncx><navMap><navPoint><navLabel><text>Le quai</text></navLabel><content src="a.xhtml"/></navPoint><navPoint><navLabel><text>La crue</text></navLabel><content src="b.xhtml"/></navPoint><navPoint><navLabel><text>Licence</text></navLabel><content src="c.xhtml"/></navPoint></navMap></ncx>"#;
    let listed = BookFile::read(book(&pages, &[("toc.ncx", ncx)])).unwrap();
    assert_eq!(titles(&listed), titled(&expected));
}

#[test]
fn a_long_chapter_title_is_not_replaced_by_that_of_its_part() {
    let long = "Où l’on apprend ce que chacun savait déjà de la crue ".repeat(3);
    let long = long.trim();
    let ncx = format!(
        r##"<ncx><navMap><navPoint><navLabel><text>Partie</text></navLabel><content src="p.xhtml"/>
          <navPoint><navLabel><text>{long}</text></navLabel><content src="a.xhtml"/></navPoint></navPoint></navMap></ncx>"##
    );
    let one = format!("<body><h2>{long}</h2>{PROSE}</body>");
    let pages = [
        ("p.xhtml", "<body><h1>Partie</h1></body>"),
        ("a.xhtml", &one),
    ];
    for others in [vec![("toc.ncx", ncx.as_str())], vec![]] {
        let epub = BookFile::read(book(&pages, &others)).unwrap();
        assert_eq!(titles(&epub), titled(&[(long, true)]));
        let text = &import(&epub)[0].1;
        assert!(text.starts_with(&format!("# {long}\n\n## Partie\n\nMaëlle")));
    }
}

#[test]
fn an_older_table_of_contents_is_read_too() {
    let ncx = r##"<ncx><navMap><navPoint><navLabel><text>I</text></navLabel><content src="tout.xhtml#a"/></navPoint>
      <navPoint><navLabel><text>II</text></navLabel><content src="tout.xhtml#b"/></navPoint></navMap></ncx>"##;
    let body = format!(r#"<body><a id="a"/>{PROSE}<p id="b">II</p>{PROSE}</body>"#);
    let epub = BookFile::read(book(&[("tout.xhtml", &body)], &[("toc.ncx", ncx)])).unwrap();
    assert_eq!(titles(&epub), titled(&[("I", true), ("II", true)]));
}

#[test]
fn chapters_are_found_without_a_table_of_contents() {
    let one = format!("<body><h1>Un</h1>{PROSE}</body>");
    let next = format!("<body>{PROSE}</body>");
    let two = format!("<body><h1>Deux</h1>{PROSE}</body>");
    // A file without a heading goes on with the chapter before it.
    let pages = [
        ("a.xhtml", one.as_str()),
        ("b.xhtml", &next),
        ("c.xhtml", &two),
    ];
    let epub = BookFile::read(book(&pages, &[])).unwrap();
    assert_eq!(titles(&epub), titled(&[("Un", true), ("Deux", true)]));

    let single = format!("<body><h1>Livre</h1><h2>Un</h2>{PROSE}<h2>Deux</h2>{PROSE}</body>");
    let epub = BookFile::read(book(&[("a.xhtml", &single)], &[])).unwrap();
    assert_eq!(
        titles(&epub),
        titled(&[("Livre — Un", true), ("Deux", true)])
    );

    let epub = BookFile::read(book(&[("a.xhtml", &next)], &[])).unwrap();
    assert_eq!(titles(&epub), titled(&[("", true)]));
}

#[test]
fn titles_without_a_heading_tag_are_found() {
    // Bold lines that open a file, without a table of contents.
    let one = format!("<body><p><b>I</b></p><p><strong>Le <i>quai</i></strong></p>{PROSE}</body>");
    let two = format!("<body><p><b>II</b></p>{PROSE}<p><b>Assez !</b></p></body>");
    let epub = BookFile::read(book(&[("a.xhtml", &one), ("b.xhtml", &two)], &[])).unwrap();
    assert_eq!(
        titles(&epub),
        titled(&[("I — Le quai", true), ("II", true)])
    );
    let files = import(&epub);
    assert!(files[0].1.starts_with("# I — Le quai\n\nMaëlle"));
    assert!(files[1].1.ends_with("**Assez \\!**\n") || files[1].1.ends_with("**Assez !**\n"));

    // Plain lines that say what the table of contents says. The first line of speech stays.
    let ncx = r#"<ncx><navMap><navPoint><navLabel><text>1. Le quai</text></navLabel><content src="a.xhtml"/></navPoint>
      <navPoint><navLabel><text>2. Louise</text></navLabel><content src="b.xhtml"/></navPoint></navMap></ncx>"#;
    let one = format!("<body><p>1</p><p>LE QUAI</p>{PROSE}</body>");
    let two = format!("<body><p>— Louise ?</p>{PROSE}</body>");
    let pages = [("a.xhtml", one.as_str()), ("b.xhtml", &two)];
    let files = import(&BookFile::read(book(&pages, &[("toc.ncx", ncx)])).unwrap());
    assert!(
        files[0].1.starts_with("# 1. Le quai\n\nMaëlle"),
        "{}",
        files[0].1
    );
    assert!(
        files[1].1.starts_with("# 2. Louise\n\n— Louise ?\n"),
        "{}",
        files[1].1
    );
}

#[test]
fn scene_breaks_become_the_separator_of_the_project() {
    let many = PROSE.repeat(6);
    let body = format!(
        r#"<body><h1>Un</h1><hr/>{many}<p>* * *</p>{PROSE}<p>&nbsp;</p>{PROSE}<hr/><h2>Note</h2>{PROSE}<p>⁂</p></body>"#
    );
    let epub = BookFile::read(book(&[("a.xhtml", &body)], &[])).unwrap();
    let mut chapters = chapters(&epub);
    chapters.truncate(1);
    chapters[0].title = "Un".into();
    let scratch = tempfile::tempdir().unwrap();
    let editor = Editor::create(&scratch.path().join("P"), "fr-FR".parse().unwrap()).unwrap();
    editor
        .import_book_file(&epub, &chapters, FileTarget::Append(None))
        .unwrap();
    let text = &texts(&scratch.path().join("P/manuscript"))[0].1;
    assert_eq!(text.matches("\n\n***\n\n").count(), 2, "{text}");
    assert!(text.ends_with("porte.\n") && text.starts_with("# Un\n\nMaëlle"));

    // A book with an empty line after every paragraph has no scenes there.
    let spaced = format!(
        "<body><h1>Un</h1>{}</body>",
        format!("{PROSE}<p>&#160;</p>").repeat(5)
    );
    let epub = BookFile::read(book(&[("a.xhtml", &spaced)], &[])).unwrap();
    assert!(!import(&epub)[0].1.contains("***"));
}

#[test]
fn notes_and_pictures_are_told_from_the_story() {
    let ornament = r#"<p><img src="o.png" alt="ornement"/></p>"#;
    let body = format!(
        r##"<body><h1>Un</h1><p>Le bief<a epub:type="noteref" href="notes.xhtml#n1">1</a> déborde.</p>{ornament}{PROSE}{ornament}{PROSE}{ornament}{PROSE}
        <p><img src="carte.png" alt="Carte"/></p></body>"##
    );
    let two = format!("<body><h1>Deux</h1>{PROSE}</body>");
    let notes = r##"<body><section epub:type="endnotes"><aside epub:type="footnote" id="n1"><p>Entre deux écluses.</p><p>Ou presque.</p></aside>
      <aside epub:type="footnote" id="n2"><p>Que rien n’appelle.</p></aside></section></body>"##;
    let pages = [
        ("a.xhtml", body.as_str()),
        ("b.xhtml", &two),
        ("notes.xhtml", notes),
    ];
    let epub = BookFile::read(book(&pages, &[])).unwrap();
    assert_eq!(preview(&epub)["images"], 1);
    let files = import(&epub);
    assert!(files[0].1.contains("Le bief[^1] déborde.\n\n***\n\nMaëlle"));
    assert!(
        files[0]
            .1
            .ends_with("\n\n[^1]: Entre deux écluses.\n\n    Ou presque.\n"),
        "{}",
        files[0].1
    );
    assert!(!files[1].1.contains("Entre deux") && files[1].1.contains("Que rien n’appelle."));
}

#[test]
fn a_book_that_cannot_be_read_is_refused() {
    let read = |bytes| BookFile::read(bytes).unwrap_err();
    let page = format!("<body>{PROSE}</body>");
    let good = book(&[("a.xhtml", &page)], &[]);
    assert_eq!(
        read(b"%PDF-1.7 a file of another kind".to_vec()),
        BookFileError::Unreadable
    );
    assert_eq!(read(Vec::new()), BookFileError::Unreadable);
    assert_eq!(
        read(good[..good.len() / 2].to_vec()),
        BookFileError::Unreadable
    );
    let empty = r#"<body><p><img src="scan.png"/></p></body>"#;
    assert_eq!(read(book(&[("a.xhtml", empty)], &[])), BookFileError::Empty);

    // A changed byte in the text does not reach the manuscript.
    let mut damaged = book(&[("a.xhtml", &page), ("b.xhtml", &page)], &[]);
    let needle = "Hidden".as_bytes();
    let at = damaged.windows(needle.len()).position(|it| it == needle);
    damaged[at.expect("the second page is not deflated")] = b'h';
    assert_eq!(read(damaged), BookFileError::Unreadable);

    let container = r#"<container><rootfile full-path="b.opf"/></container>"#;
    let package = r#"<package><manifest><item id="a" href="a.xhtml"/></manifest><spine><itemref idref="a"/></spine></package>"#;
    let locked = |algorithm: &str| {
        let lock = format!(
            r#"<encryption><enc:EncryptedData><enc:EncryptionMethod Algorithm="{algorithm}"/></enc:EncryptedData></encryption>"#
        );
        BookFile::read(zip(&[
            ("META-INF/container.xml", container),
            ("META-INF/encryption.xml", &lock),
            ("b.opf", package),
            ("a.xhtml", &page),
        ]))
    };
    assert_eq!(
        locked("http://www.w3.org/2001/04/xmlenc#aes128-cbc").unwrap_err(),
        BookFileError::Protected
    );
    assert!(locked("http://www.idpf.org/2008/embedding").is_ok());
}

#[test]
fn a_book_becomes_the_next_volume() {
    let one = format!("<body><h1>Où est-il ?</h1>{PROSE}</body>");
    let two = format!("<body><h1>Deux/trois</h1>{PROSE}</body>");
    let epub = BookFile::read(book(&[("a.xhtml", &one), ("b.xhtml", &two)], &[])).unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().join("Projet");
    let editor = Editor::create(&root, "fr-FR".parse().unwrap()).unwrap();
    let first = scratch.path().join("01.md");
    fs::write(&first, "Le premier tome.\n").unwrap();
    editor.import(None, &[first]).unwrap();
    let new = |title| FileTarget::New {
        title,
        first_title: "Tome 1",
    };

    // Nothing is written for chapters that do not fit the book.
    for wrong in [
        vec![],
        vec![(1, "A", true)],
        vec![(0, "A", true), (0, "B", true)],
        vec![(0, "A", true), (9999, "B", true)],
        vec![(0, " ", true)],
        vec![(0, "A", false)],
    ] {
        let wrong: Vec<_> = wrong
            .into_iter()
            .map(|(start, title, included)| FileChapter {
                start,
                title: title.into(),
                included,
            })
            .collect();
        assert!(
            editor
                .import_book_file(&epub, &wrong, new("Tome 2"))
                .is_err()
        );
    }
    assert!(root.join("manuscript/01.md").is_file());
    let workspace = editor
        .import_book_file(&epub, &chapters(&epub), new("Les Écluses"))
        .unwrap();
    let names: Vec<_> = workspace
        .chapters
        .iter()
        .map(|it| it.file_name.as_str())
        .collect();
    assert_eq!(
        names,
        [
            "Tome 1/01.md",
            "Les Écluses/01-Où est-il.md",
            "Les Écluses/02-Deux-trois.md"
        ]
    );
    assert!(workspace.chapters.iter().all(|it| it.revision_id.is_some()));

    // The same book again is another volume with files of its own.
    let again = editor
        .import_book_file(&epub, &chapters(&epub), new("Les Écluses"))
        .unwrap();
    assert_eq!((again.books.len(), again.chapters.len()), (3, 5));

    // An empty volume takes the chapters itself.
    let empty = editor.add_book("Tome 4", "").unwrap().books[3].id;
    let filled = editor
        .import_book_file(&epub, &chapters(&epub), FileTarget::Append(Some(empty)))
        .unwrap();
    assert_eq!((filled.books.len(), filled.chapters.len()), (4, 7));
    let project = Project::open(&root).unwrap();
    assert_eq!(project.manifest().unwrap().chapters.len(), 7);
}

#[test]
fn chapters_go_on_after_those_of_a_volume() {
    let one = format!("<body><h1>Où est-il ?</h1>{PROSE}</body>");
    let two = format!("<body><h1>Deux/trois</h1>{PROSE}</body>");
    let epub = BookFile::read(book(&[("a.xhtml", &one), ("b.xhtml", &two)], &[])).unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().join("Projet");
    let editor = Editor::create(&root, "fr-FR".parse().unwrap()).unwrap();
    let picked = ["1866 en mer.md", "Au revoir.md"].map(|name| {
        let path = scratch.path().join(name);
        fs::write(&path, format!("Le texte de {name}.\n")).unwrap();
        path
    });
    editor.import(None, &picked).unwrap();
    let names = |workspace: &narrative_editor::Workspace| -> Vec<String> {
        let chapters = workspace.chapters.iter();
        chapters.map(|it| it.file_name.clone()).collect()
    };
    let append = |id| editor.import_book_file(&epub, &chapters(&epub), FileTarget::Append(id));

    // A year is no place, so the two chapters that are there count.
    let grown = append(None).unwrap();
    let expected = [
        "1866 en mer.md",
        "Au revoir.md",
        "03-Où est-il.md",
        "04-Deux-trois.md",
    ];
    assert_eq!(names(&grown), expected);
    assert_eq!(
        fs::read_to_string(root.join("manuscript/Au revoir.md")).unwrap(),
        "Le texte de Au revoir.md.\n"
    );
    // A chapter that moved or left keeps its number, so that no name is taken twice.
    let ids: Vec<_> = grown.chapters.iter().map(|it| it.document_id).collect();
    editor.move_chapter(ids[3], Some(ids[0])).unwrap();
    let third = editor.chapter(ids[2]).unwrap();
    editor
        .archive_chapter(&third.binding, &third.file_name)
        .unwrap();
    let grown = append(None).unwrap();
    let expected = [
        "04-Deux-trois.md",
        "1866 en mer.md",
        "Au revoir.md",
        "05-Où est-il.md",
        "06-Deux-trois.md",
    ];
    assert_eq!(names(&grown), expected);

    // In a saga only the chosen volume grows.
    let target = FileTarget::New {
        title: "Tome 2",
        first_title: "Tome 1",
    };
    let saga = editor
        .import_book_file(&epub, &chapters(&epub), target)
        .unwrap();
    let grown = append(Some(saga.books[0].id)).unwrap();
    assert_eq!(names(&grown)[5], "Tome 1/07-Où est-il.md");
    assert_eq!(names(&grown)[7..], names(&saga)[5..]);
    assert!(append(None).is_err(), "a saga has to say which volume");

    // What was there stays when a chapter cannot be written.
    let before = texts(&root.join("manuscript/Tome 1"));
    let snapshots = root.join(".narrative/snapshots");
    fs::rename(&snapshots, root.join(".narrative/aside")).unwrap();
    fs::write(&snapshots, "").unwrap();
    assert!(append(Some(saga.books[0].id)).is_err());
    assert_eq!(texts(&root.join("manuscript/Tome 1")), before);
}

#[test]
fn a_volume_is_written_whole_or_not_at_all() {
    let one = format!("<body><h1>Un</h1>{PROSE}</body>");
    let epub = BookFile::read(book(&[("a.xhtml", &one)], &[])).unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().join("Projet");
    let titles = ["Tome 1".to_owned()];
    Project::init_saga(&root, "fr-FR".parse().unwrap(), "***".into(), &titles).unwrap();
    // Files left by an attempt that was cut short stay apart.
    let left = root.join("manuscript/Tome 2");
    fs::create_dir(&left).unwrap();
    fs::write(left.join("01-Un.md"), "Autre chose.\n").unwrap();
    let editor = Editor::open(&root).unwrap();
    let target = FileTarget::New {
        title: "Tome 2",
        first_title: "",
    };
    let workspace = editor
        .import_book_file(&epub, &chapters(&epub), target)
        .unwrap();
    assert_eq!(workspace.chapters[0].file_name, "Tome 2 2/01-Un.md");
    assert_eq!(
        fs::read_to_string(left.join("01-Un.md")).unwrap(),
        "Autre chose.\n"
    );

    // A snapshot that cannot be written undoes the chapter files.
    let empty = editor.add_book("Tome 3", "").unwrap().books[2].id;
    let snapshots = root.join(".narrative/snapshots");
    let aside = root.join(".narrative/aside");
    fs::rename(&snapshots, &aside).unwrap();
    fs::write(&snapshots, "").unwrap();
    let target = FileTarget::Append(Some(empty));
    assert!(
        editor
            .import_book_file(&epub, &chapters(&epub), target)
            .is_err()
    );
    assert!(texts(&root.join("manuscript/Tome 3")).is_empty());
}
