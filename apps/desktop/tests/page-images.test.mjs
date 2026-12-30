import assert from "node:assert/strict";
import test from "node:test";
import { imageDraft, reduced } from "../frontend/page-images.mjs";

const image = (file, caption = "") => ({ file, caption, source: `data:image/png;base64,${file}` });

test("a page keeps the images left on it, in the order the author gives them", () => {
  const draft = imageDraft([image("a", "Portrait"), image("b"), image("c")]);
  assert.equal(draft.dirty(), false);
  const [, b, c] = draft.list;
  draft.lead(c);
  draft.remove(b);
  draft.add("data:image/jpeg;base64,new");
  c.caption = " Le port ";
  assert.equal(draft.dirty(), true);
  // What the author saw goes along, so an image added meanwhile is not taken for a removed one.
  assert.deepEqual(draft.values(), { shown: ["a", "b", "c"], images: [
    { image: { file: "c" }, caption: "Le port" }, { image: { file: "a" }, caption: "Portrait" }, { image: { data: "new" }, caption: "" }] });
});

test("an image chosen twice or put back where it was changes nothing", () => {
  const draft = imageDraft([image("a"), image("b")]);
  draft.add("data:image/png;base64,b");
  draft.lead(draft.list[1]);
  draft.lead(draft.list[1]);
  assert.equal(draft.dirty(), false);
});

test("only an image that is too large is made smaller", () => {
  assert.deepEqual(reduced(6000, 3000), [2400, 1200]);
  assert.deepEqual(reduced(800, 600), [800, 600]);
  assert.deepEqual(reduced(1, 9000), [1, 2400]);
});
