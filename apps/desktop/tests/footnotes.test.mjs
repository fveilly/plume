import assert from "node:assert/strict";
import { test } from "node:test";
import { footnoteInsertion, noteRanges } from "../frontend/footnotes.mjs";
import { editorText, insertFootnoteSource } from "../frontend/buffer.mjs";

test("inserts a unique reference at the caret and selects the appended body", () => {
  const text = "Élan ✨.\n\nAutre paragraphe.\n";
  const offset = text.indexOf(".");
  const { label, edit } = footnoteInsertion(text, offset, "Précédent[^NOTE-1].", "Texte de la note");
  assert.equal(label, "note-2");
  const updated = text.slice(0, edit.from) + edit.value + text.slice(edit.to);
  assert.equal(updated, "Élan ✨[^note-2].\n\nAutre paragraphe.\n\n[^note-2]: Texte de la note\n\n");
  assert.equal(updated.slice(edit.start, edit.end), "Texte de la note");
});

test("adding at the final line still separates the reference and definition", () => {
  const { edit } = footnoteInsertion("Elan\n", 5, "", "Note");
  assert.equal(edit.value, "[^note-1]\n\n[^note-1]: Note\n\n");
});

test("translates exact UTF-8 note ranges for selection in the editor", () => {
  const text = "📚 [^note]: Élan";
  const prefix = Buffer.byteLength("📚 [^note]: ");
  const [note] = noteRanges(text, [{ label: "note", body: { start: prefix, end: Buffer.byteLength(text) } }]);
  assert.equal(text.slice(note.start, note.end), "Élan");
});

test("preserves the original BOM and mixed newline bytes around an insertion", () => {
  const text = "\uFEFFÉlan\r\nSuite\nFin\r\n";
  const before = editorText(text);
  const { reference, definition, edit } = footnoteInsertion(before, 4, "", "Note");
  const result = insertFootnoteSource(text, edit.from, reference, definition);
  assert.equal(result, "\uFEFFÉlan[^note-1]\r\nSuite\nFin\r\n\r\n[^note-1]: Note\r\n\r\n");
  assert.equal(editorText(result), before.slice(0, edit.from) + edit.value);
});
