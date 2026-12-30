use crate::term_words;
use narrative_core::ByteRange;

/// Find maximal runs of identical adjacent prose words and the byte span of the first word.
pub fn adjacent_repetitions(text: &str) -> impl Iterator<Item = (ByteRange, &str)> {
    let words = term_words(text);
    let mut start = 0;
    std::iter::from_fn(move || {
        while let Some(first) = words.get(start) {
            let original = &text[first.range.clone()];
            let mut end = start + 1;
            while let Some(next) = words.get(end) {
                let gap = &text[words[end - 1].range.end..next.range.start];
                if original != &text[next.range.clone()]
                    || gap.is_empty()
                    || !gap.bytes().all(|byte| matches!(byte, b' ' | b'\t'))
                {
                    break;
                }
                end += 1;
            }
            let range = first.range.start..words[end - 1].range.end;
            let repeated = end > start + 1;
            start = end;
            if repeated && range.len() <= 160 && original.chars().any(char::is_alphabetic) {
                return Some((range.into(), original));
            }
        }
        None
    })
}
