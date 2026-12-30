import assert from "node:assert/strict";
import test from "node:test";
import { layoutOf, scanMatches, typographyChanged, watchSize } from "../frontend/find.mjs";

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

test("marks keep the exact width of the text, which decides where its lines break", t => {
  globalThis.getComputedStyle = () => ({ fontSize: "17px", lineHeight: "27px" });
  t.after(() => { delete globalThis.getComputedStyle; });
  const editor = width => ({ getBoundingClientRect: () => ({ width }), offsetWidth: 661, clientWidth: 651 });
  // The scroll bar takes 10 pixels. Both widths round to 651.
  assert.match(layoutOf(editor(661.25)), /^651\.25\//);
  assert.notEqual(layoutOf(editor(661.25)), layoutOf(editor(660.75)));
});

test("marks move when the text changes its size and the editor does not", t => {
  globalThis.ResizeObserver = class { observe() {} };
  t.after(() => { delete globalThis.ResizeObserver; });
  const editor = new EventTarget();
  let moves = 0;
  watchSize(editor, () => { moves += 1; });
  typographyChanged(editor);
  assert.equal(moves, 1);
});
