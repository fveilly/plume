import assert from "node:assert/strict";
import test from "node:test";
import { asTold, bandsOf, canMove, dateText, placeAt, placeGroups, placeText, plansUnder, rowsOf, storylineChange, stretchesOf } from "../frontend/storyline.mjs";
import { scenePlaces } from "../frontend/timeline.mjs";

test("a slot between the events shown names neighbours on the whole line", () => {
  const line = ["a", "b", "c", "d"];
  assert.deepEqual(placeAt(line, line, 2), { after: "b", before: "c" });
  assert.deepEqual(placeAt(line, line, 0), { after: null, before: "a" });
  assert.deepEqual(placeAt(line, line, 4), { after: "d", before: null });
  // One character's events hide "b" and "a": the place stays beside what the author sees.
  assert.deepEqual(placeAt(line, ["c", "d"], 0), { after: "b", before: "c" });
  assert.deepEqual(placeAt(line, ["a", "d"], 1), { after: "a", before: "b" });
  assert.deepEqual(placeAt(line, [], 0), { after: "d", before: null });
  assert.deepEqual(placeAt([], [], 0), { after: null, before: null });
});

test("each person has a row, and neighbours of one scene share a heading", () => {
  const event = (scene_id, ...participants) => ({ scene_id, participants });
  const events = [event("s1", "nora"), event("s1", "ann", "nora"), event("s2"), event("s1", "ann", "nora")];
  assert.deepEqual(rowsOf(events, { ann: "Ann", nora: "Nora" }),
    [{ id: "nora", name: "Nora", columns: [0, 1, 3] }, { id: "ann", name: "Ann", columns: [1, 3] }]);
  assert.deepEqual(bandsOf(events, id => id.toUpperCase()).map(({ name, column, span }) => [name, column, span]),
    [["S1", 0, 2], ["S2", 2, 1], ["S1", 3, 1]]);
});

test("a place and a change read as sentences", () => {
  const titles = new Map([["a", "Bell"], ["b", "Ferry"]]);
  assert.equal(placeText({ after: "a", before: "b" }, titles), "storyline-after « Bell », storyline-before « Ferry »");
  assert.equal(placeText({ after: null, before: "b" }, titles), "storyline-before « Ferry »");
  assert.equal(placeText(null, titles), "storyline-no-place");
  const names = { r: "Register", n: "Nora", a: "Ann" };
  assert.equal(storylineChange({ subject_id: "r", predicate: "holder", argument_key: null, value: { kind: "entity", entity: { entity_id: "n" } }, believed_by: "a" }, names),
    "Register · analysis-change-holder : Nora (storyline-believed-by Ann)");
  assert.equal(storylineChange({ subject_id: "n", predicate: "knowledge", argument_key: "the code", value: { kind: "text", text: "the code" }, believed_by: null }, names),
    "Nora · analysis-change-knowledge : the code");
});

test("the overview has one column per run of a chapter, and marks what is told elsewhere", () => {
  const events = [1, 1, 5, 2, 2, 3].map((chapter, id) => ({ id, chapter }));
  const stretches = stretchesOf(events, event => event.chapter);
  assert.deepEqual(stretches.map(({ chapter, events: items, aside }) => [chapter, items.length, aside]),
    [[1, 2, false], [5, 1, true], [2, 2, false], [3, 1, false]]);
  assert.deepEqual(stretchesOf([], event => event.chapter), []);
});

test("the order of the book follows the scenes, then their passages", () => {
  const event = (id, scene, start) => ({ id, scene, evidence: start === undefined ? [] : [{ byte_range: { start } }] });
  const line = [event("late", 2, 5), event("second", 1, 40), event("first", 1, 3)];
  const ranks = { rank: item => item.scene };
  assert.deepEqual(asTold(line, ranks.rank).map(({ id }) => id), ["first", "second", "late"]);
  // A plan stands under the event told just before it, or at the start.
  const under = plansUnder(line, [event("plan", 1, 20), event("vow", 0, 1)], ranks.rank);
  assert.deepEqual([...under].map(([id, items]) => [id, items.map(item => item.id)]), [[null, ["vow"]], ["first", ["plan"]]]);
});

test("a date shows its year only when the text gives one", () => {
  assert.match(dateText({ year: null, month: 12, day: 17 }), /^(?!.*2000).*17/);
  assert.match(dateText({ year: 1872, month: 2, day: 29 }), /1872/);
});

test("plans and events without their passage do not move", () => {
  assert.equal(canMove({ state: "occurred", evidence: [{}] }), true);
  assert.equal(canMove({ state: "planned", evidence: [{}] }), false);
  assert.equal(canMove({ state: "uncertain", evidence: [] }), false);
});

test("a saga numbers chapters in each book and ranks them by the order of the story", () => {
  const books = [{ id: "one", title: "Tide", story_place: 2 }, { id: "two", title: "Before", story_place: 1 }];
  const scene = (scene_id, chapter) => ({ at: { scene_id }, chapter });
  const scenes = [scene("a", "Tide/01.md"), scene("b", "Tide/02.md"), scene("c", "Before/01.md"), scene("d", "Before/01.md")];
  const places = scenePlaces(scenes, file => books.find(({ title }) => file.startsWith(title)));
  const told = id => { const { index, chapter } = places.get(id); return [index, chapter.number, chapter.rank, chapter.book.id]; };
  assert.deepEqual(["a", "b", "c", "d"].map(told), [[0, 1, 2, "one"], [1, 2, 3, "one"], [2, 1, 1, "two"], [3, 1, 1, "two"]]);
  const single = scenePlaces([scene("a", "01.md"), scene("b", "02.md")]);
  assert.deepEqual([...single.values()].map(({ chapter }) => [chapter.number, chapter.rank, chapter.book]), [[1, 1, null], [2, 2, null]]);
});

test("events of a saga are grouped by book, and a plan stays in its own", () => {
  const event = (id, book, scene) => ({ id, title: id.toUpperCase(), book, scene, evidence: [{ byte_range: { start: 0 } }] });
  const line = [event("c", "Before", 3), event("a", "Tide", 1), event("d", "Before", 4)];
  const bookOf = item => item.book;
  assert.deepEqual(placeGroups(line, bookOf).map(({ book, events }) => [book, events.map(({ title, value }) => [title, value])]),
    [["Before", [["C", 1]]], ["Tide", [["A", 2]]], ["Before", [["D", 3]]]]);
  // The first page of the second book follows the last of the first, but not its events.
  const plan = event("p", "Before", 2);
  assert.deepEqual([...plansUnder(line, [plan], item => item.scene, bookOf).keys()], ["c"]);
});
