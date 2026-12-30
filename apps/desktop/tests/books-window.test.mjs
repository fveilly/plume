import assert from "node:assert/strict";
import test from "node:test";
import { volumeSizes } from "../frontend/books-window.mjs";

const chapters = [
  { document_id: "c1", book: "b1" }, { document_id: "c2", book: "b1" }, { document_id: "c3", book: "b2" },
];
const statistics = { chapters: [["c1", 10], ["c2", 5], ["c3", 7]].map(([document_id, words]) => ({ document_id, text: { words } })) };

test("each volume counts its own chapters and words", () => {
  const sizes = volumeSizes({ chapters }, statistics);
  assert.deepEqual([...sizes], [["b1", { chapters: 2, words: 15 }], ["b2", { chapters: 1, words: 7 }]]);
  // The chapters are known before the words are counted.
  assert.deepEqual(volumeSizes({ chapters }, null).get("b1"), { chapters: 2, words: 0 });
});

test("a project with one book is counted whole", () => {
  const single = chapters.map(({ document_id }) => ({ document_id }));
  assert.deepEqual(volumeSizes({ chapters: single }, statistics).get(null), { chapters: 3, words: 22 });
});
