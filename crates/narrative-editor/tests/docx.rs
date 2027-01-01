//! Books in Word documents, as different programs write them, taken into a project.

mod archive;

use archive::zip;
use narrative_editor::{
    Editor,
    book_file::{BookFile, BookFileError, FORMATS, FileChapter, FileTarget},
};
use serde_json::Value;
use std::{fs, path::Path};

const STYLES: &str = r#"<w:styles>
<w:docDefaults><w:rPrDefault><w:rPr><w:sz w:val="24"/><w:lang w:val="fr-FR"/></w:rPr></w:rPrDefault></w:docDefaults>
<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>
<w:style w:type="paragraph" w:styleId="Titre"><w:name w:val="Title"/><w:rPr><w:sz w:val="56"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Titre1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/><w:pPr><w:outlineLvl w:val="0"/></w:pPr><w:rPr><w:b/><w:sz w:val="32"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Titre2"><w:name w:val="heading 2"/><w:basedOn w:val="Titre1"/><w:pPr><w:outlineLvl w:val="1"/></w:pPr></w:style>
<w:style w:type="paragraph" w:styleId="Chapitre"><w:name w:val="Mon chapitre"/><w:basedOn w:val="Titre1"/></w:style>
<w:style w:type="paragraph" w:styleId="Numero"><w:name w:val="Chapitre compté"/><w:basedOn w:val="Titre1"/><w:pPr><w:numPr><w:numId w:val="1"/></w:numPr></w:pPr></w:style>
<w:style w:type="paragraph" w:styleId="Pensee"><w:name w:val="Pensée"/><w:rPr><w:i/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Lettre"><w:name w:val="Quote"/></w:style>
<w:style w:type="paragraph" w:styleId="TM1"><w:name w:val="toc 1"/></w:style>
<w:style w:type="character" w:styleId="Accent"><w:name w:val="Emphasis"/><w:rPr><w:i/></w:rPr></w:style>
</w:styles>"#;

const NUMBERING: &str = r#"<w:numbering>
<w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="upperRoman"/><w:lvlText w:val="Chapitre %1"/></w:lvl></w:abstractNum>
<w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0"><w:numFmt w:val="bullet"/><w:lvlText w:val="–"/></w:lvl></w:abstractNum>
<w:abstractNum w:abstractNumId="2"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl><w:lvl w:ilvl="1"><w:start w:val="1"/><w:numFmt w:val="lowerLetter"/><w:lvlText w:val="%1.%2)"/></w:lvl></w:abstractNum>
<w:abstractNum w:abstractNumId="3"><w:lvl w:ilvl="0"><w:numFmt w:val="bullet"/><w:lvlText w:val="&#xF02D;"/></w:lvl></w:abstractNum>
<w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>
<w:num w:numId="5"><w:abstractNumId w:val="3"/></w:num>
<w:num w:numId="2"><w:abstractNumId w:val="1"/></w:num>
<w:num w:numId="3"><w:abstractNumId w:val="2"/></w:num>
<w:num w:numId="4"><w:abstractNumId w:val="2"/><w:lvlOverride w:ilvl="0"><w:startOverride w:val="7"/></w:lvlOverride></w:num>
</w:numbering>"#;

/// A document whose text is `body`, with other files beside it.
fn document(body: &str, others: &[(&str, &str)]) -> Vec<u8> {
    let mut links = String::new();
    let mut files = vec![(
        "_rels/.rels".to_owned(),
        r#"<Relationships><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#.to_owned(),
    )];
    let parts = [("styles", STYLES), ("numbering", NUMBERING)];
    for (kind, text) in parts.iter().chain(others) {
        links += &format!(
            r#"<Relationship Id="{kind}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/{kind}" Target="{kind}.xml"/>"#
        );
        files.push((format!("word/{kind}.xml"), (*text).to_owned()));
    }
    for number in 1..=2 {
        links += &format!(
            r#"<Relationship Id="image{number}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/image{number}.png"/>"#
        );
    }
    files.push((
        "word/_rels/document.xml.rels".into(),
        format!("<Relationships>{links}</Relationships>"),
    ));
    files.push((
        "word/document.xml".into(),
        format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="w"><w:body>{body}<w:sectPr><w:pgSz w:w="1"/></w:sectPr></w:body></w:document>"#
        ),
    ));
    let files: Vec<_> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    zip(&files)
}

/// A paragraph with a style.
fn styled(style: &str, text: &str) -> String {
    format!(r#"<w:p><w:pPr><w:pStyle w:val="{style}"/></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#)
}

/// A paragraph with properties, written by hand.
fn shaped(paragraph: &str, run: &str, text: &str) -> String {
    format!(
        r#"<w:p><w:pPr>{paragraph}</w:pPr><w:r><w:rPr>{run}</w:rPr><w:t xml:space="preserve">{text}</w:t></w:r></w:p>"#
    )
}

fn plain(text: &str) -> String {
    shaped("", "", text)
}

/// Paragraphs that make a chapter long enough to be one.
fn prose(name: &str) -> String {
    let words = "Le vent tournait autour du phare et personne ne voulait sortir. ".repeat(6);
    format!("{}{}", plain(&format!("{name} {words}")), plain(&words))
}

const PAGE: &str = r#"<w:p><w:r><w:br w:type="page"/></w:r></w:p>"#;
const EMPTY: &str = "<w:p/>";

fn read(body: &str) -> BookFile {
    BookFile::read(document(body, &[])).unwrap()
}

fn preview(book: &BookFile) -> Value {
    serde_json::to_value(book.preview()).unwrap()
}

fn chapters(book: &BookFile) -> Vec<FileChapter> {
    serde_json::from_value(preview(book)["chapters"].clone()).unwrap()
}

fn titles(book: &BookFile) -> Vec<(String, bool)> {
    let chapters = chapters(book).into_iter();
    chapters.map(|it| (it.title, it.included)).collect()
}

fn titled(titles: &[(&str, bool)]) -> Vec<(String, bool)> {
    let titles = titles.iter();
    titles
        .map(|(title, included)| ((*title).to_owned(), *included))
        .collect()
}

/// The text of each chapter once it is in a project.
fn import(book: &BookFile) -> Vec<String> {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().join("Phare");
    let editor = Editor::create(&root, "fr-FR".parse().unwrap()).unwrap();
    editor
        .import_book_file(book, &chapters(book), FileTarget::Append(None))
        .unwrap();
    texts(&root)
}

fn texts(folder: &Path) -> Vec<String> {
    let mut files: Vec<_> = fs::read_dir(folder.join("manuscript"))
        .unwrap()
        .map(|it| it.unwrap().path())
        .filter(|it| it.extension().is_some_and(|it| it == "md"))
        .collect();
    files.sort();
    files
        .iter()
        .map(|it| fs::read_to_string(it).unwrap())
        .collect()
}

/// The text of a document of one chapter, without its title.
fn text(body: &str) -> String {
    text_of(&read(&(styled("Titre1", "Un") + body)))
}

fn text_of(book: &BookFile) -> String {
    let texts = import(book);
    assert_eq!(texts.len(), 1);
    texts[0].strip_prefix("# Un\n\n").unwrap().to_owned()
}

#[test]
fn chapters_come_from_the_styles_of_headings() {
    let book = read(
        &[
            styled("Titre", "Le Phare"),
            plain("Une autrice"),
            PAGE.into(),
            styled("Titre1", "Table des matières"),
            styled("TM1", "L’arrivée 3"),
            styled("TM1", "La tempête 9"),
            styled("Chapitre", "L’arrivée"),
            prose("Un."),
            styled("Titre2", "Le port"),
            prose("Suite."),
            styled("Chapitre", "La tempête"),
            prose("Deux."),
            styled("Titre1", "Remerciements"),
            prose("Merci."),
        ]
        .concat(),
    );
    assert_eq!(
        titles(&book),
        titled(&[
            ("", false),
            ("Table des matières", false),
            ("L’arrivée", true),
            ("La tempête", true),
            ("Remerciements", false),
        ])
    );
    let seen = preview(&book);
    assert_eq!(seen["title"], "Le Phare");
    assert_eq!(seen["language"], "fr-FR");
    assert_eq!(seen["is_pdf"], false);
    assert_eq!(seen["has_changes"], false);
    assert!(!seen.to_string().contains("L’arrivée 3"));
}

#[test]
fn parts_and_a_title_above_the_chapters_are_not_chapters() {
    let parts = [
        styled("Titre1", "Première partie"),
        styled("Titre2", "L’arrivée"),
        prose("Un."),
        styled("Titre2", "La tempête"),
        prose("Deux."),
        styled("Titre1", "Deuxième partie"),
        styled("Titre2", "Le départ"),
        prose("Trois."),
    ];
    assert_eq!(
        titles(&read(&parts.concat())),
        titled(&[
            ("Première partie — L’arrivée", true),
            ("La tempête", true),
            ("Deuxième partie — Le départ", true),
        ])
    );
    let title = [
        styled("Titre1", "Le Phare"),
        styled("Titre2", "L’arrivée"),
        prose("Un."),
        styled("Titre2", "La tempête"),
        prose("Deux."),
    ];
    let book = read(&title.concat());
    let expected = [("", false), ("L’arrivée", true), ("La tempête", true)];
    assert_eq!(titles(&book), titled(&expected));
    assert_eq!(preview(&book)["title"], "Le Phare");
}

#[test]
fn the_numbers_word_adds_are_part_of_the_titles_and_the_text() {
    let list = |list: u8, level: u8, text: &str| {
        let numbers =
            format!(r#"<w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="{list}"/></w:numPr>"#);
        shaped(&numbers, "", text)
    };
    let book = read(
        &[
            styled("Numero", "L’arrivée"),
            list(2, 0, "Bonjour, dit-elle."),
            list(5, 0, "Bonsoir."),
            list(3, 0, "du pain"),
            list(3, 1, "du seigle"),
            list(3, 0, "de l’eau"),
            list(4, 0, "du sel"),
            list(0, 0, "Rien."),
            prose("Un."),
            r#"<w:p><w:pPr><w:pStyle w:val="Numero"/></w:pPr></w:p>"#.into(),
            prose("Deux."),
        ]
        .concat(),
    );
    let expected = [("Chapitre I — L’arrivée", true), ("Chapitre II", true)];
    assert_eq!(titles(&book), titled(&expected));
    let texts = import(&book);
    assert!(texts[0].contains(
        "– Bonjour, dit-elle.\n\n– Bonsoir.\n\n1. du pain\n\n1.a) du seigle\n\n2. de l’eau\n\n7. du sel\n\nRien.\n\n"
    ));
}

#[test]
fn titles_without_a_style_are_found_by_what_they_say_and_how_they_look() {
    let center = r#"<w:jc w:val="center"/>"#;
    let labels = [
        shaped(center, r#"<w:sz w:val="60"/>"#, "LE PHARE"),
        PAGE.into(),
        shaped(center, "", "Prologue"),
        prose("Zéro."),
        PAGE.into(),
        plain("Chapitre 1"),
        shaped(center, "<w:b/>", "L’arrivée"),
        prose("Un."),
        plain("Partir ?"),
        plain("— Ici."),
        plain("Part of me stayed"),
        PAGE.into(),
        plain("Chapitre 2"),
        prose("Deux."),
    ];
    assert_eq!(
        titles(&read(&labels.concat())),
        titled(&[
            ("", false),
            ("Prologue", true),
            ("Chapitre 1 — L’arrivée", true),
            ("Chapitre 2", true),
        ])
    );
    let pages = [
        shaped("", "<w:b/>", "L’arrivée"),
        prose("Un."),
        shaped("<w:pageBreakBefore/>", "<w:b/>", "La tempête"),
        prose("Deux."),
        "<w:p><w:pPr><w:sectPr/></w:pPr></w:p>".into(),
        shaped("", "<w:b/>", "Le départ"),
        prose("Trois."),
    ];
    let found = titles(&read(&pages.concat()));
    assert_eq!(
        found[1..],
        titled(&[("La tempête", true), ("Le départ", true)])
    );
    let large = [
        shaped("", r#"<w:sz w:val="36"/>"#, "L’arrivée"),
        prose("Un."),
        shaped("", r#"<w:sz w:val="36"/>"#, "La tempête"),
        prose("Deux."),
    ];
    let expected = [("L’arrivée", true), ("La tempête", true)];
    assert_eq!(titles(&read(&large.concat())), titled(&expected));

    let none = read(&(prose("Un.") + &prose("Deux.")));
    assert_eq!(titles(&none), titled(&[("", true)]));
}

#[test]
fn the_words_keep_their_marks() {
    let run = |look: &str, text: &str| {
        format!(r#"<w:r><w:rPr>{look}</w:rPr><w:t xml:space="preserve">{text}</w:t></w:r>"#)
    };
    let line = |style: &str, runs: &[String]| {
        let runs = runs.concat();
        format!(r#"<w:p><w:pPr><w:pStyle w:val="{style}"/></w:pPr>{runs}</w:p>"#)
    };
    let body = [
        line(
            "Normal",
            &[
                run("", "Il "),
                run("<w:i/>", "par"),
                run("<w:i/>", "tit "),
                run("<w:b/>", "vite"),
                run(r#"<w:b w:val="0"/>"#, " &amp; loin"),
                run("<w:vanish/>", " (caché)"),
                run("", ", 5 * 3."),
            ],
        ),
        line(
            "Pensee",
            &[
                run("", "Je "),
                run(r#"<w:rStyle w:val="Accent"/>"#, "dois"),
                run("", " partir."),
            ],
        ),
        line("Lettre", &[run("", "Chère Anne,")]),
        r#"<w:p><w:pPr><w:tabs><w:tab w:val="left"/></w:tabs></w:pPr><w:r><w:t>Un</w:t><w:tab/><w:t>deux</w:t><w:br/><w:t>vingt</w:t><w:noBreakHyphen/><w:t>trois</w:t><w:sym w:font="Wingdings" w:char="F0E0"/></w:r></w:p>"#.into(),
    ];
    assert_eq!(
        text(&body.concat()),
        "Il *partit* **vite** & loin, 5 \\* 3.\n\n*Je* dois *partir.*\n\n> Chère Anne,\n\nUn deux  \nvingt-trois→\n"
    );
}

#[test]
fn scenes_are_separated_by_marks_pictures_lines_and_empty_lines() {
    let picture = |number: u8| {
        format!(r#"<w:p><w:r><w:drawing><a:blip r:embed="image{number}"/></w:drawing></w:r></w:p>"#)
    };
    let after = |mark: &str| plain("Avant.") + mark + &plain("Après.");
    let both = "Avant.\n\n***\n\nAprès.\n";
    let border = r#"<w:p><w:pPr><w:pBdr><w:bottom w:val="single"/></w:pBdr></w:pPr></w:p>"#;
    let rule = r#"<w:p><w:r><w:pict><v:rect o:hr="t"/></w:pict></w:r></w:p>"#;
    let sign = r#"<w:p><w:r><w:sym w:font="Wingdings" w:char="F09A"/></w:r></w:p>"#;
    for mark in [&plain("***"), &plain("* * *"), border, rule, sign] {
        assert_eq!(text(&after(mark)), both, "{mark}");
    }
    // Empty lines separate scenes only where they are rare.
    let rare = after(EMPTY) + &plain("Suite.").repeat(10);
    assert!(text(&rare).starts_with(both));
    let usual = (plain("Suite.") + EMPTY).repeat(10);
    assert!(!text(&usual).contains("***"));
    let wide = usual.clone() + EMPTY + &plain("Après.") + EMPTY;
    let found = text(&(wide + &usual));
    assert_eq!(found.matches("***").count(), 1);
    assert!(found.contains("***\n\nAprès."));

    let ornament = (plain("Avant.") + &picture(1)).repeat(3) + &plain("Après.");
    let book = read(&(styled("Titre1", "Un") + &ornament + &picture(2) + &plain("Fin.")));
    assert_eq!(preview(&book)["images"], 1);
    assert_eq!(text_of(&book).matches("***").count(), 3);
}

#[test]
fn notes_follow_their_chapter() {
    let call = |kind: &str, id: u8| format!(r#"<w:r><w:{kind}Reference w:id="{id}"/></w:r>"#);
    let body = [
        styled("Titre1", "Un"),
        format!(
            "<w:p><w:r><w:t>Le phare</w:t></w:r>{}<w:r><w:t> brille</w:t></w:r>{}</w:p>",
            call("footnote", 2),
            call("endnote", 2)
        ),
    ];
    let foot = r#"<w:footnotes><w:footnote w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:footnote><w:footnote w:id="2"><w:p><w:r><w:footnoteRef/></w:r><w:r><w:t xml:space="preserve"> Bâti en </w:t></w:r><w:r><w:rPr><w:i/></w:rPr><w:t>1840</w:t></w:r></w:p><w:p><w:r><w:t>Puis refait.</w:t></w:r></w:p></w:footnote></w:footnotes>"#;
    let end = r#"<w:endnotes><w:endnote w:id="2"><w:p><w:r><w:t>Toute la nuit.</w:t></w:r></w:p></w:endnote></w:endnotes>"#;
    let bytes = document(&body.concat(), &[("footnotes", foot), ("endnotes", end)]);
    assert_eq!(
        text_of(&BookFile::read(bytes).unwrap()),
        "Le phare[^1] brille[^2]\n\n[^1]: Bâti en *1840*\n\n    Puis refait.\n\n[^2]: Toute la nuit.\n"
    );
}

#[test]
fn changes_are_taken_as_accepted() {
    let body = [
        styled("Titre1", "Un"),
        r#"<w:p><w:pPr><w:rPr><w:del w:id="1"/></w:rPr></w:pPr><w:r><w:t xml:space="preserve">Elle </w:t></w:r><w:del><w:r><w:delText>marche</w:delText></w:r></w:del><w:ins><w:r><w:rPr><w:rPrChange><w:rPr><w:i/></w:rPr></w:rPrChange></w:rPr><w:t>court</w:t></w:r></w:ins></w:p>"#.into(),
        r#"<w:p><w:moveFrom><w:r><w:t>ailleurs</w:t></w:r></w:moveFrom><w:r><w:t xml:space="preserve"> vite.</w:t><w:commentReference w:id="0"/></w:r></w:p>"#.into(),
    ];
    let book = read(&body.concat());
    assert_eq!(text_of(&book), "Elle court vite.\n");
    assert_eq!(preview(&book)["has_changes"], true);
}

#[test]
fn what_word_adds_around_the_text_is_told_from_it() {
    let field = |kind: &str| format!(r#"<w:r><w:fldChar w:fldCharType="{kind}"/></w:r>"#);
    let code = |code: &str| format!("<w:r><w:instrText>{code}</w:instrText></w:r>");
    let body = [
        // The table of contents, over two paragraphs.
        format!(
            "<w:p>{}{}{}<w:r><w:t>Un 3</w:t></w:r></w:p><w:p><w:r><w:t>Deux 9</w:t></w:r>{}</w:p>",
            field("begin"),
            code(r#" TOC \o "1-3" "#),
            field("separate"),
            field("end")
        ),
        r#"<w:p><w:pPr><w:framePr w:dropCap="drop"/></w:pPr><w:r><w:t>L</w:t></w:r></w:p>"#.into(),
        plain("e phare brille."),
        format!(
            "<w:p>{}{}{}<w:r><w:t>Le lien</w:t></w:r>{}<w:r><w:t> reste.</w:t></w:r></w:p>",
            field("begin"),
            code(r#" HYPERLINK "x" "#),
            field("separate"),
            field("end")
        ),
        r#"<w:p><w:r><mc:AlternateContent><mc:Choice><w:txbxContent><w:p><w:r><w:t>Encadré.</w:t></w:r></w:p></w:txbxContent></mc:Choice><mc:Fallback><w:p><w:r><w:t>Encadré.</w:t></w:r></w:p></mc:Fallback></mc:AlternateContent></w:r><w:r><w:t>Autour.</w:t></w:r></w:p>"#.into(),
        "<w:tbl><w:tr><w:tc><w:p><w:r><w:t>Case</w:t></w:r></w:p></w:tc></w:tr></w:tbl>".into(),
    ];
    assert_eq!(
        text(&body.concat()),
        "Le phare brille.\n\nLe lien reste.\n\nEncadré.\n\nAutour.\n\nCase\n"
    );
    // A field that nothing ends must not hide the book.
    let open = format!("<w:p>{}{}</w:p>", field("begin"), code("TOC"));
    assert_eq!(text(&(open + &plain("La suite."))), "La suite.\n");
}

#[test]
fn a_file_that_cannot_be_read_says_why() {
    let why = |bytes: Vec<u8>| BookFile::read(bytes).unwrap_err();
    assert_eq!(why(document("<w:p/>", &[])), BookFileError::Empty);
    let mut old = vec![0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1];
    old.extend([0; 600]);
    assert_eq!(why(old.clone()), BookFileError::OldWord);
    let name = "EncryptedPackage".encode_utf16();
    old.extend(name.flat_map(u16::to_le_bytes));
    assert_eq!(why(old), BookFileError::Protected);
    let mut cut = document(&plain("Texte."), &[]);
    cut.truncate(cut.len() / 2);
    assert_eq!(why(cut), BookFileError::Unreadable);
    assert!(FORMATS.iter().any(|it| it.extensions.contains(&"docx")));
}

/// Opens documents with these names and texts as one book.
fn open(files: &[(&str, String)]) -> Result<BookFile, (String, BookFileError)> {
    let folder = tempfile::tempdir().unwrap();
    let paths = files.iter().map(|(name, body)| {
        let path = folder.path().join(name);
        fs::write(&path, document(body, &[])).unwrap();
        path
    });
    BookFile::open_parts(paths.collect()).map_err(|(path, error)| {
        let name = path.file_name().unwrap().to_string_lossy();
        (name.into_owned(), error)
    })
}

#[test]
fn a_file_for_each_chapter_makes_a_book_in_the_order_of_their_names() {
    let order = |names: &[&str]| -> Vec<String> {
        let files: Vec<_> = names.iter().map(|it| (*it, plain("Il pleut."))).collect();
        let found = titles(&open(&files).unwrap()).into_iter();
        found.map(|(title, _)| title).collect()
    };
    let names = [
        "Chapitre 10",
        "Épilogue",
        "Chapitre 2",
        "Prologue",
        "Chapitre 1",
    ];
    let names = names.map(|it| format!("{it}.docx"));
    assert_eq!(
        order(&names.each_ref().map(String::as_str)),
        [
            "Prologue",
            "Chapitre 1",
            "Chapitre 2",
            "Chapitre 10",
            "Épilogue"
        ]
    );
    assert_eq!(
        order(&[
            "Phare - IX.docx",
            "Phare - V.docx",
            "Phare - Prologue.docx",
            "Phare - X.docx"
        ]),
        ["Prologue", "", "", ""]
    );
    assert_eq!(
        order(&["02_la_tempête.docx", "01 - L’arrivée.docx", "10.docx"]),
        ["L’arrivée", "la tempête", ""]
    );
}

#[test]
fn the_title_of_each_file_is_that_of_its_chapter() {
    let center = r#"<w:jc w:val="center"/>"#;
    let book = open(&[
        // The same title of the book above each chapter, and scenes below.
        (
            "1.docx",
            [
                styled("Titre", "Le Phare"),
                styled("Titre1", "L’arrivée"),
                styled("Titre2", "Scène 1"),
                plain("Un."),
                styled("Titre2", "Scène 2"),
                plain("Deux."),
            ]
            .concat(),
        ),
        (
            "2.docx",
            styled("Titre", "Le Phare") + &styled("Titre1", "La tempête") + &plain("Trois."),
        ),
        (
            "3.docx",
            shaped(center, "<w:b/>", "La nuit") + &prose("Quatre."),
        ),
        ("4.docx", styled("Titre", "Le jour") + &plain("Cinq.")),
        // A part with its chapters, then two chapters alike.
        (
            "5.docx",
            [
                styled("Titre1", "Deuxième partie"),
                styled("Titre2", "Le retour"),
                plain("Six."),
                styled("Titre2", "Le départ"),
                plain("Sept."),
            ]
            .concat(),
        ),
        (
            "6.docx",
            plain("Chapitre 8") + &plain("Huit.") + &plain("Chapitre 9") + &plain("Neuf."),
        ),
        ("7.docx", EMPTY.into()),
        (
            "8.docx",
            styled("Titre1", "Remerciements") + &plain("Merci."),
        ),
    ])
    .unwrap();
    assert_eq!(
        titles(&book),
        titled(&[
            ("L’arrivée", true),
            ("La tempête", true),
            ("La nuit", true),
            ("Le jour", true),
            ("Deuxième partie — Le retour", true),
            ("Le départ", true),
            ("Chapitre 8", true),
            ("Chapitre 9", true),
            ("Remerciements", false),
        ])
    );
    let seen = preview(&book);
    assert_eq!(
        (&seen["title"], &seen["files"]),
        (&"Le Phare".into(), &7.into())
    );
    let texts = import(&book);
    assert_eq!(
        texts[0],
        "# L’arrivée\n\n## Scène 1\n\nUn.\n\n## Scène 2\n\nDeux.\n"
    );
    assert_eq!(texts[5], "# Le départ\n\nSept.\n");
}

#[test]
fn the_author_can_change_the_order_of_the_files() {
    let book = open(&[
        ("a.docx", styled("Titre1", "Un") + &plain("Premier.")),
        ("b.docx", styled("Titre1", "Deux") + &plain("Deuxième.")),
        ("c.docx", styled("Titre1", "Trois") + &plain("Troisième.")),
    ])
    .unwrap();
    let write = |chapters: &[FileChapter]| {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().join("Phare");
        let editor = Editor::create(&root, "fr-FR".parse().unwrap()).unwrap();
        editor
            .import_book_file(&book, chapters, FileTarget::Append(None))
            .map(|_| texts(&root))
    };
    let mut kept = chapters(&book);
    kept.rotate_left(1);
    assert_eq!(
        write(&kept).unwrap(),
        [
            "# Deux\n\nDeuxième.\n",
            "# Trois\n\nTroisième.\n",
            "# Un\n\nPremier.\n"
        ]
    );
    kept[1] = kept[0].clone();
    assert!(write(&kept).is_err());
}

#[test]
fn notes_and_errors_are_told_from_file_to_file() {
    let folder = tempfile::tempdir().unwrap();
    let noted = |text: &str| {
        let call = r#"<w:r><w:footnoteReference w:id="1"/></w:r>"#;
        let body = format!("<w:p><w:r><w:t>{text}</w:t></w:r>{call}</w:p>");
        let note = format!(
            r#"<w:footnotes><w:footnote w:id="1"><w:p><w:r><w:t>Note {text}</w:t></w:r></w:p></w:footnote></w:footnotes>"#
        );
        document(&body, &[("footnotes", &note)])
    };
    let paths = ["1.docx", "2.docx"].map(|it| folder.path().join(it));
    fs::write(&paths[0], noted("Un")).unwrap();
    fs::write(&paths[1], noted("Deux")).unwrap();
    let book = BookFile::open_parts(paths.to_vec()).unwrap();
    let mut kept = chapters(&book);
    for (number, chapter) in kept.iter_mut().enumerate() {
        chapter.title = format!("Chapitre {number}");
    }
    let root = folder.path().join("Phare");
    let editor = Editor::create(&root, "fr-FR".parse().unwrap()).unwrap();
    editor
        .import_book_file(&book, &kept, FileTarget::Append(None))
        .unwrap();
    assert!(texts(&root)[1].ends_with("Deux[^2]\n\n[^2]: Note Deux\n"));

    fs::write(&paths[1], "abîmé").unwrap();
    let error = BookFile::open_parts(paths.to_vec()).unwrap_err();
    assert_eq!(error, (paths[1].clone(), BookFileError::Unreadable));
    let empty = open(&[("1.docx", EMPTY.into()), ("2.docx", EMPTY.into())]);
    assert_eq!(empty.unwrap_err(), ("1.docx".into(), BookFileError::Empty));
}

#[test]
fn a_document_with_one_chapter_is_read_as_that_chapter() {
    let read = |name: &str, body: String| -> (Vec<String>, Option<String>) {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join(name);
        fs::write(&path, document(&body, &[])).unwrap();
        let book = BookFile::open(&path).unwrap();
        let found = titles(&book).into_iter().filter(|it| it.1).map(|it| it.0);
        let preview = serde_json::to_value(book.preview()).unwrap();
        (
            found.collect(),
            preview["title"].as_str().map(str::to_owned),
        )
    };
    let named = |name: &str, body| read(name, body).0;
    // Its title is the line that stands out, or else the name of the file.
    let bold = shaped("", "<w:b/>", "Chapitre 13");
    assert_eq!(named("a.docx", bold + &prose("Un.")), ["Chapitre 13"]);
    assert_eq!(named("Chapitre 13.docx", prose("Un.")), ["Chapitre 13"]);
    assert_eq!(named("13 - Le retour.docx", prose("Un.")), ["Le retour"]);
    assert_eq!(named("13.docx", prose("Un.")), [""]);
    // The headings under the title of a chapter are its scenes.
    let scenes = styled("Titre2", "Le port") + &prose("Un.") + &styled("Titre2", "La mer");
    let body = |title| styled("Titre1", title) + &scenes + &prose("Deux.");
    assert_eq!(named("a.docx", body("Chapitre 13")), ["Chapitre 13"]);
    let (chapters, title) = read("a.docx", body("Le phare"));
    assert_eq!(chapters, ["Le port", "La mer"]);
    assert_eq!(title.as_deref(), Some("Le phare"));
    // A number can be the title of a book, and a volume holds chapters.
    for title in ["1984", "Tome 2"] {
        assert_eq!(named("a.docx", body(title)).len(), 2, "{title}");
    }
}

#[test]
fn a_document_of_the_library_keeps_its_headings() {
    let body = [
        styled("Titre1", "Phares"),
        plain("La lampe brûle de l’huile."),
        styled("Titre2", "Marées"),
        plain("La mer monte."),
        plain("Puis elle descend."),
    ]
    .concat();
    let bytes = document(&body, &[]);
    let (_, text) = narrative_editor::library::read("phares.docx", &bytes).unwrap();
    let sections: Vec<_> = text
        .sections
        .iter()
        .map(|it| (it.headings.join(" > "), it.text.as_str()))
        .collect();
    assert_eq!(
        sections,
        [
            ("Phares".to_owned(), "La lampe brûle de l’huile."),
            (
                "Phares > Marées".to_owned(),
                "La mer monte.\n\nPuis elle descend."
            ),
        ]
    );
    // A file that lies about what it is.
    assert!(narrative_editor::library::read("phares.pdf", &bytes).is_err());
    assert!(narrative_editor::library::read("phares.docx", b"PK broken").is_err());
}
