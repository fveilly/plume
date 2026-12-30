import assert from "node:assert/strict";
import test from "node:test";
import { decisionsAbout, joinChoices, mainPages, openProposals, reviewTarget } from "../frontend/worldbuilding.mjs";

const previous = { id: "old-revision", sha256: "same-bytes" };
const current = { id: "new-revision", sha256: "same-bytes" };

test("entity review requires the current candidate revision even when two revisions have identical bytes", () => {
  const record = { id: "candidate", status: "deferred", revision: current, current_revision: current };
  assert.deepEqual(reviewTarget(record, "candidates"), { id: record.id, expected: current });
  assert.equal(reviewTarget({ ...record, revision: previous }, "candidates"), null);
  assert.equal(reviewTarget({ ...record, status: "approved" }, "candidates"), null);
  assert.equal(reviewTarget(record, "catalog"), null);
});

test("decision actions bind to the open candidate and its exact hash", () => {
  const record = { id: "decision", status: "reopened", version: { revision: current }, candidate_revision: current, active_revision: previous };
  assert.deepEqual(reviewTarget(record, "decisions"), { id: record.id, expected: current });
  assert.equal(reviewTarget({ ...record, version: { revision: previous }, status: "approved" }, "decisions"), null);
  assert.equal(reviewTarget({ ...record, version: { revision: { ...current, sha256: "changed" } } }, "decisions"), null);
  assert.equal(reviewTarget({ ...record, candidate_revision: null }, "decisions"), null);
});

test("a page shows the decisions that depend on it or name it", () => {
  const decision = (id, decision, more) => ({ id, decision, entities: [], status: "approved", ...more });
  const decisions = [decision("a", "Camille garde le registre."), decision("b", "Les Camilles sont rares."),
    decision("c", "Le bac est fermé.", { entities: ["p"] }), decision("d", "Mme Roux (Camille) ment.", { status: "rejected" }), decision("e", "Mme Roux part.")];
  assert.deepEqual(decisionsAbout(decisions, { id: "p", names: ["Camille", "Mme Roux"] }).map(({ id }) => id), ["a", "c", "e"]);
  assert.deepEqual(decisionsAbout(decisions, { id: "q", names: ["bac (ancien)"] }), []);
});

test("only proposals nobody answered or put off wait for the author", () => {
  const rows = statuses => statuses.map(status => ({ status }));
  const open = openProposals({ candidates: rows(["pending", "deferred", "approved"]), decisions: rows(["proposed", "provisional", "reopened", "approved"]) });
  assert.deepEqual([open.candidates.length, open.decisions.length], [1, 2]);
});

test("the pages that look like the same subject come first", () => {
  const rows = [["g", "Guide", "character"], ["j", "James Forster", "character"], ["b", "Bank Forster", "institution"],
    ["f", "Forster", "character"], ["s", "Suez", "location"]].map(([id, name, kind]) => ({ id, name, kind }));
  assert.deepEqual(joinChoices(rows, { id: "f", kind: "character", names: ["Forster"] }).map(row => row.id), ["j", "b", "g", "s"]);
});

test("pages the book says little about are put away, never all of them nor the open one", () => {
  const rows = ["fogg", "garde", "purser", "soldats"].map(id => ({ id }));
  const ids = ({ shown, more }) => [shown.map(({ id }) => id).join(" "), more];
  const minor = new Set(["garde", "purser", "soldats"]);
  assert.deepEqual(ids(mainPages(rows, minor)), ["fogg", 3]);
  assert.deepEqual(ids(mainPages(rows, minor, "garde")), ["fogg garde", 2]);
  assert.deepEqual(ids(mainPages(rows, new Set(["garde"]))), ["fogg garde purser soldats", 0]);
  assert.deepEqual(ids(mainPages(rows.slice(1), minor)), ["garde purser soldats", 0]);
});
