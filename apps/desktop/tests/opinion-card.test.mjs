import test from "node:test";
import assert from "node:assert/strict";
import { shownVersions } from "../frontend/opinion-card.mjs";

const version = (kind, text) => ({ kind, text, note: "" });

test("a corrected version stands for the author's, whose exact words stay one click away", () => {
  const { shown, asWritten } = shownVersions([version("corrected", "Il se tut."), version("other", "Il fit silence."), version("yours", "Il se tue.")]);
  assert.deepEqual(shown.map(({ index, title }) => [index, title]), [[0, "opinion-version-corrected"], [1, "opinion-version-other"]]);
  assert.equal(asWritten.index, 2);
});

test("a version without a mistake is shown once, and several others are numbered", () => {
  const { shown, asWritten } = shownVersions([version("yours", "Un."), version("other", "Deux."), version("other", "Trois.")]);
  assert.equal(asWritten, undefined);
  assert.deepEqual(shown.map(({ title }) => title), ["opinion-version-yours", "opinion-version-other 1", "opinion-version-other 2"]);
});
