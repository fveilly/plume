import { test } from "node:test";
import assert from "node:assert/strict";
import { interpolate, pairedScrollPoints, readingHeight, scrollFor, scrollPoints, utf16Offsets } from "../frontend/preview-scroll.mjs";

test("Markdown byte anchors map to textarea positions after accents, a BOM and emoji", () => {
  const text = "\ufeffÉté 🚢\n\nSecond paragraph";
  assert.deepEqual([...utf16Offsets(text, [3, 5, 6, 8, 9, 10, 13, 15, 50])], [
    [3, 1], [5, 2], [6, 3], [8, 4], [9, 5], [13, 7], [15, 9],
  ]);
});

test("the same source passage aligns across different heights and wrap positions", () => {
  const editor = scrollPoints([{ offset: 100, top: 120 }, { offset: 200, top: 420 }], 400, 800);
  const preview = scrollPoints([{ offset: 100, top: 50 }, { offset: 200, top: 100 }], 400, 600);
  const offset = interpolate(editor, 270, "top", "offset");
  assert.equal(offset, 150);
  assert.equal(interpolate(preview, offset, "offset", "top"), 75);
  assert.equal(interpolate(preview, 600, "top", "offset"), 400);
  assert.equal(interpolate(editor, 400, "offset", "top"), 800);
});

test("shared or reordered block positions leave a monotonic scroll map", () => {
  const points = scrollPoints([
    { offset: 10, top: 40 },
    { offset: 10, top: 80 },
    { offset: 30, top: 30 },
    { offset: 50, top: 200 },
    { offset: 60, top: 280 },
  ], 80, 240);
  assert.deepEqual(points, [
    { offset: 0, top: 0 }, { offset: 10, top: 40 }, { offset: 50, top: 200 }, { offset: 80, top: 240 },
  ]);
  assert.equal(interpolate(scrollPoints([], 0, 0), 0, "top", "offset"), 0);
});

test("reader and writer use the same end transition despite different final blocks", () => {
  const editor = scrollPoints([
    { offset: 100, top: 200 }, { offset: 200, top: 600 }, { offset: 300, top: 996 },
  ], 400, 1000);
  const preview = scrollPoints([
    { offset: 100, top: 80 }, { offset: 200, top: 480 }, { offset: 350, top: 710 },
  ], 400, 800);
  const paired = pairedScrollPoints(editor, preview, 160, 160);
  assert.deepEqual(paired, [
    { source: 0, preview: 0 }, { source: 200, preview: 80 },
    { source: 600, preview: 480 }, { source: 1000, preview: 800 },
  ]);
  assert.equal(interpolate(paired, 990, "source", "preview"), 792);
  assert.equal(interpolate(paired, 792, "preview", "source"), 990);
  assert.equal(interpolate(paired, 1000, "source", "preview"), 800);
});

test("the place read goes from the start of the page to its very end", () => {
  assert.equal(readingHeight(0, 400, 1000), 100);
  assert.equal(readingHeight(1000, 400, 1000), 1000);
  assert.equal(scrollFor(1000, 400, 1000), 1000);
  assert.equal(scrollFor(40, 400, 1000), 0);
  assert.ok(Math.abs(scrollFor(readingHeight(350, 400, 1000), 400, 1000) - 350) < 1e-9);
  // A page that hardly scrolls.
  assert.equal(scrollFor(20, 400, 20), 20);
});
