//! Turns the XHTML of a book into paragraphs of Markdown.

use super::{
    super::{
        Block, Kind,
        markdown::{BREAK, CALL, Letter},
        markup::{Element, Event, events},
        paragraph::{Form, blocks},
    },
    package::{MATTER, Target},
};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    ops::Range,
};

const BLOCKS: [&str; 31] = [
    "address",
    "article",
    "aside",
    "blockquote",
    "body",
    "caption",
    "center",
    "dd",
    "div",
    "dl",
    "dt",
    "figcaption",
    "figure",
    "footer",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "li",
    "main",
    "nav",
    "ol",
    "p",
    "pre",
    "section",
    "table",
    "tr",
    "ul",
];
const HIDDEN: [&str; 8] = [
    "head", "math", "nav", "rp", "rt", "script", "style", "template",
];
/// The classes that a style sheet shows in italics or bold.
#[derive(Default)]
pub(super) struct Styles {
    italic: HashSet<String>,
    bold: HashSet<String>,
}

fn is_italic(style: &str) -> bool {
    value(style, "font-style").is_some_and(|it| it.contains("italic") || it.contains("oblique"))
}

fn is_bold(style: &str) -> bool {
    value(style, "font-weight").is_some_and(|it| {
        it.contains("bold") || it.trim().parse::<u32>().is_ok_and(|weight| weight >= 600)
    })
}

fn value<'a>(style: &'a str, property: &str) -> Option<&'a str> {
    style.split(';').find_map(|part| {
        let (name, value) = part.split_once(':')?;
        name.trim().eq_ignore_ascii_case(property).then_some(value)
    })
}

impl Styles {
    /// Reads the rules of single classes, which is how books mark words.
    pub(super) fn add(&mut self, sheet: &str) {
        let mut rules = String::new();
        let mut rest = sheet;
        while let Some((before, after)) = rest.split_once("/*") {
            rules.push_str(before);
            rest = after.split_once("*/").map_or("", |(_, after)| after);
        }
        rules.push_str(rest);
        for rule in rules.split('}') {
            let Some((selectors, style)) = rule.rsplit_once('{') else {
                continue;
            };
            // A rule inside `@media` follows an opening brace.
            let selectors = selectors.rsplit_once('{').map_or(selectors, |(_, it)| it);
            let (italic, bold) = (is_italic(style), is_bold(style));
            for selector in selectors.split(',') {
                let Some((element, class)) = selector.trim().split_once('.') else {
                    continue;
                };
                let is_plain = |text: &str| {
                    text.chars()
                        .all(|it| it.is_alphanumeric() || "-_".contains(it))
                };
                if is_plain(element) && is_plain(class) {
                    if italic {
                        self.italic.insert(class.to_owned());
                    }
                    if bold {
                        self.bold.insert(class.to_owned());
                    }
                }
            }
        }
    }

    fn holds(classes: &HashSet<String>, element: &Element) -> bool {
        element
            .get("class")
            .is_some_and(|it| it.split_ascii_whitespace().any(|it| classes.contains(it)))
    }
}

/// What an open element says about the text inside it.
#[derive(Clone, Default)]
struct Frame {
    name: String,
    is_hidden: bool,
    italic: bool,
    bold: bool,
    is_quote: bool,
    heading: Option<u8>,
    note: Option<Target>,
    /// Where the element starts, when it is not part of the story.
    matter: Option<usize>,
}

#[derive(Default)]
pub(super) struct Reader {
    pub(super) styles: Styles,
    pub(super) blocks: Vec<Block>,
    /// Where each file, and each element with a name, starts.
    pub(super) anchors: HashMap<Target, usize>,
    /// The blocks that are not part of the story, by what the book says of them.
    pub(super) matter: Vec<Range<usize>>,
    /// The notes that the text calls, by number.
    pub(super) notes: HashMap<Target, usize>,
    /// The notes that blocks belong to.
    pub(super) owners: BTreeMap<usize, Target>,
    pub(super) images: usize,
    letters: Vec<Letter>,
    calls: Vec<usize>,
    /// The numbering of the open lists; none for one with bullets.
    lists: Vec<Option<usize>>,
    marker: Option<String>,
}

impl Reader {
    pub(super) fn read(&mut self, file: &str, source: &str) {
        let whole = Target {
            file: file.to_owned(),
            id: None,
        };
        self.anchors.entry(whole).or_insert(self.blocks.len());
        let mut stack = vec![Frame::default()];
        for event in events(source) {
            let top = stack.last().expect("the first frame stays").clone();
            match event {
                Event::Text(text) if !top.is_hidden => self.push(&text, &top),
                Event::Text(_) => {}
                Event::Open(element) => {
                    let frame = self.open(file, &element, &top);
                    stack.push(frame);
                }
                Event::Close(name) => {
                    let Some(at) = stack.iter().skip(1).rposition(|it| it.name == name) else {
                        continue;
                    };
                    while stack.len() > at + 1 {
                        let frame = stack.pop().expect("the element is open");
                        self.close(&frame);
                    }
                }
            }
        }
        while let Some(frame) = stack.pop() {
            self.close(&frame);
        }
        self.lists.clear();
        self.marker = None;
    }

    fn push(&mut self, text: &str, frame: &Frame) {
        self.letters.extend(text.chars().map(|letter| Letter {
            letter,
            italic: frame.italic,
            bold: frame.bold,
        }));
    }

    fn open(&mut self, file: &str, element: &Element, parent: &Frame) -> Frame {
        let name = element.name.as_str();
        if BLOCKS.contains(&name) {
            self.flush(parent);
        }
        let older = element.get("name").filter(|_| name == "a");
        for id in [element.get("id"), older].into_iter().flatten() {
            let target = Target {
                file: file.to_owned(),
                id: Some(id.to_owned()),
            };
            self.anchors.entry(target).or_insert(self.blocks.len());
        }
        let is = |types: &[&str], roles: &[&str]| {
            element.has("epub:type", types) || element.has("role", roles)
        };
        let is_call = is(&["noteref"], &["doc-noteref"]);
        if is_call && !parent.is_hidden {
            let target = Target::new(file, element.get("href").unwrap_or_default());
            let next = self.notes.len() + 1;
            let number = *self.notes.entry(target).or_insert(next);
            self.calls.push(number);
            self.push(&format!("{}{number}{}", CALL.0, CALL.1), &Frame::default());
        }
        let style = element.get("style").unwrap_or_default();
        let frame = Frame {
            name: element.name.clone(),
            is_hidden: parent.is_hidden
                || is_call
                || HIDDEN.contains(&name)
                || element.get("hidden").is_some()
                || is(
                    &["backlink", "pagebreak"],
                    &["doc-backlink", "doc-pagebreak"],
                ),
            italic: parent.italic
                || ["i", "em", "cite"].contains(&name)
                || is_italic(style)
                || Styles::holds(&self.styles.italic, element),
            bold: parent.bold
                || ["b", "strong"].contains(&name)
                || is_bold(style)
                || Styles::holds(&self.styles.bold, element),
            is_quote: parent.is_quote || name == "blockquote",
            heading: parent.heading.or_else(|| match name.as_bytes() {
                [b'h', level @ b'1'..=b'6'] => Some(level - b'0'),
                _ => None,
            }),
            note: parent.note.clone().or_else(|| {
                let types = ["footnote", "endnote", "rearnote"];
                is(&types, &["doc-footnote", "doc-endnote"]).then(|| Target {
                    file: file.to_owned(),
                    id: element.get("id").map(str::to_owned),
                })
            }),
            matter: element
                .has("epub:type", &MATTER)
                .then_some(self.blocks.len()),
        };
        if !frame.is_hidden {
            self.start(file, element, &frame);
        }
        frame
    }

    /// What the element itself adds to the text.
    fn start(&mut self, file: &str, element: &Element, frame: &Frame) {
        match element.name.as_str() {
            "br" => self.push(&BREAK.to_string(), frame),
            "hr" => {
                self.flush(frame);
                self.blocks.push(Block::new(Kind::Break, String::new()));
            }
            "td" | "th" => self.push(" ", frame),
            "ul" => self.lists.push(None),
            "ol" => self.lists.push(Some(0)),
            "li" => {
                self.marker = Some(match self.lists.last_mut() {
                    Some(Some(number)) => {
                        *number += 1;
                        format!("{number}. ")
                    }
                    _ => "- ".into(),
                });
            }
            "img" | "image" => {
                let alt = element.get("alt").unwrap_or_default().trim();
                let mut letters = alt.chars();
                match (letters.next(), letters.next()) {
                    // The first letter of a chapter can be a picture.
                    (Some(letter), None) if letter.is_alphabetic() => self.push(alt, frame),
                    _ if self.letters.iter().all(|it| it.letter.is_whitespace()) => {
                        let source = ["src", "xlink:href", "href"]
                            .iter()
                            .find_map(|name| element.get(name))
                            .unwrap_or_default();
                        let source = Target::new(file, source).file;
                        self.blocks.push(Block::new(Kind::Image, source));
                    }
                    _ => self.images += 1,
                }
            }
            _ => {}
        }
    }

    fn close(&mut self, frame: &Frame) {
        if BLOCKS.contains(&frame.name.as_str()) || frame.name.is_empty() {
            self.flush(frame);
        }
        if !frame.is_hidden && ["ol", "ul"].contains(&frame.name.as_str()) {
            self.lists.pop();
        }
        if let Some(start) = frame.matter {
            self.matter.push(start..self.blocks.len());
        }
    }

    /// Ends the current paragraph.
    fn flush(&mut self, frame: &Frame) {
        let form = Form {
            heading: frame.heading,
            is_quote: frame.is_quote,
            marker: &mut self.marker,
        };
        let letters = std::mem::take(&mut self.letters);
        for block in blocks(letters, std::mem::take(&mut self.calls), form) {
            if block.is_visible()
                && let Some(note) = &frame.note
            {
                self.owners.insert(self.blocks.len(), note.clone());
            }
            self.blocks.push(block);
        }
    }
}
