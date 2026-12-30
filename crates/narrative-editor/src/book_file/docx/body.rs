//! Turns the paragraphs of a document into blocks.

use super::{
    super::{
        Block, Kind,
        markdown::{BREAK, CALL, Letter},
        markup::{Element, Event, read},
        paragraph::{Form, blocks},
    },
    numbering::{Counts, Mark, Numbering},
    styles::{Look, Role, Styles},
};
use std::collections::HashMap;

/// The other files of the document.
pub(super) struct Parts {
    pub(super) styles: Styles,
    pub(super) numbering: Numbering,
    /// What each picture is, so that the same one is known wherever it stands.
    pub(super) images: HashMap<String, String>,
}

/// How a block looks, to find the titles that no style tells.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Shape {
    pub(super) is_centered: bool,
    pub(super) size: u32,
    pub(super) is_title: bool,
}

/// A note is a footnote or an endnote, and has an identifier among its own.
type NoteId = (bool, String);

#[derive(Default)]
struct Paragraph {
    style: Option<String>,
    look: Look,
    letters: Vec<Letter>,
    calls: Vec<usize>,
    size: Option<u32>,
    /// Its end was deleted, or it is the large first letter of the next one.
    joins_next: bool,
    is_rule: bool,
    has_border: bool,
    /// It holds something besides text, so it is no empty line.
    is_used: bool,
    /// A section ends with it, and the next one starts on a new page.
    ends_page: bool,
}

#[derive(Default)]
struct Run {
    style: Option<String>,
    look: Look,
}

/// A place that Word fills in, such as a table of contents.
#[derive(Default)]
struct Field {
    code: String,
    has_result: bool,
}

pub(super) struct Body<'a> {
    parts: &'a Parts,
    pub(super) blocks: Vec<Block>,
    pub(super) shapes: Vec<Shape>,
    /// The blocks that start a page.
    pub(super) starts: Vec<usize>,
    /// The notes that the text calls, by number.
    pub(super) notes: HashMap<NoteId, usize>,
    /// How many notes the files before this one call.
    earlier_notes: usize,
    pub(super) images: usize,
    /// It holds changes or comments that are waiting for the author.
    pub(super) has_changes: bool,
    /// How many letters are marked with each language.
    pub(super) languages: HashMap<String, usize>,
    counts: Counts,
    parents: Vec<String>,
    /// How many of the parents hide their text.
    hidden: usize,
    paragraphs: Vec<Paragraph>,
    runs: Vec<Run>,
    fields: Vec<Field>,
    has_fields: bool,
    carried: (Vec<Letter>, Vec<usize>),
    /// The empty lines since the last text.
    blanks: usize,
    /// Where each note starts, in a file of notes.
    note_starts: Vec<(String, usize)>,
}

/// What holds deleted text, an older state, a second version for old programs, or no text.
fn hides(name: &str) -> bool {
    name.ends_with("change")
        || ["del", "fallback", "movefrom", "rt", "sdtendpr", "sdtpr"].contains(&name)
}

impl<'a> Body<'a> {
    pub(super) fn read(source: &str, parts: &'a Parts, earlier_notes: usize) -> Self {
        let body = Self::read_with(source, parts, earlier_notes, true);
        if body.fields.is_empty() {
            body
        } else {
            // A field without an end would hide the rest of the book.
            Self::read_with(source, parts, earlier_notes, false)
        }
    }

    fn read_with(source: &str, parts: &'a Parts, earlier_notes: usize, has_fields: bool) -> Self {
        let mut body = Self {
            parts,
            blocks: Vec::new(),
            shapes: Vec::new(),
            starts: Vec::new(),
            notes: HashMap::new(),
            earlier_notes,
            images: 0,
            has_changes: false,
            languages: HashMap::new(),
            counts: Counts::default(),
            parents: Vec::new(),
            hidden: 0,
            paragraphs: Vec::new(),
            runs: Vec::new(),
            fields: Vec::new(),
            has_fields,
            carried: Default::default(),
            blanks: 0,
            note_starts: Vec::new(),
        };
        read(source, |event| match event {
            Event::Open(element) => body.open(element),
            Event::Close(name) => body.close(&name),
            Event::Text(text) => body.text(&text),
        });
        while let Some(name) = body.parents.last().cloned() {
            body.close(&name);
        }
        if !body.carried.0.is_empty() {
            body.finish(Paragraph::default());
        }
        let blocks = body.blocks.len();
        body.starts.retain(|it| *it < blocks);
        body.starts.dedup();
        body
    }

    /// The name of an open element, from the innermost one.
    fn parent(&self, above: usize) -> &str {
        let at = self.parents.len().checked_sub(above + 1);
        at.map_or("", |at| self.parents[at].as_str())
    }

    fn open(&mut self, element: Element) {
        if self.hidden == 0 {
            self.start(&element);
        }
        self.hidden += usize::from(hides(&element.name));
        self.parents.push(element.name);
    }

    fn close(&mut self, name: &str) {
        let Some(at) = self.parents.iter().rposition(|it| it == name) else {
            return;
        };
        while self.parents.len() > at {
            let name = self.parents.pop().expect("the element is open");
            self.hidden -= usize::from(hides(&name));
            if self.hidden > 0 {
                continue;
            }
            match name.as_str() {
                "p" => {
                    if let Some(paragraph) = self.paragraphs.pop() {
                        self.finish(paragraph);
                    }
                }
                "r" => {
                    self.runs.pop();
                }
                _ => {}
            }
        }
    }

    fn start(&mut self, element: &Element) {
        let value = || element.named("val").map(str::to_owned);
        let (parent, above) = (self.parent(0), self.parent(1));
        let is_own = parent == "ppr" && above == "p" || parent == "numpr";
        let is_run = parent == "rpr" && above == "r";
        let is_mark = parent == "rpr" && above == "ppr";
        let (in_run, in_section) = (parent == "r", parent == "sectpr");
        let name = element.name.as_str();
        match name {
            "ins" | "del" | "moveto" | "movefrom" | "commentreference" => self.has_changes = true,
            "footnote" | "endnote" => {
                let id = element.named("id").unwrap_or_default().to_owned();
                self.note_starts.push((id, self.blocks.len()));
            }
            "p" => self.paragraphs.push(Paragraph::default()),
            "r" => self.runs.push(Run::default()),
            _ => {}
        }
        if is_run && let Some(run) = self.runs.last_mut() {
            match name {
                "rstyle" => run.style = value(),
                _ => run.look.add(element),
            }
            return;
        }
        let Some(paragraph) = self.paragraphs.last_mut() else {
            return;
        };
        if is_mark {
            paragraph.joins_next |= name == "del";
            return;
        }
        if is_own {
            match name {
                "pstyle" => paragraph.style = value(),
                "framepr" => {
                    let is_large = element.named("dropcap").is_some_and(|it| it != "none");
                    paragraph.joins_next |= is_large;
                }
                "pbdr" => paragraph.has_border = true,
                "sectpr" => paragraph.ends_page = true,
                _ => paragraph.look.add(element),
            }
            return;
        }
        match name {
            // The kind of a section, inside `w:sectPr`.
            "type" if in_section => {
                paragraph.ends_page = !matches!(element.named("val"), Some("continuous"));
            }
            "br" if element.named("type") == Some("page") => self.end_page(),
            "br" | "cr" if in_run => self.push(&BREAK.to_string()),
            "tab" | "ptab" if in_run => self.push(" "),
            "nobreakhyphen" => self.push("-"),
            "sym" => {
                let code = element.named("char").unwrap_or_default();
                let code = u32::from_str_radix(code, 16).unwrap_or_default();
                self.push(&symbol(code).to_string());
            }
            "footnotereference" | "endnotereference" => {
                let id = element.named("id").unwrap_or_default().to_owned();
                let next = self.earlier_notes + self.notes.len() + 1;
                let is_end = name == "endnotereference";
                let number = *self.notes.entry((is_end, id)).or_insert(next);
                paragraph.calls.push(number);
                let call = format!("{}{number}{}", CALL.0, CALL.1);
                let letters = call.chars().map(|letter| Letter {
                    letter,
                    italic: false,
                    bold: false,
                });
                paragraph.letters.extend(letters);
            }
            "fldchar" if self.has_fields => match element.named("fldchartype") {
                Some("begin") => self.fields.push(Field::default()),
                Some("separate") => {
                    if let Some(field) = self.fields.last_mut() {
                        field.has_result = true;
                    }
                }
                Some("end") => {
                    self.fields.pop();
                }
                _ => {}
            },
            "blip" | "imagedata" => {
                let id = element.named("embed").or(element.named("id"));
                paragraph.is_used = true;
                let is_alone = paragraph
                    .letters
                    .iter()
                    .all(|it| it.letter.is_whitespace() || it.letter == BREAK);
                match id.and_then(|id| self.parts.images.get(id)) {
                    Some(image) if is_alone => {
                        let block = Block::new(Kind::Image, image.clone());
                        self.add(block, Shape::default());
                    }
                    _ => self.images += 1,
                }
            }
            // The line that Word draws for `---`.
            "rect" if element.named("hr").is_some_and(|it| it.starts_with('t')) => {
                paragraph.is_rule = true;
            }
            _ => {}
        }
    }

    fn text(&mut self, text: &str) {
        if self.hidden > 0 {
            return;
        }
        match self.parent(0) {
            "t" => self.push(text),
            "instrtext" => {
                if let Some(field) = self.fields.last_mut() {
                    field.code.push_str(text);
                }
            }
            _ => {}
        }
    }

    /// Adds text with the look of its run.
    fn push(&mut self, text: &str) {
        let is_filled = self.fields.iter().any(|field| {
            let code = field.code.trim_start();
            !field.has_result || code.starts_with("TOC") || code.starts_with("INDEX")
        });
        let (Some(paragraph), false) = (self.paragraphs.last_mut(), text.is_empty()) else {
            return;
        };
        if is_filled {
            paragraph.is_used = true;
            return;
        }
        let styles = &self.parts.styles;
        let run = self.runs.last();
        let direct = run.map(|it| it.look.clone()).unwrap_or_default();
        let words = styles
            .run(run.and_then(|it| it.style.as_deref()))
            .map(|it| it.look.clone())
            .unwrap_or_default();
        let lines = styles
            .paragraph(paragraph.style.as_deref())
            .map(|it| it.look.clone())
            .unwrap_or_default();
        // Emphasis inside a paragraph in italics is upright: the two styles cancel each other.
        let both = |words: Option<bool>, lines: Option<bool>| {
            words.unwrap_or(false) != lines.unwrap_or(false)
        };
        let italic = direct
            .italic
            .unwrap_or_else(|| both(words.italic, lines.italic));
        let bold = direct.bold.unwrap_or_else(|| both(words.bold, lines.bold));
        let look = direct.or(&words).or(&lines).or(&styles.base);
        if look.is_hidden == Some(true) {
            paragraph.is_used = true;
            return;
        }
        if let Some(language) = &look.language {
            let count = text.chars().filter(|it| it.is_alphabetic()).count();
            match self.languages.get_mut(language) {
                Some(all) => *all += count,
                None => {
                    self.languages.insert(language.clone(), count);
                }
            }
        }
        if text.contains(char::is_alphanumeric) {
            paragraph.size = paragraph.size.or(look.size);
        }
        let is_symbol = look.is_symbol == Some(true);
        let letters = text.chars().map(|letter| Letter {
            letter: match u32::from(letter) {
                code @ 0xf000..=0xf0ff => symbol(code),
                code if is_symbol && !letter.is_whitespace() && letter != BREAK => symbol(code),
                _ => letter,
            },
            italic,
            bold,
        });
        paragraph.letters.extend(letters);
    }

    /// Ends the text before a page break inside a paragraph.
    fn end_page(&mut self) {
        let Some(paragraph) = self.paragraphs.last_mut() else {
            return;
        };
        let rest = Paragraph {
            style: paragraph.style.clone(),
            look: Look {
                opens_page: None,
                list: None,
                ..paragraph.look.clone()
            },
            is_used: true,
            joins_next: paragraph.joins_next,
            ends_page: paragraph.ends_page,
            ..Paragraph::default()
        };
        let before = std::mem::replace(paragraph, rest);
        if !before.letters.is_empty() {
            self.finish(Paragraph {
                joins_next: false,
                ends_page: false,
                ..before
            });
        }
        self.starts.push(self.blocks.len());
    }

    fn add(&mut self, block: Block, shape: Shape) {
        self.blocks.push(block);
        self.shapes.push(shape);
    }

    fn finish(&mut self, mut paragraph: Paragraph) {
        let (mut letters, mut calls) = std::mem::take(&mut self.carried);
        if !letters.is_empty() {
            letters.append(&mut paragraph.letters);
            calls.append(&mut paragraph.calls);
            (paragraph.letters, paragraph.calls) = (letters, calls);
        }
        if paragraph.joins_next {
            self.carried = (paragraph.letters, paragraph.calls);
            return;
        }
        let style = self.parts.styles.paragraph(paragraph.style.as_deref());
        let role = style.map_or(Role::Text, |it| it.role);
        let look = style.map(|it| it.look.clone()).unwrap_or_default();
        let look = paragraph.look.clone().or(&look);
        if look.opens_page == Some(true) {
            self.starts.push(self.blocks.len());
        }
        if role != Role::Contents || !self.has_fields {
            self.write(paragraph.is_rule, role, &look, &mut paragraph);
        }
        if paragraph.ends_page {
            self.starts.push(self.blocks.len());
        }
    }

    fn write(&mut self, is_rule: bool, role: Role, look: &Look, paragraph: &mut Paragraph) {
        let level = look.outline.filter(|it| *it < 9 && role != Role::Title);
        let heading = level.map(|it| (it + 1).min(6));
        let is_empty = paragraph
            .letters
            .iter()
            .all(|it| it.letter.is_whitespace() || it.letter == BREAK);
        let mut marker = None;
        // Word shows no number before an empty line, except where the number is the whole title.
        if let Some(list) = &look.list
            && (!is_empty || heading.is_some() && !paragraph.is_used)
        {
            let numbering = &self.parts.numbering;
            let level = look.list_level.unwrap_or(0);
            match numbering.mark(&mut self.counts, list, level) {
                Some(Mark::Item(number)) if heading.is_none() => {
                    marker = Some(number.map_or("- ".into(), |it| format!("{it}. ")));
                }
                Some(Mark::Item(Some(number))) => paragraph.put_before(&format!("{number}."), true),
                Some(Mark::Words(words)) => paragraph.put_before(&words, heading.is_some()),
                Some(Mark::Item(None)) | None => {}
            }
        }
        let shape = Shape {
            is_centered: look.is_centered == Some(true),
            size: paragraph.size.or(self.parts.styles.base.size).unwrap_or(0),
            is_title: role == Role::Title,
        };
        let form = Form {
            heading,
            is_quote: role == Role::Quote,
            marker: &mut marker,
        };
        let calls = std::mem::take(&mut paragraph.calls);
        let found = blocks(std::mem::take(&mut paragraph.letters), calls, form);
        let has_text = found.iter().any(|it| it.kind != Kind::Blank);
        if has_text {
            self.end_blanks();
            for block in found {
                self.add(block, shape);
            }
        } else if is_rule || paragraph.has_border {
            self.end_blanks();
            self.add(Block::new(Kind::Break, String::new()), shape);
        } else if !paragraph.is_used {
            self.blanks += 1;
        }
    }

    /// Writes the empty lines before a text as one block, whose size is how many they are.
    fn end_blanks(&mut self) {
        let size = u32::try_from(std::mem::take(&mut self.blanks)).unwrap_or(u32::MAX);
        if size > 0 {
            let shape = Shape {
                size,
                ..Shape::default()
            };
            let at = self.blocks.len();
            self.add(Block::new(Kind::Blank, String::new()), shape);
            // The page starts with the text, not with the lines before it.
            for start in self.starts.iter_mut().filter(|it| **it == at) {
                *start += 1;
            }
        }
    }
}

impl Paragraph {
    fn put_before(&mut self, words: &str, is_heading: bool) {
        let is_plain = words.ends_with(char::is_alphanumeric);
        let between = match is_heading {
            _ if self.letters.is_empty() => "",
            true if is_plain => " — ",
            _ => " ",
        };
        let first = self.letters.first().copied();
        let letters = words.chars().chain(between.chars()).map(|letter| Letter {
            letter,
            italic: false,
            bold: first.is_some_and(|it| it.bold),
        });
        self.letters.splice(0..0, letters);
    }
}

/// The letter that says what a sign of a symbol font shows. Ornaments share one.
fn symbol(code: u32) -> char {
    match code & 0xff {
        0x4a => '☺',
        0x4b => '😐',
        0x4c => '☹',
        0xdf => '←',
        0xe0 | 0xe8 => '→',
        0xf3 => '↔',
        _ => '❖',
    }
}

/// The text of the notes that are called, by their number.
pub(super) fn notes(
    files: &[String; 2],
    called: &HashMap<NoteId, usize>,
    parts: &Parts,
) -> HashMap<usize, String> {
    let mut notes = HashMap::new();
    for (is_end, file) in [false, true].into_iter().zip(files) {
        let body = Body::read(file, parts, 0);
        let ends = body.note_starts.iter().skip(1).map(|(_, start)| *start);
        let ends = ends.chain([body.blocks.len()]);
        for ((id, start), end) in body.note_starts.iter().zip(ends) {
            let Some(number) = called.get(&(is_end, id.clone())) else {
                continue;
            };
            let texts: Vec<_> = body.blocks[*start..end]
                .iter()
                .filter(|block| block.is_visible())
                .map(|block| block.text.as_str())
                .collect();
            notes.insert(*number, texts.join("\n\n    "));
        }
    }
    notes
}
