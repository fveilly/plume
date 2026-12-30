//! Puts the lines of the pages together into paragraphs and headings, and leaves out what the
//! pages repeat. A PDF tells none of this, so it is worked out from the places of the lines.

use super::super::{
    Block, Kind, Line as ShortLine, MAX_TITLE,
    headings::{is_label, is_number},
    letters as letters_of,
    markdown::{self, CALL, is_scene_break, markdown},
};
use super::page::{Letter, Line, Sheet};
use std::collections::{HashMap, HashSet};

/// Where a block starts.
#[derive(Clone, Copy, Debug)]
pub(super) struct Place {
    pub(super) page: usize,
    pub(super) y: f64,
}

#[derive(Default)]
pub(super) struct Layout {
    pub(super) blocks: Vec<Block>,
    pub(super) places: Vec<Place>,
    pub(super) notes: HashMap<usize, String>,
}

/// The value that most of the weight is at, among values rounded to `step`.
fn usual(values: impl Iterator<Item = (f64, usize)>, step: f64) -> Option<f64> {
    let mut weights: HashMap<i64, usize> = HashMap::new();
    for (value, weight) in values {
        *weights.entry((value / step).round() as i64).or_default() += weight;
    }
    weights
        .into_iter()
        .max_by_key(|(value, weight)| (*weight, *value))
        .map(|(value, _)| value as f64 * step)
}

/// The value of a number alone, in digits or Roman.
fn number(text: &str) -> Option<i64> {
    let text = text.trim_matches(|it: char| !it.is_alphanumeric());
    if let Ok(number) = text.parse() {
        return Some(number);
    }
    let digits: Option<Vec<i64>> = text
        .to_lowercase()
        .chars()
        .map(|it| {
            Some(match it {
                'i' => 1,
                'v' => 5,
                'x' => 10,
                'l' => 50,
                'c' => 100,
                _ => return None,
            })
        })
        .collect();
    let digits = digits.filter(|it| !it.is_empty())?;
    let value = |at: usize| {
        let is_less = digits.get(at + 1).is_some_and(|next| *next > digits[at]);
        if is_less { -digits[at] } else { digits[at] }
    };
    Some((0..digits.len()).map(value).sum())
}

/// The size that most of the letters have.
fn text_size(sheets: &[Sheet]) -> f64 {
    let lines = sheets.iter().flat_map(|sheet| &sheet.lines);
    usual(lines.map(|it| (it.size, it.letters.len())), 0.25).unwrap_or(10.0)
}

/// Whether the first or last line of a sheet is not a line of its text, by its size or the space
/// beside it.
fn is_apart(sheet: &Sheet, is_top: bool) -> bool {
    let lines = &sheet.lines;
    let mut gaps: Vec<f64> = lines.windows(2).map(|it| it[1].y - it[0].y).collect();
    let own = if is_top { gaps.first() } else { gaps.last() }.copied();
    gaps.sort_by(f64::total_cmp);
    let usual = gaps.get(gaps.len() / 2).copied().unwrap_or(0.0);
    let (edge, next) = if is_top {
        (lines.first(), lines.get(1))
    } else {
        (lines.last(), lines.iter().rev().nth(1))
    };
    match (edge, next, own) {
        (Some(edge), Some(next), Some(own)) => {
            own > usual * 1.15 || (edge.size - next.size).abs() > next.size * 0.04
        }
        _ => false,
    }
}

/// Leaves out page numbers and running titles. They stand at one height, first or last on the
/// page, and most lines at that height are numbers or repeat.
fn remove_furniture(sheets: &mut [Sheet]) {
    let size = text_size(sheets);
    // Two rounds, for a number under a running title.
    for _ in 0..2 {
        for is_top in [true, false] {
            let edge = |sheet: &Sheet| -> Option<(i64, String)> {
                let line = if is_top {
                    sheet.lines.first()
                } else {
                    sheet.lines.last()
                }?;
                Some(((line.y / 2.0).round() as i64, line.text()))
            };
            let same = |text: &str| -> String {
                let text: String = text.chars().filter(|it| !it.is_ascii_digit()).collect();
                letters_of(&text)
            };
            let mut repeats: HashMap<(i64, String), usize> = HashMap::new();
            let edges: Vec<_> = sheets.iter().map(edge).collect();
            // Page numbers go up with the pages. Those of the chapters do not.
            let mut distances: HashMap<i64, usize> = HashMap::new();
            let distance = |at: usize, text: &str| {
                let number = is_number(text).then(|| number(text)).flatten()?;
                Some(number - at as i64)
            };
            let mut exact: HashMap<&str, usize> = HashMap::new();
            for (at, edge) in edges.iter().enumerate() {
                let Some((y, text)) = edge else { continue };
                *repeats.entry((*y, same(text))).or_default() += 1;
                *exact.entry(text).or_default() += 1;
                if let Some(distance) = distance(at, text) {
                    *distances.entry(distance).or_default() += 1;
                }
            }
            let is_repeated = |at: usize, y: i64, text: &str| {
                if let Some(distance) = distance(at, text) {
                    return distances[&distance] > 1;
                }
                // `Chapitre 3` once is a title, and on each page a running one.
                repeats[&(y, same(text))] > 2 && (!is_label(text) || exact[text] > 1)
            };
            let mut heights: HashMap<i64, (usize, usize)> = HashMap::new();
            for (at, edge) in edges.iter().enumerate() {
                let Some((y, text)) = edge else { continue };
                let (all, repeated) = heights.entry(*y).or_default();
                *all += 1;
                if is_repeated(at, *y, text) {
                    *repeated += 1;
                }
            }
            for (at, sheet) in sheets.iter_mut().enumerate() {
                let Some((y, text)) = &edges[at] else {
                    continue;
                };
                // The rounding can split one height in two.
                let (all, repeated) = (-1..=1)
                    .filter_map(|near| heights.get(&(y + near)))
                    .fold((0, 0), |sum, it| (sum.0 + it.0, sum.1 + it.1));
                let is_kept = is_label(text) && !is_repeated(at, *y, text);
                let is_kept = is_kept || !is_number(text) && !is_apart(sheet, is_top);
                // A title at the top of its page is larger than the text.
                let edge = if is_top {
                    sheet.lines.first()
                } else {
                    sheet.lines.last()
                };
                let is_kept = is_kept || edge.is_some_and(|it| it.size > size * 1.12);
                if repeated < 2 || repeated * 2 < all || is_kept {
                    continue;
                }
                if is_top {
                    sheet.lines.remove(0);
                } else {
                    sheet.lines.pop();
                }
            }
        }
    }
    sheets.iter_mut().for_each(|sheet| {
        // An empty page can still have its number.
        sheet.lines.retain(|line| !line.letters.is_empty());
    });
}

/// How the text of the book is set.
struct Setting {
    size: f64,
    pitch: f64,
    /// Most paragraphs are apart from each other instead of indented.
    is_spaced: bool,
    paragraph_gap: f64,
    /// The left and right edges of each sheet.
    edges: Vec<(f64, f64)>,
    is_bold: bool,
    is_italic: bool,
}

impl Setting {
    fn of(sheets: &[Sheet]) -> Self {
        let lines = || sheets.iter().flat_map(|sheet| &sheet.lines);
        let size = text_size(sheets);
        let is_body = |line: &&Line| (line.size - size).abs() < size * 0.06;
        let gaps = || {
            sheets.iter().flat_map(|sheet| {
                sheet
                    .lines
                    .windows(2)
                    .filter(|pair| pair.iter().all(|it| is_body(&it)))
                    .map(|pair| pair[1].y - pair[0].y)
            })
        };
        let pitch = usual(gaps().map(|it| (it, 1)), 0.25).unwrap_or(size * 1.2);
        let wide: Vec<_> = gaps()
            .filter(|gap| (1.25..3.0).contains(&(gap / pitch)))
            .collect();
        let paragraph_gap = usual(wide.iter().map(|it| (*it, 1)), 0.5).unwrap_or(pitch);
        let count = gaps().count();
        let edges_of = |lines: &[&Line]| -> Option<(f64, f64)> {
            let mut lefts: Vec<f64> = lines.iter().map(|it| it.x).collect();
            lefts.sort_by(f64::total_cmp);
            // One line can hang out on the left. The margin has several.
            let left = lefts
                .windows(2)
                .find(|pair| pair[1] - pair[0] < 1.5)
                .map(|pair| pair[0])
                .or(lefts.first().copied())?;
            let mut rights: Vec<f64> = lines.iter().map(|it| it.end).collect();
            rights.sort_by(f64::total_cmp);
            Some((left, rights[(rights.len() - 1) * 19 / 20]))
        };
        // Left and right pages have margins of their own.
        let sides = [0, 1].map(|side| {
            let lines: Vec<_> = sheets
                .iter()
                .skip(side)
                .step_by(2)
                .flat_map(|sheet| &sheet.lines)
                .filter(is_body)
                .collect();
            let left = usual(lines.iter().map(|it| (it.x, 1)), 1.0);
            edges_of(&lines).map(|(_, right)| (left.unwrap_or(0.0), right))
        });
        let edges = sheets
            .iter()
            .enumerate()
            .map(|(place, sheet)| {
                let lines: Vec<_> = sheet.lines.iter().filter(is_body).collect();
                let (_, usual_right) = sides[place % 2].or(sides[0]).unwrap_or_default();
                match edges_of(&lines) {
                    Some((left, right)) if lines.len() >= 8 => (left, right),
                    Some((left, right)) => {
                        let side = sides[place % 2].or(sides[0]).unwrap_or_default().0;
                        (left.min(side), right.max(usual_right))
                    }
                    None => (0.0, usual_right),
                }
            })
            .collect();
        let count_of = |is: fn(&Letter) -> bool| {
            let letters = || lines().flat_map(|line| &line.letters);
            letters().filter(|it| is(it)).count() * 2 > letters().count()
        };
        Self {
            size,
            pitch,
            is_spaced: wide.len() * 12 > count,
            paragraph_gap,
            edges,
            is_bold: count_of(|it| it.bold),
            is_italic: count_of(|it| it.italic),
        }
    }
}

/// The words of the book that no line breaks, to know which hyphens belong to a word.
struct Vocabulary {
    words: HashSet<String>,
    /// Whether the book breaks words at the end of its lines.
    has_breaks: bool,
}

impl Vocabulary {
    fn of(sheets: &[Sheet]) -> Self {
        let words = whole_words(sheets);
        let (mut all, mut broken) = (0, 0);
        for pair in sheets.iter().flat_map(|sheet| sheet.lines.windows(2)) {
            let (text, next) = (pair[0].text(), pair[1].text());
            let Some(text) = text.strip_suffix('-') else {
                continue;
            };
            let before = text.rsplit(|it: char| !is_of_word(it)).next();
            let after = next.split(|it: char| !is_of_word(it)).next();
            let (before, after) = (before.unwrap_or_default(), after.unwrap_or_default());
            all += 1;
            broken += usize::from(words.contains(&format!("{before}{after}").to_lowercase()));
        }
        Self {
            words,
            has_breaks: broken * 5 > all,
        }
    }

    fn contains(&self, word: &str) -> bool {
        self.words.contains(word)
    }
}

fn whole_words(sheets: &[Sheet]) -> HashSet<String> {
    let mut words = HashSet::new();
    for line in sheets.iter().flat_map(|sheet| &sheet.lines) {
        let text = line.text();
        let mut own: Vec<_> = text.split(|it: char| !is_of_word(it)).collect();
        if text.ends_with('-') {
            own.pop();
        }
        if line.capital > 0 {
            own.remove(0);
        }
        words.extend(
            own.iter()
                .filter(|it| it.len() > 2)
                .map(|it| it.to_lowercase()),
        );
    }
    words
}

/// A large first letter can be a word of its own: `À sept heures`.
fn part_capital(line: &mut Line, words: &Vocabulary) {
    let text = line.text().to_lowercase();
    let word: String = text.chars().take_while(|it| is_of_word(*it)).collect();
    let rest: String = word.chars().skip(line.capital).collect();
    if line.capital > 0 && rest.len() > 2 && !words.contains(&word) && words.contains(&rest) {
        let last = line.letters[line.capital - 1];
        line.letters.insert(line.capital, last.space());
    }
}

fn is_of_word(letter: char) -> bool {
    letter.is_alphanumeric() || letter == '-'
}

/// Whether the hyphen at the end of a line belongs to the word: `peut-être`, not `mai-son`.
fn keeps_hyphen(before: &str, after: &str, words: &Vocabulary) -> bool {
    /// Words that often start one with a hyphen.
    const FIRST: [&str; 44] = [
        "arrière",
        "après",
        "avant",
        "beau",
        "beaux",
        "belle",
        "cent",
        "chef",
        "chou",
        "cinquante",
        "coffre",
        "dix",
        "quelques",
        "toute",
        "hors",
        "demi",
        "ex",
        "garde",
        "grand",
        "grands",
        "half",
        "haut",
        "huit",
        "laissez",
        "lieutenant",
        "mi",
        "moi",
        "non",
        "nouveau",
        "petit",
        "petite",
        "petits",
        "peut",
        "quarante",
        "quatre",
        "rez",
        "sept",
        "six",
        "soixante",
        "sous",
        "trente",
        "vice",
        "vingt",
        "vis",
    ];
    const AFTER_VERB: [&str; 25] = [
        "je", "tu", "il", "elle", "on", "nous", "vous", "ils", "elles", "moi", "toi", "lui",
        "leur", "y", "en", "ce", "la", "le", "les", "là", "ci", "même", "mêmes", "t", "être",
    ];
    let before = before.trim_end_matches('-').to_lowercase();
    if words.contains(&format!("{before}-{}", after.to_lowercase())) {
        return true;
    }
    if words.contains(&format!("{before}{}", after.to_lowercase())) {
        return false;
    }
    let next = after.split('-').next().unwrap_or_default().to_lowercase();
    if FIRST.contains(&before.as_str()) && (next.len() < 3 || words.contains(&next)) {
        return true;
    }
    !words.has_breaks
        || after.starts_with(|it: char| it.is_uppercase() || it.is_ascii_digit())
        || before.contains('-') && !before.starts_with('-')
        || AFTER_VERB.contains(&after.to_lowercase().as_str())
}

#[derive(Clone, Copy, PartialEq)]
enum Heading {
    /// Larger than the text, in this size.
    Large(i64),
    /// `Chapitre 3`, or a number alone.
    Label,
    /// Bold, or in capitals.
    Marked,
}

/// `3. Le départ`, or `IV — Le retour`.
fn is_numbered(text: &str) -> bool {
    let Some((first, rest)) = text.split_once(['.', ' ', ':', ')']) else {
        return false;
    };
    let title = rest.trim_start_matches(|it: char| !it.is_alphanumeric());
    is_number(first)
        && rest.len() > title.len()
        && title.starts_with(char::is_uppercase)
        && !text.ends_with(['.', ';'])
}

/// A line of a table of contents that is printed in the book: a title, then its page.
fn is_contents_line(text: &str) -> bool {
    let title = text.trim_end_matches(|it: char| it.is_ascii_digit() || it.is_whitespace());
    title.len() < text.len()
        && title.chars().any(char::is_alphabetic)
        && (title.ends_with("..") || title.ends_with(". .") || title.ends_with('…'))
}

/// What a line can be the heading of, by its looks. One of the size of the text also has to stand
/// apart from it.
fn heading(line: &Line, edges: (f64, f64), set: &Setting) -> Option<Heading> {
    let text = line.text();
    if text.chars().count() > MAX_TITLE
        || is_contents_line(&text)
        || is_scene_break(&text)
        || !text.chars().any(char::is_alphanumeric)
    {
        return None;
    }
    if line.size > set.size * 1.12 {
        return Some(Heading::Large((line.size * 2.0).round() as i64));
    }
    if line.size < set.size * 0.94 {
        return None;
    }
    let is_label = is_label(&text);
    let middle = f64::midpoint(edges.0, edges.1);
    let is_balanced = (f64::midpoint(line.x, line.end) - middle).abs() < set.size;
    let is_centered = is_balanced && line.x > edges.0 + set.size * 1.5;
    let is_bold = !set.is_bold && line.letters.iter().all(|it| it.bold || it.letter == ' ');
    let is_capital = (is_centered || is_balanced && !set.is_spaced)
        && text.chars().filter(|it| it.is_alphabetic()).count() > 2
        && !text.chars().any(char::is_lowercase);
    if is_numbered(&text) && (is_centered || is_bold || !set.is_spaced) {
        return Some(Heading::Label);
    }
    if is_label && (is_centered || is_bold || !is_number(&text)) {
        Some(Heading::Label)
    } else if is_bold || is_capital {
        Some(Heading::Marked)
    } else {
        None
    }
}

/// Whether two lines are written in the same way, and not like the text of the book.
fn looks_same(first: &Line, next: &Line, set: &Setting) -> bool {
    let all = |line: &Line, is: fn(&Letter) -> bool| {
        line.letters.iter().all(|it| it.letter == ' ' || is(it))
    };
    let both = |is: fn(&Letter) -> bool| all(first, is) && all(next, is);
    (first.size - next.size).abs() < 0.5
        && (both(|it| it.bold) && !set.is_bold
            || both(|it| it.italic) && !set.is_italic
            || both(|it| !it.letter.is_lowercase()))
}

/// The headings of a sheet, line by line.
fn headings(sheet: &Sheet, edges: (f64, f64), set: &Setting) -> Vec<Option<Heading>> {
    let lines = &sheet.lines;
    let mut found: Vec<_> = lines.iter().map(|it| heading(it, edges, set)).collect();
    let is_apart = |before: usize, after: usize| {
        lines
            .get(after)
            .is_none_or(|line| line.y - lines[before].y > set.pitch * 1.4)
    };
    let mut at = 0;
    while at < lines.len() {
        let first = at;
        at += 1;
        if !matches!(found[first], Some(Heading::Label | Heading::Marked)) {
            continue;
        }
        // The lines of one title stay together.
        while found
            .get(at)
            .is_some_and(|it| !matches!(it, Some(Heading::Large(_))))
            && !is_apart(at - 1, at)
            && looks_same(&lines[first], &lines[at], set)
        {
            found[at] = found[first];
            at += 1;
        }
        let is_alone = (first == 0 || is_apart(first - 1, first)) && is_apart(at - 1, at);
        // A page of verse in capitals, or a letter in bold, is no title.
        if !is_alone || at - first > 4 || at - first == lines.len() {
            found[first..at].fill(None);
        }
    }
    found
}

/// The notes at the bottom of a sheet, each with its mark. The lines are taken from the sheet.
fn take_notes(sheet: &mut Sheet, set: &Setting) -> Vec<(Option<String>, Vec<Line>)> {
    let is_small = |line: &Line| line.size < set.size * 0.94;
    let count = sheet
        .lines
        .iter()
        .rev()
        .take_while(|it| is_small(it))
        .count();
    if count == 0 || count == sheet.lines.len() {
        return Vec::new();
    }
    let mut notes: Vec<(Option<String>, Vec<Line>)> = Vec::new();
    for line in sheet.lines.split_off(sheet.lines.len() - count) {
        let text = line.text();
        let digits: String = text.chars().take_while(char::is_ascii_digit).collect();
        let stars: String = text.chars().take_while(|it| "*†‡".contains(*it)).collect();
        let mark = if stars.is_empty() { digits } else { stars };
        let rest = &text[mark.len()..];
        let is_mark = !mark.is_empty()
            && mark.len() <= 6
            && (line.letters[0].is_raised
                || rest.starts_with([' ', '.', ')'])
                || !mark.as_bytes()[0].is_ascii_digit());
        if is_mark {
            let skipped = rest.chars().take_while(|it| " .)".contains(*it)).count();
            let mut line = line;
            line.letters.drain(..mark.chars().count() + skipped);
            notes.push((Some(mark), vec![line]));
        } else if let Some((_, lines)) = notes.last_mut() {
            lines.push(line);
        } else {
            notes.push((None, vec![line]));
        }
    }
    notes
}

struct Writer<'a> {
    set: &'a Setting,
    words: &'a Vocabulary,
    layout: Layout,
    text: Vec<markdown::Letter>,
    calls: Vec<usize>,
    place: Place,
    /// Notes that nothing on their page calls. They wait for the end of the paragraph.
    waiting: Vec<(Vec<Line>, Place)>,
}

impl Writer<'_> {
    fn letter(&self, letter: &Letter) -> markdown::Letter {
        markdown::Letter {
            letter: letter.letter,
            italic: letter.italic && !self.set.is_italic,
            bold: letter.bold && !self.set.is_bold,
        }
    }

    /// Adds a line to a text, and joins a word that the line before broke.
    fn add(
        &self,
        text: &mut Vec<markdown::Letter>,
        line: impl IntoIterator<Item = markdown::Letter>,
    ) {
        let line: Vec<_> = line.into_iter().collect();
        let is_word = |it: &&markdown::Letter| is_of_word(it.letter);
        let is_broken = text.len() > 1
            && text[text.len() - 1].letter == '-'
            && text[text.len() - 2].letter.is_alphabetic()
            && line.first().is_some_and(|it| it.letter.is_alphanumeric());
        if is_broken {
            let mut before: Vec<char> = text
                .iter()
                .rev()
                .take_while(is_word)
                .map(|it| it.letter)
                .collect();
            before.reverse();
            let after: String = line
                .iter()
                .take_while(is_word)
                .map(|it| it.letter)
                .collect();
            if !keeps_hyphen(&before.iter().collect::<String>(), &after, self.words) {
                text.pop();
            }
        } else if let Some(last) = text.last().copied().filter(|it| it.letter != ' ') {
            text.push(markdown::Letter {
                letter: ' ',
                ..last
            });
        }
        text.extend(line);
    }

    fn push(&mut self, block: Block, place: Place) {
        self.layout.blocks.push(block);
        self.layout.places.push(place);
    }

    fn write_text(&self, text: &[markdown::Letter]) -> (Kind, String, Option<ShortLine>) {
        let plain: String = text.iter().map(|it| it.letter).collect();
        if is_scene_break(&plain) {
            return (Kind::Break, String::new(), None);
        }
        let line = (plain.chars().count() <= MAX_TITLE).then(|| ShortLine {
            text: plain,
            is_bold: text.iter().all(|it| it.bold || it.letter == ' '),
        });
        (Kind::Text, markdown(text), line)
    }

    /// Ends the paragraph.
    fn flush(&mut self) {
        let text = std::mem::take(&mut self.text);
        if !text.is_empty() {
            let (kind, text, line) = self.write_text(&text);
            let mut block = Block::new(kind, text);
            block.line = line;
            block.calls = std::mem::take(&mut self.calls);
            self.push(block, self.place);
        }
        for (lines, place) in std::mem::take(&mut self.waiting) {
            let text = self.join(&lines);
            let (kind, text, _) = self.write_text(&text);
            self.push(Block::new(kind, text), place);
        }
    }

    fn join(&self, lines: &[Line]) -> Vec<markdown::Letter> {
        let mut text = Vec::new();
        for line in lines {
            self.add(&mut text, line.letters.iter().map(|it| self.letter(it)));
        }
        text
    }

    /// The letters of a line, with the calls of the notes at the bottom of its page.
    fn with_calls(&mut self, line: &Line, marks: &HashMap<String, usize>) -> Vec<markdown::Letter> {
        let mut letters: Vec<markdown::Letter> = Vec::with_capacity(line.letters.len());
        let mut at = 0;
        while at < line.letters.len() {
            let own = line.letters[at];
            let is_star = |it: char| "*†‡".contains(it);
            let mark: String = line.letters[at..]
                .iter()
                .take_while(|it| it.is_raised && it.letter.is_ascii_digit() || is_star(it.letter))
                .map(|it| it.letter)
                .collect();
            if let Some(number) = marks.get(&mark).filter(|_| at > 0) {
                self.calls.push(*number);
                letters.pop_if(|it| it.letter == ' ');
                let call = format!("{}{number}{}", CALL.0, CALL.1);
                letters.extend(call.chars().map(|letter| markdown::Letter {
                    letter,
                    italic: false,
                    bold: false,
                }));
                at += mark.chars().count();
            } else {
                letters.push(self.letter(&own));
                at += 1;
            }
        }
        letters
    }
}

/// Whether a line starts a new paragraph after the one before it.
fn starts_paragraph(
    last: &Line,
    last_edges: (f64, f64),
    line: &Line,
    edges: (f64, f64),
    gap: Option<f64>,
    set: &Setting,
) -> bool {
    if last.letters.last().is_some_and(|it| it.letter == '-')
        && line.letters[0].letter.is_lowercase()
    {
        return false;
    }
    if gap.is_some_and(|gap| gap > set.pitch * 1.25) {
        return true;
    }
    let ends = last
        .letters
        .iter()
        .rev()
        .find(|it| !" »”\"’)*".contains(it.letter) && !it.is_raised)
        .is_some_and(|it| ".!?…:".contains(it.letter));
    let indent = line.x - edges.0;
    let last_indent = last.x - last_edges.0;
    if indent > set.size * 0.7 && (indent - last_indent).abs() > set.size * 0.4 {
        return true;
    }
    // The first word would have found its place on the line before.
    let word = line
        .letters
        .iter()
        .take_while(|it| it.letter != ' ')
        .count();
    let room = line.letters[..word]
        .iter()
        .zip(line.letters.get(word.saturating_sub(1)))
        .next()
        .map_or(0.0, |(first, last)| last.end() - first.start());
    if last_edges.1 - last.end > room + set.size * 1.2 {
        return true;
    }
    let is_speech = matches!(line.letters[0].letter, '—' | '–');
    // Two indented lines in a row are two paragraphs of one line, unless all the text is.
    let both = indent > set.size * 0.7 && (indent - last_indent).abs() <= set.size * 0.4;
    ends && (is_speech || both || gap.is_none() && set.is_spaced)
}

pub(super) fn lay_out(mut sheets: Vec<Sheet>) -> Layout {
    remove_furniture(&mut sheets);
    let set = Setting::of(&sheets);
    let words = Vocabulary::of(&sheets);
    for line in sheets.iter_mut().flat_map(|sheet| &mut sheet.lines) {
        part_capital(line, &words);
    }
    let sizes: Vec<i64> = {
        let mut sizes: Vec<i64> = sheets
            .iter()
            .flat_map(|sheet| &sheet.lines)
            .filter_map(|line| match heading(line, (0.0, 0.0), &set) {
                Some(Heading::Large(size)) => Some(size),
                _ => None,
            })
            .collect();
        sizes.sort_unstable_by(|a, b| b.cmp(a));
        // One size is often written with a small difference.
        sizes.dedup_by(|next, last| *last - *next <= 1);
        sizes
    };
    let level = |heading: Heading| -> u8 {
        let below = sizes.len().min(6);
        let level = match heading {
            Heading::Large(size) => sizes
                .iter()
                .position(|it| (it - size).abs() <= 1)
                .unwrap_or(below),
            Heading::Label => below,
            Heading::Marked => below + 1,
        };
        level as u8 + 1
    };
    let mut writer = Writer {
        set: &set,
        words: &words,
        layout: Layout::default(),
        text: Vec::new(),
        calls: Vec::new(),
        place: Place { page: 0, y: 0.0 },
        waiting: Vec::new(),
    };
    let mut numbers = 0;
    let mut open_note: Option<usize> = None;
    let mut last: Option<(Line, (f64, f64))> = None;
    for (at, mut sheet) in sheets.into_iter().enumerate() {
        let edges = set.edges[at];
        let mut marks = HashMap::new();
        for (mark, lines) in take_notes(&mut sheet, &set) {
            let place = Place {
                page: sheet.page,
                y: lines[0].y,
            };
            let text = markdown(&writer.join(&lines));
            match (mark, open_note) {
                (Some(mark), _) if is_called(&sheet, &mark) => {
                    numbers += 1;
                    marks.insert(mark, numbers);
                    writer.layout.notes.insert(numbers, text);
                    open_note = Some(numbers);
                }
                (None, Some(number)) => {
                    let note = writer.layout.notes.entry(number).or_default();
                    note.push(' ');
                    note.push_str(&text);
                }
                _ => writer.waiting.push((lines, place)),
            }
        }
        if marks.is_empty() {
            open_note = None;
        }
        let mut is_first = true;
        let mut open_heading: Option<(u8, f64)> = None;
        let found = headings(&sheet, edges, &set);
        for (index, line) in sheet.lines.iter().enumerate() {
            let place = Place {
                page: sheet.page,
                y: line.y,
            };
            let above = index.checked_sub(1).map(|it| line.y - sheet.lines[it].y);
            if let Some(heading) = found[index] {
                let level = level(heading);
                let text = line.text();
                let goes_on = open_heading.is_some_and(|(last, size)| {
                    last == level && above.is_some_and(|gap| gap < size.max(set.pitch) * 1.6)
                });
                if goes_on && let Some(block) = writer.layout.blocks.last_mut() {
                    block.text.push(' ');
                    block.text.push_str(&text);
                } else {
                    writer.flush();
                    writer.push(Block::new(Kind::Heading(level), text), place);
                }
                open_heading = Some((level, line.size));
                last = None;
                is_first = false;
                continue;
            }
            open_heading = None;
            let gap = above.filter(|_| !is_first);
            let is_new = last.as_ref().is_none_or(|(last, last_edges)| {
                starts_paragraph(last, *last_edges, line, edges, gap, &set)
            });
            if is_new {
                writer.flush();
                let wide = if set.is_spaced {
                    set.paragraph_gap * 1.4
                } else {
                    set.pitch * 1.5
                };
                if last.is_some() && gap.is_some_and(|gap| gap > wide) {
                    writer.push(Block::new(Kind::Blank, String::new()), place);
                }
                writer.place = place;
            }
            let letters = writer.with_calls(line, &marks);
            let mut text = std::mem::take(&mut writer.text);
            writer.add(&mut text, letters);
            writer.text = text;
            last = Some((line.clone(), edges));
            is_first = false;
        }
    }
    writer.flush();
    writer.layout
}

/// Whether a line of the sheet calls the note with this mark.
fn is_called(sheet: &Sheet, mark: &str) -> bool {
    let is_digit = mark.starts_with(|it: char| it.is_ascii_digit());
    sheet.lines.iter().any(|line| {
        if !is_digit {
            return line
                .text()
                .chars()
                .skip(1)
                .collect::<String>()
                .contains(mark);
        }
        line.letters
            .split(|it| !(it.is_raised && it.letter.is_ascii_digit()))
            .any(|run| run.iter().map(|it| it.letter).eq(mark.chars()))
    })
}
