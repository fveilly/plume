//! Reads several documents as one book, for an author who keeps a file for each chapter.

use super::{
    super::{
        Block, BookFile, BookFileError, FileChapter, Kind, MATTER_TITLES,
        headings::{is_label, is_number, names_part},
        letters, settle, title,
    },
    Archive, OLD_WORD, Shape, Text, document, titles, why_old,
};
use std::{
    cmp::Ordering,
    collections::HashMap,
    path::{Path, PathBuf},
};

/// The words that open the names of what comes before the first chapter.
const FIRST: [&str; 15] = [
    "avantpropos",
    "dedication",
    "dédicace",
    "foreword",
    "introducción",
    "introduction",
    "pagedetitre",
    "prefacio",
    "preface",
    "préambule",
    "préface",
    "prologo",
    "prologue",
    "prólogo",
    "titlepage",
];
/// The same for what comes after the last one.
const LAST: [&str; 12] = [
    "acknowledgements",
    "acknowledgments",
    "afterword",
    "agradecimientos",
    "annexe",
    "epilogo",
    "epilogue",
    "epílogo",
    "postface",
    "remerciements",
    "thanks",
    "épilogue",
];

#[derive(Eq, Ord, PartialEq, PartialOrd)]
enum Piece {
    Number(u64),
    Text(String),
}

fn stem(path: &Path) -> String {
    path.file_stem()
        .map_or(String::new(), |it| it.to_string_lossy().into_owned())
}

/// The length of what all the names start with, up to the end of a word.
fn common_start(names: &[String]) -> usize {
    let Some((first, others)) = names.split_first().filter(|(_, others)| !others.is_empty()) else {
        return 0;
    };
    let mut end = 0;
    for (at, letter) in first.char_indices() {
        let next = at + letter.len_utf8();
        if !others
            .iter()
            .all(|it| it.get(at..next) == first.get(at..next))
        {
            break;
        }
        if !letter.is_alphanumeric() {
            end = next;
        }
    }
    end
}

fn from_roman(word: &str) -> Option<u64> {
    let value = |letter| match letter {
        'I' => Some(1),
        'V' => Some(5),
        'X' => Some(10),
        'L' => Some(50),
        'C' => Some(100),
        _ => None,
    };
    let values: Vec<i64> = word.chars().map(value).collect::<Option<_>>()?;
    let mut total = 0;
    for (at, own) in values.iter().enumerate() {
        // The I of IV is taken away.
        if values.get(at + 1).is_some_and(|next| next > own) {
            total -= own;
        } else {
            total += own;
        }
    }
    u64::try_from(total).ok().filter(|it| *it > 0)
}

/// Where a name stands among the others: chapter 2 before chapter 10, IX before X, and the
/// prologue before both.
fn rank(name: &str) -> (u8, Vec<Piece>) {
    let mut pieces = Vec::new();
    let words = name.split_inclusive(|it: char| !it.is_alphanumeric());
    for word in words {
        let own = word.trim_end_matches(|it: char| !it.is_alphanumeric());
        // `L'arrivée` starts with no number.
        let is_whole = !word.ends_with(['\'', '’']);
        if let Some(number) = from_roman(own).filter(|_| is_whole) {
            pieces.push(Piece::Number(number));
            continue;
        }
        let mut rest = own;
        while !rest.is_empty() {
            let is_digit = rest.starts_with(|it: char| it.is_ascii_digit());
            let end = rest
                .find(|it: char| it.is_ascii_digit() != is_digit)
                .unwrap_or(rest.len());
            let (piece, after) = rest.split_at(end);
            pieces.push(match piece.parse() {
                Ok(number) if is_digit => Piece::Number(number),
                _ => Piece::Text(piece.to_lowercase()),
            });
            rest = after;
        }
    }
    let said = letters(name);
    let opens = |words: &[&str]| words.iter().any(|it| said.starts_with(it));
    let place = match () {
        () if opens(&FIRST) => 0,
        () if opens(&LAST) => 2,
        () => 1,
    };
    (place, pieces)
}

/// Puts the files in the order of the chapters that their names tell.
pub(in super::super) fn sort_chapters(paths: &mut [PathBuf]) {
    let names: Vec<_> = paths.iter().map(|it| stem(it)).collect();
    let start = common_start(&names);
    let compare = |left: &PathBuf, right: &PathBuf| -> Ordering {
        let key = |path: &Path| rank(&stem(path)[start..]);
        key(left).cmp(&key(right)).then_with(|| left.cmp(right))
    };
    paths.sort_by(compare);
}

/// The title that the name of a file gives, without the number that keeps the files in order.
/// Empty when it is only a number.
fn name_of(stem: &str, start: usize) -> String {
    let is_sign = |it: char| it.is_whitespace() || "-–—_.)".contains(it);
    let clean = |name: &str| -> String {
        let after = name.trim_start_matches(|it: char| it.is_ascii_digit());
        let name = if after.len() < name.len() && (after.is_empty() || after.starts_with(is_sign)) {
            after
        } else {
            name
        };
        let name = name.replace('_', " ");
        name.trim_matches(is_sign).to_owned()
    };
    let own = clean(&stem[start..]);
    if !own.is_empty() && !is_number(&own) {
        return own;
    }
    // `Chapter 1` and `Chapter 2` start alike, and say nothing without that word.
    Some(clean(stem))
        .filter(|it| is_label(it))
        .unwrap_or_default()
}

fn read_text(path: &Path, earlier_notes: usize) -> Result<Text, BookFileError> {
    let bytes = super::super::read_file(path)?;
    if bytes.starts_with(&OLD_WORD) {
        return Err(why_old(&bytes));
    }
    let archive = Archive::new(bytes)?;
    let document = document(&archive).ok_or(BookFileError::Unreadable)?;
    Text::read(&archive, &document, earlier_notes)
}

/// Blanks the title of the book where it stands above the title of the chapter in several files.
fn drop_book_title(texts: &mut [(String, Text)]) -> Option<String> {
    let first = |text: &Text| -> Option<(usize, String)> {
        let mut visible = (0..text.blocks.len()).filter(|at| text.blocks[*at].is_visible());
        let (at, next) = (visible.next()?, visible.next()?);
        let is_heading = |at: usize| matches!(text.blocks[at].kind, Kind::Heading(_));
        (is_heading(at) && is_heading(next)).then(|| (at, text.blocks[at].text.clone()))
    };
    let found: Vec<_> = texts.iter().map(|(_, text)| first(text)).collect();
    let mut uses: HashMap<String, usize> = HashMap::new();
    for (_, title) in found.iter().flatten() {
        *uses.entry(letters(title)).or_default() += 1;
    }
    let (most, count) = uses.into_iter().max_by_key(|(_, count)| *count)?;
    if count < 2 {
        return None;
    }
    let mut named = None;
    for ((_, text), found) in texts.iter_mut().zip(found) {
        if let Some((at, title)) = found.filter(|(_, title)| letters(title) == most) {
            text.blocks[at] = Block::new(Kind::Blank, String::new());
            text.shapes[at] = Shape::default();
            // They stood below that title.
            for block in &mut text.blocks {
                if let Kind::Heading(level) = &mut block.kind {
                    *level = (*level - 1).max(1);
                }
            }
            named = Some(title);
        }
    }
    named
}

/// The title of a file that is one chapter, when the title of its first scene follows it.
fn title_without_scenes(blocks: &[Block]) -> Option<String> {
    let level = |block: &Block| match block.kind {
        Kind::Heading(level) => Some(level),
        _ => None,
    };
    let first = blocks.iter().position(Block::is_visible)?;
    let top = level(&blocks[first])?;
    let scene = (first + 1..blocks.len())
        .take_while(|at| !blocks[*at].is_visible() || level(&blocks[*at]).is_some())
        .find(|at| {
            let own = level(&blocks[*at]).filter(|it| *it > top);
            let is_alike = |it: &&Block| level(it) == own;
            own.is_some() && blocks.iter().filter(is_alike).count() > 1
        })?;
    Some(title(&blocks[..scene], ""))
}

/// Reads a document again as one file among others when it holds one chapter of a book: no title
/// was found in it, or the only one above the others is that of a chapter.
pub(in super::super) fn read_as_chapter(path: &Path, book: &mut BookFile) {
    let is_untitled = matches!(&book.chapters[..], [only] if only.title.is_empty());
    let headings = || {
        book.blocks.iter().filter_map(|block| match block.kind {
            Kind::Heading(level) => Some((level, block.text.as_str())),
            _ => None,
        })
    };
    let is_chapter = headings().next().is_some_and(|(top, title)| {
        is_label(title)
            && !is_number(title)
            && !names_part(title)
            && headings().skip(1).all(|(level, _)| level > top)
    });
    if !is_untitled && !is_chapter {
        return;
    }
    // Another kind of file is refused here, and stays as it was read.
    if let Ok(mut chapter) = read_parts(&[path.to_owned()]) {
        chapter.title = book.title.take();
        *book = chapter;
    }
}

/// Reads the files in this order. The error names the file that cannot be read.
pub(in super::super) fn read_parts(
    paths: &[PathBuf],
) -> Result<BookFile, (PathBuf, BookFileError)> {
    let names: Vec<_> = paths.iter().map(|it| stem(it)).collect();
    let start = common_start(&names);
    let mut texts = Vec::new();
    let (mut images, mut notes) = (0, HashMap::new());
    let mut languages: HashMap<String, usize> = HashMap::new();
    let mut has_changes = false;
    for (path, name) in paths.iter().zip(&names) {
        let mut text = read_text(path, notes.len()).map_err(|error| (path.clone(), error))?;
        images += text.images;
        has_changes |= text.has_changes;
        for (language, count) in std::mem::take(&mut text.languages) {
            *languages.entry(language).or_default() += count;
        }
        // An empty document is no chapter.
        if text.has_words() {
            notes.extend(std::mem::take(&mut text.notes));
            titles::tag_part(&mut text);
            texts.push((name_of(name, start), text));
        }
    }
    let named = drop_book_title(&mut texts);
    let (mut blocks, mut shapes, mut chapters) =
        (Vec::new(), Vec::new(), Vec::<FileChapter>::new());
    let files = texts.len();
    for (name, text) in texts {
        let starts = titles::part_starts(&text.blocks);
        let from = blocks.len();
        let ends = starts.iter().skip(1).copied().chain([text.blocks.len()]);
        for (own, end) in starts.iter().zip(ends) {
            let mut title = title(&text.blocks[*own..end], "");
            if starts.len() == 1 {
                title = title_without_scenes(&text.blocks).unwrap_or(title);
            }
            if title.is_empty() && *own == 0 {
                title.clone_from(&name);
            }
            let included = !MATTER_TITLES.contains(&letters(&title).as_str());
            chapters.push(FileChapter {
                start: from + own,
                title,
                included,
            });
        }
        blocks.extend(text.blocks);
        shapes.extend(text.shapes);
    }
    if blocks.is_empty() {
        let first = paths.first().cloned().unwrap_or_default();
        return Err((first, BookFileError::Empty));
    }
    if !chapters.iter().any(|it| it.included) {
        chapters.iter_mut().for_each(|it| it.included = true);
    }
    // The author writes every file alike, so what a line means is told from all of them.
    titles::settle_blanks(&mut blocks, &shapes);
    images += settle(&mut blocks);
    let language = languages.into_iter().max_by_key(|(_, count)| *count);
    Ok(BookFile {
        files,
        is_pdf: false,
        has_changes,
        title: named,
        language: language.map(|(language, _)| language),
        images,
        blocks,
        notes,
        chapters,
    })
}
