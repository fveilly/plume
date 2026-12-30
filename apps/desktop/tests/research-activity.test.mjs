import assert from "node:assert/strict";
import test from "node:test";
import { researchCeiling } from "../frontend/research-activity.mjs";

test("the approval names the other books that a run may read", () => {
  const plan = { rounds: 6, input_ceiling: 10, output_ceiling: 5 };
  assert.ok(!researchCeiling(plan).includes("saga-other-books"));
  assert.ok(researchCeiling({ ...plan, books: [{ title: "One" }, { title: "Mine", open: true }, { title: "Two" }] }).endsWith("One, Two"));
});
