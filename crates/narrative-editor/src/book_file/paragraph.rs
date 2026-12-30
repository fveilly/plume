//! Turns the letters of a paragraph into Markdown, for the files that say where paragraphs start.

use super::{
    Block, Kind, Line, MAX_TITLE,
    markdown::{BREAK, CALL, Letter, is_scene_break, markdown},
};

/// What the file says a paragraph is.
pub(super) struct Form<'a> {
    pub(super) heading: Option<u8>,
    pub(super) is_quote: bool,
    /// The mark of a list. The first text takes it.
    pub(super) marker: &'a mut Option<String>,
}

/// The blocks of a paragraph: several when it holds empty lines, none when it holds nothing.
pub(super) fn blocks(letters: Vec<Letter>, calls: Vec<usize>, form: Form<'_>) -> Vec<Block> {
    let letters = one_line(letters);
    let mut blocks = Vec::new();
    let mut calls = Some(calls);
    // Two line breaks in a row separate paragraphs.
    for part in paragraphs(&letters) {
        let part = trimmed(part);
        if part.is_empty() {
            blocks.push(Block::new(Kind::Blank, String::new()));
            continue;
        }
        let plain = plain(part);
        if is_scene_break(&plain) && !plain.is_empty() {
            blocks.push(Block::new(Kind::Break, String::new()));
            continue;
        }
        let mut line = None;
        let block = if let Some(level) = form.heading {
            Block::new(Kind::Heading(level), plain)
        } else {
            if plain.chars().count() <= MAX_TITLE && form.marker.is_none() && !form.is_quote {
                line = Some(Line {
                    text: plain,
                    is_bold: part
                        .iter()
                        .all(|it| it.bold || it.letter.is_whitespace() || it.letter == BREAK),
                });
            }
            let mut text = markdown(part);
            if let Some(marker) = form.marker.take() {
                text.insert_str(0, &marker);
            }
            if form.is_quote {
                text = format!("> {}", text.replace('\n', "\n> "));
            }
            Block::new(Kind::Text, text)
        };
        blocks.push(Block {
            calls: calls.take().unwrap_or_default(),
            line,
            ..block
        });
    }
    blocks
}

/// The words of a line, without its line breaks and the calls of its notes.
fn plain(letters: &[Letter]) -> String {
    let mut text = String::new();
    let mut is_call = false;
    for letter in letters.iter().map(|it| it.letter) {
        match letter {
            it if it == CALL.0 => is_call = true,
            it if it == CALL.1 => is_call = false,
            _ if is_call => {}
            BREAK => text.push(' '),
            _ => text.push(letter),
        }
    }
    text.replace("  ", " ")
}

/// Joins the white space of the markup, which a reader never shows.
fn one_line(letters: Vec<Letter>) -> Vec<Letter> {
    let mut line: Vec<Letter> = Vec::with_capacity(letters.len());
    for it in letters {
        match it.letter {
            '\u{ad}' | '\u{200b}' | '\u{feff}' => {}
            ' ' | '\t' | '\n' | '\r' | '\u{c}' => {
                if line
                    .last()
                    .is_some_and(|last| ![' ', BREAK].contains(&last.letter))
                {
                    line.push(Letter { letter: ' ', ..it });
                }
            }
            BREAK => {
                line.pop_if(|last| last.letter == ' ');
                line.push(it);
            }
            _ => line.push(it),
        }
    }
    line
}

fn paragraphs(letters: &[Letter]) -> Vec<&[Letter]> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut at = 0;
    while at < letters.len() {
        let breaks = letters[at..]
            .iter()
            .take_while(|it| it.letter == BREAK)
            .count();
        if breaks > 1 && at > start {
            parts.push(&letters[start..at]);
            start = at + breaks;
        }
        at += breaks.max(1);
    }
    if start < letters.len() {
        parts.push(&letters[start..]);
    }
    parts
}

fn trimmed(letters: &[Letter]) -> &[Letter] {
    let is_text = |it: &Letter| !it.letter.is_whitespace();
    match (
        letters.iter().position(is_text),
        letters.iter().rposition(is_text),
    ) {
        (Some(start), Some(end)) => &letters[start..=end],
        _ => &[],
    }
}
