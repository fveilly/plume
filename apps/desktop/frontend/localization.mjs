let messages = {};
let errors = {};
let errorPatterns = [];
export let locale = "en";

export const formatNumber = value => value.toLocaleString(locale);
/** A large count in a few characters: "9.1K". */
export const formatShort = value => value.toLocaleString(locale, { notation: "compact", maximumFractionDigits: 1 });

/** How long a run has lasted: "12 s", then "1 min 05 s". */
export function elapsedTime(ms) {
  const seconds = Math.floor(ms / 1000);
  if (seconds < 1) return "";
  return seconds < 60 ? `${formatNumber(seconds)} s`
    : `${formatNumber(Math.floor(seconds / 60))} min ${String(seconds % 60).padStart(2, "0")} s`;
}

/** The text of a message. The second argument is what to show without one, or what fills its %named% parts. */
export function t(id, given = id) {
  if (typeof given === "string") return messages[id] ?? given;
  return (messages[id] ?? id).replace(/%(\w+)%/gu, (part, name) => {
    const value = given[name] ?? part;
    return typeof value === "number" ? formatNumber(value) : value;
  });
}

/** The name of a value the program writes with underscores. One without a text keeps its own words. */
export const named = (prefix, value) => t(`${prefix}-${value.replaceAll("_", "-")}`, value.replaceAll("_", " "));

const PLACE = /\{(\w+)\}/gu;

/** The program writes its errors in English. The text of one in the chosen language, or its own text without a translation. */
export function errorText(error) {
  if (typeof error !== "string") return error;
  const text = translated(error, 3);
  return text === error ? error : text.charAt(0).toLocaleUpperCase(locale) + text.slice(1);
}

function translated(error, depth) {
  if (Object.hasOwn(errors, error)) return errors[error];
  if (!depth) return error;
  for (const { pattern, names, translation } of errorPatterns) {
    const found = pattern.exec(error);
    if (!found) continue;
    const values = {};
    // A part of an error can be another error.
    names.forEach((name, index) => { values[name] ??= translated(found[index + 1], depth - 1); });
    return translation.replace(PLACE, (part, name) => values[name] ?? part);
  }
  return error;
}

/** An error as the program writes it, for a report: a chapter name, a path or another value stays a
    `{name}`, and only numbers are filled in. An unknown text keeps nothing but its code. */
export function errorPlain(error, depth = 3) {
  if (Object.hasOwn(errors, error)) return error;
  for (const { english, pattern, names } of depth ? errorPatterns : []) {
    const found = pattern.exec(error);
    if (!found) continue;
    const values = names.map((name, index) => {
      const value = found[index + 1];
      if (/^\d+$/u.test(value)) return value;
      const inner = errorPlain(value, depth - 1);
      return inner === OTHER ? `{${name}}` : inner;
    });
    return english.replace(PLACE, () => values.shift());
  }
  return /\(os error \d+\)/u.exec(error)?.[0] ?? OTHER;
}
const OTHER = "(another message)";

/** The most precise pattern first: the one with the longest fixed text. */
const patternsOf = texts => Object.entries(texts).filter(([english]) => english.search(PLACE) >= 0)
  .sort(([left], [right]) => right.replace(PLACE, "").length - left.replace(PLACE, "").length)
  .map(([english, translation]) => ({
    pattern: new RegExp(`^${english.split(/\{\w+\}/u).map(part => part.replace(/[.*+?^${}()|[\]\\]/gu, "\\$&")).join("([^]+?)")}$`, "u"),
    names: [...english.matchAll(PLACE)].map(([, name]) => name),
    english,
    translation,
  }));

export function localize(data, root = document) {
  if (!data) return;
  locale = data.locale;
  messages = data.messages;
  errors = data.errors ?? {};
  errorPatterns = patternsOf(errors);
  root.documentElement.lang = locale;
  for (const node of root.querySelectorAll("[data-l10n]")) node.textContent = t(node.dataset.l10n, node.textContent);
  for (const [field, attribute] of [["label", "aria-label"], ["title", "title"], ["placeholder", "placeholder"]]) {
    for (const node of root.querySelectorAll(`[data-l10n-${field}]`)) {
      node.setAttribute(attribute, t(node.getAttribute(`data-l10n-${field}`), node.getAttribute(attribute)));
    }
  }
}
