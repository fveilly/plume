import assert from "node:assert/strict";
import test from "node:test";
import { editorText, editingText } from "../frontend/buffer.mjs";
import { evidenceMatches, passageRange, wholeParagraphs } from "../frontend/stylist.mjs";

const first = "\uFEFFMaëlle attend. 🦊\r\n\r\n***\r\n\r\n";
const second = "🦉 Île île.\r\n";
const text = first + second;
const byteLength = value => new TextEncoder().encode(value).length;
const binding = { document_id: "document", revision_id: "revision", revision_sha256: "same-bytes" };
const chapter = { binding, text, scenes: [
  { id: "first", byte_range: { start: 0, end: byteLength(first) } },
  { id: "second", byte_range: { start: byteLength(first), end: byteLength(text) } },
] };
const source = { ...binding, byte_range: { start: byteLength(first + "🦉 "), end: byteLength(first + "🦉 Île île") } };

test("Stylist evidence selects the exact text at chapter and scene offsets", () => {
  for (const scene of [null, "second"]) {
    const range = passageRange(chapter, scene, source);
    assert.equal(editorText(editingText(chapter, scene)).slice(range.start, range.end), "Île île");
  }
  assert.equal(passageRange(chapter, "first", source), null);
});

test("correcting a finding on one word takes the whole paragraph, so no sentence is written twice", () => {
  const prose = "Un.\n\n***\n\nLe garde replia le billet\nsans répondre.  \n\n— Écoutez.\n";
  const cut = (from, to = from) => {
    const start = prose.indexOf(from);
    const range = wholeParagraphs(prose, { start, end: prose.indexOf(to) + to.length });
    return prose.slice(range.start, range.end);
  };
  assert.equal(cut("replia"), "Le garde replia le billet\nsans répondre.");
  assert.equal(cut("Un"), "Un.");
  assert.equal(cut("Écoutez"), "— Écoutez.");
  assert.equal(cut("billet", "Écoutez"), "Le garde replia le billet\nsans répondre.  \n\n— Écoutez.");
});

test("a byte-identical successor does not navigate a historical Stylist finding", () => {
  const successor = { ...chapter, binding: { ...binding, revision_id: "successor" } };
  assert.equal(evidenceMatches(successor, source), false);
  assert.equal(passageRange(successor, "second", source), null);
});
