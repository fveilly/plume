import assert from "node:assert/strict";
import test from "node:test";
import { movedOffsets } from "../frontend/disk-changes.mjs";

test("an external insertion preserves a cursor in the unchanged suffix", () => {
  const before = "Préface\nLe quai 🌙\n";
  const after = "Préface\nUn bruit.\nLe quai 🌙\n";
  const move = movedOffsets(before, after);
  assert.equal(move(before.indexOf("quai")), after.indexOf("quai"));
  assert.equal(move(2), 2);
});

test("a cursor inside externally deleted text moves to the join", () => {
  const move = movedOffsets("Prelude\nCut\nTail", "Prelude\nTail");
  assert.equal(move(10), 8);
  assert.equal(move(15), 11);
});
