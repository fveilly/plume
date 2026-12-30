//! The parts of a book: its title, the order of its files and its table of contents.

use super::super::{
    BookFileError,
    archive::Archive,
    markup::{Element, Event, events},
};
use std::collections::HashMap;

/// The parts of a book that are not its story.
pub(super) const MATTER: [&str; 21] = [
    "acknowledgements",
    "acknowledgments",
    "backlink",
    "colophon",
    "contributors",
    "copyright",
    "copyright-page",
    "cover",
    "dedication",
    "halftitle",
    "halftitlepage",
    "imprint",
    "index",
    "landmarks",
    "loi",
    "other-credits",
    "seriespage",
    "title-page",
    "titlepage",
    "toc",
    "praise",
];

/// Where a link leads: a file, and an element of it.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(super) struct Target {
    pub(super) file: String,
    pub(super) id: Option<String>,
}

impl Target {
    /// Reads a link found in `from`.
    pub(super) fn new(from: &str, link: &str) -> Self {
        let (path, id) = link.split_once('#').unwrap_or((link, ""));
        let decode = |text: &str| {
            percent_encoding::percent_decode_str(text)
                .decode_utf8_lossy()
                .into_owned()
        };
        let file = if path.is_empty() {
            from.to_owned()
        } else {
            let mut parts: Vec<&str> = from.split('/').collect();
            parts.pop();
            let path = decode(path);
            for part in path.split('/') {
                match part {
                    "" | "." => {}
                    ".." => drop(parts.pop()),
                    _ => parts.push(part),
                }
            }
            parts.join("/")
        };
        Self {
            file,
            id: (!id.is_empty()).then(|| decode(id)),
        }
    }
}

/// A line of the table of contents.
pub(super) struct Line {
    pub(super) depth: usize,
    pub(super) label: String,
    pub(super) target: Target,
}

pub(super) struct Package {
    pub(super) title: Option<String>,
    pub(super) language: Option<String>,
    /// The text files, in reading order.
    pub(super) files: Vec<String>,
    pub(super) styles: Vec<String>,
    pub(super) contents: Vec<Line>,
    /// The files the book itself calls a cover, a title page and so on.
    pub(super) matter: Vec<Target>,
}

/// The text up to where the element opened just before closes, on one line.
fn text_of(events: &[Event]) -> String {
    let mut depth = 0;
    let mut text = String::new();
    for event in events {
        match event {
            Event::Open(_) => depth += 1,
            Event::Close(_) if depth == 0 => break,
            Event::Close(_) => depth -= 1,
            Event::Text(part) => text.push_str(part),
        }
    }
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn opened<'a>(events: &'a [Event], name: &'a str) -> impl Iterator<Item = (usize, &'a Element)> {
    events
        .iter()
        .enumerate()
        .filter_map(move |(at, event)| match event {
            Event::Open(element) if element.name == name => Some((at, element)),
            _ => None,
        })
}

/// Refuses a book whose text is locked. Fonts may be scrambled without any effect on it.
fn check_protection(archive: &Archive) -> Result<(), BookFileError> {
    const FONTS: [&str; 2] = [
        "http://www.idpf.org/2008/embedding",
        "http://ns.adobe.com/pdf/enc#RC",
    ];
    const NAME: &str = "META-INF/encryption.xml";
    if archive.has(NAME) {
        let events = events(&archive.text(NAME)?);
        let mut inside = false;
        for event in &events {
            match event {
                Event::Open(it) if it.name == "encrypteddata" => inside = true,
                Event::Close(name) if name == "encrypteddata" => inside = false,
                Event::Open(it)
                    if inside
                        && it.name == "encryptionmethod"
                        && !it.get("algorithm").is_some_and(|it| FONTS.contains(&it)) =>
                {
                    return Err(BookFileError::Protected);
                }
                _ => {}
            }
        }
    }
    Ok(())
}

impl Package {
    pub(super) fn read(archive: &Archive) -> Result<Self, BookFileError> {
        check_protection(archive)?;
        let container = events(&archive.text("META-INF/container.xml")?);
        let path = opened(&container, "rootfile")
            .find_map(|(_, it)| it.get("full-path"))
            .ok_or(BookFileError::Unreadable)?;
        let package = events(&archive.text(path)?);
        let items: HashMap<_, _> = opened(&package, "item")
            .filter_map(|(_, it)| {
                Some((it.get("id")?, (it, Target::new(path, it.get("href")?).file)))
            })
            .collect();
        let files = opened(&package, "itemref")
            // Files outside the reading order hold notes or pictures opened from the text.
            .filter_map(|(_, it)| Some(items.get(it.get("idref")?)?.1.clone()))
            .filter(|file| archive.has(file))
            .collect();
        let named = |name| {
            opened(&package, name)
                .map(|(at, _)| text_of(&package[at + 1..]))
                .find(|text| !text.is_empty())
        };
        let nav = items
            .values()
            .find(|(it, _)| it.has("properties", &["nav"]))
            .map(|(_, file)| file);
        let ncx = opened(&package, "spine")
            .find_map(|(_, it)| items.get(it.get("toc")?))
            .or_else(|| {
                items
                    .values()
                    .find(|(it, _)| it.get("media-type") == Some("application/x-dtbncx+xml"))
            })
            .map(|(_, file)| file);
        let read = |file: Option<&String>, list: fn(&str, &[Event]) -> Vec<Line>| {
            file.filter(|file| archive.has(file))
                .and_then(|file| Some(list(file, &events(&archive.text(file).ok()?))))
                .unwrap_or_default()
        };
        let mut contents = read(nav, nav_entries);
        if contents.is_empty() {
            contents = read(ncx, ncx_entries);
        }
        Ok(Self {
            title: named("title"),
            language: named("language"),
            files,
            styles: items
                .values()
                .filter(|(it, file)| it.get("media-type") == Some("text/css") && archive.has(file))
                .map(|(_, file)| file.clone())
                .collect(),
            contents,
            matter: opened(&package, "reference")
                .filter(|(_, it)| it.has("type", &MATTER))
                .filter_map(|(_, it)| Some(Target::new(path, it.get("href")?)))
                .collect(),
        })
    }
}

/// The table of contents of EPUB 3: nested lists of links.
fn nav_entries(file: &str, events: &[Event]) -> Vec<Line> {
    let Some((start, _)) = opened(events, "nav")
        .find(|(_, it)| it.has("epub:type", &["toc"]))
        .or_else(|| opened(events, "nav").next())
    else {
        return Vec::new();
    };
    let mut entries = Vec::new();
    let mut depth = 0_usize;
    for (at, event) in events.iter().enumerate().skip(start) {
        match event {
            Event::Open(it) if it.name == "ol" => depth += 1,
            Event::Close(name) if name == "ol" => depth = depth.saturating_sub(1),
            Event::Close(name) if name == "nav" => break,
            Event::Open(it) if it.name == "a" => {
                if let Some(link) = it.get("href") {
                    entries.push(Line {
                        depth,
                        label: text_of(&events[at + 1..]),
                        target: Target::new(file, link),
                    });
                }
            }
            _ => {}
        }
    }
    entries
}

/// The table of contents of EPUB 2: nested points, each with a label before its link.
fn ncx_entries(file: &str, events: &[Event]) -> Vec<Line> {
    let mut entries = Vec::new();
    let mut depth = 0_usize;
    let mut label = String::new();
    for (at, event) in events.iter().enumerate() {
        match event {
            Event::Open(it) if it.name == "navpoint" => depth += 1,
            Event::Close(name) if name == "navpoint" => depth = depth.saturating_sub(1),
            Event::Open(it) if it.name == "navlabel" => label = text_of(&events[at + 1..]),
            Event::Open(it) if it.name == "content" && depth > 0 => {
                if let Some(link) = it.get("src") {
                    entries.push(Line {
                        depth,
                        label: label.clone(),
                        target: Target::new(file, link),
                    });
                }
            }
            _ => {}
        }
    }
    entries
}
