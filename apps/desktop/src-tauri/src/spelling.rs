use serde::Serialize;

#[derive(Serialize)]
pub struct Misspelling {
    start: usize,
    end: usize,
}

#[derive(Serialize)]
pub struct SpellingCheck {
    prose: Vec<Misspelling>,
    findings: Option<Vec<Misspelling>>,
}

#[tauri::command]
pub async fn check_spelling(language: String, text: String) -> Option<SpellingCheck> {
    if language.len() > 64 || text.len() > 2 * 1024 * 1024 || text.contains('\0') {
        return None;
    }
    tauri::async_runtime::spawn_blocking(move || {
        let mut prose = Vec::new();
        let mut masked = String::new();
        let mut previous = 0;
        let mut offset = 0;
        for range in narrative_editor::diagnostics::spelling_prose(&text) {
            let gap = text[previous..range.start].encode_utf16().count();
            masked.extend(std::iter::repeat_n(' ', gap));
            let segment = &text[range.clone()];
            masked.push_str(segment);
            let start = offset + gap;
            offset = start + segment.encode_utf16().count();
            previous = range.end;
            prose.push(Misspelling { start, end: offset });
        }
        SpellingCheck {
            prose,
            findings: system::check(&language, &masked),
        }
    })
    .await
    .ok()
}

#[tauri::command]
pub async fn spelling_suggestions(language: String, word: String) -> Vec<String> {
    if language.len() > 64 || word.len() > 100 || word.contains('\0') {
        return Vec::new();
    }
    tauri::async_runtime::spawn_blocking(move || system::suggest(&language, &word))
        .await
        .unwrap_or_default()
}

#[cfg(target_os = "linux")]
#[path = "spelling/linux.rs"]
mod system;

#[cfg(target_os = "macos")]
#[path = "spelling/macos.rs"]
mod system;

#[cfg(any(target_os = "linux", target_os = "macos", test))]
fn locale_candidates(language: &str) -> impl Iterator<Item = &str> {
    std::iter::successors(Some(language), |tag| {
        tag.rsplit_once(['-', '_']).map(|(parent, _)| parent)
    })
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
mod system {
    pub fn check(_: &str, _: &str) -> Option<Vec<super::Misspelling>> {
        None
    }

    pub fn suggest(_: &str, _: &str) -> Vec<String> {
        Vec::new()
    }
}

#[cfg(test)]
#[test]
fn spelling_locale_fallback_keeps_the_requested_language() {
    assert_eq!(
        locale_candidates("zh-Hant-TW").collect::<Vec<_>>(),
        ["zh-Hant-TW", "zh-Hant", "zh"]
    );
    assert_eq!(
        locale_candidates("fr_CA").collect::<Vec<_>>(),
        ["fr_CA", "fr"]
    );
}

#[cfg(windows)]
mod system {
    use super::Misspelling;
    use windows::{
        Win32::{
            Globalization::{ISpellChecker, ISpellCheckerFactory, SpellCheckerFactory},
            System::Com::{
                CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
                CoTaskMemFree, CoUninitialize,
            },
        },
        core::{HSTRING, PWSTR, Result},
    };

    struct Apartment;

    impl Drop for Apartment {
        fn drop(&mut self) {
            // This guard only exists after successful initialization on this worker thread.
            unsafe { CoUninitialize() };
        }
    }

    fn with_checker<T>(language: &str, run: impl FnOnce(ISpellChecker) -> Result<T>) -> Result<T> {
        // The checker and its enumerators stay on this blocking worker inside its COM lifetime.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            let _apartment = Apartment;
            let factory: ISpellCheckerFactory =
                CoCreateInstance(&SpellCheckerFactory, None, CLSCTX_INPROC_SERVER)?;
            run(factory.CreateSpellChecker(&HSTRING::from(language))?)
        }
    }

    pub fn check(language: &str, mut text: &str) -> Option<Vec<Misspelling>> {
        with_checker(language, |checker| {
            let mut offset = 0;
            let mut findings = Vec::new();
            // Keep calls bounded and split between words. Oversized single tokens are skipped.
            while !text.is_empty() {
                let split = chunk_end(text);
                let (chunk, rest) = text.split_at(split);
                let length = chunk.encode_utf16().count();
                if chunk.len() <= 2048 {
                    // The Windows API reports UTF-16 offsets, as does the editor textarea.
                    unsafe {
                        let errors = checker.Check(&HSTRING::from(chunk))?;
                        loop {
                            let mut error = None;
                            errors.Next(&mut error).ok()?;
                            let Some(error) = error else { break };
                            let start = error.StartIndex()? as usize;
                            let end = start + error.Length()? as usize;
                            if start < end && end <= length {
                                findings.push(Misspelling {
                                    start: offset + start,
                                    end: offset + end,
                                });
                            }
                        }
                    }
                }
                offset += length;
                text = rest;
            }
            Ok(findings)
        })
        .ok()
    }

    fn chunk_end(text: &str) -> usize {
        if text.len() <= 2048 {
            return text.len();
        }
        let mut boundary = 2048;
        while !text.is_char_boundary(boundary) {
            boundary -= 1;
        }
        text[..boundary]
            .rfind(char::is_whitespace)
            .filter(|index| *index > 0)
            .or_else(|| {
                text[boundary..]
                    .find(char::is_whitespace)
                    .map(|index| boundary + index)
            })
            .unwrap_or(text.len())
    }

    pub fn suggest(language: &str, word: &str) -> Vec<String> {
        with_checker(language, |checker| {
            let mut results = Vec::new();
            // IEnumString returns caller-owned COM strings.
            unsafe {
                let suggestions = checker.Suggest(&HSTRING::from(word))?;
                for _ in 0..6 {
                    let mut values = [PWSTR::null()];
                    let mut fetched = 0;
                    suggestions.Next(&mut values, Some(&mut fetched)).ok()?;
                    if fetched == 0 || values[0].is_null() {
                        break;
                    }
                    let suggestion = values[0].to_string();
                    CoTaskMemFree(Some(values[0].0.cast()));
                    if let Ok(value) = suggestion {
                        results.push(value);
                    }
                }
            }
            Ok(results)
        })
        .unwrap_or_default()
    }

    #[cfg(test)]
    mod tests {
        use super::{check, chunk_end, suggest};

        #[test]
        fn source_chunks_preserve_unicode_and_word_boundaries() {
            let text = format!("{} été prochain", "é".repeat(1023));
            assert_eq!(chunk_end(&text), 2046);
            let text = format!("{} fin", "é".repeat(1025));
            assert_eq!(chunk_end(&text), 2050);
        }

        #[test]
        #[ignore = "requires the Windows French spelling dictionary"]
        fn windows_french_service_reports_utf16_ranges_and_suggestions() {
            let findings = check("fr-FR", "🦊 Le bonjor.").expect("Windows French dictionary");
            assert!(
                findings
                    .iter()
                    .any(|item| item.start == 6 && item.end == 12)
            );
            assert!(
                suggest("fr-FR", "bonjor")
                    .iter()
                    .any(|word| word == "bonjour")
            );
        }
    }
}
