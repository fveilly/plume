use super::{Misspelling, locale_candidates};
use objc2::rc::autoreleasepool;
use objc2_app_kit::NSSpellChecker;
use objc2_foundation::{NSRange, NSString};
use std::{ptr, sync::Mutex};

static SPELL_CHECKER: Mutex<()> = Mutex::new(());

fn with_checker<T>(language: &str, run: impl FnOnce(&NSSpellChecker, &NSString) -> T) -> Option<T> {
    // Keep requests to the shared AppKit checker serialized. No object escapes this worker's pool.
    let _guard = SPELL_CHECKER.lock().ok()?;
    autoreleasepool(|_| {
        let checker = NSSpellChecker::sharedSpellChecker();
        let available: Vec<_> = checker
            .availableLanguages()
            .to_vec()
            .into_iter()
            .map(|language| (language.to_string().replace('_', "-"), language))
            .collect();
        let locale = locale_candidates(language).find_map(|tag| {
            let tag = tag.replace('_', "-");
            available
                .iter()
                .find(|(available, _)| available.eq_ignore_ascii_case(&tag))
        })?;
        Some(run(&checker, &locale.1))
    })
}

pub fn check(language: &str, text: &str) -> Option<Vec<Misspelling>> {
    with_checker(language, |checker, language| {
        let text = NSString::from_str(text);
        let length = text.length();
        let mut findings = Vec::new();
        let mut offset = 0;
        while offset < length {
            // AppKit measures NSString ranges in UTF-16. Disable wrap and use no document tag.
            let range = unsafe {
                checker.checkSpellingOfString_startingAt_language_wrap_inSpellDocumentWithTag_wordCount(
                    &text, offset as isize, Some(language), false, 0, ptr::null_mut(),
                )
            };
            if range.length == 0 || range.location < offset {
                break;
            }
            let Some(end) = range
                .location
                .checked_add(range.length)
                .filter(|end| *end <= length)
            else {
                break;
            };
            findings.push(Misspelling {
                start: range.location,
                end,
            });
            offset = end;
        }
        findings
    })
}

pub fn suggest(language: &str, word: &str) -> Vec<String> {
    with_checker(language, |checker, language| {
        let word = NSString::from_str(word);
        checker
            .guessesForWordRange_inString_language_inSpellDocumentWithTag(
                NSRange::new(0, word.length()),
                &word,
                Some(language),
                0,
            )
            .map(|guesses| {
                guesses
                    .objects_in_range(0..guesses.count().min(6))
                    .into_iter()
                    .map(|guess| guess.to_string())
                    .collect()
            })
            .unwrap_or_default()
    })
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires the macOS English spelling dictionary"]
    fn macos_appkit_service_reports_utf16_ranges_and_suggestions() {
        let findings = check("en-US", "🦊 Please corect it.").expect("AppKit English dictionary");
        assert!(
            findings
                .iter()
                .any(|item| item.start == 10 && item.end == 16)
        );
        assert!(
            suggest("en-US", "corect")
                .iter()
                .any(|word| word == "correct")
        );
    }
}
