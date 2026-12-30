import assert from "node:assert/strict";
import test from "node:test";
import { canCorrect, createStoryDraft, sheetRows } from "../frontend/sheet-edit.mjs";

const page = id => ({ kind: "entity", entity: { entity_id: id } });
const words = text => ({ kind: "text", text });
const place = { id: "c1", subject_id: "p", predicate: "place", argument_key: null, value: words("Suez"), believed_by: null };
const holder = { id: "c2", subject_id: "s", predicate: "holder", argument_key: null, value: page("p"), believed_by: null };
const theft = { id: "e1", revision: "r1", participants: ["p", "f"], changes: [holder] };
const sheet = more => ({ standing: [{ ...place, since: "e0" }], events: [theft], passages: { e1: { title: "Vol du sac", source: {} } }, ...more });

test("only what differs from the story is sent", () => {
  const draft = createStoryDraft();
  assert.equal(draft.dirty(), false);
  draft.setValue(place, "  Port   Saïd ");
  draft.setValue(holder, "f");
  const event = draft.event(theft, "Vol du sac");
  assert.equal(draft.valueOf("c1"), "Port Saïd");
  assert.deepEqual(draft.values(), { events: [], changes: [
    { id: "c1", value: { kind: "text", text: "Port Saïd" } }, { id: "c2", value: { kind: "page", id: "f" } }] });

  // Typing the same words again, or nothing, leaves the line as it was.
  draft.setValue(place, " Suez ");
  draft.setValue(holder, "p");
  event.participants = ["f", "p"];
  event.title = "";
  assert.equal(draft.dirty(), false);

  draft.remove(place);
  event.title = " Le sac disparaît ";
  event.participants = ["f"];
  assert.deepEqual(draft.values(), { events: [{ id: "e1", revision: "r1", title: "Le sac disparaît", participants: ["f"] }], changes: [{ id: "c1", value: null }] });
  draft.restore("c1");
  assert.deepEqual(draft.values().changes, []);
});

test("a sheet read again keeps the corrections, and says which line has gone", () => {
  const draft = createStoryDraft();
  draft.setValue(place, "Aden");
  draft.event(theft, "Vol du sac").title = "Le sac disparaît";
  // The event moved in the story: its words are still those the author corrected.
  assert.deepEqual(draft.follow(sheet({ events: [{ ...theft, revision: "r2" }] })), []);
  assert.equal(draft.values().events[0].revision, "r2");

  const lost = draft.follow(sheet({ standing: [], events: [] }));
  assert.deepEqual(lost.map(({ title, value }) => title ?? value), ["Aden", "Le sac disparaît"]);
  assert.equal(draft.dirty(), true);
  for (const { drop } of lost) drop();
  assert.equal(draft.dirty(), false);
});

test("a line is corrected only where its passage still reads the same", () => {
  const rows = sheetRows(sheet());
  assert.equal(rows.get("c2").since, "e1");
  assert.equal(canCorrect(rows.get("c2"), sheet().passages), true);
  assert.equal(canCorrect(rows.get("c1"), sheet().passages), false);
  assert.equal(canCorrect({ ...rows.get("c2"), value: { kind: "unknown" } }, sheet().passages), false);
});

test("a trait is corrected in its passage, or where the author wrote it", () => {
  const trait = (id, written) => ({ id, subject_id: "p", predicate: "looks", value: { kind: "text", text: "yeux bleus" }, written });
  const rows = sheetRows({ traits: [trait("t", false), trait("w", true)], standing: [], events: [] });
  assert.equal(canCorrect(rows.get("t"), { t: { title: "les yeux bleus", source: {} } }), true);
  assert.equal(canCorrect(rows.get("t"), { t: { title: "les yeux bleus", source: null } }), false);
  assert.equal(canCorrect(rows.get("w"), {}), true);
});
