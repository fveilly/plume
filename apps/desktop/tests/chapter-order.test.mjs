import assert from "node:assert/strict";
import test from "node:test";
import { chapterAfter, rowAfter } from "../frontend/chapter-order.mjs";

const chapters = ["a", "b", "c"].map(document_id => ({ document_id }));

test("a chapter that moves by one place is named by the chapter that follows it", () => {
  assert.equal(chapterAfter(chapters, "b", -1), "a");
  assert.equal(chapterAfter(chapters, "a", 1), "c");
  // Nothing follows the last place.
  assert.equal(chapterAfter(chapters, "b", 1), null);
});

test("a chapter stays within its list", () => {
  assert.equal(chapterAfter(chapters, "a", -1), undefined);
  assert.equal(chapterAfter(chapters, "c", 1), undefined);
  assert.equal(chapterAfter(chapters, "elsewhere", 1), undefined);
});

test("the arrows go through the rows and stop at both ends", () => {
  const rows = ["one", "scene", "two"];
  assert.equal(rowAfter(rows, "one", "ArrowDown"), "scene");
  assert.equal(rowAfter(rows, "one", "ArrowUp"), "one");
  assert.equal(rowAfter(rows, "two", "ArrowDown"), "two");
  assert.equal(rowAfter(rows, "scene", "Home"), "one");
  assert.equal(rowAfter(rows, "scene", "End"), "two");
  assert.equal(rowAfter(rows, "scene", "Enter"), undefined);
  assert.equal(rowAfter(rows, "elsewhere", "ArrowDown"), undefined);
});
