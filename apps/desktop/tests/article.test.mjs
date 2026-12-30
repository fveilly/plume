import assert from "node:assert/strict";
import test from "node:test";
import { historyParts, linkNames, plainTitle, presence, relationsOf } from "../frontend/article.mjs";

const names = { p: "Phileas Fogg", f: "Fix", c: "Consul", a: "Mrs. Aouda" };
const happens = (id, more) => ({ id, placed: true, state: "occurred", recalled: false, participants: ["p"], changes: [], ...more });
const told = rows => Object.fromEntries(rows.map(([id, document_id, title = id, start = 0]) => [id, { title, source: document_id && { document_id, byte_range: { start } } }]));

test("a title loses the marks of its slanted words, and nothing else", () => {
  assert.equal(plainTitle("Fogg achète l'_Henrietta_ et le **Mongolia**"), "Fogg achète l'Henrietta et le Mongolia");
  assert.equal(plainTitle("le code a_b_c vaut 2 * 3 * 4"), "le code a_b_c vaut 2 * 3 * 4");
});

test("the first mention of each other page is a link, as a whole word", () => {
  const seen = new Set();
  assert.deepEqual(linkNames("Fix suit Phileas Fogg. Fixe, Fix attend le consul", names, "p", seen),
    [{ text: "Fix", id: "f" }, " suit Phileas Fogg. Fixe, Fix attend le consul"]);
  assert.deepEqual(linkNames("Fix salue Mrs. Aouda", names, "p", seen), ["Fix salue ", { text: "Mrs. Aouda", id: "a" }]);
  assert.deepEqual(linkNames("Fix", {}, "p"), ["Fix"]);
});

test("a short page tells everything that happened, in one part", () => {
  const events = [happens("one"), happens("plan", { state: "planned" }), happens("lost", { placed: false }), happens("two")];
  const parts = historyParts({ events, passages: told([["one", "d1"], ["plan", "d1"], ["lost", "d1"], ["two", "d2"]]) }, "Phileas Fogg");
  assert.deepEqual(parts.map(({ events }) => events.map(({ id }) => id)), [["one", "two"]]);
  assert.deepEqual(historyParts({ events: [], passages: {} }, "Phileas Fogg"), []);
});

test("a long page keeps the events that matter most, part by part", () => {
  const change = predicate => [{ predicate, believed_by: null }];
  const events = [happens("memory", { recalled: true }),
    ...Array.from({ length: 40 }, (_, index) => happens(`e${index}`, index === 7 ? { changes: change("condition") } : {}))];
  const passages = told([["memory", "d0"], ...Array.from({ length: 40 }, (_, index) => [`e${index}`, `d${Math.floor(index / 10)}`, index === 9 ? "Fogg part" : "Le train roule"])]);
  const parts = historyParts({ events, passages }, "Phileas Fogg");
  assert.deepEqual(parts.map(({ before, chapters, events }) => [before, chapters, events.map(({ id }) => id)]), [
    [true, [], ["memory"]],
    [false, ["d0", "d1"], ["e0", "e1", "e7", "e9"]],
    [false, ["d2", "d3"], ["e20", "e21", "e22", "e23"]],
  ]);
  // A part never runs over two books of a saga.
  const books = historyParts({ events, passages }, "Phileas Fogg", chapter => chapter === "d0" ? "one" : "two");
  assert.deepEqual(books.slice(1).map(({ chapters }) => chapters), [["d0"], ["d1", "d2"], ["d3"]]);
});

test("relations name who shares the story, with the words of the book when it has some", () => {
  const linked = (value, more) => ({ subject_id: "p", predicate: "relationship", value, believed_by: null, ...more });
  const sheet = { names, standing: [linked({ kind: "text", text: "suspect de Fix" }), linked({ kind: "text", text: "Mrs. Aouda" }),
    linked({ kind: "entity", entity: { entity_id: "a" } }),
    linked({ kind: "text", text: "ami du Consul" }, { believed_by: "f" })],
  events: [happens("one", { participants: ["p", "f", "c"], recalled: true }), happens("two", { participants: ["p", "f"] }), happens("three", { participants: ["f", "c"] })] };
  assert.deepEqual(relationsOf(sheet, "p"), [
    { id: "f", says: ["suspect de Fix"], together: 2, since: "two" },
    { id: "a", says: [], together: 0, since: null },
  ]);
});

test("a page counts the chapters where it takes part, not those that look back on it", () => {
  const events = [happens("memory", { recalled: true }), happens("late"), happens("first"), happens("unplaced", { placed: false })];
  const passages = told([["memory", "d1"], ["late", "d2", "", 90], ["first", "d2", "", 10], ["unplaced", "d3"]]);
  assert.deepEqual(presence({ events, passages }, ["d1", "d2", "d3", "d4"]), { first: "first", present: 2, of: 4 });
  assert.deepEqual(presence({ events: [], passages: {} }, ["d1"]), { first: null, present: 0, of: 1 });
});
