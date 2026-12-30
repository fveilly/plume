//! What every format reads in the text of a chapter.

use crate::markdown_preview::markdown_options;
use percent_encoding::{AsciiSet, CONTROLS, utf8_percent_encode};
use pulldown_cmark::{Event, LinkType, Parser, Tag, TagEnd};
use std::{collections::HashMap, ops::Range};

/// What an address cannot hold as it is. A bad one can spoil the whole file.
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

/// Where the notes of a chapter are defined, and whether the text calls them.
pub(super) type Notes = HashMap<String, (Range<usize>, bool)>;

pub(super) fn parse(text: &str) -> Vec<Event<'_>> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    Parser::new_ext(text, markdown_options()).collect()
}

/// Whether the chapter opens with its title, and how many levels stand above its other headings.
/// The title takes the first level, whatever its own is.
pub(super) fn levels(events: &[Event]) -> (Option<usize>, usize) {
    let level = |event: &Event| match event {
        Event::Start(Tag::Heading { level, .. }) => Some(*level as usize),
        _ => None,
    };
    let opening = events.first().and_then(level);
    let above = match opening {
        Some(level) => level,
        None => events.iter().filter_map(level).min().unwrap_or(1) - 1,
    };
    (opening, above)
}

/// Where the text starts once its title, when it has one, is left out.
pub(super) fn after_title(events: &[Event], opening: Option<usize>) -> usize {
    opening.map_or(0, |_| end_of(events, 0) + 1)
}

pub(super) fn notes(events: &[Event]) -> Notes {
    let mut notes = Notes::new();
    for (at, event) in events.iter().enumerate() {
        if let Event::Start(Tag::FootnoteDefinition(label)) = event {
            let own = at + 1..end_of(events, at);
            notes.entry(label.to_lowercase()).or_insert((own, false));
        }
    }
    let mut is_note = false;
    for event in events {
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
    notes
}

/// Text as XML holds it. Control characters are not allowed, even as entities.
pub(super) fn escape(text: &str) -> String {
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

/// The address a link leads to, when it is one that any program can open.
pub(super) fn address(kind: LinkType, target: &str) -> Option<String> {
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
pub(super) fn end_of(events: &[Event], start: usize) -> usize {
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
