import assert from "node:assert/strict";
import test from "node:test";
import { scanMatches } from "../frontend/find.mjs";

test("Find treats punctuation literally and navigates case-insensitive UTF-16 ranges", () => {
  const text = "🌿 Café?\nCAFE! CAFÉ?";
  assert.deepEqual(scanMatches(text, "café?", 0, 0), {
    count: 2, current: 0, previous: { start: 15, end: 20 }, next: { start: 3, end: 8 },
  });
  assert.deepEqual(scanMatches(text, "café?", 15, 20), {
    count: 2, current: 2, previous: { start: 3, end: 8 }, next: { start: 3, end: 8 },
  });
  assert.deepEqual(scanMatches(text, "[", 0, 0), {
    count: 0, current: 0, previous: null, next: null,
  });
});
