//! PDF files made here, letter by letter, from made-up text.

use narrative_editor::{
    Editor,
    book_file::{BookFile, BookFileError, FileChapter, FileTarget},
};
use std::fs;

const FONTS: [&str; 3] = ["Courier", "Courier-Oblique", "Courier-Bold"];
const PLAIN: usize = 0;
const ITALIC: usize = 1;
const BOLD: usize = 2;
const SIZE: f64 = 10.0;
/// The width of a letter of ten points.
const STEP: f64 = 6.0;
const LEFT: f64 = 60.0;
const PITCH: f64 = 12.0;

#[derive(Default)]
struct Page {
    content: String,
}

impl Page {
    fn put(&mut self, font: usize, size: f64, x: f64, y: f64, text: &str) -> &mut Self {
        let bytes: String = text
            .chars()
            .map(|it| match it {
                '—' => "\\227".to_owned(),
                '’' => "\\222".to_owned(),
                '(' | ')' | '\\' => format!("\\{it}"),
                it if it.is_ascii() => it.to_string(),
                it => format!("\\{:03o}", it as u32),
            })
            .collect();
        self.content.push_str(&format!(
            "BT /F{font} {size} Tf {x} {} Td ({bytes}) Tj ET\n",
            600.0 - y
        ));
        self
    }

    /// Lines of the text of the book. Those that start with a tab are indented.
    fn lines(&mut self, y: f64, lines: &[&str]) -> &mut Self {
        for (at, line) in lines.iter().enumerate() {
            let text = line.trim_start_matches('\t');
            let indent = if line.starts_with('\t') { 18.0 } else { 0.0 };
            self.put(PLAIN, SIZE, LEFT + indent, y + PITCH * at as f64, text);
        }
        self
    }
}

/// Builds the file. `more` is added to its catalog, and `objects` come after the pages.
fn pdf(pages: &[Page], more: &str, objects: &[String]) -> Vec<u8> {
    let first_page = 3 + FONTS.len();
    let kids: String = (0..pages.len())
        .map(|it| format!("{} 0 R ", first_page + it * 2))
        .collect();
    let mut all = vec![
        format!("<</Type/Catalog/Pages 2 0 R {more}>>"),
        format!(
            "<</Type/Pages/Count {}/Kids[{kids}]/MediaBox[0 0 480 600]>>",
            pages.len()
        ),
    ];
    let mut fonts = String::new();
    for (at, name) in FONTS.iter().enumerate() {
        fonts.push_str(&format!("/F{at} {} 0 R ", 3 + at));
        all.push(format!(
            "<</Type/Font/Subtype/Type1/BaseFont/{name}/Encoding/WinAnsiEncoding>>"
        ));
    }
    for (at, page) in pages.iter().enumerate() {
        all.push(format!(
            "<</Type/Page/Parent 2 0 R/Resources<</Font<<{fonts}>>>>/Contents {} 0 R>>",
            first_page + at * 2 + 1
        ));
        all.push(format!(
            "<</Length {}>>stream\n{}endstream",
            page.content.len(),
            page.content
        ));
    }
    all.extend_from_slice(objects);
    write(&all, "")
}

fn write(objects: &[String], trailer: &str) -> Vec<u8> {
    let mut file = "%PDF-1.7\n".to_owned();
    let mut places = Vec::new();
    for (at, object) in objects.iter().enumerate() {
        places.push(file.len());
        file.push_str(&format!("{} 0 obj\n{object}\nendobj\n", at + 1));
    }
    let start = file.len();
    file.push_str(&format!(
        "xref\n0 {}\n0000000000 65535 f \n",
        places.len() + 1
    ));
    for place in &places {
        file.push_str(&format!("{place:010} 00000 n \n"));
    }
    file.push_str(&format!(
        "trailer<</Size {}/Root 1 0 R{trailer}>>\nstartxref\n{start}\n%%EOF\n",
        places.len() + 1
    ));
    file.into_bytes()
}

/// Puts the book in a new project and returns the chapters it writes.
fn import(file: Vec<u8>) -> Vec<String> {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().join("Livre");
    let editor = Editor::create(&root, "fr-FR".parse().unwrap()).unwrap();
    let book = BookFile::read(file).unwrap();
    let preview = serde_json::to_value(book.preview()).unwrap();
    let mut chapters: Vec<FileChapter> =
        serde_json::from_value(preview["chapters"].clone()).unwrap();
    for chapter in &mut chapters {
        if chapter.title.is_empty() {
            chapter.title = "Sans titre".to_owned();
        }
    }
    editor
        .import_book_file(&book, &chapters, FileTarget::Append(None))
        .unwrap();
    let mut files: Vec<_> = fs::read_dir(root.join("manuscript"))
        .unwrap()
        .map(|it| it.unwrap().path())
        .collect();
    files.sort();
    files
        .iter()
        .map(|it| fs::read_to_string(it).unwrap())
        .collect()
}

/// Two full lines, so that the right edge of the text is known.
const FULL: [&str; 2] = [
    "La barque quitta le quai avant le lever du soleil, sans un",
    "bruit, et personne au village ne remarqua son grand départ.",
];

fn chapter(number: usize, page: usize) -> Page {
    let mut it = Page::default();
    it.put(PLAIN, 8.0, 200.0, 30.0, "Les Eaux calmes")
        .put(PLAIN, 14.0, 180.0, 100.0, &format!("Chapitre {number}"))
        .lines(
            150.0,
            &["\tLe matin, la brume couvrait encore la rivière et les"],
        )
        .lines(162.0, &FULL)
        .lines(186.0, &["\tNora attendit."])
        .lines(
            198.0,
            &[&format!("\t— Tu viens ? demanda-t-elle {number} fois.")],
        )
        .put(PLAIN, 8.0, 230.0, 570.0, &page.to_string());
    it
}

#[test]
fn chapters_and_paragraphs_are_put_together_again() {
    let pages: Vec<_> = (1..=4).map(|it| chapter(it, it + 6)).collect();
    let chapters = import(pdf(&pages, "", &[]));

    assert_eq!(chapters.len(), 4);
    assert_eq!(
        chapters[2].trim(),
        "# Chapitre 3\n\nLe matin, la brume couvrait encore la rivière et les La barque quitta \
         le quai avant le lever du soleil, sans un bruit, et personne au village ne remarqua son \
         grand départ.\n\nNora attendit.\n\n— Tu viens ? demanda-t-elle 3 fois."
    );
}

#[test]
fn a_paragraph_goes_on_over_a_broken_word_and_a_page() {
    let mut first = Page::default();
    first
        .lines(
            100.0,
            &["\tNora regarda la lanterne et compta les pas jusqu'au"],
        )
        .lines(112.0, &FULL)
        .lines(
            136.0,
            &["\tElle posa la lanterne, puis chercha encore une autre lan-"],
        );
    let mut second = Page::default();
    second
        .lines(
            100.0,
            &["terne dans le coffre. Il en restait une, tout au fond. Peut-"],
        )
        .lines(112.0, &["être deux."])
        .lines(124.0, &["\tLa nuit tombait."]);
    let chapters = import(pdf(&[first, second], "", &[]));

    assert_eq!(chapters.len(), 1);
    assert!(
        chapters[0].contains(
            "chercha encore une autre lanterne dans le coffre. Il en restait une, tout au fond. \
             Peut-être deux.\n\nLa nuit tombait."
        ),
        "{}",
        chapters[0]
    );
}

#[test]
fn italics_and_notes_are_kept() {
    let mut page = Page::default();
    page.lines(
        100.0,
        &["\tLe matin, la brume couvrait encore la rivière et les"],
    )
    .lines(112.0, &FULL)
    .put(PLAIN, SIZE, LEFT + 18.0, 136.0, "Nora lisait")
    .put(ITALIC, SIZE, LEFT + 18.0 + STEP * 12.0, 136.0, "Le Phare")
    .put(PLAIN, SIZE, LEFT + 18.0 + STEP * 20.0, 136.0, ", son livre")
    .put(PLAIN, 6.0, LEFT + 18.0 + STEP * 31.0, 132.0, "1")
    .put(PLAIN, SIZE, LEFT + 18.0 + STEP * 31.0 + 3.6, 136.0, ".")
    .put(PLAIN, 7.0, LEFT, 540.0, "1. Un roman de marins,")
    .put(PLAIN, 7.0, LEFT, 549.0, "perdu depuis longtemps.");
    let chapters = import(pdf(&[page], "", &[]));

    assert!(
        chapters[0].contains("Nora lisait *Le Phare*, son livre[^1]."),
        "{}",
        chapters[0]
    );
    assert!(
        chapters[0].contains("[^1]: Un roman de marins, perdu depuis longtemps."),
        "{}",
        chapters[0]
    );
}

#[test]
fn bookmarks_say_where_the_chapters_start() {
    let page = |title: &str| {
        let mut it = Page::default();
        it.put(BOLD, SIZE, LEFT, 100.0, title)
            .lines(
                112.0,
                &["Le matin, la brume couvrait encore la rivière et les"],
            )
            .lines(124.0, &FULL)
            .lines(148.0, &FULL)
            .lines(172.0, &FULL);
        it
    };
    let pages = [page("Le Quai"), page("La Barque")];
    // The objects after the pages start at 10: the list, then its two lines.
    let objects = [
        "<</Type/Outlines/First 11 0 R/Last 12 0 R/Count 2>>".to_owned(),
        "<</Title(Le Quai)/Parent 10 0 R/Next 12 0 R/Dest[6 0 R/XYZ 0 510 0]>>".to_owned(),
        "<</Title<FEFF004C00610020004200610072007100750065>/Parent 10 0 R/A<</S/GoTo/D[8 0 R/Fit]>>>>"
            .to_owned(),
    ];
    let chapters = import(pdf(&pages, "/Outlines 10 0 R", &objects));

    assert_eq!(chapters.len(), 2);
    assert!(
        chapters[0].starts_with("# Le Quai\n\nLe matin"),
        "{}",
        chapters[0]
    );
    assert!(
        chapters[1].starts_with("# La Barque\n\nLe matin"),
        "{}",
        chapters[1]
    );
}

#[test]
fn the_text_under_a_scanned_page_is_read() {
    let mut page = Page::default();
    page.content.push_str("3 Tr\n");
    page.lines(100.0, &FULL);
    let chapters = import(pdf(&[page], "", &[]));
    assert!(chapters[0].contains("sans un bruit"), "{}", chapters[0]);
}

#[test]
fn a_file_without_readable_text_is_refused() {
    let empty = BookFile::read(pdf(&[Page::default(), Page::default()], "", &[]));
    assert!(matches!(empty, Err(BookFileError::Empty)));

    let damaged = BookFile::read(b"%PDF-1.7\nnothing else".to_vec());
    assert!(matches!(damaged, Err(BookFileError::Unreadable)));

    let key = "0".repeat(64);
    let protected = write(
        &[
            "<</Type/Catalog/Pages 2 0 R>>".to_owned(),
            "<</Type/Pages/Count 0/Kids[]>>".to_owned(),
            format!("<</Filter/Standard/V 1/R 2/P -4/O<{key}>/U<{key}>>>"),
        ],
        "/Encrypt 3 0 R/ID[<00><00>]",
    );
    assert!(matches!(
        BookFile::read(protected),
        Err(BookFileError::Protected)
    ));
}

#[test]
fn letters_without_a_name_are_refused() {
    let mut page = Page::default();
    page.lines(100.0, &FULL);
    let file = String::from_utf8(pdf(&[page], "", &[])).unwrap();
    // Each letter gets a name that only this file knows.
    let names: String = (0..224).map(|it| format!("/zz{it}q")).collect();
    let file = file.replace(
        "/Encoding/WinAnsiEncoding",
        &format!("/Encoding<</Differences[32{names}]>>"),
    );
    let result = BookFile::read(file.into_bytes());
    assert!(matches!(result, Err(BookFileError::Garbled)));
}

#[test]
fn a_document_of_the_library_keeps_its_pages() {
    let mut pages = [Page::default(), Page::default()];
    pages[0].lines(
        60.0,
        &[
            "\tLa lampe du phare brule de l'huile.",
            "\tElle s'eteint a l'aube.",
        ],
    );
    // A page needs a line at the margin for an indent to show.
    pages[1].lines(60.0, &FULL);
    pages[1].lines(200.0, &["\tLa mer monte deux fois par jour."]);
    let bytes = pdf(&pages, "", &[]);
    let (_, text) = narrative_editor::library::read("phares.PDF", &bytes).unwrap();
    let found = |words: &str| {
        let section = text
            .sections
            .iter()
            .find(|it| it.text.contains(words))
            .unwrap();
        section.page
    };
    assert_eq!(found("La lampe"), Some(1));
    assert_eq!(found("La mer"), Some(2));
    // The author hears that columns and tables are guessed.
    assert_eq!(text.warnings, ["layout"]);
    // A page that only shows a picture has no text, and none is made up.
    let empty = pdf(&[Page::default()], "", &[]);
    assert!(narrative_editor::library::read("scan.pdf", &empty).is_err());
    assert!(narrative_editor::library::read("faux.pdf", &bytes[..200]).is_err());
}
