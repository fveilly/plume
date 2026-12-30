use super::{Category, Observation, ParagraphInput, Provider, Severity, Tier};
use narrative_core::ByteRange;
use narrative_project::{adjacent_repetitions, term_words};
use std::collections::HashMap;
use unicode_segmentation::UnicodeSegmentation;

pub(super) struct ProseRules;

const COMMON: &[&str] = &[
    "about", "after", "again", "before", "could", "their", "there", "these", "those", "where",
    "which", "would", "alors", "après", "avant", "comme", "encore", "entre", "était", "leurs",
    "parce", "quand", "aquel", "antes", "donde", "entre", "estas", "estos", "luego", "puede",
    "sobre",
];

impl Provider for ProseRules {
    fn source(&self) -> &'static str {
        "stylist"
    }

    fn tier(&self) -> Tier {
        Tier::Deterministic
    }

    fn analyze(&self, input: &ParagraphInput<'_>, output: &mut Vec<Observation>) {
        for &(start, end) in input.prose {
            let text = &input.text[start..end];
            let mut emit =
                |rule: &str, category, severity, range: ByteRange, replacement: Option<&str>| {
                    output.push(Observation {
                        rule: rule.into(),
                        category,
                        severity,
                        range: (start + range.start..start + range.end).into(),
                        message: format!("diagnostic-rule-{rule}"),
                        explanation: None,
                        replacement: replacement.map(str::to_owned),
                    });
                };
            let adjacent: Vec<_> = adjacent_repetitions(text).collect();
            for &(range, replacement) in &adjacent {
                emit(
                    "adjacent",
                    Category::Repetition,
                    Severity::Warning,
                    range,
                    Some(replacement),
                );
            }

            let mut previous = HashMap::new();
            for (index, word) in term_words(text).iter().enumerate() {
                let raw = &text[word.range.clone()];
                let key = raw.to_lowercase();
                let known = input
                    .vocabulary
                    .iter()
                    .any(|name| name.eq_ignore_ascii_case(raw) || name.to_lowercase() == key);
                if key.chars().count() >= 5
                    && !known
                    && !COMMON.contains(&key.as_str())
                    && let Some(previous) = previous.insert(key.clone(), index)
                    && index - previous <= 12
                    && !adjacent.iter().any(|(range, _)| {
                        range.start <= word.range.start && word.range.end <= range.end
                    })
                {
                    emit(
                        "nearby",
                        Category::Repetition,
                        Severity::Suggestion,
                        word.range.clone().into(),
                        None,
                    );
                }
                if input.patterns.iter().any(|name| name.to_lowercase() == key) {
                    emit(
                        "pattern",
                        Category::Lexical,
                        Severity::Suggestion,
                        word.range.clone().into(),
                        None,
                    );
                }
            }

            let mut spaces = None;
            for (index, ch) in text.char_indices() {
                if ch == ' ' {
                    spaces.get_or_insert(index);
                } else if let Some(from) = spaces.take()
                    && from > 0
                    && !ch.is_whitespace()
                    && !text[..from].ends_with(['\r', '\n'])
                {
                    let french_space = matches!(input.locale, "fr" | "fr-FR" | "fr-BE" | "fr-CH")
                        && matches!(ch, ';' | ':' | '?' | '!');
                    if french_space {
                        emit(
                            "french-spacing",
                            Category::Typography,
                            Severity::Suggestion,
                            (from..index + ch.len_utf8()).into(),
                            Some(match ch {
                                ';' => "\u{202f};",
                                ':' => "\u{a0}:",
                                '?' => "\u{202f}?",
                                _ => "\u{202f}!",
                            }),
                        );
                    } else if index - from > 1 {
                        emit(
                            "spaces",
                            Category::Whitespace,
                            Severity::Suggestion,
                            (from..index).into(),
                            Some(" "),
                        );
                    }
                }
            }

            for (offset, sentence) in text.split_sentence_bound_indices() {
                if sentence.unicode_words().take(56).count() > 55 {
                    let end = offset + sentence.trim_end().len();
                    let start = end - sentence.trim().len();
                    let mark = sentence
                        .trim()
                        .unicode_word_indices()
                        .next()
                        .map_or(end, |(position, word)| start + position + word.len());
                    emit(
                        "long-sentence",
                        Category::Readability,
                        Severity::Suggestion,
                        (start..mark).into(),
                        None,
                    );
                }
            }
        }
        let count = input
            .prose
            .iter()
            .map(|&(start, end)| input.text[start..end].unicode_words().take(201).count())
            .sum::<usize>();
        if count > 200
            && let Some(&(start, end)) = input.prose.first()
            && let Some((offset, word)) = input.text[start..end].unicode_word_indices().next()
        {
            output.push(Observation {
                rule: "long-paragraph".into(),
                category: Category::Readability,
                severity: Severity::Suggestion,
                range: (start + offset..start + offset + word.len()).into(),
                message: "diagnostic-rule-long-paragraph".into(),
                explanation: None,
                replacement: None,
            });
        }
    }
}
