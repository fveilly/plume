import assert from "node:assert/strict";
import test from "node:test";
import { chapterAfter } from "../frontend/chapter-order.mjs";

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
