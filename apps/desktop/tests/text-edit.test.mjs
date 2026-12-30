import assert from "node:assert/strict";
import test from "node:test";
import { createTextDraft } from "../frontend/text-edit.mjs";

const lead = { id: "a", kind: "lead", title: null, text: "Nora arrive." };
const history = { id: "b", kind: "history", title: "Le départ", text: "Elle part.", written: true };

test("only the parts the author changed are saved", () => {
  const draft = createTextDraft();
  draft.of(lead);
  draft.of(history).title = "Le retour ";
  assert.equal(draft.dirty(), true);
  assert.deepEqual(draft.values("p"), [{ page: "p", id: "b", title: "Le retour", text: "Elle part." }]);
  draft.of(history).title = "Le départ";
  assert.equal(draft.dirty(), false);
});

test("an empty part leaves the page, and a part given back has no text of its own", () => {
  const draft = createTextDraft();
  draft.of(lead).text = " ";
  draft.of(history).back = true;
  assert.deepEqual(draft.values("p").map(({ id, text }) => [id, text]), [["a", ""], ["b", null]]);
  draft.clear();
  assert.equal(draft.dirty(), false);
});

test("words written in a part that is gone are shown until they are let go", () => {
  const draft = createTextDraft();
  draft.of(lead).text = "Nora revient.";
  draft.of(history);
  assert.deepEqual(draft.follow([lead, history]), []);
  const [lost, ...others] = draft.follow([]);
  assert.equal(others.length, 0);
  assert.equal(lost.title, "Nora revient.");
  lost.drop();
  assert.equal(draft.dirty(), false);
});
