import assert from "node:assert/strict";
import test from "node:test";
import { spellingTargets, spellingVocabulary } from "../frontend/spelling.mjs";

test("the manuscript dictionary and approved names accept their exact spellings", () => {
  const dictionary = spellingVocabulary({ words: ["Thaumique"], names: ["Élyse Brindelune"], aliases: ["Lys"] });
  assert.ok(dictionary.accepted("thaumique"));
  assert.ok(dictionary.accepted("E\u0301lyse"));
  assert.ok(dictionary.accepted("Brindelune"));
  assert.ok(dictionary.accepted("Lys"));
  assert.equal(dictionary.correction("Brindelune"), null);
});

test("automatic name correction is limited to recognizable capitalized forms", () => {
  const dictionary = spellingVocabulary({
    words: ["Idefense"], names: ["Élyse Brindelune", "Idéfense", "Hélène", "Helène", "Anséric"],
    aliases: ["Aldebrand"],
  });
  assert.equal(dictionary.correction("Elyse"), "Élyse");
  assert.equal(dictionary.correction("ÉLYSE"), "Élyse");
  for (const word of ["elyse", "Élysa", "Idefense", "Helene", "Aldebrand"]) {
    assert.equal(dictionary.correction(word), null);
  }
});

test("native findings can correct part of a word without changing an elision or a protected name", () => {
  const source = "🦊 l’oiseu voit Élyse-Brindelune et Thaumique.";
  const dictionary = spellingVocabulary({ words: ["Thaumique"], names: ["Élyse-Brindelune"] });
  const range = word => ({ start: source.indexOf(word), end: source.indexOf(word) + word.length });
  const findings = ["Brindelune", "Thaumique", "oiseu"].map(range);
  const targets = spellingTargets(source, { prose: [{ start: 0, end: source.length }], findings }, dictionary);
  assert.deepEqual(targets, [{
    ...range("l’oiseu"), word: "l’oiseu", correction: null,
    issue: { ...range("oiseu"), word: "oiseu" },
  }]);
});
