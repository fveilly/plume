import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";
import { errorText, localize } from "../frontend/localization.mjs";

const root = fileURLToPath(new URL("../../../", import.meta.url));
const texts = JSON.parse(readFileSync(join(root, "apps/desktop/frontend/locales/errors.json"), "utf8"));
const page = { documentElement: {}, querySelectorAll: () => [] };
const inLanguage = tag => localize({ locale: tag, messages: {},
  errors: Object.fromEntries(Object.entries(texts).map(([english, translations]) => [english, translations[tag]])) }, page);
const places = text => [...new Set(text.match(/\{\w+\}/gu))].sort();

/** The error texts a Rust source writes, with numbers for its unnamed parts. */
function written(source) {
  const found = [];
  const literal = String.raw`"((?:[^"\\]|\\[^])*)"`;
  for (const start of [String.raw`#\[error\(\s*`, String.raw`InvalidTask\(\s*`, String.raw`\bErr\(\s*`, String.raw`\bok_or\(\s*`,
    String.raw`\bErr\(format!\(\s*`, String.raw`map_err\(\|\w+\| \{?\s*format!\(\s*`,
    String.raw`\bOutcome::\w+ => (?:format!\(\s*)?`]) {
    for (const [, text] of source.matchAll(new RegExp(start + literal, "gu"))) {
      let next = 0;
      found.push(text.replace(/\\\n\s*/gu, "").replaceAll('\\"', '"')
        .replace(/\{(\w*)(?::[^}]*)?\}/gu, (_, name) => `{${name || next++}}`));
    }
  }
  // A text without words only repeats another error or a path. A name with dashes is the id of a message.
  return found.filter(text => /[a-z]{3}/iu.test(text.replace(/\{\w+\}/gu, "")) && !/^[a-z]+(-[a-z]+)+$/u.test(text));
}

function sources(folder) {
  return readdirSync(folder, { withFileTypes: true }).flatMap(entry => {
    const path = join(folder, entry.name);
    if (entry.isDirectory()) return sources(path);
    return entry.name.endsWith(".rs") ? [path] : [];
  });
}

test("each error the author can see has a French and a Spanish text", () => {
  const folders = readdirSync(join(root, "crates")).filter(name => name !== "plume-cli").map(name => join(root, "crates", name, "src"));
  const missing = [...folders, join(root, "apps/desktop/src-tauri/src")].flatMap(sources)
    // The book search answers the model, not the author.
    .filter(path => !/[\\/]research(\.rs|[\\/])/u.test(path))
    .flatMap(path => written(readFileSync(path, "utf8").replaceAll("\r\n", "\n").split("#[cfg(test)]\nmod ")[0]))
    .filter(text => !Object.hasOwn(texts, text));
  assert.deepEqual([...new Set(missing)], []);
});

test("each translation keeps the parts the program fills", () => {
  for (const [english, { fr, es }] of Object.entries(texts)) {
    assert.ok(fr && es, english);
    assert.deepEqual(places(fr), places(english), english);
    assert.deepEqual(places(es), places(english), english);
  }
});

test("an error is shown in the chosen language, with the errors inside it", () => {
  inLanguage("fr");
  assert.equal(errorText("Open a project first."), "Ouvrez d’abord un projet.");
  assert.equal(errorText("The story bible could not be searched. block 7 does not exist in this chapter"),
    "La recherche dans la bible narrative a échoué. le bloc 7 n’existe pas dans ce chapitre");
  assert.equal(errorText("block 7 does not exist in this chapter"), "Le bloc 7 n’existe pas dans ce chapitre");
  assert.equal(errorText("chapter_file_missing"), "chapter_file_missing");
  assert.equal(errorText("Accès refusé. (os error 5)"), "Accès refusé. (os error 5)");
  assert.equal(errorText("The name $& stays. 100 %"), "The name $& stays. 100 %");
  localize({ locale: "en", messages: {} }, page);
  assert.equal(errorText("Open a project first."), "Open a project first.");
});
