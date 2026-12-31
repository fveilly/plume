import assert from "node:assert/strict";
import test from "node:test";
import { destinations, followed, takesNotes, unsent } from "../frontend/note-attachments.mjs";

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
