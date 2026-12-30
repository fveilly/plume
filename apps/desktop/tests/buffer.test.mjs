import assert from "node:assert/strict";
import test from "node:test";
import { draftChapterText, editingText, editorRange, editorText, updateSource } from "../frontend/buffer.mjs";

test("the editor preserves an existing BOM and mixed newline bytes around an edit", () => {
  const source = "\uFEFF# Quai\r\n\r\nMaëlle attend.\n\nDernier mot.\r";
  assert.equal(updateSource(source, editorText(source)), source);
  assert.equal(updateSource(source, editorText(source).replace("attend", "relit")), source.replace("attend", "relit"));
  assert.equal(updateSource(source, editorText(source).replace("# Quai\n", "# Quai\nUne ligne\n")),
    source.replace("# Quai\r\n", "# Quai\r\nUne ligne\r\n"));
});

test("the selected scene buffer excludes its neighbours and preserves Unicode and CRLF", () => {
  const prefix = "\uFEFFMaëlle 🌕\r\n\r\n***\r\n";
  const scene = "\r\nL’été.\r\n\r\n";
  const suffix = "***\r\n\r\nLa nuit.\r\n";
  const bytes = new TextEncoder();
  const start = bytes.encode(prefix).length;
  const end = bytes.encode(prefix + scene).length;
  const chapter = { text: prefix + scene + suffix, scenes: [{ id: "second", byte_range: { start, end } }] };
  assert.equal(editingText(chapter, null), chapter.text);
  const scoped = editingText(chapter, "second");
  assert.equal(scoped, scene);
  assert.equal(updateSource(scoped, "111\nL’été.\n\n"), "111\r\nL’été.\r\n\r\n");
  assert.equal(draftChapterText(chapter, "second", "\r\nL’été commence.\r\n\r\n"),
    editorText(prefix) + "\nL’été commence.\n\n" + editorText(suffix));
  assert.throws(() => editingText(chapter, "missing"), /scene-changed/);
});

test("adjacent standalone CR and LF still display as separate breaks after deleting text between them", () => {
  const edited = updateSource("A\rB\nC", "A\n\nC");
  assert.equal(edited, "A\r\r\nC");
  assert.equal(editorText(edited), "A\n\nC");
});

test("evidence jumps select the exact UTF-16 passage after a BOM, CRLF and an emoji", () => {
  const prefix = "\uFEFFMaëlle 🌕\r\n\r\n";
  const evidence = "Prisme bleu 🦊";
  const chapter = prefix + evidence + ".\r\n";
  const bytes = new TextEncoder();
  const selected = editorRange(chapter, {
    start: bytes.encode(prefix).length,
    end: bytes.encode(prefix + evidence).length,
  });
  assert.equal(editorText(chapter).slice(selected.start, selected.end), evidence);
});
