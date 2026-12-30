import { test } from "node:test";
import assert from "node:assert/strict";
import { defaultTargetLanguage, languageCatalog, matchesLanguage } from "../frontend/language-picker.mjs";

test("the picker ranks the preference first and then by frequency, breaking ties by recency", () => {
  const choices = { preferred: "fr-CA", usage: [
    { language: "fr-FR", openings: 2 }, { language: "fr-CA", openings: 1 },
    { language: "pt-BR", openings: 3 }, { language: "en-GB", openings: 10 },
    { language: "es-MX", openings: 2 },
  ] };
  const catalog = languageCatalog("en", "en-GB", choices, "fr-FR");
  assert.deepEqual(catalog.featured.map(entry => entry.code), ["fr-CA", "pt-BR", "fr-FR", "es-MX"]);
  const otherCodes = catalog.all.map(entry => entry.code);
  assert.ok(!otherCodes.includes("en-GB") && !otherCodes.includes("fr-CA"));
  assert.ok(otherCodes.includes("en-US") && otherCodes.includes("pt-PT"));
});

test("the same locale can be found by localized, English, native and exact names", () => {
  const { all } = languageCatalog("fr", "en-GB");
  const german = all.find(entry => entry.code === "de");
  for (const search of ["allemand", "German", "Deutsch", "de"]) assert.ok(matchesLanguage(german, search));
  const french = all.find(entry => entry.code === "fr-CA");
  assert.ok(matchesLanguage(french, "francais canada"));
  assert.ok(!matchesLanguage(french, "Belgique"));
});

test("the translation starts with a preferred or recent target distinct from the source", () => {
  const preferences = { preferred: "fr-CA", usage: [{ language: "fr-CA", openings: 1 }, { language: "es-MX", openings: 2 }] };
  assert.equal(defaultTargetLanguage("en-GB", preferences), "fr-CA");
  assert.equal(defaultTargetLanguage("fr-CA", preferences), "es-MX");
  assert.equal(defaultTargetLanguage("en-CA"), "fr-FR");
  assert.equal(defaultTargetLanguage("fr-FR"), "en-GB");
});
