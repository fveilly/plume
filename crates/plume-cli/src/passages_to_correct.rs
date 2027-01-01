//! Short passages with mistakes of spelling, agreement and punctuation. Each mistake has one right
//! answer, and nothing else is to be touched.

use std::sync::LazyLock;

/// A passage with its mistakes as `[right|wrong]`. `{f}` is a man of the book and `{h}` a woman.
pub(crate) struct Flawed(&'static str);

/// The first ones serve to tune a change. The others are only for measures.
pub(crate) const TUNING: usize = 36;

pub(crate) static PASSAGES: LazyLock<Vec<Flawed>> = LazyLock::new(|| {
    let lines = include_str!("passages_to_correct.txt").lines();
    lines.map(Flawed).collect()
});

impl Flawed {
    pub fn has_name(&self) -> bool {
        self.0.contains('{')
    }

    fn mistakes(&self) -> usize {
        self.0.matches('[').count()
    }

    pub fn right(&self, man: &str, woman: &str) -> String {
        self.with(usize::MAX, man, woman)
    }

    /// The passage with the mistakes whose bit is not in `corrected`.
    pub fn with(&self, corrected: usize, man: &str, woman: &str) -> String {
        let (mut text, mut rest) = (String::new(), self.0);
        for index in 0..self.mistakes() {
            let (before, choice) = rest.split_once('[').expect("a mistake");
            let (choice, after) = choice.split_once(']').expect("its end");
            let (right, wrong) = choice.split_once('|').expect("two forms");
            text += before;
            text += if corrected & (1 << index) == 0 {
                wrong
            } else {
                right
            };
            rest = after;
        }
        text += rest;
        text.replace("{f}", man).replace("{h}", woman)
    }

    /// The part of the mistakes that `text` corrects, or nothing when it changes anything else.
    pub fn score(&self, text: &str, man: &str, woman: &str) -> f64 {
        let count = self.mistakes();
        let same = (0..1usize << count).find(|kept| self.with(*kept, man, woman) == text.trim());
        same.map_or(0.0, |kept| f64::from(kept.count_ones()) / count as f64)
    }
}

/// The name with a mistake that only the rest of the book can tell: by `way`, a letter less, one
/// twice, two in the wrong order or another one.
pub(crate) fn misspelled(name: &str, way: usize) -> String {
    let mut letters: Vec<char> = name.chars().collect();
    let at = letters.len() - 2;
    match way % 4 {
        0 => {
            letters.remove(at);
        }
        1 => letters.insert(at, letters[at]),
        2 => letters.swap(at - 1, at),
        _ => letters[at] = if letters[at] == 'a' { 'o' } else { 'a' },
    }
    letters.into_iter().collect()
}

/// The right text of a passage of this file, for the program that stands in for a model. A
/// misspelled name is put right only when `is_known` says that the book has the right one.
pub(crate) fn correct(
    passage: &str,
    men: &[&str],
    women: &[&str],
    is_known: impl Fn(&str) -> bool,
) -> Option<String> {
    PASSAGES.iter().find_map(|flawed| {
        let names = if flawed.0.contains("{h}") { women } else { men };
        names.iter().find_map(|name| {
            if flawed.with(0, name, name) == passage {
                return Some(flawed.right(name, name));
            }
            let mut wrong = (0..4).map(|way| misspelled(name, way));
            let wrong = wrong.find(|wrong| flawed.with(0, wrong, wrong) == passage)?;
            let name = if is_known(name) { name } else { wrong.as_str() };
            Some(flawed.right(name, name))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_mistake_shows_and_each_can_be_corrected_alone() {
        assert_eq!(PASSAGES.len(), TUNING + 120);
        for flawed in PASSAGES.iter() {
            let all = 1usize << flawed.mistakes();
            let mut texts: Vec<_> = (0..all)
                .map(|kept| flawed.with(kept, "Ulysse", "Zélie"))
                .collect();
            assert!(all >= 8, "{}", flawed.0);
            assert!(!texts[0].contains(['[', ']', '|', '{']));
            assert_eq!(flawed.score(&texts[0], "Ulysse", "Zélie"), 0.0);
            assert_eq!(flawed.score(&texts[all - 1], "Ulysse", "Zélie"), 1.0);
            texts.sort();
            texts.dedup();
            assert_eq!(texts.len(), all, "{}", flawed.0);
            assert!(!(flawed.0.contains("{f}") && flawed.0.contains("{h}")));
        }
        // A word cut before a vowel would be one more mistake, in some books only.
        for flawed in &PASSAGES[TUNING..] {
            let before = flawed.0.split(['{']).next().unwrap_or_default();
            let is_cut = ["de ", "que ", "le ", "se "]
                .iter()
                .any(|word| before.ends_with(word));
            assert!(!(flawed.has_name() && is_cut), "{}", flawed.0);
        }
    }
}
