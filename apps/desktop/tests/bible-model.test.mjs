import assert from "node:assert/strict";
import test from "node:test";
import { analysisState, betweenStates, createTrail, filterRows, findPages, groupsOf, markAfter, marksOf, measureOf, notesAbout, peopleHere, recentPages, shadeOf, sortRows } from "../frontend/bible-model.mjs";

const row = (id, kind, more) => ({ id, name: id, kind, written: false, mentions: 0, chapters: 0, ...more });
const ids = rows => rows.map(({ id }) => id);
const book = count => Array.from({ length: count }, (_, index) => ({ id: `c${index}`, state: "read" }));

test("each page is in one group, and a category of the author comes after the kinds", () => {
  const rows = [row("épée", "object"), row("Alix", "character"), row("Nacre", "object"), row("Mer", "courant"), row("Quai", "location")];
  const view = { categories: [{ id: "k1", name: "Créatures" }, { id: "k2", name: "Vide" }], members: { Nacre: "k1", Alix: "gone" } };
  assert.deepEqual(groupsOf(rows, view).map(group => [group.id, ids(group.rows)]),
    [["character", ["Alix"]], ["location", ["Quai"]], ["object", ["épée"]], ["courant", ["Mer"]], ["k1", ["Nacre"]], ["k2", []]]);
  assert.equal(groupsOf(rows).flatMap(({ rows }) => rows).length, rows.length);
});

test("the list follows the presence in the book or the names, and keeps to what is asked", () => {
  const rows = [row("Zoé", "character", { rank: 1, chapters: 2 }), row("Éloi", "character", { rank: 2, chapters: 9, written: true }), row("Basile", "character", { rank: 0, chapters: 7, here: [1, 0, 0] }), row("Lou", "character")];
  assert.deepEqual(ids(sortRows(rows)), ["Basile", "Zoé", "Éloi", "Lou"]);
  assert.deepEqual(ids(sortRows(rows, "name")), ["Basile", "Éloi", "Lou", "Zoé"]);
  assert.deepEqual(ids(sortRows([row("Zoé", "character"), row("Alix", "character")])), ["Alix", "Zoé"]);
  assert.deepEqual(ids(filterRows(rows, "here")), ["Basile"]);
  assert.deepEqual(ids(filterRows(rows, "written")), ["Éloi"]);
  assert.equal(filterRows(rows, "unwritten").length, 3);
});

test("a search needs no accent, says which name led to a page, and leaves two namesakes open", () => {
  const rows = [row("Éloi", "character"), row("Basile", "character", { aliases: ["Le facteur"] }), row("Lou", "character", { aliases: ["L. M."] }), row("Lou Martin", "character", { aliases: ["L. M."] })];
  assert.deepEqual(ids(findPages(rows, "eloi").rows), ["Éloi"]);
  const alias = findPages(rows, "FACTEUR");
  assert.deepEqual([ids(alias.rows), alias.by.get("Basile")], [["Basile"], "Le facteur"]);
  assert.deepEqual(ids(findPages(rows, "l. m.").same), ["Lou", "Lou Martin"]);
  // The exact name comes first, and is not alone in the list.
  assert.deepEqual([ids(findPages(rows, "lou").rows), ids(findPages(rows, "lou").same)], [["Lou", "Lou Martin"], ["Lou"]]);
  assert.deepEqual(findPages(rows, "nobody").rows, []);
  assert.equal(findPages(rows, "  ").rows.length, 4);
});

test("a strip counts what is on record and never makes a count up", () => {
  assert.equal(measureOf([[0, 2, 1, 0]]), "mentions");
  assert.equal(measureOf([[0, 0, 1, 1]]), "events");
  assert.equal(measureOf([]), null);
  const marks = marksOf([[1, 2, 1, 0]], [{ id: "a", state: "read" }, { id: "b", state: "read" }, { id: "c", state: "changed" }]);
  assert.deepEqual(marks.map(({ mentions, events, parts, isUnread }) => [mentions, events, parts, isUnread]), [[0, 0, 0, false], [2, 1, 0, false], [0, 0, 0, true]]);
  assert.equal(shadeOf(marks[0], "mentions"), 0);
});

test("a long book is cut into neighbours that stay inside their volume and lose no chapter", () => {
  const chapters = book(250);
  const volume = id => Number(id.slice(1)) < 90 ? "one" : Number(id.slice(1)) < 97 ? "two" : "three";
  const marks = marksOf([[0, 3, 0, 0], [89, 1, 0, 0], [90, 5, 0, 0], [249, 1, 1, 1]], chapters, volume);
  assert.ok(marks.length <= 62, String(marks.length));
  assert.deepEqual(marks.flatMap(mark => mark.chapters), chapters.map((_, index) => index));
  for (const mark of marks) assert.equal(new Set(mark.chapters.map(index => volume(`c${index}`))).size, 1);
  assert.deepEqual(marks.filter(mark => mark.isFirst).map(mark => mark.chapters[0]), [0, 90, 97]);
  assert.equal(marks.reduce((total, mark) => total + mark.mentions, 0), 10);
  assert.equal(marksOf([], book(37)).length, 37);
  assert.equal(marksOf([], []).length, 0);
});

test("the shade is the same for every page, and the mean of the chapters a mark stands for", () => {
  const shade = (mentions, chapters = 1) => shadeOf({ mentions, chapters: Array(chapters) }, "mentions");
  assert.deepEqual([0, 1, 2, 3, 4, 9, 10, 400].map(count => shade(count)), [0, 40, 58, 58, 78, 78, 100, 100]);
  assert.deepEqual([shade(1, 7), shade(14, 7)], [40, 58]);
});

test("the arrows walk along a strip without leaving it", () => {
  assert.deepEqual([markAfter("ArrowRight", 0, 3), markAfter("ArrowRight", 2, 3), markAfter("ArrowLeft", 0, 3), markAfter("End", 0, 3), markAfter("Home", 2, 3), markAfter("a", 1, 3)], [1, 2, 0, 2, 0, null]);
});

test("someone who is named is not someone who is there", () => {
  const { part, named, told } = peopleHere([row("Basile", "character", { here: [2, 1, 0] }), row("Alix", "character", { here: [1, 2, 2] }), row("Lou", "character"), row("Cloche", "object", { here: [0, 1, 0] })]);
  assert.deepEqual([ids(part), ids(named), ids(told)], [["Alix"], ["Basile"], ["Cloche"]]);
});

test("a note about two pages shows on both and counts once", () => {
  const link = id => ({ kind: "page", id });
  const { pages, all } = notesAbout({
    notes: [{ id: "n1", state: "open" }, { id: "n2", state: "open" }, { id: "n3", state: "archived" }, { id: "n4", state: "open" }],
    shelves: { notes: { n1: { links: [link("a"), link("b"), link("a")] }, n2: { links: [link("b"), { kind: "note", id: "n1" }] }, n3: { links: [link("a")] } } } });
  const moved = notesAbout({ notes: [{ id: "n1", state: "open" }], shelves: { notes: { n1: { links: [link("gone"), link("a")] } } } }, { gone: "a" });
  assert.deepEqual([[...moved.pages.keys()], ids(moved.pages.get("a"))], [["a"], ["n1"]]);
  assert.deepEqual([ids(all), ids(pages.get("a")), ids(pages.get("b"))], [["n1", "n2"], ["n1"], ["n1", "n2"]]);
});

test("the bible says it is current only once everything was read", () => {
  const id = values => analysisState(values)?.id ?? null;
  assert.equal(id({}), null);
  assert.equal(id({ scenes: 3, unread: 3, pending: 3 }), "never");
  assert.equal(id({ scenes: 3, unread: 1, pending: 2 }), "stale");
  assert.equal(id({ scenes: 3 }), "current");
  assert.equal(id({ scenes: 3, pending: 1, ended: "stopped" }), "stopped");
  assert.equal(id({ scenes: 3, pending: 1, ended: "failed" }), "incomplete");
  assert.deepEqual(analysisState({ running: { read: 3, total: 3, stopping: false }, scenes: 3 }), { id: "running", count: 3, total: 3 });
  assert.equal(id({ running: { read: 0, total: 3, stopping: true }, scenes: 3 }), "stopping");
});

test("the way back gives each place as it was left, and a new page closes the way forward", () => {
  const trail = createTrail(2);
  assert.equal(trail.back("x"), null);
  trail.leave("one"); trail.leave("two");
  assert.equal(trail.back("three"), "two");
  assert.equal(trail.back("two"), "one");
  assert.equal(trail.forward("one"), "two");
  trail.leave("two");
  assert.equal(trail.canForward, false);
  trail.leave("four");
  assert.equal(trail.back("five"), "four");
  trail.clear();
  assert.deepEqual([trail.canBack, trail.canForward], [false, false]);
  assert.deepEqual(recentPages(["a", "b", "c"], "b", 3), ["b", "a", "c"]);
});

test("two moments of a page show what moved apart from what stayed", () => {
  const line = (key, text, since) => ({ key, name: key, text, since });
  const rows = betweenStates([line("place", "Suez", "e1"), line("holds", "Sac", "e1")], [line("place", "Suez", "e3"), line("holds", "Sac", "e1"), line("holds", "Clé", "e4"), line("knows", "la vente", "e5")]);
  assert.deepEqual(rows.map(({ key, before, after, isSame }) => [key, before.length, after.length, isSame]), [["place", 1, 1, true], ["holds", 1, 2, false], ["knows", 0, 1, false]]);
});
