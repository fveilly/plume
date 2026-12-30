//! What the styles of a document say about its paragraphs and words.

use super::super::markup::{Element, Event, read};
use std::collections::HashMap;

/// What a style, a paragraph or a run says about its text. None when it says nothing.
#[derive(Clone, Debug, Default)]
pub(super) struct Look {
    pub(super) bold: Option<bool>,
    pub(super) italic: Option<bool>,
    pub(super) is_hidden: Option<bool>,
    pub(super) is_centered: Option<bool>,
    pub(super) opens_page: Option<bool>,
    /// In half points.
    pub(super) size: Option<u32>,
    /// The level of a heading from 0; 9 for text.
    pub(super) outline: Option<u8>,
    pub(super) list: Option<String>,
    pub(super) list_level: Option<usize>,
    pub(super) language: Option<String>,
    pub(super) is_symbol: Option<bool>,
}

/// Whether a mark such as `<w:b/>` is on.
pub(super) fn is_on(element: &Element) -> bool {
    !matches!(
        element.named("val"),
        Some("0" | "false" | "off" | "none" | "False")
    )
}

impl Look {
    /// Takes a property of `w:pPr`, `w:rPr` or `w:numPr`.
    pub(super) fn add(&mut self, element: &Element) {
        let value = element.named("val");
        match element.name.as_str() {
            "b" => self.bold = Some(is_on(element)),
            "i" => self.italic = Some(is_on(element)),
            "vanish" => self.is_hidden = Some(is_on(element)),
            "jc" => self.is_centered = Some(value == Some("center")),
            "pagebreakbefore" => self.opens_page = Some(is_on(element)),
            "sz" => self.size = value.and_then(|it| it.parse().ok()),
            "outlinelvl" => self.outline = value.and_then(|it| it.parse().ok()),
            "numid" => self.list = value.map(str::to_owned),
            "ilvl" => self.list_level = value.and_then(|it| it.parse().ok()),
            "lang" => self.language = value.map(str::to_owned),
            "rfonts" => {
                if let Some(font) = element.named("ascii").or(element.named("hansi")) {
                    let is_symbol = ["Wingdings", "Webdings"]
                        .iter()
                        .any(|it| font.starts_with(it));
                    self.is_symbol = Some(is_symbol);
                }
            }
            _ => {}
        }
    }

    /// Completes what this one does not say with what another says.
    pub(super) fn or(self, other: &Self) -> Self {
        Self {
            bold: self.bold.or(other.bold),
            italic: self.italic.or(other.italic),
            is_hidden: self.is_hidden.or(other.is_hidden),
            is_centered: self.is_centered.or(other.is_centered),
            opens_page: self.opens_page.or(other.opens_page),
            size: self.size.or(other.size),
            outline: self.outline.or(other.outline),
            list: self.list.or_else(|| other.list.clone()),
            list_level: self.list_level.or(other.list_level),
            language: self.language.or_else(|| other.language.clone()),
            is_symbol: self.is_symbol.or(other.is_symbol),
        }
    }
}

/// What a paragraph is for, from the name of its style. Word writes these names in English
/// whatever its language.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum Role {
    #[default]
    Text,
    /// The title of the book.
    Title,
    Quote,
    /// A line of the table of contents.
    Contents,
}

#[derive(Clone, Debug, Default)]
pub(super) struct Style {
    pub(super) role: Role,
    pub(super) look: Look,
    based_on: Option<String>,
}

#[derive(Default)]
pub(super) struct Styles {
    styles: HashMap<String, Style>,
    /// The style of a paragraph that names none.
    usual: Option<String>,
    /// What stands for all the text.
    pub(super) base: Look,
}

impl Styles {
    pub(super) fn read(source: &str) -> Self {
        let mut all = Self::default();
        let mut open: Option<(String, Style)> = None;
        let mut parents: Vec<String> = Vec::new();
        read(source, |event| match event {
            Event::Open(it) => {
                let parent = parents.last().map_or("", String::as_str);
                let is_look = ["ppr", "rpr", "numpr"].contains(&parent);
                let is_base = parents.iter().any(|it| it == "docdefaults");
                match (it.name.as_str(), &mut open) {
                    ("style", _) => {
                        let id = it.named("styleid").unwrap_or_default().to_owned();
                        let is_usual = it.named("default").is_some_and(|it| it != "0")
                            && it.named("type") == Some("paragraph");
                        if is_usual {
                            all.usual = Some(id.clone());
                        }
                        open = Some((id, Style::default()));
                    }
                    ("name", Some((_, style))) if parent == "style" => {
                        let name = it.named("val").unwrap_or_default().to_lowercase();
                        style.role = role(&name);
                        let level = name.strip_prefix("heading ").and_then(|it| it.parse().ok());
                        if let Some(level @ 1..=9) = level {
                            style.look.outline.get_or_insert(level - 1);
                        }
                    }
                    ("basedon", Some((_, style))) => {
                        style.based_on = it.named("val").map(str::to_owned);
                    }
                    (_, Some((_, style))) if is_look => style.look.add(&it),
                    (_, None) if is_look && is_base => all.base.add(&it),
                    _ => {}
                }
                parents.push(it.name);
            }
            Event::Close(name) => {
                if let Some(at) = parents.iter().rposition(|it| *it == name) {
                    parents.truncate(at);
                }
                if name == "style"
                    && let Some((id, style)) = open.take()
                {
                    all.styles.insert(id, style);
                }
            }
            Event::Text(_) => {}
        });
        all.complete();
        all
    }

    /// Gives each style what it takes from those it is based on.
    fn complete(&mut self) {
        let whole = self.styles.iter().map(|(id, style)| {
            let mut whole = style.clone();
            let mut next = style.based_on.as_ref();
            // A damaged file can have a style based on itself.
            for _ in 0..32 {
                let Some(base) = next.and_then(|it| self.styles.get(it)) else {
                    break;
                };
                whole.look = whole.look.or(&base.look);
                // A style based on a line of the contents or a title is one too.
                if whole.role == Role::Text {
                    whole.role = base.role;
                }
                next = base.based_on.as_ref();
            }
            (id.clone(), whole)
        });
        self.styles = whole.collect();
    }

    pub(super) fn paragraph(&self, id: Option<&str>) -> Option<&Style> {
        id.and_then(|id| self.styles.get(id))
            .or_else(|| self.styles.get(self.usual.as_ref()?))
    }

    pub(super) fn run(&self, id: Option<&str>) -> Option<&Style> {
        self.styles.get(id?)
    }
}

fn role(name: &str) -> Role {
    match name {
        "title" => Role::Title,
        "quote" | "intense quote" | "block text" => Role::Quote,
        "toc heading" => Role::Contents,
        _ if name
            .strip_prefix("toc ")
            .is_some_and(|it| it.parse::<u8>().is_ok()) =>
        {
            Role::Contents
        }
        _ => Role::Text,
    }
}
