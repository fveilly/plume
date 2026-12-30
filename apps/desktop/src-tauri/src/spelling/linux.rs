use super::{Misspelling, locale_candidates};
use libloading::Library;
use regex::Regex;
use std::{
    ffi::{CStr, CString, c_char, c_int, c_void},
    ptr::NonNull,
    sync::{LazyLock, OnceLock},
};

static ENCHANT: OnceLock<Option<Library>> = OnceLock::new();
// Keep token boundaries aligned with the context-menu word selection.
static WORD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\p{L}\p{M}]+(?:[’'-][\p{L}\p{M}]+)*").unwrap());

type Broker = c_void;
type Dict = c_void;
type FreeBroker = unsafe extern "C" fn(*mut Broker);
type FreeDict = unsafe extern "C" fn(*mut Broker, *mut Dict);

struct Dictionary {
    broker: NonNull<Broker>,
    dict: Option<NonNull<Dict>>,
    free_broker: FreeBroker,
    free_dict: FreeDict,
}

impl Drop for Dictionary {
    fn drop(&mut self) {
        // Both handles come from this same Enchant broker. The library stays loaded.
        unsafe {
            if let Some(dict) = self.dict {
                (self.free_dict)(self.broker.as_ptr(), dict.as_ptr());
            }
            (self.free_broker)(self.broker.as_ptr());
        }
    }
}

fn with_dictionary<T>(
    language: &str,
    run: impl FnOnce(&Library, NonNull<Dict>) -> Option<T>,
) -> Option<T> {
    // Load the installed Enchant 2 ABI. A missing runtime or dictionary leaves native WebKit
    // spell checking available. Keep the handle alive for all blocking worker calls.
    let lib = ENCHANT
        .get_or_init(|| unsafe { Library::new("libenchant-2.so.2").ok() })
        .as_ref()?;
    // The exported signatures below match the Enchant 2 headers.
    unsafe {
        let init = lib
            .get::<unsafe extern "C" fn() -> *mut Broker>(b"enchant_broker_init")
            .ok()?;
        let request = lib
            .get::<unsafe extern "C" fn(*mut Broker, *const c_char) -> *mut Dict>(
                b"enchant_broker_request_dict",
            )
            .ok()?;
        let free_broker = *lib.get::<FreeBroker>(b"enchant_broker_free").ok()?;
        let free_dict = *lib.get::<FreeDict>(b"enchant_broker_free_dict").ok()?;
        let mut dictionary = Dictionary {
            broker: NonNull::new(init())?,
            dict: None,
            free_broker,
            free_dict,
        };
        dictionary.dict = locale_candidates(language).find_map(|tag| {
            let tag = CString::new(tag.replace('-', "_")).ok()?;
            NonNull::new(request(dictionary.broker.as_ptr(), tag.as_ptr()))
        });
        run(lib, dictionary.dict?)
    }
}

fn check_words(
    text: &str,
    mut misspelled: impl FnMut(&str) -> Option<bool>,
) -> Option<Vec<Misspelling>> {
    let mut findings = Vec::new();
    let mut previous = 0;
    let mut offset = 0;
    for token in WORD.find_iter(text) {
        let word = token.as_str();
        let start = offset + text[previous..token.start()].encode_utf16().count();
        offset = start + word.encode_utf16().count();
        previous = token.end();
        if word.len() <= 100 && misspelled(word)? {
            findings.push(Misspelling { start, end: offset });
        }
    }
    Some(findings)
}

pub fn check(language: &str, text: &str) -> Option<Vec<Misspelling>> {
    with_dictionary(language, |lib, dict| {
        // Enchant reads exactly the supplied UTF-8 byte length.
        unsafe {
            let check = lib
                .get::<unsafe extern "C" fn(*mut Dict, *const c_char, isize) -> c_int>(
                    b"enchant_dict_check",
                )
                .ok()?;
            check_words(text, |word| {
                match check(dict.as_ptr(), word.as_ptr().cast(), word.len() as isize) {
                    0 => Some(false),
                    1.. => Some(true),
                    _ => None,
                }
            })
        }
    })
}

pub fn suggest(language: &str, word: &str) -> Vec<String> {
    with_dictionary(language, |lib, dict| {
        // Enchant owns the string list until free_string_list. Copy only the displayed suggestions.
        unsafe {
            type Suggest = unsafe extern "C" fn(
                *mut Dict,
                *const c_char,
                isize,
                *mut usize,
            ) -> *mut *mut c_char;
            type FreeList = unsafe extern "C" fn(*mut Dict, *mut *mut c_char);
            let suggest = lib.get::<Suggest>(b"enchant_dict_suggest").ok()?;
            let free = lib.get::<FreeList>(b"enchant_dict_free_string_list").ok()?;
            let mut count = 0;
            let strings = suggest(
                dict.as_ptr(),
                word.as_ptr().cast(),
                word.len() as isize,
                &mut count,
            );
            if strings.is_null() {
                return Some(Vec::new());
            }
            let suggestions = std::slice::from_raw_parts(strings, count.min(6))
                .iter()
                .filter(|value| !value.is_null())
                .filter_map(|&value| CStr::from_ptr(value).to_str().ok().map(str::to_owned))
                .collect();
            free(dict.as_ptr(), strings);
            Some(suggestions)
        }
    })
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_offsets_use_utf16_after_emoji_and_combining_marks() {
        let text = "🦊 E\u{301}lyse l’eau, bonjor.";
        let mut words = Vec::new();
        let result = check_words(text, |word| {
            words.push(word.to_owned());
            Some(word == "bonjor")
        })
        .unwrap();
        assert_eq!(words, ["E\u{301}lyse", "l’eau", "bonjor"]);
        assert_eq!((result[0].start, result[0].end), (17, 23));
    }

    #[test]
    #[ignore = "requires Enchant 2 and a French dictionary"]
    fn linux_enchant_service_reports_french_ranges_and_suggestions() {
        let findings = check("fr-FR", "🦊 Le bonjor.").expect("Enchant French dictionary");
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
