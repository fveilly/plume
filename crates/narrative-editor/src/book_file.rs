//! Reads a finished book, an EPUB, a PDF or a Word document, and finds its chapters, so that the
//! author can take it into the project. The file is read and never written.
//!
//! Each format is a feature of the crate, so that a build can leave out what only it needs.

// Each format uses a part of what they share.
#![cfg_attr(
    not(all(
        feature = "import-docx",
        feature = "import-epub",
        feature = "import-pdf"
    )),
    allow(dead_code, unused_variables)
)]

#[cfg(any(feature = "import-docx", feature = "import-epub"))]
mod archive;
#[cfg(feature = "import-docx")]
mod docx;
#[cfg(feature = "import-epub")]
mod epub;
#[cfg(any(feature = "import-docx", feature = "import-pdf"))]
mod headings;
mod markdown;
#[cfg(any(feature = "import-docx", feature = "import-epub"))]
mod markup;
#[cfg(any(feature = "import-docx", feature = "import-epub"))]
mod paragraph;
#[cfg(feature = "import-pdf")]
mod pdf;

use crate::{Editor, Result, Workspace};
use markdown::plain_markdown;
use narrative_project::{NewChapter, library::Section};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    ops::Range,
    path::{Path, PathBuf},
};
use thiserror::Error;
use uuid::Uuid;

/// A kind of file that this build reads.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Format {
    pub name: &'static str,
    /// What the names of its files end with.
    pub extensions: &'static [&'static str],
    /// Whether several files can be the chapters of one book.
    pub is_for_chapters: bool,
}

pub const FORMATS: &[Format] = &[
    #[cfg(feature = "import-docx")]
    Format {
        name: "Word",
        // The old one is only recognized, to tell the author how to go on.
        extensions: &["docx", "docm", "dotx", "doc"],
        is_for_chapters: true,
    },
    #[cfg(feature = "import-epub")]
    Format {
        name: "EPUB",
        extensions: &["epub"],
        is_for_chapters: false,
    },
    #[cfg(feature = "import-pdf")]
    Format {
        name: "PDF",
        extensions: &["pdf"],
        is_for_chapters: false,
    },
];

const MAX_FILE_BYTES: u64 = 512 * 1024 * 1024;
const MAX_TITLE: usize = 120;
const PREVIEW: usize = 160;
/// A line of the table of contents with less text of its own is a part that holds chapters.
const PART_WORDS: usize = 100;

#[derive(Clone, Copy, Debug, Eq, Error, PartialEq)]
pub enum BookFileError {
    #[error("this file cannot be read, or it is damaged")]
    Unreadable,
    #[error("this book is protected, so its text cannot be read")]
    Protected,
    #[error("this book is too large")]
    TooLarge,
    #[error("this book has no text")]
    Empty,
    #[error("the letters of this book cannot be told")]
    Garbled,
    #[error("this file has the old format of Word; save it as .docx")]
    OldWord,
    #[error("the chapters do not match this book")]
    Chapters,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Kind {
    Heading(u8),
    Text,
    Break,
    /// An empty line, which can separate two scenes.
    Blank,
    Image,
}

/// A paragraph, a heading or what stands between them.
#[derive(Debug)]
struct Block {
    kind: Kind,
    /// Markdown for a paragraph, plain text for a heading, the file of an image.
    text: String,
    /// Whether it is part of a note, which is kept apart.
    is_note: bool,
    /// The numbers of the notes it calls.
    calls: Vec<usize>,
    /// The words of a short paragraph, which can be a title without its tag.
    line: Option<Line>,
    /// The page it starts on, from 1, when the file has pages.
    page: Option<usize>,
}

#[derive(Debug)]
struct Line {
    text: String,
    is_bold: bool,
}

impl Block {
    fn new(kind: Kind, text: String) -> Self {
        Self {
            kind,
            text,
            is_note: false,
            calls: Vec::new(),
            line: None,
            page: None,
        }
    }

    fn is_visible(&self) -> bool {
        !self.is_note && matches!(self.kind, Kind::Heading(_) | Kind::Text)
    }

    fn words(&self) -> usize {
        if self.kind != Kind::Text || self.is_note {
            return 0;
        }
        self.text
            .split_whitespace()
            .filter(|word| word.contains(char::is_alphanumeric))
            .count()
    }
}

/// A chapter: the blocks from `start` up to the next one.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FileChapter {
    pub start: usize,
    /// Empty when the book gives none.
    pub title: String,
    pub included: bool,
}

#[derive(Debug, Serialize)]
struct BlockPreview<'a> {
    kind: &'static str,
    #[serde(skip_serializing_if = "str::is_empty")]
    text: &'a str,
    #[serde(skip_serializing_if = "is_zero")]
    words: usize,
}

fn is_zero(count: &usize) -> bool {
    *count == 0
}

/// What the author sees before the book is taken in.
#[derive(Debug, Serialize)]
pub struct FilePreview<'a> {
    /// The chapters follow the names of these files when there are several.
    files: usize,
    /// Its paragraphs are worked out, and can be wrong.
    pub is_pdf: bool,
    /// It holds changes or comments that are waiting for the author.
    pub has_changes: bool,
    title: Option<&'a str>,
    language: Option<&'a str>,
    /// Pictures stay in the file.
    images: usize,
    blocks: Vec<BlockPreview<'a>>,
    chapters: &'a [FileChapter],
}

/// Where the chapters go.
pub enum FileTarget<'a> {
    /// A new book at the end. `first_title` names the book of a project that had only one.
    New {
        title: &'a str,
        first_title: &'a str,
    },
    /// The end of a book; none for a project that is a single book.
    Append(Option<Uuid>),
}

#[derive(Debug)]
pub struct BookFile {
    files: usize,
    is_pdf: bool,
    has_changes: bool,
    title: Option<String>,
    language: Option<String>,
    images: usize,
    blocks: Vec<Block>,
    notes: HashMap<usize, String>,
    chapters: Vec<FileChapter>,
}

fn read_file(path: &Path) -> std::result::Result<Vec<u8>, BookFileError> {
    let size = fs::metadata(path)
        .map_err(|_| BookFileError::Unreadable)?
        .len();
    if size > MAX_FILE_BYTES {
        return Err(BookFileError::TooLarge);
    }
    fs::read(path).map_err(|_| BookFileError::Unreadable)
}

impl BookFile {
    pub fn open(path: &Path) -> std::result::Result<Self, BookFileError> {
        let mut book = Self::read(read_file(path)?)?;
        #[cfg(feature = "import-docx")]
        docx::read_as_chapter(path, &mut book);
        if book.title.is_none() {
            book.title = path.file_stem().map(|it| it.to_string_lossy().into_owned());
        }
        Ok(book)
    }

    /// Opens files that each hold a part of a book, in the order that their names tell. The error
    /// names the file it comes from.
    pub fn open_parts(
        mut paths: Vec<PathBuf>,
    ) -> std::result::Result<Self, (PathBuf, BookFileError)> {
        #[cfg(feature = "import-docx")]
        {
            docx::sort_chapters(&mut paths);
            docx::read_parts(&paths)
        }
        #[cfg(not(feature = "import-docx"))]
        Err((paths.pop().unwrap_or_default(), BookFileError::Unreadable))
    }

    pub fn read(bytes: Vec<u8>) -> std::result::Result<Self, BookFileError> {
        // Some programs write a line before the header of a PDF.
        #[cfg(feature = "import-pdf")]
        if bytes[..bytes.len().min(1024)]
            .windows(5)
            .any(|it| it == b"%PDF-")
        {
            return pdf::read(bytes);
        }
        #[cfg(feature = "import-docx")]
        if bytes.starts_with(&docx::OLD_WORD) {
            return Err(docx::why_old(&bytes));
        }
        #[cfg(any(feature = "import-docx", feature = "import-epub"))]
        {
            let archive = archive::Archive::new(bytes)?;
            #[cfg(feature = "import-docx")]
            if let Some(document) = docx::document(&archive) {
                return docx::read(&archive, &document);
            }
            #[cfg(feature = "import-epub")]
            return epub::read(&archive);
        }
        #[allow(unreachable_code)]
        Err(BookFileError::Unreadable)
    }

    /// A page of the Web, which is never a book to import.
    #[cfg(feature = "import-epub")]
    pub(crate) fn page(source: &str) -> Self {
        epub::read_page(source)
    }

    pub(crate) fn is_pdf(&self) -> bool {
        self.is_pdf
    }

    /// The whole text by heading and page, for the library.
    pub(crate) fn sections(&self) -> Vec<Section> {
        let mut sections: Vec<Section> = Vec::new();
        let mut path: Vec<(u8, String)> = Vec::new();
        let mut is_new = true;
        for block in self.blocks.iter().filter(|block| block.is_visible()) {
            if let Kind::Heading(level) = block.kind {
                path.retain(|(other, _)| *other < level);
                path.push((level, block.text.clone()));
                is_new = true;
                continue;
            }
            match sections.last_mut() {
                Some(last) if !is_new && last.page == block.page => {
                    last.text.push_str("\n\n");
                    last.text.push_str(&block.text);
                }
                _ => sections.push(Section {
                    headings: path.iter().map(|(_, title)| title.clone()).collect(),
                    page: block.page,
                    text: block.text.clone(),
                }),
            }
            is_new = false;
        }
        let mut notes: Vec<_> = self.notes.iter().collect();
        notes.sort_by_key(|(number, _)| **number);
        sections.extend(notes.into_iter().map(|(number, text)| Section {
            headings: vec![format!("[{number}]")],
            page: None,
            text: text.clone(),
        }));
        sections
    }

    /// What the reader left out, by code.
    pub(crate) fn warnings(&self) -> Vec<String> {
        let mut warnings = Vec::new();
        if self.images > 0 {
            warnings.push("images".to_owned());
        }
        if self.is_pdf {
            // Tables, columns and repeated lines are worked out from the places of the words.
            warnings.push("layout".to_owned());
        }
        if self.has_changes {
            warnings.push("changes".to_owned());
        }
        warnings
    }

    pub fn preview(&self) -> FilePreview<'_> {
        FilePreview {
            files: self.files,
            is_pdf: self.is_pdf,
            has_changes: self.has_changes,
            title: self.title.as_deref(),
            language: self.language.as_deref(),
            images: self.images,
            blocks: self
                .blocks
                .iter()
                .map(|block| BlockPreview {
                    kind: match block.kind {
                        _ if block.is_note => "other",
                        Kind::Heading(_) => "heading",
                        Kind::Text => "text",
                        Kind::Break => "break",
                        Kind::Blank | Kind::Image => "other",
                    },
                    text: match block.text.char_indices().nth(PREVIEW) {
                        _ if !block.is_visible() => "",
                        Some((end, _)) if block.kind == Kind::Text => &block.text[..end],
                        _ => &block.text,
                    },
                    words: block.words(),
                })
                .collect(),
            chapters: &self.chapters,
        }
    }

    /// The files of the chapters the author keeps.
    fn files(
        &self,
        chapters: &[FileChapter],
        separator: &str,
        first_number: usize,
    ) -> std::result::Result<Vec<NewChapter>, BookFileError> {
        // The author can put them in another order, and each still ends where the next one of the
        // file starts.
        let mut starts: Vec<_> = chapters.iter().map(|it| it.start).collect();
        starts.sort_unstable();
        let is_whole = starts.first() == Some(&0)
            && starts.is_sorted_by(|a, b| a < b)
            && starts.last().is_some_and(|last| *last < self.blocks.len());
        let kept = chapters.iter().filter(|chapter| chapter.included).count();
        if !is_whole || kept == 0 {
            return Err(BookFileError::Chapters);
        }
        let width = (first_number + kept - 1).to_string().len().max(2);
        let end = |start: usize| {
            let next = starts.partition_point(|it| *it <= start);
            starts.get(next).copied().unwrap_or(self.blocks.len())
        };
        chapters
            .iter()
            .filter(|chapter| chapter.included)
            .enumerate()
            .map(|(index, chapter)| {
                let title = chapter
                    .title
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
                if title.is_empty() {
                    return Err(BookFileError::Chapters);
                }
                Ok(NewChapter {
                    file_name: file_name(first_number + index, width, &title),
                    text: self.write(chapter.start..end(chapter.start), &title, separator),
                })
            })
            .collect()
    }

    fn write(&self, blocks: Range<usize>, title: &str, separator: &str) -> String {
        let mut parts = vec![format!("# {}", plain_markdown(title))];
        let mut calls = Vec::new();
        let named = letters(title);
        let (mut has_text, mut has_break) = (false, false);
        for block in &self.blocks[blocks] {
            if block.is_note {
                continue;
            }
            match block.kind {
                Kind::Heading(level) => {
                    // The title says these already.
                    if has_text || !named.contains(&letters(&block.text)) {
                        let marks = "#".repeat(level.max(2).into());
                        parts.push(format!("{marks} {}", plain_markdown(&block.text)));
                        has_break = false;
                    }
                }
                Kind::Text => {
                    if has_text && has_break {
                        parts.push(separator.to_owned());
                    }
                    parts.push(block.text.clone());
                    (has_text, has_break) = (true, false);
                }
                // One at either end of a chapter, or beside a heading, separates nothing.
                Kind::Break => has_break = !parts.last().is_some_and(|it| it.starts_with('#')),
                Kind::Blank | Kind::Image => {}
            }
            calls.extend(&block.calls);
        }
        for number in calls {
            if let Some(note) = self.notes.get(number) {
                parts.push(format!("[^{number}]: {note}"));
            }
        }
        parts.join("\n\n") + "\n"
    }
}

/// Decides what the empty lines and the pictures of a book mean. Returns how many pictures it
/// has besides ornaments.
fn settle(blocks: &mut [Block]) -> usize {
    let mut uses: HashMap<String, usize> = HashMap::new();
    for block in blocks.iter().filter(|block| block.kind == Kind::Image) {
        *uses.entry(block.text.clone()).or_default() += 1;
    }
    let texts = blocks.iter().filter(|it| it.kind == Kind::Text).count();
    let blanks = blocks.iter().filter(|it| it.kind == Kind::Blank).count();
    // Some books put an empty line after every paragraph.
    let is_rare = blanks * 5 < texts;
    let mut images = 0;
    for block in blocks {
        match block.kind {
            Kind::Blank if is_rare => block.kind = Kind::Break,
            Kind::Image if uses[&block.text] >= 3 => block.kind = Kind::Break,
            Kind::Image => images += 1,
            _ => {}
        }
    }
    images
}

/// A line of the table of contents.
struct Entry {
    /// The block it leads to.
    at: usize,
    depth: usize,
    label: String,
}

/// Where the table of contents says that something starts, with its name. The sections of a
/// chapter are left out, and the chapters of a part are kept.
fn outline(blocks: &[Block], entries: &[Entry]) -> BTreeMap<usize, String> {
    let mut found = BTreeMap::new();
    let mut inside = None;
    for (place, Entry { at, depth, label }) in entries.iter().enumerate() {
        if inside.is_some_and(|chapter| depth > chapter) {
            continue;
        }
        inside = None;
        if let Some(Entry {
            at: next,
            depth: next_depth,
            ..
        }) = entries.get(place + 1)
            && next_depth > depth
            && blocks[*at..*next.max(at)]
                .iter()
                .map(Block::words)
                .sum::<usize>()
                > PART_WORDS
        {
            inside = Some(depth);
        }
        found.insert(*at, label.clone());
    }
    found
}

/// Many books style a paragraph as a title and do not tag it. At the start of a chapter the lines
/// that say its name in the table of contents are its title, and so are short lines all in bold.
fn tag_titles(blocks: &mut [Block], outline: &BTreeMap<usize, String>, files: &[usize]) {
    let mut starts: Vec<usize> = if outline.len() > 1 {
        outline.keys().copied().collect()
    } else {
        files.to_vec()
    };
    starts.sort_unstable();
    for (place, start) in starts.iter().enumerate() {
        let end = starts.get(place + 1).copied().unwrap_or(blocks.len());
        let visible = |at: &usize| blocks[*at].is_visible();
        let first: Vec<_> = (*start..end).filter(visible).take(3).collect();
        let lines: Vec<_> = first
            .into_iter()
            .map_while(|at| Some((at, blocks[at].line.take()?)))
            .collect();
        let bold = lines.iter().take_while(|(_, line)| line.is_bold).count();
        let label = outline.get(start).map(|it| letters(it));
        let mut said = String::new();
        let named = lines.iter().position(|(_, line)| {
            said += &letters(&line.text);
            !said.is_empty() && label.as_ref() == Some(&said)
        });
        let count = bold.max(named.map_or(0, |last| last + 1));
        for (at, line) in lines.into_iter().take(count) {
            blocks[at].kind = Kind::Heading(2);
            blocks[at].text = line.text;
        }
    }
}

/// The titles of the pages of a book that are not its story, without spaces or punctuation.
const MATTER_TITLES: [&str; 32] = [
    "acknowledgements",
    "acknowledgments",
    "agradecimientos",
    "bythesameauthor",
    "colophon",
    "contents",
    "copyright",
    "créditos",
    "crédits",
    "delamêmeautrice",
    "delmismoautor",
    "dumêmeauteur",
    "fullprojectgutenberglicense",
    "indice",
    "license",
    "licence",
    "licencia",
    "mentionslégales",
    "remerciements",
    "sommaire",
    "table",
    "tabledesmatières",
    "tableofcontents",
    "thefullprojectgutenberglicense",
    "índice",
    "àproposdecetteéditionélectronique",
    "àproposdelauteur",
    "aproposdelauteur",
    "abouttheauthor",
    "sobreelautor",
    "avisolegal",
    "legalnotice",
];

fn find_chapters(
    blocks: &[Block],
    outline: &BTreeMap<usize, String>,
    files: &[usize],
    matter: &[Range<usize>],
) -> Vec<FileChapter> {
    let first_visible = |at: usize| (at..blocks.len()).find(|at| blocks[*at].is_visible());
    let is_heading = |at: usize| matches!(blocks[at].kind, Kind::Heading(_)) && !blocks[at].is_note;
    let has_outline = outline.len() > 1;
    let mut starts: Vec<usize> = if has_outline {
        outline.keys().copied().collect()
    } else {
        let titled = files.iter().copied();
        let titled: Vec<_> = titled
            .filter(|at| first_visible(*at).is_some_and(is_heading))
            .collect();
        let by_level = |level| -> Vec<usize> {
            (0..blocks.len())
                .filter(|at| blocks[*at].kind == Kind::Heading(level) && is_heading(*at))
                .collect()
        };
        if titled.len() > 1 {
            titled
        } else {
            (1..=6)
                .map(by_level)
                .find(|found| found.len() > 1)
                .unwrap_or_default()
        }
    };
    starts.dedup();
    let has_front = starts.first().is_none_or(|first| *first > 0);
    if has_front {
        starts.insert(0, 0);
    }
    let mut chapters: Vec<FileChapter> = Vec::new();
    // Headings and pictures alone open the chapter that follows.
    let mut waiting = None;
    for (place, start) in starts.iter().copied().enumerate() {
        let end = starts.get(place + 1).copied().unwrap_or(blocks.len());
        let own = &blocks[start..end];
        let visible = first_visible(start).filter(|at| *at < end);
        let says_matter = visible.is_some_and(|at| {
            let title = match outline.get(&start).filter(|it| !it.is_empty()) {
                Some(label) => letters(label),
                None if is_heading(at) => letters(&blocks[at].text),
                None => return false,
            };
            MATTER_TITLES.contains(&title.as_str())
        });
        let is_matter =
            says_matter || visible.is_some_and(|at| matter.iter().any(|it| it.contains(&at)));
        // What stands before the first line of the table of contents is rarely the story.
        let is_front = has_front && has_outline && place == 0 && visible.is_some();
        let is_opening = !is_matter && !is_front && own.iter().all(|block| block.words() == 0);
        if is_opening && place + 1 < starts.len() {
            waiting = waiting.or(Some(start));
            continue;
        }
        let from = match waiting.take() {
            Some(from) if is_matter => {
                chapters.push(chapter(blocks, from..start, "", false));
                start
            }
            Some(from) => from,
            None => start,
        };
        let label = outline.get(&start).map_or("", String::as_str);
        if is_opening && !chapters.is_empty() {
            continue;
        }
        chapters.push(chapter(blocks, from..end, label, !is_matter && !is_front));
    }
    if let Some(first) = chapters.first_mut() {
        first.start = 0;
    }
    if !chapters.iter().any(|chapter| chapter.included) {
        chapters
            .iter_mut()
            .for_each(|chapter| chapter.included = true);
    }
    chapters
}

fn chapter(blocks: &[Block], own: Range<usize>, label: &str, included: bool) -> FileChapter {
    FileChapter {
        start: own.start,
        title: title(&blocks[own], label),
        included,
    }
}

/// The title of a chapter: the headings it opens with, or its name in the table of contents
/// when that says more or stands alone.
fn title(blocks: &[Block], label: &str) -> String {
    let headings: Vec<_> = blocks
        .iter()
        .filter(|block| block.is_visible())
        .map_while(|block| matches!(block.kind, Kind::Heading(_)).then_some(block.text.as_str()))
        .collect();
    let joined = headings.join(" — ");
    let (said, listed) = (letters(&joined), letters(label));
    let holds_all = headings.iter().all(|it| listed.contains(&letters(it)));
    if said.is_empty() || !listed.is_empty() && holds_all {
        label.to_owned()
    } else if joined.chars().count() <= MAX_TITLE {
        joined
    } else if !listed.is_empty() {
        label.to_owned()
    } else {
        // The headings nearest to the text say the most.
        let mut kept = headings.as_slice();
        while kept.len() > 1 && kept.join(" — ").chars().count() > MAX_TITLE {
            kept = &kept[1..];
        }
        kept.join(" — ")
    }
}

/// The letters and digits of a line, to compare it whatever its case and punctuation.
fn letters(text: &str) -> String {
    text.chars()
        .filter(|it| it.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// A title as the name of a file, without what a system refuses there.
pub(crate) fn clean_name(title: &str) -> String {
    let clean: String = title
        .chars()
        .map(|it| match it {
            '/' | '\\' | '|' => '-',
            it if it.is_control() || "<>:\"?*".contains(it) => ' ',
            it => it,
        })
        .take(80)
        .collect();
    let clean = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    clean.trim_matches(['.', ' ', '-']).to_owned()
}

fn file_name(number: usize, width: usize, title: &str) -> String {
    match clean_name(title).as_str() {
        "" => format!("{number:0width$}.md"),
        clean => format!("{number:0width$}-{clean}.md"),
    }
}

impl Editor {
    /// Writes the chapters the author kept into a new book, or after those of another.
    pub fn import_book_file(
        &self,
        book: &BookFile,
        chapters: &[FileChapter],
        target: FileTarget,
    ) -> Result<Workspace> {
        let separator = self.project().reopen()?.config().scene_separator.clone();
        match target {
            FileTarget::New { title, first_title } => {
                let files = book.files(chapters, &separator, 1)?;
                self.project()
                    .add_written_book(title, first_title, &files)?;
            }
            FileTarget::Append(id) => {
                let view = self.view(id)?;
                let files = book.files(chapters, &separator, view.next_file_number()?)?;
                view.append_chapters(&files)?;
            }
        }
        self.workspace()
    }
}
