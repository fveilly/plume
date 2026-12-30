import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { CHAT_LEAST, chatBounds, chatWidth, createAssistantWidth, EDITOR_LEAST } from "../frontend/assistant-width.mjs";

test("the assistant grows with the window up to a point", () => {
  assert.deepEqual([1366, 1440, 1660, 2280, 3160].map(frame => chatWidth(null, frame)), [420, 432, 498, 580, 580]);
  // The page keeps its least width first.
  assert.equal(chatWidth(null, 850), 850 - 1 - EDITOR_LEAST);
  assert.equal(chatWidth(null, 500), CHAT_LEAST);
  // An author can go beyond the automatic width, not beyond the page.
  assert.equal(chatWidth(900, 3160), 900);
  assert.equal(chatWidth(9000, 3160), 1738);
  assert.equal(chatWidth(10, 3160), CHAT_LEAST);
  assert.deepEqual(chatBounds(1000), { least: 320, most: 539 });
});

test("the styles stack the panes where their least widths do not fit", () => {
  const css = readFileSync(new URL("../frontend/studio.css", import.meta.url), "utf8");
  const limit = Number(css.match(/@container \(max-width: (\d+)px\) \{\r?\n  \.editor-frame\.assisted-layout/)[1]);
  assert.equal(limit, EDITOR_LEAST + CHAT_LEAST);
});

function setup(entries, width = 2000) {
  const kept = new Map(entries);
  const heard = {};
  const attributes = new Map();
  const box = { width };
  let size;
  globalThis.ResizeObserver = class { constructor(run) { box.resized = run; } observe() { box.resized(); } };
  createAssistantWidth({
    frame: { getBoundingClientRect: () => ({ width: box.width, right: box.width }), style: { setProperty: (name, value) => { size = value; } } },
    divider: {
      addEventListener: (name, run) => { heard[name] = run; }, setPointerCapture() {}, hasPointerCapture: () => true,
      setAttribute: (name, value) => attributes.set(name, value), getAttribute: name => attributes.get(name),
    },
    storage: { getItem: key => kept.get(key) ?? null, setItem: (key, value) => kept.set(key, value), removeItem: key => kept.delete(key) },
  });
  return { kept, heard, attributes, box, size: () => size, key: key => heard.keydown({ key, preventDefault() {} }) };
}

test("a former share still counts as a share, and a new choice replaces it", t => {
  t.after(() => { delete globalThis.ResizeObserver; });
  const screen = setup([["plume.assistant-width", "35"]]);
  assert.equal(screen.size(), "700px");
  assert.deepEqual([...screen.kept], [["plume.assistant-width", "35"]]);
  screen.key("ArrowLeft");
  assert.equal(screen.size(), "716px");
  assert.deepEqual([...screen.kept], [["plume.assistant-pixels", "716"]]);
  screen.key("Enter");
  assert.equal(screen.size(), "580px");
  assert.equal(screen.kept.size, 0);
});

test("a smaller window does not change the width the author chose", t => {
  t.after(() => { delete globalThis.ResizeObserver; });
  const screen = setup([["plume.assistant-pixels", "800"]]);
  for (const [width, size] of [[2000, "800px"], [1000, "539px"], [0, "539px"], [2000, "800px"]]) {
    screen.box.width = width;
    screen.box.resized();
    assert.equal(screen.size(), size);
  }
  assert.deepEqual([...screen.kept], [["plume.assistant-pixels", "800"]]);
  screen.key("Home");
  assert.equal(screen.attributes.get("aria-valuenow"), "320");
  screen.key("End");
  assert.equal(screen.attributes.get("aria-valuenow"), screen.attributes.get("aria-valuemax"));
  // The two presses of a double-click do not move the line.
  screen.heard.pointermove({ pointerId: 1, movementX: 0, clientX: 1500 });
  assert.equal(screen.attributes.get("aria-valuenow"), "1100");
  screen.heard.pointermove({ pointerId: 1, movementX: 4, clientX: 1500 });
  assert.equal(screen.attributes.get("aria-valuenow"), "500");
});
