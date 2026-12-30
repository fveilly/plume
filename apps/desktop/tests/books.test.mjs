import assert from "node:assert/strict";
import test from "node:test";
import { bookOf, chaptersOf, isSaga, openBook, placeTitle, shortName, storyBooks } from "../frontend/books.mjs";
import { researchCeiling } from "../frontend/research-activity.mjs";

const saga = {
  books: [{ id: "b1", title: "L'arrivée" }, { id: "b2", title: "La crue" }, { id: "b3", title: "Le large" }],
  chapters: [
    { document_id: "c1", book: "b1", file_name: "L'arrivée/01.md" },
    { document_id: "c2", book: "b2", file_name: "La crue/01.md" },
    { document_id: "c3", book: "b2", file_name: "La crue/02.md" },
  ],
};
const single = { chapters: [{ document_id: "c1", file_name: "01.md" }] };
const title = file => shortName(file).replace(/\.md$/u, "");

test("a chapter belongs to its book and a single book has no list", () => {
  assert.equal(isSaga(saga), true);
  assert.equal(isSaga(single), false);
  assert.deepEqual(chaptersOf(saga, "b2").map(chapter => chapter.document_id), ["c2", "c3"]);
  assert.deepEqual(chaptersOf(saga, "b3"), []);
  assert.deepEqual(chaptersOf(single, null), single.chapters);
  assert.deepEqual(chaptersOf(null, null), []);
});

test("a project with one book in its list looks like any other", () => {
  const project = { books: [{ id: "b1", title: "Tome 1" }], chapters: [{ document_id: "c1", book: "b1", file_name: "Tome 1/01.md" }] };
  assert.equal(isSaga(project), false);
  assert.equal(placeTitle(project, "Tome 1/01.md", title), "01");
  // Its chapters still belong to that book.
  assert.equal(openBook(project, "c1", null), "b1");
  assert.deepEqual(chaptersOf(project, "b1"), project.chapters);
});

test("the open book follows the open chapter, then the author's choice", () => {
  assert.equal(openBook(saga, "c3", "b1"), "b2");
  assert.equal(openBook(saga, undefined, "b3"), "b3");
  assert.equal(openBook(saga, undefined, "removed"), "b1");
  assert.equal(openBook(single, "c1", null), null);
});

test("lists of the whole saga name the book before the chapter", () => {
  assert.equal(placeTitle(saga, "La crue/01.md", title), "La crue · 01");
  assert.equal(placeTitle(saga, "La crue/removed.md", title), "removed");
  assert.equal(placeTitle(single, "01.md", title), "01");
});

test("the approval line names the other books, never the open one", () => {
  const plan = { rounds: 1, input_ceiling: 1, output_ceiling: 1, books: [{ id: "b1", title: "L'arrivée" }, { id: "b2", title: "La crue", open: true }] };
  assert.match(researchCeiling(plan), /L'arrivée$/u);
  assert.doesNotMatch(researchCeiling(plan), /La crue/u);
});

test("the books have an order in the story beside the reading order", () => {
  const places = [2, 3, 1];
  const project = { ...saga, books: saga.books.map((book, index) => ({ ...book, story_place: places[index] })) };
  assert.deepEqual(storyBooks(project).map(({ id }) => id), ["b3", "b1", "b2"]);
  assert.deepEqual(project.books.map(({ id }) => id), ["b1", "b2", "b3"]);
  assert.deepEqual([storyBooks(single), storyBooks(null)], [[], []]);
  assert.equal(bookOf(project, "La crue/02.md").id, "b2");
  assert.equal(bookOf(single, "01.md"), null);
});
