import assert from "node:assert/strict";
import test from "node:test";
import { areMore, chapterWords, isForeign, joinToPrevious, moveChapter, namedChapters, openingTitle, splitAt } from "../frontend/book-file-import.mjs";

const heading = text => ({ kind: "heading", text });
const prose = words => ({ kind: "text", text: "…", words });
const blocks = [prose(4), heading("Un"), { kind: "other" }, heading("Le quai"), prose(10), { kind: "break" }, prose(5), heading("Deux"), prose(3)];
const chapters = [
  { start: 0, title: "", included: false },
  { start: 1, title: "Un — Le quai", included: true },
];

test("a chapter ends where the next one starts", () => {
  assert.deepEqual([chapterWords(chapters, 0, blocks), chapterWords(chapters, 1, blocks)], [4, 18]);
});

test("a chapter is split at a paragraph, and named by its headings", () => {
  assert.equal(openingTitle(blocks, 1), "Un — Le quai");
  const split = splitAt(chapters, blocks, 7);
  assert.deepEqual(split.map(({ start, title, included }) => [start, title, included]), [[0, "", false], [1, "Un — Le quai", true], [7, "Deux", true]]);
  assert.equal(splitAt(split, blocks, 6)[2].title, "");
  // A chapter that already starts there stays as it is.
  assert.equal(splitAt(split, blocks, 7), split);
  assert.equal(splitAt(split, blocks, 0), split);
});

test("a joined chapter keeps the first title and stays in the book", () => {
  assert.deepEqual(joinToPrevious(chapters, 1), [{ start: 0, title: "Un — Le quai", included: true }]);
  const split = splitAt(chapters, blocks, 7);
  assert.deepEqual(joinToPrevious(split, 2), chapters);
  assert.equal(joinToPrevious(chapters, 0), chapters);
});

test("a chapter that was moved keeps its text", () => {
  const split = splitAt(chapters, blocks, 7);
  const moved = moveChapter(split, 2, -1);
  assert.deepEqual(moved.map(({ start }) => start), [0, 7, 1]);
  assert.deepEqual(moved.map((_, index) => chapterWords(moved, index, blocks)), [4, 3, 15]);
  // Two chapters that do not follow each other in the file cannot be joined.
  assert.equal(joinToPrevious(moved, 1), moved);
  assert.equal(joinToPrevious(moved, 2), moved);
  assert.deepEqual(splitAt(moved, blocks, 4).map(({ start }) => start), [0, 7, 1, 4]);
  assert.equal(moveChapter(split, 0, -1), split);
});

test("a chapter without a title takes its number among those that are kept", () => {
  const all = [{ title: "", included: false }, { title: " Un ", included: true }, { title: " ", included: true }];
  assert.deepEqual(namedChapters(all, number => `Chapitre ${number}`).map(({ title }) => title), ["Chapitre 0", "Un", "Chapitre 2"]);
});

test("the author is told of another language, not of another region", () => {
  assert.equal(isForeign("en-US", "fr-FR"), true);
  assert.equal(isForeign("FR", "fr-CA"), false);
  assert.equal(isForeign(null, "fr-FR"), false);
  assert.equal(isForeign("und", "fr-FR"), false);
});

test("chapters that go on from others are told from a whole book", () => {
  const titles = (...names) => names.map(title => ({ title, included: true }));
  assert.ok(areMore(titles("Le retour")));
  // What is left out does not count.
  assert.ok(areMore([{ title: "Copyright", included: false }, ...titles("Le retour")]));
  for (const first of ["Chapitre 13", "13. Le retour", "Chapitre XIII — Le retour", "IX"]) {
    assert.ok(areMore(titles(first, "La suite")), first);
  }
  for (const first of ["Chapitre 1", "I", "Chapitre I", "Prologue", "", "Il revient", "Le DIVAN", "Le retour"]) {
    assert.ok(!areMore(titles(first, "La suite")), first);
  }
});
