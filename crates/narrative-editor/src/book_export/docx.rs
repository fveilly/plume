//! A Word document. Every look is a named style, so that the author changes it in one place.

mod parts;

use super::{Volume, zip::zip};
use crate::markdown_preview::markdown_options;
use percent_encoding::{AsciiSet, CONTROLS, utf8_percent_encode};
use pulldown_cmark::{Event, LinkType, Parser, Tag, TagEnd};
use std::{collections::HashMap, ops::Range};

/// What an address cannot hold as it is. Word refuses a whole document for one bad link.
const ADDRESS: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'<')
    .add(b'>')
    .add(b'[')
    .add(b'\\')
    .add(b']')
    .add(b'^')
    .add(b'`')
    .add(b'{')
    .add(b'|')
    .add(b'}');

/// The deepest list and heading that Word has a style for.
const DEEPEST_LIST: usize = 8;
const DEEPEST_HEADING: usize = 6;
/// How far each level of a list is indented, in twentieths of a point.
const LIST_STEP: usize = 720;
/// The list of all bullets. Numbered lists each have their own after it, to start again.
const BULLETS: usize = 1;

const TEXT_STYLE: &str = "BodyText";

/// Returns the document and how many pictures it leaves out.
pub(super) fn write(title: &str, language: &str, volumes: &[Volume]) -> (Vec<u8>, usize) {
    let mut writer = Writer::default();
    let mut body = paragraph("Title", title);
    let has_volumes = volumes.iter().any(|volume| volume.title.is_some());
    for volume in volumes {
        if let Some(title) = &volume.title {
            body += &paragraph("Heading1", title);
        }
        for chapter in &volume.chapters {
            let depth = usize::from(has_volumes);
            body += &writer.chapter(&chapter.name, &chapter.text, depth);
        }
    }
    let links = parts::links(&writer.links);
    let files = [
        ("[Content_Types].xml", parts::CONTENT_TYPES.to_owned()),
        ("_rels/.rels", parts::ROOT_LINKS.to_owned()),
        ("docProps/core.xml", parts::properties(title, language)),
        ("word/document.xml", parts::document(&body, language)),
        (
            "word/_rels/document.xml.rels",
            parts::document_links(&links),
        ),
        ("word/styles.xml", parts::styles(language, has_volumes)),
        ("word/settings.xml", parts::SETTINGS.to_owned()),
        ("word/numbering.xml", parts::numbering(&writer.lists)),
        ("word/footnotes.xml", parts::footnotes(&writer.notes)),
        ("word/_rels/footnotes.xml.rels", parts::note_links(&links)),
        ("word/footer1.xml", parts::FOOTER.to_owned()),
    ];
    (zip(&files), writer.images)
}

/// Text as XML holds it. Control characters are not allowed, even as entities.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for letter in text.chars() {
        match letter {
            '&' => out += "&amp;",
            '<' => out += "&lt;",
            '>' => out += "&gt;",
            '"' => out += "&quot;",
            '\t' => out.push(letter),
            '\u{fffe}' | '\u{ffff}' => {}
            letter if letter.is_ascii_control() => {}
            letter => out.push(letter),
        }
    }
    out
}

fn text_run(look: &str, text: &str) -> String {
    let mut run = String::from("<w:r>");
    if !look.is_empty() {
        run += &format!("<w:rPr>{look}</w:rPr>");
    }
    for (place, piece) in text.split('\t').enumerate() {
        if place > 0 {
            run += "<w:tab/>";
        }
        if !piece.is_empty() {
            run += &format!(r#"<w:t xml:space="preserve">{}</w:t>"#, escape(piece));
        }
    }
    run + "</w:r>"
}

fn paragraph(style: &str, text: &str) -> String {
    let run = text_run("", text);
    format!(r#"<w:p><w:pPr><w:pStyle w:val="{style}"/></w:pPr>{run}</w:p>"#)
}

/// The address a link leads to, when it is one that Word can open.
fn address(kind: LinkType, target: &str) -> Option<String> {
    let target = match kind {
        LinkType::Email => format!("mailto:{target}"),
        _ => target.to_owned(),
    };
    let (_, rest) = target
        .split_once("://")
        .filter(|(scheme, _)| ["http", "https"].contains(&scheme.to_lowercase().as_str()))
        .or_else(|| target.split_once(':').filter(|(it, _)| *it == "mailto"))?;
    rest.starts_with(char::is_alphanumeric)
        .then(|| utf8_percent_encode(&target, ADDRESS).to_string())
}

/// Where the event that `start` opens is closed.
fn end_of(events: &[Event], start: usize) -> usize {
    let mut depth = 0;
    for (at, event) in events.iter().enumerate().skip(start) {
        match event {
            Event::Start(_) => depth += 1,
            Event::End(_) => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return at;
        }
    }
    events.len()
}

/// What the whole document shares.
#[derive(Default)]
struct Writer {
    /// The addresses of the links.
    links: Vec<String>,
    /// The level of each numbered list, and its first number.
    lists: Vec<(usize, u64)>,
    notes: Vec<String>,
    images: usize,
}

impl Writer {
    fn chapter(&mut self, name: &str, text: &str, depth: usize) -> String {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let events: Vec<_> = Parser::new_ext(text, markdown_options()).collect();
        let level = |event: &Event| match event {
            Event::Start(Tag::Heading { level, .. }) => Some(*level as usize),
            _ => None,
        };
        let opening = events.first().and_then(level);
        // The title of the chapter takes the first level, whatever its own is.
        let above = match opening {
            Some(level) => level,
            None => events.iter().filter_map(level).min().unwrap_or(1) - 1,
        };
        let mut notes = Notes::new();
        for (at, event) in events.iter().enumerate() {
            if let Event::Start(Tag::FootnoteDefinition(label)) = event {
                let own = at + 1..end_of(&events, at);
                notes.entry(label.to_lowercase()).or_insert((own, false));
            }
        }
        let mut is_note = false;
        for event in &events {
            match event {
                Event::Start(Tag::FootnoteDefinition(_)) => is_note = true,
                Event::End(TagEnd::FootnoteDefinition) => is_note = false,
                Event::FootnoteReference(label) if !is_note => {
                    if let Some((_, is_called)) = notes.get_mut(&label.to_lowercase()) {
                        *is_called = true;
                    }
                }
                _ => {}
            }
        }
        let mut flow = Flow::new(self, &events, &notes);
        flow.heading_shift = (depth, above);
        if opening.is_none() {
            flow.out += &paragraph(&format!("Heading{}", depth + 1), name);
        }
        flow.write(0..events.len());
        flow.out
    }
}

struct List {
    /// The list it is numbered by.
    number: usize,
    /// The next paragraph is the first of an item, which gets the bullet.
    is_new: bool,
}

/// Where the notes of a chapter are defined, and whether the text calls them.
type Notes = HashMap<String, (Range<usize>, bool)>;

struct Flow<'a, 'b> {
    writer: &'a mut Writer,
    events: &'b [Event<'b>],
    notes: &'b Notes,
    out: String,
    /// How many volumes stand above the chapters, and the level that a chapter's title has.
    heading_shift: (usize, usize),
    is_open: bool,
    is_note: bool,
    /// The mark that opens a note, until it is written.
    mark: bool,
    heading: Option<usize>,
    is_code: bool,
    is_cell: bool,
    quotes: usize,
    lists: Vec<List>,
    bold: usize,
    italic: usize,
    strike: usize,
    is_link: bool,
}

impl<'a, 'b> Flow<'a, 'b> {
    fn new(writer: &'a mut Writer, events: &'b [Event<'b>], notes: &'b Notes) -> Self {
        Self {
            writer,
            events,
            notes,
            out: String::new(),
            heading_shift: (0, 1),
            is_open: false,
            is_note: false,
            mark: false,
            heading: None,
            is_code: false,
            is_cell: false,
            quotes: 0,
            lists: Vec::new(),
            bold: 0,
            italic: 0,
            strike: 0,
            is_link: false,
        }
    }

    /// Opens a paragraph when something is about to stand in it, so that none stays empty.
    fn open(&mut self) {
        if self.is_open {
            return;
        }
        self.is_open = true;
        let depth = self.lists.len();
        let mut rest = String::new();
        let style = if let Some(level) = self.heading {
            format!("Heading{level}")
        } else if self.is_code {
            "CodeBlock".into()
        } else if self.is_cell {
            "TableText".into()
        } else if let Some(list) = self.lists.last_mut() {
            let level = (depth - 1).min(DEEPEST_LIST);
            rest = if std::mem::take(&mut list.is_new) {
                format!(
                    r#"<w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="{}"/></w:numPr>"#,
                    list.number
                )
            } else {
                format!(r#"<w:ind w:left="{}"/>"#, LIST_STEP * (level + 1))
            };
            "ListParagraph".into()
        } else if self.is_note {
            "FootnoteText".into()
        } else if self.quotes > 0 {
            "Quote".into()
        } else {
            TEXT_STYLE.to_owned()
        };
        self.out += &format!(r#"<w:p><w:pPr><w:pStyle w:val="{style}"/>{rest}</w:pPr>"#);
        if std::mem::take(&mut self.mark) {
            self.out += r#"<w:r><w:rPr><w:rStyle w:val="FootnoteReference"/></w:rPr><w:footnoteRef/></w:r><w:r><w:t xml:space="preserve"> </w:t></w:r>"#;
        }
    }

    fn close(&mut self) {
        if std::mem::take(&mut self.is_open) {
            self.out += "</w:p>";
        }
    }

    fn text(&mut self, text: &str, is_code: bool) {
        if text.is_empty() {
            return;
        }
        self.open();
        // The order is that of the format.
        let mut look = String::new();
        if is_code {
            look += r#"<w:rStyle w:val="CodeText"/>"#;
        } else if self.is_link {
            look += r#"<w:rStyle w:val="Hyperlink"/>"#;
        }
        for (count, mark) in [
            (self.bold, "<w:b/>"),
            (self.italic, "<w:i/>"),
            (self.strike, "<w:strike/>"),
        ] {
            if count > 0 {
                look += mark;
            }
        }
        self.out += &text_run(&look, text);
    }

    fn line_break(&mut self) {
        self.open();
        self.out += "<w:r><w:br/></w:r>";
    }

    /// Lines that keep their ends, without the last one.
    fn lines(&mut self, text: &str) {
        for (place, line) in text.trim_end_matches('\n').split('\n').enumerate() {
            if place > 0 {
                self.line_break();
            }
            self.text(line.trim_end_matches('\r'), false);
        }
    }

    fn call(&mut self, label: &str) {
        let events = self.notes.get(&label.to_lowercase());
        let Some((own, _)) = events.filter(|_| !self.is_note) else {
            // Word has no note inside a note.
            self.text(&format!("[^{label}]"), false);
            return;
        };
        let mut note = Flow::new(self.writer, self.events, self.notes);
        (note.is_note, note.mark) = (true, true);
        note.write(own.clone());
        if note.mark {
            note.open();
            note.close();
        }
        let body = note.out;
        self.writer.notes.push(body);
        let id = self.writer.notes.len();
        self.open();
        self.out += &format!(
            r#"<w:r><w:rPr><w:rStyle w:val="FootnoteReference"/></w:rPr><w:footnoteReference w:id="{id}"/></w:r>"#
        );
    }

    fn write(&mut self, own: Range<usize>) {
        let mut at = own.start;
        while at < own.end {
            let events = self.events;
            match &events[at] {
                Event::Start(tag) => {
                    if let Some(next) = self.start(tag, at) {
                        at = next;
                    }
                }
                Event::End(tag) => self.end(tag),
                Event::Text(text) if self.is_code => self.lines(text),
                Event::Text(text) => self.text(text, false),
                // The preview shows these as they are written.
                Event::Html(text) | Event::InlineHtml(text) => self.lines(text),
                Event::Code(text) => self.text(text, true),
                Event::InlineMath(text) | Event::DisplayMath(text) => self.text(text, false),
                Event::FootnoteReference(label) => self.call(label),
                Event::SoftBreak => self.text(" ", false),
                Event::HardBreak => self.line_break(),
                Event::Rule => {
                    self.close();
                    self.out += &paragraph("SceneBreak", "* * *");
                }
                Event::TaskListMarker(is_done) => {
                    self.text(if *is_done { "☑ " } else { "☐ " }, false);
                }
            }
            at += 1;
        }
        self.close();
    }

    /// Returns the end of what is left out.
    fn start(&mut self, tag: &Tag, at: usize) -> Option<usize> {
        let is_inline = matches!(
            tag,
            Tag::Emphasis
                | Tag::Strong
                | Tag::Strikethrough
                | Tag::Superscript
                | Tag::Subscript
                | Tag::Link { .. }
                | Tag::Image { .. }
        );
        if !is_inline {
            self.close();
        }
        match tag {
            Tag::Heading { level, .. } => {
                let (depth, top) = self.heading_shift;
                let own = (*level as usize + 1).saturating_sub(top).max(1) + depth;
                self.heading = Some(own.min(DEEPEST_HEADING));
            }
            Tag::BlockQuote(_) => self.quotes += 1,
            Tag::CodeBlock(_) => self.is_code = true,
            Tag::List(first) => {
                let number = match first {
                    Some(first) => {
                        let level = self.lists.len().min(DEEPEST_LIST);
                        self.writer.lists.push((level, *first));
                        BULLETS + self.writer.lists.len()
                    }
                    None => BULLETS,
                };
                self.lists.push(List {
                    number,
                    is_new: false,
                });
            }
            Tag::Item => {
                if let Some(list) = self.lists.last_mut() {
                    list.is_new = true;
                }
            }
            // The note stands where the text calls it. One that nothing calls stays in the text.
            Tag::FootnoteDefinition(label) => {
                let is_called = self.notes.get(&label.to_lowercase()).is_some_and(|it| it.1);
                if is_called {
                    return Some(end_of(self.events, at));
                }
            }
            Tag::Table(columns) => self.out += &parts::table_start(columns.len()),
            Tag::TableHead => {
                self.bold += 1;
                self.out += "<w:tr>";
            }
            Tag::TableRow => self.out += "<w:tr>",
            Tag::TableCell => {
                self.is_cell = true;
                self.out += r#"<w:tc><w:tcPr><w:tcW w:w="0" w:type="auto"/></w:tcPr>"#;
            }
            Tag::Emphasis => self.italic += 1,
            Tag::Strong => self.bold += 1,
            Tag::Strikethrough => self.strike += 1,
            Tag::Link {
                link_type,
                dest_url,
                ..
            } => {
                if let Some(target) = address(*link_type, dest_url) {
                    self.writer.links.push(target);
                    self.open();
                    let id = self.writer.links.len();
                    self.out += &format!(r#"<w:hyperlink r:id="link{id}">"#);
                    self.is_link = true;
                }
            }
            Tag::Image { .. } => {
                self.writer.images += 1;
                return Some(end_of(self.events, at));
            }
            _ => {}
        }
        None
    }

    fn end(&mut self, tag: &TagEnd) {
        match tag {
            TagEnd::Emphasis => self.italic -= 1,
            TagEnd::Strong => self.bold -= 1,
            TagEnd::Strikethrough => self.strike -= 1,
            TagEnd::Superscript | TagEnd::Subscript | TagEnd::Image => {}
            TagEnd::Link => {
                if std::mem::take(&mut self.is_link) {
                    self.out += "</w:hyperlink>";
                }
            }
            TagEnd::TableCell => {
                // A cell holds at least one paragraph.
                self.open();
                self.close();
                self.is_cell = false;
                self.out += "</w:tc>";
            }
            _ => {
                self.close();
                match tag {
                    TagEnd::Heading(_) => self.heading = None,
                    TagEnd::BlockQuote(_) => self.quotes -= 1,
                    TagEnd::CodeBlock => self.is_code = false,
                    TagEnd::List(_) => {
                        self.lists.pop();
                    }
                    TagEnd::TableHead => {
                        self.bold -= 1;
                        self.out += "</w:tr>";
                    }
                    TagEnd::TableRow => self.out += "</w:tr>",
                    // Word joins two tables that touch.
                    TagEnd::Table => self.out += "</w:tbl><w:p/>",
                    _ => {}
                }
            }
        }
    }
}
