//! The length an author asks for in an instruction such as « Resserre ce passage d'un tiers ».
//! A model counts words badly, so Plume gives it the number and counts the reply.
use narrative_project::folded_words;

/// Below this a word more or less changes the share too much.
const SHORTEST: usize = 12;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Length {
    now: usize,
    asked: usize,
}

pub(crate) fn words(markdown: &str) -> usize {
    crate::text_statistics(markdown).words
}

enum Amount {
    /// Taken away or added, as a share of the text.
    By(f64),
    /// The share of the text that must be left.
    To(f64),
    ByWords(usize),
    ToWords(usize),
    /// The text grows or shrinks this many times.
    Times(f64),
}

const SHORTER: [&str; 16] = [
    "resserr", "raccour", "redui", "condens", "abreg", "alleg", "compress", "ramen", "shorten",
    "tighten", "trim", "reduc", "reduz", "acort", "recort", "abrevi",
];
const SHORTER_WORDS: [&str; 11] = [
    "coupe", "coupes", "couper", "coupez", "cut", "court", "courte", "shorter", "tighter", "corto",
    "corta",
];
const LONGER: [&str; 13] = [
    "allong",
    "rallong",
    "develop",
    "etend",
    "etoff",
    "augment",
    "lengthen",
    "expand",
    "extend",
    "alarg",
    "ampli",
    "extiend",
    "desarroll",
];
const LONGER_WORDS: [&str; 5] = ["long", "longue", "longer", "largo", "larga"];
const AGAIN: [&str; 6] = ["reecri", "recri", "rewrit", "reescrib", "resum", "summar"];
const NOT: [&str; 10] = [
    "ne", "n", "pas", "jamais", "not", "don", "never", "no", "sin", "without",
];
/// An instruction about one part of the text says nothing about the length of the whole.
const PARTS: [&str; 44] = [
    "paragraphe",
    "paragraphes",
    "phrase",
    "phrases",
    "dialogue",
    "dialogues",
    "replique",
    "repliques",
    "echange",
    "debut",
    "fin",
    "description",
    "descriptions",
    "premier",
    "premiere",
    "deuxieme",
    "second",
    "seconde",
    "dernier",
    "derniere",
    "paragraph",
    "paragraphs",
    "sentence",
    "sentences",
    "beginning",
    "start",
    "end",
    "ending",
    "first",
    "last",
    "line",
    "lines",
    "opening",
    "parrafo",
    "parrafos",
    "frase",
    "frases",
    "dialogo",
    "dialogos",
    "principio",
    "final",
    "primer",
    "primera",
    "ultimo",
];
const WHOLE: [&str; 21] = [
    "passage", "texte", "scene", "chapitre", "extrait", "longueur", "taille", "mots", "text",
    "chapter", "excerpt", "length", "size", "words", "it", "pasaje", "texto", "escena", "capitulo",
    "longitud", "palabras",
];

impl Length {
    /// The length that `instruction` asks for a text of `now` words, or `None` when it asks for
    /// none, or when it is not clear what must be shorter or longer.
    pub(crate) fn asked(instruction: &str, now: usize) -> Option<Self> {
        if now < SHORTEST {
            return None;
        }
        let mut found = None;
        for sentence in instruction.split(['.', ';', '!', '?', '\n']) {
            let all = folded_words(sentence);
            let has = |stems: &[&str], whole: &[&str]| {
                all.iter().any(|word| {
                    whole.contains(&word.key.as_str())
                        || stems.iter().any(|stem| word.key.starts_with(stem))
                })
            };
            let shorter = has(&SHORTER, &SHORTER_WORDS);
            let longer = has(&LONGER, &LONGER_WORDS);
            let again = has(&AGAIN, &[]);
            for clause in sentence.split([',', ':', '(', ')']) {
                let Some(amount) = amount(clause) else {
                    continue;
                };
                let is_clear = found.is_none() && !(shorter && longer);
                let change = |share: f64| match (shorter, longer) {
                    (true, false) => Some(1.0 - share),
                    (false, true) => Some(1.0 + share),
                    _ => None,
                };
                let now = now as f64;
                let asked = match amount {
                    _ if !is_clear => None,
                    Amount::By(share) => change(share).map(|share| now * share),
                    Amount::To(share) => shorter.then_some(now * share),
                    Amount::ByWords(words) => change(words as f64 / now).map(|share| now * share),
                    Amount::ToWords(words) => (shorter || longer || again).then_some(words as f64),
                    Amount::Times(times) => Some(now * times),
                };
                found = Some(asked?);
            }
        }
        let asked = found?;
        let share = asked / now as f64;
        let is_sensible = (0.1..=5.0).contains(&share) && !(0.95..=1.05).contains(&share);
        is_sensible.then_some(Self {
            now,
            asked: asked.round() as usize,
        })
    }

    /// How far from the length asked a text may be: closer than doing half of the change.
    fn margin(self) -> usize {
        let half = self.now.abs_diff(self.asked) / 2;
        (self.asked * 15 / 100).min(half).max(2)
    }

    /// Whether a text of `words` words is so far from the length asked that it must be asked for
    /// again. A text just past the margin is kept: a second try costs as much as the first, hardly
    /// brings it closer, and can lose facts.
    pub(crate) fn is_far(self, words: usize) -> bool {
        let most = self.now.abs_diff(self.asked) * 3 / 4;
        self.away(words) > (self.asked / 4).min(most).max(self.margin())
    }

    /// How many words a text is from the length asked.
    pub(crate) fn away(self, words: usize) -> usize {
        words.abs_diff(self.asked)
    }

    /// What the model reads with the author's instruction.
    pub(crate) fn note(self) -> String {
        format!(
            "Length, counted by Plume: the text has {} words now. The author asks for about {}, so the whole new text must have between {} and {} words. {}",
            self.now,
            self.asked,
            self.asked.saturating_sub(self.margin()),
            self.asked + self.margin(),
            self.advice(),
        )
    }

    /// What the model reads when its text of `words` words is too far from the length asked.
    pub(crate) fn correction(self, words: usize) -> String {
        format!(
            "Your earlier reply gives a text of {words} words. The author asks for about {}, between {} and {}. Answer the author's instruction again with a complete reply of that length. Work from the author's text and not only from your reply, so that nothing they want to keep goes away. {}",
            self.asked,
            self.asked.saturating_sub(self.margin()),
            self.asked + self.margin(),
            self.advice(),
        )
    }

    fn advice(self) -> &'static str {
        if self.asked < self.now {
            "Small cuts will not do: join sentences, and drop repeated ideas and ornament. Drop minor gestures and details only when the author does not ask to keep the facts. When they do, go through the facts of their text one by one, places, objects and causes included, and say each in fewer words: the facts come before the length. Keep the verb tenses of their text."
        } else {
            "Develop what the text already holds, and add no fact that the book contradicts. Keep the verb tenses of the text."
        }
    }
}

/// The amount in a clause that speaks of the whole text.
fn amount(clause: &str) -> Option<Amount> {
    let words = folded_words(clause);
    let key = |at: usize| words.get(at).map_or("", |word| word.key.as_str());
    let before = |at: usize| at.checked_sub(1).map_or("", key);
    let is_any = |list: &[&str]| words.iter().any(|word| list.contains(&word.key.as_str()));
    if is_any(&NOT) || is_any(&PARTS) {
        return None;
    }
    for at in 0..words.len() {
        // « deux fois plus long », "twice as long"
        let times = match (key(at), before(at)) {
            ("fois", "deux") | ("twice", _) => 2.0,
            ("fois", "trois") => 3.0,
            _ => 0.0,
        };
        if times > 0.0 {
            match key(at + 2) {
                "long" | "longue" => return Some(Amount::Times(times)),
                "court" | "courte" | "short" => return Some(Amount::Times(1.0 / times)),
                _ => {}
            }
        }
        if ["double", "doubler", "doublez", "duplica", "duplicar"].contains(&key(at))
            && is_any(&["longueur", "taille", "length", "longitud"])
        {
            return Some(Amount::Times(2.0));
        }
        // The amount goes from `first` to before `next`.
        let share = match (before(at), key(at)) {
            ("un" | "du", "tiers") | ("a" | "one", "third") | ("un", "tercio") => 1.0 / 3.0,
            ("deux", "tiers") | ("two", "thirds") | ("dos", "tercios") => 2.0 / 3.0,
            ("un" | "du", "quart") | ("a" | "one", "quarter") | ("un", "cuarto") => 0.25,
            ("trois", "quarts") | ("three", "quarters") | ("tres", "cuartos") => 0.75,
            ("de" | "la", "moitie") | ("la", "mitad") => 0.5,
            ("by" | "in" | "a" | "cut" | "to", "half") => 0.5,
            _ => 0.0,
        };
        let (first, next, share, count) = if share > 0.0 {
            // "by half" and « de moitié » have no article.
            let has_article = !["de", "by", "in", "cut", "to"].contains(&before(at));
            (at - usize::from(has_article), at + 1, share, None)
        } else if let Ok(number) = key(at).parse::<usize>() {
            let rest = clause[words[at].range.end..].trim_start();
            let percent = [("pour", "cent"), ("per", "cent"), ("por", "ciento")];
            if rest.starts_with('%') || key(at + 1) == "percent" {
                let next = at + 1 + usize::from(!rest.starts_with('%'));
                (at, next, number as f64 / 100.0, None)
            } else if percent.contains(&(key(at + 1), key(at + 2))) {
                (at, at + 3, number as f64 / 100.0, None)
            } else if ["mots", "words", "palabras"].contains(&key(at + 1)) {
                (at, at + 2, 0.0, Some(number))
            } else {
                continue;
            }
        } else {
            continue;
        };
        // « la moitié des adjectifs » is no length.
        if ["du", "de", "des", "d", "of", "del"].contains(&key(next)) {
            let of = (next + 1..words.len()).map(key).find(|word| {
                ![
                    "la", "le", "les", "l", "ce", "cette", "cet", "sa", "son", "the", "this",
                    "that", "its", "el", "este", "esta", "su",
                ]
                .contains(word)
            });
            if of.is_some_and(|word| !WHOLE.contains(&word)) {
                return None;
            }
        }
        let is_about = |word: &str| {
            [
                "environ",
                "presque",
                "about",
                "around",
                "roughly",
                "almost",
                "approximately",
                "unos",
                "unas",
                "casi",
            ]
            .contains(&word)
        };
        let lead = (0..first).rev().map(key).find(|word| !is_about(word));
        let lead = lead.unwrap_or_default();
        return Some(match count {
            Some(count) if ["to", "a", "en", "in"].contains(&lead) => Amount::ToWords(count),
            Some(count) => Amount::ByWords(count),
            None if ["to", "a"].contains(&lead) || before(at) == "to" => Amount::To(share),
            None => Amount::By(share),
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_length_is_read_only_where_the_author_asks_for_one() {
        for (instruction, asked) in [
            (
                "Resserre ce passage d'un tiers environ. Garde tous les faits.",
                67,
            ),
            ("Resserre d'un tiers, garde la dernière phrase", 67),
            ("Raccourcis de 30 %.", 70),
            ("Réduis ce texte à un tiers de sa longueur", 33),
            ("Réduis la scène de moitié", 50),
            ("Coupe la moitié du passage", 50),
            ("Coupe 20 mots", 80),
            ("Réécris ce passage en 60 mots", 60),
            ("Ramène la scène à environ 80 mots.", 80),
            ("Développe d'un quart", 125),
            ("Rends-le deux fois plus long", 200),
            ("Double la longueur", 200),
            ("Cut this by a third.", 67),
            ("Shorten it to a third", 33),
            ("Cut it in half", 50),
            ("Expand the scene by 50%", 150),
            ("Make it twice as short", 50),
            ("Acorta el pasaje en un tercio", 67),
            ("Reduce la escena a la mitad", 50),
        ] {
            let length = Length::asked(instruction, 100);
            assert_eq!(
                length.map(|length| length.asked),
                Some(asked),
                "{instruction}"
            );
        }
        for instruction in [
            "Resserre ce passage.",
            "Améliore cette scène",
            "Resserre le deuxième paragraphe d'un tiers",
            "Raccourcis la première moitié",
            "Coupe la moitié des adjectifs",
            "Jeanne partage la moitié du pain avec Tiphaine",
            "Raccourcis la moitié du pain de Jeanne",
            "Dis en 5 mots pourquoi elle part",
            "Ne raccourcis pas de plus d'un tiers",
            "Développe la peur et raccourcis le reste d'un tiers",
            "Fais tomber 200 mots de pluie",
            "Resserre d'un tiers. Puis raccourcis de moitié.",
            "Jeanne entra au tiers de la nuit",
        ] {
            assert_eq!(Length::asked(instruction, 100), None, "{instruction}");
        }
        assert_eq!(Length::asked("Resserre d'un tiers", 5), None);
    }

    #[test]
    fn only_a_text_far_from_the_length_asked_is_asked_for_again() {
        let third = Length::asked("Resserre d'un tiers", 81).unwrap();
        assert_eq!(third.asked, 54);
        assert!(!third.is_far(54) && !third.is_far(62) && !third.is_far(46));
        assert!(third.is_far(76) && third.is_far(40));
        // A text just past the margin is not worth a second try.
        assert!(third.note().contains("between 46 and 62 words"));
        assert!(!third.is_far(67) && third.is_far(68));
        assert!(third.note().contains("81 words") && third.note().contains("about 54"));
        assert!(third.correction(76).contains("76 words"));
        // A small change is not met by doing nothing.
        let tenth = Length::asked("Raccourcis de 10 %", 100).unwrap();
        assert!(!tenth.is_far(92) && tenth.is_far(100));
    }
}
