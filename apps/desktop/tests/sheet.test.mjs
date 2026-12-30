import assert from "node:assert/strict";
import test from "node:test";
import { createSheet, eventGroups, paragraphsOf, standingLines, traitLines, visitors } from "../frontend/sheet.mjs";
import { createStoryEditor } from "../frontend/sheet-edit.mjs";

const page = id => ({ kind: "entity", entity: { entity_id: id } });
const words = text => ({ kind: "text", text });
const row = (subject_id, predicate, value, since, more) => ({ id: `${since}-${predicate}`, subject_id, predicate, argument_key: null, value, believed_by: null, since, ...more });
const names = { p: "Passepartout", f: "Fogg", s: "Sac", b: "Babouches" };

test("what stands is grouped by kind, with what the person holds and knows", () => {
  const { lines, knows, believes } = standingLines([
    row("b", "holder", page("p"), "e4"),
    row("p", "knowledge", words("le pont cède"), "e3", { argument_key: "le pont cède" }),
    row("p", "relationship", page("f"), "e2"),
    row("s", "holder", page("p"), "e1"),
    row("p", "place", words("Suez"), "e1"),
    row("f", "condition", words("ruiné"), "e5", { believed_by: "p" }),
  ], "p", names);
  assert.deepEqual(lines.map(({ items }) => items.map(({ text }) => text)), [["Suez"], ["Babouches", "Sac"], ["Fogg"]]);
  assert.deepEqual(knows, [{ text: "le pont cède", since: "e3", change: "e3-knowledge" }]);
  assert.equal(believes.length, 1);
  assert.match(believes[0].text, /^Fogg · .* : ruiné$/u);
});

test("a place shows who is there, and an object who holds it", () => {
  const place = standingLines([row("p", "place", page("s"), "e1"), row("f", "place", page("s"), "e2")], "s", names).lines;
  assert.deepEqual(place.map(({ items }) => items.map(({ text }) => text)), [["Passepartout", "Fogg"]]);
  const object = standingLines([row("s", "holder", page("p"), "e1")], "s", names).lines;
  assert.deepEqual(object[0].items, [{ text: "Passepartout", since: "e1", change: "e1-holder" }]);
});

test("a place lists each visitor once, with every stay in story order", () => {
  const stay = (who, since) => ({ who, since, next: null });
  const stays = [stay("f", "e1"), stay("p", "e1"), stay("f", "e4")];
  assert.deepEqual(visitors(stays), [["f", [stays[0], stays[2]]], ["p", [stays[1]]]]);
  assert.deepEqual(visitors(), []);
});

test("the events of a page follow the story, chapter by chapter", () => {
  const event = (id, placed = true) => ({ id, placed });
  const at = document_id => ({ title: "", source: { document_id } });
  const groups = eventGroups({ events: [event("a"), event("b"), event("c"), event("d"), event("e", false)],
    passages: { a: at("one"), b: at("one"), c: at("two"), d: at("one"), e: at("one") } });
  assert.deepEqual(groups.map(({ placed, chapter, events }) => [placed, chapter, events.map(({ id }) => id)]),
    [[true, "one", ["a", "b"]], [true, "two", ["c"]], [true, "one", ["d"]], [false, null, ["e"]]]);
});

test("the text of a page keeps the paragraphs its author made", () => {
  const said = (text, sources = []) => ({ text, sources });
  const text = "Nora arrive. Elle hésite.\n\nElle repart.\n\nIl pleut.";
  const rows = paragraphsOf({ text, sentences: [said("Nora arrive.", ["a"]), said("Elle hésite.\n\nElle repart."), said("Il pleut.", ["b"])] });
  assert.deepEqual(rows, [[said("Nora arrive.", ["a"]), said("Elle hésite.")], [said("Elle repart.")], [said("Il pleut.", ["b"])]]);
  // The model joins its sentences with a space.
  assert.equal(paragraphsOf({ text: "Un. Deux.", sentences: [said("Un."), said("Deux.")] }).length, 1);
});

test("a line is taken away only while the author writes the page", () => {
  const element = (tag, textContent = "", className = "") => ({
    tag, textContent, className, dataset: {}, children: [], on: {}, attributes: {},
    append(...nodes) { this.children.push(...nodes); },
    replaceChildren(...nodes) { this.children = nodes; },
    querySelector() { return this.children.find(node => node.tag === "button"); },
    setAttribute(name, value) { this.attributes[name] = value; },
    toggleAttribute() {},
    addEventListener(name, work) { this.on[name] = work; },
    focus() {},
  });
  const all = nodes => nodes.flatMap(node => node?.children ? [node, ...all(node.children)] : []);
  const sheet = createSheet({ element, notify() {}, jump() {}, chapterTitle: () => "", call() { throw new Error("nothing is sent"); } });
  const role = row("p", "role", words("valet"), "e1");
  const data = { names, passages: { e1: { title: "Fogg débarque" } }, standing: [role], traits: [], events: [{ id: "e1", state: "occurred", placed: true, participants: ["f"], changes: [role] }],
    stays: [{ who: "f", since: "e1", at: "quai de Suez", next: null }, { who: "p", since: "e1", at: "quai de Suez", next: null }] };
  const marks = nodes => all(nodes).filter(node => node.className === "sheet-remove");

  const read = Object.values(sheet.drawArticle(data, "s", { name: "Suez", kind: "location" })).flat();
  assert.ok(all(read).some(node => node.textContent === "quai de Suez"));
  assert.deepEqual(marks([...read, ...sheet.drawStanding(data.standing, "p", data), ...sheet.drawEvents(data.events, "p", data).children]), []);

  // The same place stands at two visits. Nothing is sent before the page is saved.
  const editor = createStoryEditor({ element, pages: [], story: {} });
  const ofPlace = nodes => marks(nodes).filter(node => node.attributes["aria-label"].includes("quai de Suez"));
  const written = sheet.drawPage(data, "s", editor);
  assert.equal(ofPlace(written).length, 2);
  ofPlace(written)[0].on.click();
  assert.equal(ofPlace(written).length, 0);
  assert.equal(editor.dirty(), true);
  assert.deepEqual(editor.values().elsewhere, [{ place: "quai de Suez", page: "s" }]);
  all(written).find(node => node.className === "text-button" && node.attributes["aria-label"]?.includes("quai de Suez")).on.click();
  assert.equal(ofPlace(written).length, 2);
  assert.equal(editor.dirty(), false);
});

test("the traits of a page make one line for each kind", () => {
  const row = (id, predicate, text) => ({ id, predicate, value: { kind: "text", text } });
  assert.deepEqual(traitLines([row("1", "trade", "gymnaste"), row("2", "trade", "pompier"), row("3", "looks", "yeux bleus")]), [
    { name: "Trait-trade", items: [{ text: "gymnaste", id: "1", also: [] }, { text: "pompier", id: "2", also: [] }] },
    { name: "Trait-looks", items: [{ text: "yeux bleus", id: "3", also: [] }] },
  ]);
  assert.deepEqual(traitLines(), []);
});
