//! Tells whether two short sentences are about the same event, by the words they share. A word
//! that few titles of the book use counts for much more than an article or the name of the hero,
//! so that no list of words is needed in any language.

use std::collections::{BTreeSet, HashMap};

/// From here on, two titles of one passage tell the same event. Both limits come from two
/// readings of one novel by the same model, compared by hand.
pub(super) const SAME: f64 = 0.4;
/// Below this, they are taken for two events. In between, only the author can say.
pub(super) const NEAR: f64 = 0.3;

/// How many characters of a word count, so that its endings do not.
const STEM: usize = 5;
/// The distance in bytes at which a likeness counts for half.
const FAR: f64 = 4_000.0;

fn stems(title: &str) -> BTreeSet<String> {
    super::review::words(title)
        .split(' ')
        .filter(|word| !word.is_empty())
        .map(|word| word.chars().take(STEM).collect())
        .collect()
}

/// How much each word of the titles of a book says.
pub(super) struct Likeness {
    titles: f64,
    used: HashMap<String, f64>,
}

impl Likeness {
    pub(super) fn new<'a>(titles: impl Iterator<Item = &'a str>) -> Self {
        let mut known = Self {
            titles: 0.0,
            used: HashMap::new(),
        };
        for title in titles {
            known.titles += 1.0;
            for stem in stems(title) {
                *known.used.entry(stem).or_default() += 1.0;
            }
        }
        known
    }

    fn weight<'a>(&self, stems: impl Iterator<Item = &'a String>) -> f64 {
        stems
            .map(|stem| {
                let used = self.used.get(stem).copied().unwrap_or(1.0);
                (1.0 + self.titles / used).ln().powi(2)
            })
            .sum()
    }

    /// From 0 for nothing in common to 1 for the same words. `apart` is the distance between the
    /// passages, in bytes.
    #[expect(clippy::cast_precision_loss)]
    pub(super) fn of(&self, title: &str, other: &str, apart: usize) -> f64 {
        let (title, other) = (stems(title), stems(other));
        let (own, others) = (self.weight(title.iter()), self.weight(other.iter()));
        if own == 0.0 || others == 0.0 {
            return 0.0;
        }
        let shared = self.weight(title.intersection(&other));
        // One title can say more than the other about the same event.
        let whole = 2.0 * shared / (own + others);
        let part = shared / own.min(others);
        f64::midpoint(whole, part) / (1.0 + apart as f64 / FAR)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TITLES: [&str; 8] = [
        "Camille quitte la maison",
        "Camille quitte sa maison pour se rendre à la gare",
        "Camille parie cent livres avec Nora",
        "Camille achète un billet pour Lyon",
        "Nora range le registre dans la malle",
        "Nora cache le registre au fond de sa malle",
        "Camille parle à Nora",
        "Nora part pour Lyon",
    ];

    #[test]
    fn the_same_event_in_other_words_is_told_from_another_one() {
        // A whole book says how common its names and its little words are.
        let book: Vec<_> = (0..40)
            .map(|day| format!("Camille et Nora prennent la route pour l'étape{day}"))
            .collect();
        let known = Likeness::new(TITLES.into_iter().chain(book.iter().map(String::as_str)));
        let of = |title: usize, other: usize| known.of(TITLES[title], TITLES[other], 0);
        assert!(of(0, 1) >= SAME, "{}", of(0, 1));
        assert!(of(4, 5) >= SAME, "{}", of(4, 5));
        for (title, other) in [(0, 2), (0, 4), (2, 5), (3, 6)] {
            let near = of(title, other);
            assert!(near < NEAR, "{title} {other} {near}");
        }
        assert!((of(3, 3) - 1.0).abs() < 1e-9);
        // The same words far apart in the scene may tell a second event.
        assert!(known.of(TITLES[0], TITLES[1], 20_000) < NEAR);
        assert!(known.of("", TITLES[1], 0) < NEAR);
    }
}
