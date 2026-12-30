use fluent_bundle::{FluentBundle, FluentResource};
use fluent_syntax::ast::Entry;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const ENGLISH: &str = include_str!("../../frontend/locales/en.ftl");
const FRENCH: &str = include_str!("../../frontend/locales/fr.ftl");
const SPANISH: &str = include_str!("../../frontend/locales/es.ftl");
/// The English text of each error, as its source writes it, with its translations.
const ERRORS: &str = include_str!("../../frontend/locales/errors.json");

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    #[default]
    System,
    En,
    Fr,
    Es,
}

#[derive(Serialize)]
struct Catalog {
    code: Language,
    name: &'static str,
    #[serde(skip)]
    tag: &'static str,
    #[serde(skip)]
    source: &'static str,
}

const CATALOGS: &[Catalog] = &[
    Catalog {
        code: Language::En,
        name: "English",
        tag: "en",
        source: ENGLISH,
    },
    Catalog {
        code: Language::Fr,
        name: "Français",
        tag: "fr",
        source: FRENCH,
    },
    Catalog {
        code: Language::Es,
        name: "Español",
        tag: "es",
        source: SPANISH,
    },
];

impl Language {
    fn catalog(
        self,
        system_locales: impl IntoIterator<Item = impl AsRef<str>>,
    ) -> &'static Catalog {
        if self == Self::System {
            for locale in system_locales {
                let base = locale.as_ref().split(['-', '_']).next().unwrap_or_default();
                if let Some(catalog) = CATALOGS
                    .iter()
                    .find(|catalog| catalog.tag.eq_ignore_ascii_case(base))
                {
                    return catalog;
                }
            }
            return &CATALOGS[0];
        }
        CATALOGS
            .iter()
            .find(|catalog| catalog.code == self)
            .expect("catalog for installed language")
    }

    pub fn labels(self) -> Labels {
        let selected = self.catalog(sys_locale::get_locales());
        let mut resolved = messages("en", ENGLISH);
        if selected.code != Self::En {
            resolved.extend(messages(selected.tag, selected.source));
        }
        Labels {
            locale: selected.tag,
            messages: resolved,
            errors: errors(selected.tag),
            languages: CATALOGS,
        }
    }
}

#[derive(Serialize)]
pub struct Labels {
    locale: &'static str,
    messages: BTreeMap<String, String>,
    /// The error texts by their English text, which a problem report uses in every language.
    errors: BTreeMap<String, String>,
    languages: &'static [Catalog],
}

impl Labels {
    pub fn get<'a>(&'a self, id: &'a str) -> &'a str {
        self.messages.get(id).map_or(id, String::as_str)
    }
}

fn errors(tag: &str) -> BTreeMap<String, String> {
    serde_json::from_str::<BTreeMap<String, BTreeMap<String, String>>>(ERRORS)
        .expect("bundled error texts")
        .into_iter()
        .map(|(english, mut translations)| {
            let text = translations.remove(tag);
            (english.clone(), text.unwrap_or(english))
        })
        .collect()
}

fn messages(locale: &str, source: &str) -> BTreeMap<String, String> {
    let resource = FluentResource::try_new(source.to_owned()).expect("bundled Fluent catalog");
    let ids = resource
        .entries()
        .filter_map(|entry| match entry {
            Entry::Message(message) => Some(message.id.name.to_owned()),
            _ => None,
        })
        .collect::<Vec<_>>();
    let mut bundle = FluentBundle::new(vec![locale.parse().expect("bundled locale")]);
    bundle
        .add_resource(resource)
        .expect("unique Fluent messages");
    ids.into_iter()
        .filter_map(|id| {
            let pattern = bundle.get_message(&id)?.value()?;
            let mut errors = Vec::new();
            let text = bundle
                .format_pattern(pattern, None, &mut errors)
                .into_owned();
            errors.is_empty().then_some((id, text))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalogs_have_the_same_messages_and_use_fluent_references() {
        let en = messages("en", ENGLISH);
        assert_eq!(en["settings-title"], "Editor settings");
        for catalog in CATALOGS {
            let translated = messages(catalog.tag, catalog.source);
            assert_eq!(
                en.keys().collect::<Vec<_>>(),
                translated.keys().collect::<Vec<_>>(),
                "{}",
                catalog.tag
            );
            assert_eq!(translated["settings-title"], translated["settings"]);
        }
        assert_eq!(Language::Fr.labels().get("preview"), "Aperçu");
        assert_eq!(Language::Es.labels().get("preview"), "Vista previa");
        assert_eq!(
            Language::Fr.labels().errors["Open a project first."],
            "Ouvrez d’abord un projet."
        );
        assert_eq!(
            Language::En.labels().errors["Open a project first."],
            "Open a project first."
        );
        assert_eq!(
            Language::System.catalog(["de-DE", "es-MX"]).code,
            Language::Es
        );
        assert_eq!(Language::System.catalog(["pt-BR"]).code, Language::En);
    }
}
