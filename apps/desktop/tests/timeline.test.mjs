import assert from "node:assert/strict";
import test from "node:test";
import { eventNotes, outcomeLines, statementText } from "../frontend/timeline.mjs";

const titles = new Map([["left", "The ferry leaves"], ["docked", "The ferry docks"]]);

test("a contradiction reads as the dates and delays the author approved", () => {
  const order = gap => statementText({ kind: "order", before: "left", after: "docked", gap }, titles);
  const time = value => statementText({ kind: "time", event_id: "left", time: value }, titles);
  assert.equal(time({ kind: "exact", tick: 2 }), "The ferry leaves · 2");
  assert.equal(time({ kind: "approximate", earliest: 2, latest: 4 }), "The ferry leaves · ≈ 2–4");
  assert.equal(order(undefined), "The ferry leaves · timeline-before The ferry docks");
  assert.equal(order({ at_least: 3, at_most: 3 }), "The ferry leaves · timeline-before The ferry docks · timeline-gap 3");
  assert.equal(order({ at_least: 3, at_most: null }), "The ferry leaves · timeline-before The ferry docks · timeline-gap ≥ 3");
  assert.equal(order({ at_least: null, at_most: 5 }), "The ferry leaves · timeline-before The ferry docks · timeline-gap ≤ 5");
});

test("an event shows its possible start and what the check could not trust", () => {
  const chronology = {
    windows: [{ event_id: "docked", earliest: 5, latest: 7, estimated: true }],
    unchecked: [
      { event_id: "left", linked_event_id: "docked", reason: "earlier_version" },
      { event_id: "left", reason: "passage_changed" },
      { event_id: "docked", reason: "planned" },
    ],
  };
  assert.deepEqual(eventNotes(chronology, "docked", titles), ["timeline-window 5–7 · timeline-estimate"]);
  assert.deepEqual(eventNotes(chronology, "left", titles), ["timeline-before The ferry docks · timeline-earlier-version", "timeline-passage-changed"]);
  assert.deepEqual(eventNotes(null, "left", titles), []);
});

test("a character's state shows the value, its span in the story and what stays open", () => {
  const text = value => ({ kind: "text", text: value });
  assert.deepEqual(outcomeLines({ resolution: "resolved", value: text("wet"), carried: true, estimated: true,
    since: { id: "s", title: "The storm" }, until: { id: "q", title: "The quay" } }),
  ["wet · timeline-depends-on-estimate", "timeline-since The storm", "timeline-until The quay"]);
  assert.deepEqual(outcomeLines({ resolution: "resolved", value: text("dry"), carried: true }), ["dry · timeline-carried"]);
  assert.deepEqual(outcomeLines({ resolution: "ambiguous", value: null, possible: [text("dry"), null] }),
    ["timeline-ambiguous", "timeline-possible-values dry / timeline-unknown-value"]);
  const nora = { kind: "entity", entity: { entity_id: "nora-id" } };
  assert.deepEqual(outcomeLines({ resolution: "resolved", value: nora }, { "nora-id": "Nora" }), ["Nora"]);
});
