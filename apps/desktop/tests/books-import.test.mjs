import assert from "node:assert/strict";
import test from "node:test";
import { answerFor, earlierPages, isReady, sortQuestions } from "../frontend/books-import.mjs";

const plan = {
  books: [{ id: "b1" }, { id: "b2" }, { id: "b3" }],
  pages: [{ id: "p1", book: "b1" }, { id: "p2", book: "b2" }, { id: "p3", book: "b3" }, { id: "p4", book: "b2" }],
  questions: [
    { id: "p2", choices: [{ id: "p1" }], answer: { kind: "same", id: "p1" } },
    { id: "p3", choices: [{ id: "p1" }, { id: "p2" }], answer: { kind: "open" } },
    { id: "p4", choices: [{ id: "p1" }], answer: { kind: "different" } },
  ],
};
const ids = questions => questions.map(({ id }) => id);

test("the author is asked only what Plume cannot tell", () => {
  const { doubts, found } = sortQuestions(plan, new Set());
  assert.deepEqual([ids(doubts), ids(found)], [["p3"], ["p2", "p4"]]);
  // An answered doubt stays where the author can change it.
  assert.deepEqual(ids(sortQuestions(plan, new Set(["p4"])).doubts), ["p3", "p4"]);
});

test("only a doubt keeps the books from coming in", () => {
  assert.equal(isReady(plan), false);
  const settled = { ...plan, questions: plan.questions.filter(({ id }) => id !== "p3") };
  assert.equal(isReady(settled), true);
  assert.equal(isReady({ books: [{ id: "b1" }], questions: [], pages: [] }), false);
  assert.deepEqual([answerFor("none"), answerFor("p1")], [null, "p1"]);
});

test("a page is joined to one of a book read before its own", () => {
  assert.deepEqual(ids(earlierPages(plan, "p3")), ["p1", "p2", "p4"]);
  assert.deepEqual(ids(earlierPages(plan, "p2")), ["p1"]);
  assert.deepEqual([earlierPages(plan, "p1"), earlierPages(plan, "gone")], [[], []]);
});
