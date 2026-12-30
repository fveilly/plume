//! What the words of a book say about a text written on it: whether it is in another language,
//! and whether what it quotes is there. Neither needs a model or a list of words.

use super::review::words;
use std::collections::{HashMap, HashSet};

/// Words this short are mostly the little words of a language, which every text uses.
const SHORT: usize = 3;
/// The share of the short words of a text that the book uses too. Notes on a French novel had
/// 0.67 or more in French and 0.64 or less in English, whatever the length of the book.
const OWN: f64 = 0.65;
/// The short words it takes to judge a text, and the words it takes to know a book.
const FEWEST_SHORT: usize = 5;
const FEWEST_WORDS: usize = 1_000;
/// In a long book, a short word counts once it is used this many times less than once.
const RARE: usize = 20_000;
/// Letters beyond this one are not Latin.
const LAST_LATIN: char = '\u{24f}';

pub(super) struct Wording {
    /// Every word in lower case, with one space around each.
    text: String,
    short: HashSet<String>,
    is_long_enough: bool,
}

impl Wording {
    pub(super) fn new<'a>(texts: impl Iterator<Item = &'a str>) -> Self {
        let mut text = String::from(" ");
        for scene in texts {
            let scene = words(scene);
            if !scene.is_empty() {
                text.push_str(&scene);
                text.push(' ');
            }
        }
        let mut used: HashMap<&str, usize> = HashMap::new();
        let mut count = 0;
        for word in text.split_whitespace() {
            count += 1;
            if is_short(word) {
                *used.entry(word).or_default() += 1;
            }
        }
        let short = used
            .into_iter()
            .filter(|(_, times)| *times > count / RARE)
            .map(|(word, _)| word.to_owned())
            .collect();
        Self {
            short,
            text,
            is_long_enough: count >= FEWEST_WORDS,
        }
    }

    /// Whether a text is in another language than the book, or has letters of another script.
    #[expect(clippy::cast_precision_loss)]
    pub(super) fn is_foreign(&self, text: &str) -> bool {
        if !self.is_long_enough {
            return false;
        }
        let mut letters = text.chars().filter(|letter| letter.is_alphabetic());
        if letters.any(|letter| letter > LAST_LATIN && !self.text.contains(letter)) {
            return true;
        }
        let text = words(text);
        let short: Vec<_> = text.split(' ').filter(|word| is_short(word)).collect();
        let own = short.iter().filter(|word| self.short.contains(**word));
        short.len() >= FEWEST_SHORT && (own.count() as f64) < OWN * short.len() as f64
    }

    /// What a text gives as the words of the book and the book does not have.
    pub(super) fn false_quotes<'a>(&self, text: &'a str) -> Vec<&'a str> {
        let mut quotes = quotations(text);
        quotes.retain(|quote| {
            // A quotation can leave something out.
            let mut pieces = quote.split(['…', '[', ']']).flat_map(|it| it.split("..."));
            !pieces.all(|piece| {
                self.text
                    .contains(&format!(" {} ", words(piece)).replace("  ", " "))
            })
        });
        quotes
    }
}

fn is_short(word: &str) -> bool {
    !word.is_empty()
        && word.chars().count() <= SHORT
        && !word.contains(|letter: char| letter.is_numeric())
}

/// The passages in quotation marks.
fn quotations(text: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find(['«', '“', '„', '"']) {
        let Some(open) = rest[start..].chars().next() else {
            break;
        };
        let inside = &rest[start + open.len_utf8()..];
        let close: &[char] = match open {
            '«' => &['»'],
            '"' => &['"'],
            _ => &['”', '“'],
        };
        let Some(end) = inside.find(close) else {
            break;
        };
        found.push(&inside[..end]);
        rest = &inside[end..];
        rest = &rest[rest.chars().next().map_or(0, char::len_utf8)..];
    }
    found
}

/// The same text without its quotation marks.
pub(super) fn unquoted(text: &str) -> String {
    let text = text.replace(['«', '»', '“', '”', '„', '"'], " ");
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn book() -> Wording {
        let scene = "Camille prend le registre et quitte la gare. « La vilaine bonne femme! » \
            dit-elle de Nora, qui a une lettre pour son oncle et ne le dit pas à la police.";
        Wording::new(std::iter::repeat_n(scene, 40))
    }

    #[test]
    fn notes_in_another_language_are_told_from_those_of_the_book() {
        let book = book();
        assert!(book.is_foreign("She is at the pagoda and he is the one to go in with a rope."));
        assert!(!book.is_foreign("Nora a une lettre et ne la donne pas à son oncle."));
        assert!(book.is_foreign("Camille prend le registre pour和支持 Nora."));
        // Too few words to tell, in the note or in the book.
        assert!(!book.is_foreign("Nora is ill."));
        let short = Wording::new(["Camille prend le registre."].into_iter());
        assert!(!short.is_foreign("She is at the pagoda and he is the one to go in."));
    }

    #[test]
    fn a_quotation_has_to_be_in_the_book() {
        let book = book();
        let quotes = |text| book.false_quotes(text);
        assert!(quotes("Elle crie « La vilaine bonne femme ! ».").is_empty());
        assert!(quotes("Elle « prend le registre […] une lettre ».").is_empty());
        assert_eq!(
            quotes("Elle dit “the old body” et \"la gare\"."),
            ["the old body"]
        );
        assert_eq!(
            quotes("Elle dit « la gare » puis « le train »."),
            [" le train "]
        );
        assert_eq!(
            unquoted("Elle est « la vilaine »."),
            "Elle est la vilaine ."
        );
    }
}
