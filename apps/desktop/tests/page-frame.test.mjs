import assert from "node:assert/strict";
import test from "node:test";
import { chapterTitle, editorText, framed, insertFootnoteSource, pageFrame, updateSource, withTitle } from "../frontend/buffer.mjs";

const chapter = "\uFEFF# Au feu !\r\n\r\nLe bistrot.\r\n\r\nLa nuit.\r\n";

test("the page of a chapter leaves out its title, and the text keeps it", () => {
  const frame = pageFrame(chapter, { opens: true });
  assert.equal(frame.shown, "Le bistrot.\n\nLa nuit.\n");
  assert.equal(framed(frame, frame.shown), editorText(chapter));
  assert.equal(updateSource(chapter, framed(frame, "Le bistrot.\n\nLa pluie.\n")), chapter.replace("nuit", "pluie"));
});

test("only a first-level heading on the first line is a title", () => {
  for (const text of ["## Une scène\n\nTexte.\n", "Texte.\n\n# Plus loin\n", "#hashtag\n", "# \n\nTexte.\n", "    # du code\n", ""]) {
    assert.equal(chapterTitle(text), null, text);
    assert.equal(pageFrame(text, { opens: true }).shown, text);
  }
  assert.equal(chapterTitle("\n  # Le *quai* ##\nTexte.").text, "Le *quai*");
});

test("the page of a scene leaves out the empty lines around it", () => {
  const scene = "\n\n  Il pleut.\n\nEncore.\n \n\n";
  const frame = pageFrame(scene, { opens: false, isScene: true, isLast: false });
  assert.equal(frame.shown, "  Il pleut.\n\nEncore.");
  assert.equal(framed(frame, frame.shown), scene);
  // The whole chapter shows them.
  assert.equal(pageFrame(scene, { opens: true }).shown, scene);
  assert.equal(pageFrame("# Titre\n\nIl pleut.\n\n", { opens: true, isScene: true, isLast: false }).shown, "Il pleut.");
});

test("a first text stands apart from the title and from the next scene", () => {
  assert.equal(framed(pageFrame("# Titre", { opens: true }), "Il"), "# Titre\n\nIl");
  assert.equal(framed(pageFrame("# Titre\n", { opens: true }), "Il"), "# Titre\n\nIl");
  assert.equal(framed(pageFrame("# Titre\n\n", { opens: true, isScene: true, isLast: false }), "Il"), "# Titre\n\nIl\n\n");
  assert.equal(framed(pageFrame("# Titre", { opens: true }), ""), "# Titre");
});

test("a new title keeps the rest of the file, and none takes its empty lines away", () => {
  assert.equal(withTitle(chapter, "L'incendie"), chapter.replace("Au feu !", "L'incendie"));
  assert.equal(withTitle(chapter, ""), "\uFEFFLe bistrot.\r\n\r\nLa nuit.\r\n");
});

test("a note is defined before the empty lines that the page leaves out", () => {
  const scene = "Il pleut.\r\n\r\n";
  assert.equal(insertFootnoteSource(scene, 8, "[^1]", "\n\n[^1]: Note", 9), "Il pleut[^1].\r\n\r\n[^1]: Note\r\n\r\n");
});
