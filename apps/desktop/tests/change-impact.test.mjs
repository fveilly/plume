import assert from "node:assert/strict";
import test from "node:test";
import { candidateKey, filterFindings, selectCurrentCandidates } from "../frontend/change-impact.mjs";
import { correctedValue } from "../frontend/knowledge.mjs";

test("refreshing candidates keeps exact selections and never silently switches revisions", () => {
  const first = { mutation: { kind: "entity", candidate_id: "candidate", revision: { id: "old", sha256: "same" } } };
  const current = { mutation: { ...first.mutation, revision: { id: "new", sha256: "same" } } };
  const decision = { mutation: { kind: "decision", decision_id: "decision", revision: { id: "rule", sha256: "different" } } };
  const keys = new Set([candidateKey(first.mutation), candidateKey(decision.mutation)]);
  assert.deepEqual(selectCurrentCandidates(keys, [current, decision]), [decision]);
  assert.deepEqual(selectCurrentCandidates(keys, [first, decision]), [first, decision]);
  assert.deepEqual(selectCurrentCandidates(keys, [{ mutation: { ...first.mutation, revision: { id: "old", sha256: "wrong" } } }]), []);
  const reveal = { mutation: { kind: "canon", record_id: "target-canon", revision: current.mutation.revision } };
  const other = { mutation: { ...reveal.mutation, record_id: "other-canon" } };
  assert.deepEqual(selectCurrentCandidates(new Set([candidateKey(reveal.mutation)]), [other, reveal]), [reveal]);
});

test("findings filters follow examined paths from each selected root and preserve ambiguity", () => {
  const entity = { kind: "entity", id: "entity" };
  const decision = { kind: "decision", id: "decision" };
  const event = { kind: "record", id: "event" };
  const edge = (from, to, chapter) => ({ pinned_reference: { node: from }, dependent: { node: to }, evidence: chapter ? { document_id: chapter } : null });
  const possible = { source: { document_id: "a" }, changed_entities: ["entity"], possible_entities: ["entity"] };
  const ambiguous = { source: { document_id: "b" }, changed_entities: ["entity"], possible_entities: ["entity", "other"] };
  const report = {
    dependencies: { edges: [edge(entity, event, "a"), edge(decision, event, "b"), edge(event, decision, null)],
      records: [{ affected: { node: event }, root: entity, path: [0] }] },
    mentions: [possible, ambiguous],
  };
  const filtered = filterFindings(report, { root: "decision/decision", chapter: "b", onlyAmbiguous: false });
  assert.deepEqual(filtered.records.map(({ path }) => path), [[1]]);
  assert.equal(filtered.mentions.length, 0);
  assert.deepEqual(filterFindings(report, { root: "entity/entity", onlyAmbiguous: true }).mentions, [ambiguous]);
  assert.deepEqual(filterFindings(report, { chapter: "a" }).mentions, [possible]);
  assert.equal(filterFindings(report, { root: "decision/decision", chapter: "a" }).records.length, 0);
});

test("linked passages follow the change that reaches their fact and the chapter in view", () => {
  const age = { kind: "fact", id: "age" };
  const signature = { kind: "fact", id: "signature" };
  const rule = { kind: "decision", id: "rule" };
  const direct = { id: "direct", fact: age, root: age, path: [], source: { document_id: "a" } };
  const reached = { id: "reached", fact: signature, root: age, path: [0], source: { document_id: "b" } };
  const report = {
    dependencies: { edges: [{ pinned_reference: { node: age }, dependent: { node: signature }, evidence: null }], records: [] },
    mentions: [], facts: { uses: [direct, reached] },
  };
  const ids = filter => filterFindings(report, filter).uses.map(({ id }) => id);
  assert.deepEqual(ids({}), ["direct", "reached"]);
  assert.deepEqual(ids({ root: "fact/age", chapter: "b" }), ["reached"]);
  assert.deepEqual(ids({ root: "fact/signature" }), ["reached"]);
  assert.deepEqual(ids({ root: "decision/rule" }), [], rule.id);
  assert.deepEqual(filterFindings({ ...report, facts: undefined }, {}).uses, []);
  const revision = { id: "new", sha256: "hash" };
  assert.notEqual(candidateKey({ kind: "fact", assertion_id: "age", revision }), candidateKey({ kind: "fact", assertion_id: "signature", revision }));
});

test("a corrected fact keeps its kind and unit, and a corrected amount is exact", () => {
  assert.deepEqual(correctedValue({ kind: "quantity", amount: "14", unit: "year", precision: "approximate" }, " 16,5 "),
    { kind: "quantity", amount: "16.5", unit: "year", precision: "exact" });
  assert.deepEqual(correctedValue({ kind: "boolean", value: true }, "false"), { kind: "boolean", value: false });
  assert.deepEqual(correctedValue({ kind: "text", text: "bleu" }, " rouge "), { kind: "text", text: "rouge" });
});
