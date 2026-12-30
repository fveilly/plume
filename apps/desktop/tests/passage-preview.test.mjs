import assert from "node:assert/strict";
import test from "node:test";
import { excerptOf } from "../frontend/passage-preview.mjs";

test("a long paragraph is cut between two words on either side of the passage", () => {
  assert.equal(excerptOf("Nora arrive.\n", 40), "Nora arrive. ");
  assert.equal(excerptOf("Nora arrive au quai du port", 14), "Nora arrive\u00a0…");
  assert.equal(excerptOf("Nora arrive au quai du port", 14, true), "…\u00a0quai du port");
  assert.equal(excerptOf("_Tankadère_ part", 40), "Tankadère part");
});
