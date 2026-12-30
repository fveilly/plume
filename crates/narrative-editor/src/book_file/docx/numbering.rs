//! The numbers and marks that Word shows before paragraphs without writing them in the text.

use super::super::markup::{Event, read};
use std::collections::{HashMap, HashSet};

const LEVELS: usize = 9;

#[derive(Clone, Debug, Default)]
struct Level {
    start: usize,
    format: String,
    /// The text around the numbers, where `%1` is the number of the first level.
    text: String,
}

#[derive(Default)]
struct List {
    pattern: String,
    /// The levels that start again, and at what number.
    starts: HashMap<usize, usize>,
}

#[derive(Default)]
pub(super) struct Numbering {
    patterns: HashMap<String, HashMap<usize, Level>>,
    lists: HashMap<String, List>,
}

/// What stands before a paragraph.
#[derive(Debug, Eq, PartialEq)]
pub(super) enum Mark {
    /// The number of a list, or none for a bullet.
    Item(Option<usize>),
    /// Words, as `Chapter 1`, or the dash of a dialogue.
    Words(String),
}

/// How far each list has come.
#[derive(Default)]
pub(super) struct Counts {
    counts: HashMap<String, [Option<usize>; LEVELS]>,
    seen: HashSet<String>,
}

impl Numbering {
    pub(super) fn read(source: &str) -> Self {
        let mut all = Self::default();
        let (mut pattern, mut list) = (None::<String>, None::<String>);
        let mut level = 0;
        read(source, |event| {
            let it = match event {
                Event::Open(it) => it,
                Event::Close(name) => {
                    match name.as_str() {
                        "abstractnum" => pattern = None,
                        "num" => list = None,
                        _ => {}
                    }
                    return;
                }
                Event::Text(_) => return,
            };
            let value = it.named("val").unwrap_or_default();
            let number = |name| it.named(name).and_then(|it| it.parse().ok());
            if let Some(list) = &list {
                let list = all.lists.entry(list.clone()).or_default();
                match it.name.as_str() {
                    "abstractnumid" => list.pattern = value.to_owned(),
                    "lvloverride" => level = number("ilvl").unwrap_or(0),
                    "startoverride" => {
                        list.starts.insert(level, value.parse().unwrap_or(1));
                    }
                    _ => {}
                }
                return;
            }
            match it.name.as_str() {
                "abstractnum" => pattern = it.named("abstractnumid").map(str::to_owned),
                "num" => list = it.named("numid").map(str::to_owned),
                "lvl" => level = number("ilvl").unwrap_or(0),
                _ => {}
            }
            if let Some(pattern) = &pattern {
                let levels = all.patterns.entry(pattern.clone()).or_default();
                let own = levels.entry(level).or_insert_with(|| Level {
                    start: 1,
                    ..Level::default()
                });
                match it.name.as_str() {
                    "start" => own.start = value.parse().unwrap_or(1),
                    "numfmt" => own.format = value.to_owned(),
                    "lvltext" => own.text = value.to_owned(),
                    _ => {}
                }
            }
        });
        all
    }

    /// Counts a paragraph of a list and tells what stands before it.
    pub(super) fn mark(&self, counts: &mut Counts, list: &str, level: usize) -> Option<Mark> {
        // The list 0 takes a paragraph out of the list of its style.
        let own = self.lists.get(list)?;
        let levels = self.patterns.get(&own.pattern)?;
        let pattern = levels.get(&level).filter(|_| level < LEVELS)?;
        let count = counts.counts.entry(own.pattern.clone()).or_default();
        if counts.seen.insert(list.to_owned()) {
            for (level, start) in own.starts.iter().filter(|(level, _)| **level < LEVELS) {
                count[*level] = start.checked_sub(1);
            }
        }
        let start = |level: usize| levels.get(&level).map_or(1, |it| it.start);
        let next = count[level].map_or(start(level), |it| it.saturating_add(1));
        count[level] = Some(next);
        count[level + 1..].fill(None);
        if pattern.format == "bullet" {
            let mark = pattern.text.trim();
            // Word makes a list of the lines of a dialogue that start with a dash.
            return Some(match mark {
                "-" | "–" | "—" | "―" | "−" => Mark::Words(mark.to_owned()),
                // The same dash in the font Symbol.
                "\u{f02d}" => Mark::Words("–".to_owned()),
                _ => Mark::Item(None),
            });
        }
        if pattern.format == "decimal" && pattern.text == format!("%{}.", level + 1) {
            return Some(Mark::Item(Some(next)));
        }
        let mut text = pattern.text.clone();
        for (above, count) in count.iter().enumerate().take(level + 1) {
            let format = levels.get(&above).map_or("", |it| it.format.as_str());
            let number = write_number(count.unwrap_or(start(above)), format);
            text = text.replace(&format!("%{}", above + 1), &number);
        }
        let text = text.trim();
        (!text.is_empty()).then(|| Mark::Words(text.to_owned()))
    }
}

fn write_number(number: usize, format: &str) -> String {
    match format {
        "none" => String::new(),
        "upperRoman" => roman(number),
        "lowerRoman" => roman(number).to_lowercase(),
        "upperLetter" => letter(number),
        "lowerLetter" => letter(number).to_lowercase(),
        "decimalZero" => format!("{number:02}"),
        _ => number.to_string(),
    }
}

/// A, B… Z, AA, BB…
fn letter(number: usize) -> String {
    let Some(place) = number.checked_sub(1) else {
        return String::new();
    };
    let letter = char::from(b'A' + (place % 26) as u8);
    letter.to_string().repeat((place / 26 + 1).min(20))
}

fn roman(mut number: usize) -> String {
    const VALUES: [(usize, &str); 13] = [
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    if number > 9999 {
        return number.to_string();
    }
    let mut text = String::new();
    for (value, letters) in VALUES {
        while number >= value {
            text.push_str(letters);
            number -= value;
        }
    }
    text
}
