//! Finds the titles of a document whose author wrote them without the styles for headings.

use super::{
    super::{
        Block, Kind, MATTER_TITLES,
        headings::{is_label, is_number, names_part},
        letters,
    },
    Text,
    body::Shape,
};
use std::collections::{BTreeMap, HashMap};

/// Settles what the title of the book is, and tags the titles that no style tells. Returns the
/// title of the book.
pub(super) fn settle_titles(text: &mut Text) -> Option<String> {
    let named = book_title(&mut text.blocks, &text.shapes);
    let headings = text.blocks.iter().filter(|it| is_heading(it)).count();
    if headings < 2 {
        for (at, level) in guess(&text.blocks, &text.shapes, &text.starts, false) {
            tag(&mut text.blocks[at], level);
        }
    }
    named
}

fn tag(block: &mut Block, level: u8) {
    if let Some(line) = block.line.take() {
        block.kind = Kind::Heading(level);
        block.text = line.text;
    }
}

/// Tags the titles of a document that holds a part of a book, often one chapter. A line with the
/// style of titles is that of the chapter.
pub(super) fn tag_part(text: &mut Text) {
    let is_title = |at: &usize| text.shapes[*at].is_title && text.blocks[*at].is_visible();
    let titled: Vec<_> = (0..text.blocks.len()).filter(is_title).collect();
    if !titled.is_empty() {
        for block in &mut text.blocks {
            if let Kind::Heading(level) = &mut block.kind {
                *level = (*level + 1).min(6);
            }
        }
    }
    for at in titled {
        tag(&mut text.blocks[at], 1);
    }
    if !text.blocks.iter().any(is_heading) {
        for (at, level) in guess(&text.blocks, &text.shapes, &text.starts, true) {
            tag(&mut text.blocks[at], level);
        }
    }
}

/// Where the chapters of such a document start. The first one always starts with it.
pub(super) fn part_starts(blocks: &[Block]) -> Vec<usize> {
    let level = |at: usize| match blocks[at].kind {
        Kind::Heading(level) => Some(level),
        _ => None,
    };
    let mut levels: Vec<u8> = (0..blocks.len()).filter_map(level).collect();
    levels.sort_unstable();
    levels.dedup();
    let mut chosen = Vec::new();
    for own in levels {
        // A title with two lines is one start.
        let found: Vec<_> = (0..blocks.len())
            .filter(|at| level(*at).is_some_and(|it| it <= own))
            .filter(|at| {
                let before = (0..*at).rev().find(|at| blocks[*at].is_visible());
                before.is_none_or(|before| level(before).is_none())
            })
            .collect();
        if found.len() < 2 {
            continue;
        }
        // The headings under the only title of a chapter are its scenes, unless they say that they
        // are chapters or that title says that it is a part.
        let names: Vec<_> = (0..blocks.len())
            .filter(|at| level(*at) == Some(own))
            .map(|at| blocks[at].text.as_str())
            .collect();
        let labels = names.iter().filter(|it| is_label(it) && !is_number(it));
        let is_part = blocks
            .iter()
            .find(|it| is_heading(it))
            .is_some_and(|it| names_part(&it.text) && is_label(&it.text));
        let is_top = (0..blocks.len()).filter_map(level).min() == Some(own);
        if is_top || is_part || labels.count() * 2 > names.len() {
            chosen = found;
        }
        break;
    }
    let has_front = chosen
        .first()
        .is_some_and(|first| blocks[..*first].iter().any(|it| it.words() > 0));
    if has_front {
        chosen.insert(0, 0);
    }
    match chosen.first_mut() {
        Some(first) => *first = 0,
        None => chosen.push(0),
    }
    chosen
}

fn is_heading(block: &Block) -> bool {
    matches!(block.kind, Kind::Heading(_))
}

/// In a document with an empty line after every paragraph, two of them separate scenes.
pub(super) fn settle_blanks(blocks: &mut [Block], shapes: &[Shape]) {
    let texts = blocks.iter().filter(|it| it.kind == Kind::Text).count();
    let blanks = blocks.iter().filter(|it| it.kind == Kind::Blank).count();
    let wide = |(block, shape): &(&mut Block, &Shape)| block.kind == Kind::Blank && shape.size > 1;
    if blanks * 5 >= texts {
        let found: Vec<_> = blocks.iter_mut().zip(shapes).filter(wide).collect();
        if found.len() * 5 < texts {
            for (block, _) in found {
                block.kind = Kind::Break;
            }
        }
    }
}

/// The title of the book is no chapter: a line with the style of titles, or the only heading above
/// the level of the others. An author can also give that style to every chapter.
fn book_title(blocks: &mut [Block], shapes: &[Shape]) -> Option<String> {
    let is_title = |at: &usize| shapes[*at].is_title && blocks[*at].is_visible();
    let titled: Vec<_> = (0..blocks.len()).filter(is_title).collect();
    let first = blocks.iter().position(is_heading);
    if titled.len() > 1 && first.is_none() {
        for at in titled {
            if let Some(line) = blocks[at].line.take() {
                blocks[at].kind = Kind::Heading(1);
                blocks[at].text = line.text;
            }
        }
        return None;
    }
    if let Some(at) = titled.first().filter(|at| first.is_none_or(|it| **at < it)) {
        return Some(blocks[*at].line.as_ref()?.text.clone());
    }
    let first = first?;
    let Kind::Heading(top) = blocks[first].kind else {
        return None;
    };
    let mut others = blocks[first + 1..].iter().filter(|it| is_heading(it));
    let is_alone = others.clone().count() > 1
        && others.all(|it| matches!(it.kind, Kind::Heading(level) if level > top));
    if !is_alone || is_label(&blocks[first].text) {
        return None;
    }
    let has_text = blocks[..first].iter().any(|it| it.words() > 0);
    blocks[first].kind = Kind::Text;
    let text = blocks[first].text.clone();
    blocks[first].text = super::super::markdown::plain_markdown(&text);
    (!has_text).then_some(text)
}

/// A line such as `Chapter 1` or `Prologue`, which is a title however it looks.
fn is_plain_label(text: &str) -> bool {
    let words: Vec<_> = text.split_whitespace().collect();
    let last = words.last().copied().unwrap_or_default();
    match words.len() {
        1 => !is_number(text) && !text.ends_with(['.', '!', '?', '…']),
        2 | 3 => is_number(last.trim_end_matches([':', '.'])) && !text.ends_with(['!', '?']),
        _ => false,
    }
}

/// The blocks that look like the titles of chapters, with their level. In a part of a book the first
/// line alone can be one.
fn guess(
    blocks: &[Block],
    shapes: &[Shape],
    starts: &[usize],
    is_part: bool,
) -> BTreeMap<usize, u8> {
    let texts = || (0..blocks.len()).filter(|at| blocks[*at].kind == Kind::Text);
    let mut sizes: HashMap<u32, usize> = HashMap::new();
    let (mut bold, mut centered, mut all) = (0, 0, 0);
    // How many words have each look: what most of the text has tells nothing.
    for at in texts() {
        let words = blocks[at].words();
        *sizes.entry(shapes[at].size).or_default() += words;
        let is_bold = blocks[at].line.as_ref().is_some_and(|it| it.is_bold);
        all += words;
        bold += if is_bold { words } else { 0 };
        centered += if shapes[at].is_centered { words } else { 0 };
    }
    let usual = sizes
        .into_iter()
        .max_by_key(|(size, words)| (*words, *size));
    let usual = usual.map_or(0, |(size, _)| size);
    let (is_bold_rare, is_centered_rare) = (bold * 3 < all, centered * 3 < all);
    let next = |at: usize| (at..blocks.len()).find(|at| blocks[*at].is_visible());
    let opening: Vec<_> = starts.iter().filter_map(|at| next(*at)).collect();

    let line = |at: usize| {
        let line = blocks[at].line.as_ref()?;
        // These open a reply, or go on with a sentence.
        let is_text = line.text.starts_with(['—', '–', '«', '“', '"', '„'])
            && !is_number(&line.text)
            || line.text.ends_with([',', ';']);
        (!is_text && line.text.contains(char::is_alphanumeric)).then_some(line)
    };
    let is_bold = |at: usize| is_bold_rare && line(at).is_some_and(|it| it.is_bold);
    let is_centered = |at: usize| is_centered_rare && shapes[at].is_centered;
    let is_large = |at: usize| shapes[at].size > usual + usual / 10;
    let is_capital = |text: &str| {
        text.chars().filter(|it| it.is_alphabetic()).count() > 2
            && !text.contains(char::is_lowercase)
    };
    let stands_out = |at: usize| {
        let has_look = is_bold(at) || is_centered(at) || is_large(at);
        has_look || line(at).is_some_and(|it| is_capital(&it.text))
    };
    let level = |text: &str| {
        if names_part(text) && is_label(text) {
            1
        } else {
            2
        }
    };

    // The first line is the title of a chapter when its text follows, and else that of the book.
    let first = next(0).filter(|at| {
        next(at + 1).is_some_and(|after| {
            !stands_out(after) && !starts.iter().any(|it| (at + 1..=after).contains(it))
        })
    });

    let mut found = BTreeMap::new();
    for at in texts() {
        let Some(text) = line(at).map(|it| it.text.as_str()) else {
            continue;
        };
        let (opens, stands_out) = (first == Some(at) || opening.contains(&at), stands_out(at));
        let is_named = is_label(text) && (opens || stands_out || is_plain_label(text))
            || MATTER_TITLES.contains(&letters(text).as_str()) && (opens || stands_out);
        if is_named || opens && stands_out && !text.ends_with('.') {
            found.insert(at, level(text));
        }
    }
    if found.len() < 2 && is_part {
        let opening = next(0).filter(|at| {
            found.contains_key(at)
                || stands_out(*at) && line(*at).is_some_and(|it| !it.text.ends_with('.'))
        });
        found.extend(opening.map(|at| (at, 2)));
    } else if found.len() < 2 {
        let strong = texts().filter(|at| {
            let is_strong = is_large(*at) || is_bold(*at) && is_centered(*at);
            is_strong && line(*at).is_some_and(|it| !it.text.ends_with('.'))
        });
        found = strong.map(|at| (at, 2)).collect();
    }
    if found.len() < 2 && !is_part {
        return BTreeMap::new();
    }
    // A chapter can have its number on one line, and its title on the next.
    let labels: Vec<_> = found.iter().map(|(at, level)| (*at, *level)).collect();
    for (at, level) in labels {
        let is_number = line(at).is_some_and(|it| is_label(&it.text));
        if let Some(after) = next(at + 1).filter(|_| is_number)
            && blocks[after].kind == Kind::Text
            && line(after).is_some_and(|it| !it.text.ends_with('.'))
            && stands_out(after)
        {
            found.entry(after).or_insert(level);
        }
    }
    found
}
