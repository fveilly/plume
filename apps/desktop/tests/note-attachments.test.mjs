import assert from "node:assert/strict";
import test from "node:test";
import { destinations, followed, takesNotes, unsent, nearestFirst } from "../frontend/note-attachments.mjs";

const note = (id, body, extra = {}) => ({ id, sha256: `${id}-1`, body, ai: "on_request", ...extra });

test("the notes attached follow the notebook: a new text stays, a private or deleted note leaves", () => {
  const attached = [note("p", "Le bouton."), note("c", "Le doute."), note("l", "Le vol.")];
  const read = [note("p", "Le bouton bleu.", { sha256: "p-2" }), note("c", "Le doute.", { ai: "private" })];
  const { kept, gone } = followed(attached, read);
  assert.deepEqual(kept, [read[0]]);
  assert.deepEqual(gone, ["private", "deleted"]);
  // A setting that this version does not know gives no access.
  assert.deepEqual(followed([attached[0]], [note("p", "Le bouton.", { ai: "team" })]).gone, ["private"]);
});

test("a request takes its notes with it, and one attached meanwhile waits for the next", () => {
  const [first, second] = [note("p", "Le bouton."), note("c", "Le doute.")];
  assert.deepEqual(unsent([first, second], [{ id: "p", sha256: "p-1" }]), [second]);
  assert.deepEqual(unsent([first], [{ id: "p", sha256: "p-1" }]), []);
});

test("questions, rewrites, reviews and new scenes take notes; the other tasks say that they do not", () => {
  for (const intent of ["interpret", "ask", "review", "edit", "insert", "opinion", "followup", "create_scene", "create_chapter"]) {
    assert.ok(takesNotes(intent), intent);
  }
  for (const intent of ["council", "compare", "summarize", "check", "commit", "knowledge", "diagnostics"]) assert.ok(!takesNotes(intent), intent);
});

test("the author reads which model gets the notes, for each task when they differ", () => {
  const ai = { provider: "openai", model: "one", models: null, connections: null };
  assert.equal(destinations(ai).length, 1);
  assert.match(destinations(ai)[0].name, /one$/u);
  const apart = destinations({ ...ai, connections: { review: "chatgpt" }, models: { review: "two" } });
  assert.deepEqual(apart.map(({ task }) => task), ["rewrite", "review", "question"]);
  assert.match(apart[1].name, /two$/u);
});

test("the notes nearest to the open passage come first, and the others keep their order", () => {
  const at = (id, scope, place = { state: "here" }) => ({ id, scope, place });
  const inside = (id, start, scene) => at(id, { kind: "passage", anchor: { saved: { document_id: "one" } } },
    { state: "attached", passage: { byte_range: { start, end: start + 10 }, scene: { id: scene } } });
  const notes = [
    at("free", { kind: "free" }), at("other", { kind: "chapter", document_id: "two" }), at("book", { kind: "book" }),
    at("chapter", { kind: "chapter", document_id: "one" }), at("scene", { kind: "scene", document_id: "one", scene_id: "s" }, { state: "here", scene: { id: "s" } }),
    inside("far", 900, "t"), inside("near", 100, "s"), inside("here", 20, "s"),
  ];
  const order = (open, signals) => nearestFirst(notes, open, signals).map(({ id }) => id);
  const open = { document: "one", scene: "s", range: { start: 25, end: 25 } };
  assert.deepEqual(order(open), ["here", "scene", "near", "chapter", "far", "book", "free", "other"]);
  assert.deepEqual(order(open, []), notes.map(({ id }) => id));
  assert.deepEqual(order({ document: null }), ["book", ...notes.map(({ id }) => id).filter(id => id !== "book")]);
});
