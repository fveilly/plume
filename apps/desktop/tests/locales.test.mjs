import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import test from "node:test";

const frontend = new URL("../frontend/", import.meta.url);
const read = name => readFileSync(new URL(name, frontend), "utf8");
const catalogs = Object.fromEntries(["en", "fr", "es"].map(tag => [tag, [...read(`locales/${tag}.ftl`).matchAll(/^([\w-]+) = (.*)$/gmu)]]));
const parts = text => [...new Set(text.match(/%\w+%/gu))].sort();

test("each language has every text once, with the same parts to fill", () => {
  const english = new Map(catalogs.en.map(([, id, text]) => [id, text]));
  for (const [tag, texts] of Object.entries(catalogs)) {
    const ids = texts.map(([, id]) => id);
    assert.deepEqual(ids.filter((id, index) => ids.indexOf(id) !== index), [], `${tag} repeats a text`);
    assert.deepEqual([...english.keys()].filter(id => !ids.includes(id)), [], `${tag} misses a text`);
    assert.deepEqual(texts.filter(([, id, text]) => String(parts(text)) !== String(parts(english.get(id) ?? ""))).map(([, id]) => id), [], tag);
  }
});

test("each text the interface names exists", () => {
  const known = new Set(catalogs.en.map(([, id]) => id));
  const missing = readdirSync(frontend).filter(name => /\.(mjs|html)$/u.test(name)).flatMap(name =>
    [...read(name).matchAll(/(?<![.\w$])t\("([\w-]+)"|data-l10n(?:-\w+)?="([\w-]+)"/gu)]
      .map(([, code, markup]) => code ?? markup).filter(id => !known.has(id)).map(id => `${name}: ${id}`));
  assert.deepEqual(missing, []);
});
