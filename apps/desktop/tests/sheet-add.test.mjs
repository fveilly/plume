import assert from "node:assert/strict";
import test from "node:test";
import { changeOf, createAdditions, likelyPassage, linesFor, traitsFor } from "../frontend/sheet-add.mjs";

const names = { p: "Passepartout", s: "Suez" };

test("each line of a page is said about the right thing", () => {
  const change = (line, value, id = "p") => changeOf({ line, value, event: "e" }, id, names);
  const text = words => ({ kind: "text", text: words });
  assert.deepEqual(change("condition", "  ivre  mort "), { event_id: "e", subject: "p", kind: "condition", value: text("ivre mort"), believed_by: null });
  assert.deepEqual(change("holds", "sac"), { event_id: "e", subject: "sac", kind: "holder", value: { kind: "page", id: "p" }, believed_by: null });
  assert.deepEqual(change("holder", "p", "sac"), { event_id: "e", subject: "sac", kind: "holder", value: { kind: "page", id: "p" }, believed_by: null });
  assert.deepEqual(change("here", "p", "s"), { event_id: "e", subject: "p", kind: "place", value: text("Suez"), believed_by: null });
  assert.deepEqual(change("belief", "le pont tient"), { event_id: "e", subject: "p", kind: "knowledge", value: text("le pont tient"), believed_by: "p" });
  assert.ok(linesFor("ship").includes("place"));
});

test("the paragraph closest to the title is suggested", () => {
  const quotes = ["Il pleut.", "Passepartout perd ses souliers dans la pagode.", "Passepartout court."];
  assert.equal(likelyPassage("Passepartout laisse ses souliers", quotes), 1);
  assert.equal(likelyPassage("", quotes), 0);
  assert.equal(likelyPassage("Fuite", []), 0);
});

test("only what is filled in is sent, and an event waits for its passage", () => {
  const added = createAdditions();
  const event = added.addEvent({ key: "k", title: "", participants: ["p"], state: "planned", place: { kind: "start" }, anchor: null });
  const line = added.addChange({ line: "place", value: " ", event: "k" });
  assert.equal(added.dirty(), false);
  event.title = " Le  départ ";
  line.value = "Suez";
  assert.throws(() => added.values("p", names, "passage"), /passage/);
  event.anchor = { quote: "Il part." };
  const sent = added.values("p", names, "passage");
  // A plan has no place in the story yet.
  assert.deepEqual(sent.added_events, [{ key: "k", anchor: event.anchor, title: "Le départ", state: "planned", participants: ["p"], place: { kind: "unknown" } }]);
  assert.equal(sent.added_changes[0].event_id, "k");
  assert.deepEqual(added.lost([]), []);
  const other = added.addChange({ line: "place", value: "Aden", event: "e1" });
  assert.deepEqual(added.lost(["e2"]), [other]);
  added.drop(event);
  assert.deepEqual(added.changes(), [other]);
});

test("a trait needs no event, and only a filled one is sent", () => {
  const added = createAdditions();
  const age = added.addTrait({ kind: "age", value: " " });
  assert.equal(added.dirty(), false);
  age.value = " trente  ans ";
  assert.equal(added.dirty(), true);
  assert.deepEqual(added.values("p", names, "passage").added_traits, [{ subject: "p", kind: "age", value: "trente ans" }]);
  added.drop(age);
  assert.deepEqual(added.traits(), []);
  assert.ok(!traitsFor("location").includes("family"));
  assert.ok(traitsFor("ship").includes("nature"));
});
