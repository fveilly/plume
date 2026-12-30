import { locale, t } from "./localization.mjs";

const regionalLanguages = [
  "ar-EG", "ar-SA", "bn-BD", "bn-IN", "de-AT", "de-CH", "de-DE", "en-AU", "en-CA",
  "en-GB", "en-IE", "en-IN", "en-NZ", "en-US", "es-419", "es-AR", "es-ES", "es-MX",
  "es-US", "fa-AF", "fa-IR", "fr-BE", "fr-CA", "fr-CH", "fr-FR", "it-CH", "it-IT",
  "nl-BE", "nl-NL", "pa-Arab", "pa-Guru", "pt-BR", "pt-PT", "sr-Cyrl", "sr-Latn",
  "zh-Hans", "zh-Hant", "zh-HK", "zh-TW",
];
const alphabet = [..."abcdefghijklmnopqrstuvwxyz"];
const baseLanguages = alphabet.flatMap(first => alphabet.map(second => first + second))
  .filter(code => Intl.getCanonicalLocales(code)[0] === code);
const fold = value => value.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase();
const languageNames = language => new Intl.DisplayNames([language], {
  type: "language", languageDisplay: "standard", fallback: "none",
});

export const languageName = code => languageNames(locale).of(code) ?? code;

export function defaultTargetLanguage(source, { preferred, usage = [] } = {}) {
  const fallback = source?.split("-")[0] === "en" ? "fr-FR" : "en-GB";
  return [preferred, ...usage.map(entry => entry.language), fallback].find(language => language && language !== source);
}

export function languageCatalog(interfaceLanguage, source, { preferred, usage = [] } = {}, current) {
  const names = languageNames(interfaceLanguage);
  const english = languageNames("en");
  const collator = new Intl.Collator(interfaceLanguage);
  const ranked = [...usage].sort((a, b) => b.openings - a.openings).map(entry => entry.language);
  const first = [...new Set([preferred, ...ranked].filter(language => language && language !== source))].slice(0, 8);
  const languages = new Set([...baseLanguages.filter(language => names.of(language)), ...regionalLanguages, current, preferred, ...ranked]);
  const entries = Array.from(languages).filter(language => language && language !== source).map(code => {
    const name = names.of(code) ?? code;
    const native = languageNames(code).of(code);
    return { code, name, search: fold([code, name, native, english.of(code)].filter(Boolean).join(" ")) };
  });
  const byCode = new Map(entries.map(entry => [entry.code, entry]));
  return {
    featured: first.map(code => byCode.get(code)),
    all: entries.filter(({ code }) => !first.includes(code)).sort((a, b) => collator.compare(a.name, b.name)),
  };
}

export function matchesLanguage(entry, query) {
  return fold(query).trim().split(/\s+/).every(word => entry.search.includes(word));
}

export function createLanguagePicker() {
  const $ = id => document.getElementById(id);
  const dialog = $("language-picker");
  const form = dialog.querySelector("form");
  const search = $("language-search");
  const results = $("language-results");
  const selection = $("language-selection");
  const selectionName = $("language-selection-name");
  const custom = $("language-custom");
  const details = custom.closest("details");
  const preferred = $("language-preferred");
  const choose = $("choose-language");
  const cancel = $("cancel-language");
  const error = $("language-error");
  let settings;
  let catalog;
  let saving = false;

  function syncChoice() {
    const entered = custom.value.trim();
    const code = entered || results.value;
    let name = results.selectedOptions[0]?.label ?? "";
    if (entered) {
      try { name = languageNames(locale).of(entered) ?? entered; }
      catch { name = ""; }
    }
    selectionName.textContent = name;
    selection.hidden = !name;
    preferred.checked = Boolean(code && code === settings.choices.preferred);
    choose.disabled = !code;
    error.hidden = true;
  }

  function fill() {
    const selected = results.value || settings.current;
    results.replaceChildren();
    const allLabel = catalog.featured.length ? "all-languages" : "available-languages";
    for (const [label, entries] of [["preferred-frequent-languages", catalog.featured], [allLabel, catalog.all]]) {
      const visible = entries.filter(entry => matchesLanguage(entry, search.value));
      if (!visible.length) continue;
      const group = document.createElement("optgroup");
      group.label = t(label);
      group.append(...visible.map(entry => new Option(entry.name, entry.code)));
      results.append(group);
    }
    if ([...results.options].some(option => option.value === selected)) results.value = selected;
    else results.selectedIndex = results.options.length ? 0 : -1;
    $("language-empty").hidden = results.options.length > 0;
    syncChoice();
  }

  function pick({ current, source, choices = {}, updatePreference, editSource = false }) {
    if (dialog.open) return Promise.resolve(null);
    settings = { current, source, choices, updatePreference };
    const target = Boolean(updatePreference);
    $("language-picker-title").textContent = t(target ? "target-language" : editSource ? "source-language" : "new-manuscript");
    results.setAttribute("aria-label", t(target ? "available-languages" : "source-language"));
    choose.textContent = t(target || editSource ? "choose-language" : "choose-folder");
    preferred.closest("label").hidden = !target;
    catalog = languageCatalog(locale, source, choices, current);
    results.value = "";
    search.value = custom.value = "";
    details.open = false;
    fill();
    dialog.returnValue = "";
    return new Promise(resolve => {
      dialog.addEventListener("close", () => resolve(dialog.returnValue || null), { once: true });
      dialog.showModal();
      if (catalog.featured.length) results.scrollTop = 0;
    });
  }
  search.addEventListener("input", () => {
    custom.value = "";
    fill();
  });
  results.addEventListener("change", () => {
    custom.value = "";
    syncChoice();
  });
  custom.addEventListener("input", syncChoice);
  details.addEventListener("toggle", () => {
    if (details.open) return;
    custom.value = "";
    syncChoice();
  });
  cancel.addEventListener("click", () => dialog.close(""));
  dialog.addEventListener("cancel", event => { if (saving) event.preventDefault(); });
  results.addEventListener("dblclick", () => form.requestSubmit());
  results.addEventListener("keydown", event => {
    if (event.key === "Enter" && !event.isComposing) {
      event.preventDefault();
      form.requestSubmit();
    }
  });
  search.addEventListener("keydown", event => {
    if (event.key === "ArrowDown" && results.options.length) {
      event.preventDefault();
      results.focus();
    }
  });
  form.addEventListener("submit", async event => {
    event.preventDefault();
    if (saving || choose.disabled) return;
    let code;
    try {
      // Plume stores language identifiers without Unicode extensions or private-use tags.
      const input = custom.value.trim() || results.value;
      const canonical = Intl.getCanonicalLocales(input)[0];
      if (!canonical || new Intl.Locale(canonical).baseName !== canonical) throw new RangeError();
      code = input.split("-").map((part, index) => {
        if (index && part.length === 2) return part.toUpperCase();
        if (index === 1 && part.length === 4 && /^[a-z]+$/i.test(part)) {
          return part[0].toUpperCase() + part.slice(1).toLowerCase();
        }
        return part.toLowerCase();
      }).join("-");
      if (code === settings.source) throw new RangeError();
    } catch {
      error.textContent = t(settings.updatePreference ? "invalid-target-language" : "invalid-source-language");
      error.hidden = false;
      return;
    }
    if (!settings.updatePreference) {
      dialog.close(code);
      return;
    }
    saving = true;
    for (const field of [search, results, custom, preferred, choose, cancel]) field.disabled = true;
    try {
      if (preferred.checked && code !== settings.choices.preferred) {
        await settings.updatePreference(code, "prefer");
      } else if (!preferred.checked && code === settings.choices.preferred) {
        await settings.updatePreference(code, "unprefer");
      }
      dialog.close(code);
    } catch (reason) {
      error.textContent = String(reason?.message ?? reason);
      error.hidden = false;
    } finally {
      for (const field of [search, results, custom, preferred, choose, cancel]) field.disabled = false;
      saving = false;
    }
  });

  return pick;
}

export function createTargetLanguage(preferences, pickLanguage) {
  const control = document.getElementById("translation-language");
  let projectSource;
  let value;
  const choices = () => preferences.current().translation_languages ?? {};

  function refresh() {
    const names = languageNames(locale);
    control.textContent = value ? names.of(value) ?? value : t("choose-language");
  }

  control.addEventListener("click", async () => {
    const selected = await pickLanguage({
      current: value, source: projectSource, choices: choices(),
      updatePreference: preferences.updateTranslationLanguage,
    });
    if (selected) {
      value = selected;
      refresh();
    }
  });

  return {
    reset() { projectSource = value = undefined; refresh(); },
    enter(source) {
      if (projectSource === source && value) return;
      projectSource = source;
      value = defaultTargetLanguage(source, choices());
      refresh();
    },
    refresh,
    current: () => value,
    set(language) { value = language; refresh(); },
  };
}
