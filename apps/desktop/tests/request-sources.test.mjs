import assert from "node:assert/strict";
import test from "node:test";
import { contextOf, keepsToScene, passageWithin, suppliedChapters } from "../frontend/request-sources.mjs";

test("the whole book adds nothing to a request, and a scene says so", () => {
  assert.deepEqual(contextOf("whole"), {});
  assert.deepEqual(contextOf("here"), { context: { reading: "here" } });
});

test("an open chapter gives only the scene at the cursor to a request kept to it", () => {
  const chapter = { kind: "chapter" }, scene = { kind: "scene", scene_id: "two" };
  assert.deepEqual(passageWithin(chapter, contextOf("here"), "two"), scene);
  assert.equal(passageWithin(chapter, contextOf("whole"), "two"), chapter);
  // What the author chose themselves stays, and without a scene there is only the chapter.
  const selection = { kind: "selection" };
  assert.equal(passageWithin(selection, contextOf("here"), "two"), selection);
  assert.equal(passageWithin(chapter, contextOf("here"), undefined), chapter);
});

test("a task that reads the whole book does not start with a request kept to its scene", () => {
  for (const intent of ["council", "compare", "compare_reviews", "summarize", "check"]) assert.ok(!keepsToScene(intent), intent);
  for (const intent of ["interpret", "ask", "review", "edit", "insert", "opinion", "create_scene", "create_chapter"]) {
    assert.ok(keepsToScene(intent), intent);
  }
});

test("an answer names the chapters it was given and says which ones have changed", () => {
  const supplied = [
    { chapter: 1, form: "whole", document_id: "a", revision_id: "a1", sha256: "x" },
    { chapter: 2, form: "cut", document_id: "b", revision_id: "b1", sha256: "y" },
    { chapter: 7, form: "summary", document_id: "gone", revision_id: "c1", sha256: "z" },
  ];
  const now = { a: "a1", b: "b2" }, names = { a: "Le phare", b: "Le bal" };
  const given = suppliedChapters({ supplied }, id => names[id], binding => now[binding.document_id] === binding.revision_id);
  assert.deepEqual(given.map(({ form, isCurrent }) => [form, isCurrent]), [["whole", true], ["cut", false], ["summary", false]]);
  assert.equal(given[0].name, "Le phare");
  // A chapter that was removed keeps its number rather than another chapter's name.
  assert.match(given[2].name, /7$/u);
  assert.deepEqual(given[0].source, { document_id: "a", revision_id: "a1", revision_sha256: "x", byte_range: { start: 0, end: 0 } });
  // A run made before receipts named them, or without the book.
  assert.deepEqual(suppliedChapters(undefined, () => null, () => true), []);
});
