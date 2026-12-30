//! Finds the chapters of a file without a table of contents from its headings.

use super::{Block, Kind, MATTER_TITLES, letters};
use std::{collections::BTreeMap, ops::Range};

/// A chapter has at most this many words on average. Longer ones are the parts of the book.
const CHAPTER_WORDS: usize = 15_000;
/// Fewer words before the first chapter are a title page, a dedication or a quote.
const FRONT_WORDS: usize = 400;

/// A page with fewer words before the first chapter is no chapter.
const PAGE_WORDS: usize = 60;

/// A number alone, in digits or Roman, as on a page or above a chapter.
pub(super) fn is_number(text: &str) -> bool {
    let text = text.trim_matches(|it: char| it.is_whitespace() || "-–—.·•[]".contains(it));
    let is_roman = |text: &str| {
        text.chars().all(|it| "ivxlc".contains(it)) || text.chars().all(|it| "IVXLC".contains(it))
    };
    !text.is_empty()
        && (text.len() <= 4 && text.bytes().all(|it| it.is_ascii_digit())
            || text.len() <= 8 && is_roman(text))
}

/// A line that says which chapter or part it opens.
pub(super) fn is_label(text: &str) -> bool {
    const WORDS: [&str; 17] = [
        "chapitre",
        "chapter",
        "capítulo",
        "capitulo",
        "partie",
        "part",
        "parte",
        "livre",
        "tome",
        "acte",
        "prologue",
        "prólogo",
        "épilogue",
        "epilogue",
        "epílogo",
        "introduction",
        "interlude",
    ];
    let words: Vec<_> = text.split_whitespace().collect();
    let is_first = |word: &str| {
        let word = word
            .trim_matches(|it: char| !it.is_alphanumeric())
            .to_lowercase();
        WORDS.contains(&word.as_str())
    };
    is_number(text)
        || words.len() <= 12
            && (is_first(words.first().copied().unwrap_or_default())
                || words.len() <= 3 && is_first(words.last().copied().unwrap_or_default()))
            && !text.ends_with([',', ';', '-'])
}

/// The title of the file, unless it is the name that a program gave it.
pub(super) fn clean_title(title: &str) -> Option<String> {
    let title = title.strip_prefix("Microsoft Word - ").unwrap_or(title);
    let lower = title.to_lowercase();
    let is_file = [
        ".doc", ".docx", ".odt", ".indd", ".pdf", ".rtf", ".tex", ".html",
    ]
    .iter()
    .any(|it| lower.ends_with(it));
    let is_empty =
        ["", "untitled", "sans titre", "sin título", "about:blank"].contains(&lower.as_str());
    (!is_file && !is_empty).then(|| title.to_owned())
}

pub(super) fn names_part(title: &str) -> bool {
    const WORDS: [&str; 7] = ["partie", "part", "parte", "livre", "book", "libro", "tome"];
    title.split_whitespace().take(3).any(|it| {
        WORDS.contains(
            &it.to_lowercase()
                .trim_matches(|it: char| !it.is_alphabetic()),
        )
    })
}

/// Where the chapters start in a book without bookmarks: at the largest headings that are not
/// those of its parts.
pub(super) fn headings(blocks: &[Block]) -> BTreeMap<usize, String> {
    let level = |at: usize| match blocks[at].kind {
        Kind::Heading(level) => Some(level),
        _ => None,
    };
    let words = |level_of: u8| -> Vec<usize> {
        let mut counts = Vec::new();
        for (at, block) in blocks.iter().enumerate() {
            if level(at).is_some_and(|it| it <= level_of) {
                counts.push(0);
            } else if let Some(count) = counts.last_mut() {
                *count += block.words();
            }
        }
        counts.retain(|it| *it >= 100);
        counts
    };
    let mut levels: Vec<u8> = (0..blocks.len()).filter_map(level).collect();
    levels.sort_unstable();
    levels.dedup();
    let candidates: Vec<_> = levels
        .into_iter()
        .map(|level| (level, words(level)))
        .filter(|(_, counts)| counts.len() > 1)
        .collect();
    // The parts of a book are not its chapters.
    let is_part = |of: u8| {
        let titles = blocks.iter().filter(|it| it.kind == Kind::Heading(of));
        let (all, parts) = titles.fold((0, 0), |(all, parts), it| {
            (all + 1, parts + usize::from(names_part(&it.text)))
        });
        parts * 2 > all
    };
    let below = candidates.iter().position(|(level, _)| !is_part(*level));
    let candidates = &candidates[below.unwrap_or(0)..];
    let Some((chosen, _)) = candidates
        .iter()
        .find(|(_, counts)| counts.iter().sum::<usize>() / counts.len() <= CHAPTER_WORDS)
        .or(candidates.first())
    else {
        return BTreeMap::new();
    };
    let mut starts = BTreeMap::new();
    for at in 0..blocks.len() {
        if level(at).is_none_or(|it| it > *chosen) {
            continue;
        }
        // A small number can stand above a large title. The table of contents can be empty.
        let is_matter = |at: usize| MATTER_TITLES.contains(&letters(&blocks[at].text).as_str());
        let first = (0..at)
            .rev()
            .take_while(|before| level(*before).is_some() || !blocks[*before].is_visible())
            .filter(|before| level(*before).is_some())
            .take_while(|before| !is_matter(*before))
            .last();
        starts.insert(first.unwrap_or(at), String::new());
    }
    starts
}

/// What is not the story: the pages before the first chapter when they say little, and the lists
/// that a book has at its end.
pub(super) fn matter(blocks: &[Block], starts: &mut BTreeMap<usize, String>) -> Vec<Range<usize>> {
    if starts.is_empty() {
        return Vec::new();
    }
    let story = starts.keys().next().copied().unwrap_or(0);
    let mut matter = Vec::new();
    for (at, block) in blocks.iter().enumerate() {
        let title = match (&block.kind, &block.line) {
            (Kind::Heading(_), _) => letters(&block.text),
            // A single word in the middle of the story is a reply, not a title.
            (Kind::Text, Some(line)) if at < story => letters(&line.text),
            _ => continue,
        };
        if MATTER_TITLES.contains(&title.as_str()) {
            starts.entry(at).or_default();
            matter.push(at);
        }
    }
    // A title page is a chapter with almost no words, before the others.
    let places: Vec<_> = starts.keys().copied().collect();
    for pair in places.windows(2) {
        let own = &blocks[pair[0]..pair[1]];
        let is_part = own
            .iter()
            .any(|it| matches!(it.kind, Kind::Heading(_)) && is_label(&it.text));
        if is_part || own.iter().map(Block::words).sum::<usize>() >= PAGE_WORDS {
            break;
        }
        matter.push(pair[0]);
    }
    let first = places.first().copied().unwrap_or(0);
    let front: usize = blocks[..first].iter().map(Block::words).sum();
    if first > 0 && front >= FRONT_WORDS {
        starts.insert(0, String::new());
    }
    matter
        .into_iter()
        .map(|at| {
            let end = starts
                .range(at + 1..)
                .next()
                .map_or(blocks.len(), |it| *it.0);
            at..end
        })
        .collect()
}
