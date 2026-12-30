import assert from "node:assert/strict";
import test from "node:test";
import { columnWidth, createChapterColumn } from "../frontend/chapter-column.mjs";

test("the column leaves room for titles and for the page", () => {
  assert.equal(columnWidth(300.4, 1440), 300);
  assert.equal(columnWidth(20, 1440), 180);
  assert.equal(columnWidth(900, 1440), 420);
  assert.equal(columnWidth(330, 700), 280);
  // A very small window keeps the least width.
  assert.equal(columnWidth(330, 300), 180);
});

test("the width and the hidden column are kept, apart from each other", t => {
  globalThis.ResizeObserver = class { observe() {} };
  t.after(() => { delete globalThis.ResizeObserver; });
  const kept = new Map([["plume.assistant-width", "40"]]);
  const storage = {
    getItem: key => kept.get(key) ?? null, setItem: (key, value) => kept.set(key, value), removeItem: key => kept.delete(key),
  };
  const styles = new Map();
  const heard = {};
  let changes = 0;
  const start = () => createChapterColumn({
    storage, changed: () => { changes += 1; },
    workspace: {
      getBoundingClientRect: () => ({ left: 0, width: 1440 }), classList: { toggle() {} },
      style: { setProperty: (name, value) => styles.set(name, value), removeProperty: name => styles.delete(name) },
    },
    column: { offsetWidth: 270 },
    handle: { addEventListener: (name, run) => { heard[name] = run; } },
  });
  const column = start();
  assert.equal(styles.size, 0);
  assert.equal(column.isHidden(), false);

  heard.keydown({ key: "ArrowRight", preventDefault() {} });
  assert.equal(kept.get("plume.chapters-width"), "286");
  column.toggle();
  assert.equal(changes, 1);
  styles.clear();
  assert.equal(start().isHidden(), true);
  assert.equal(styles.get("--chapter-width"), "286px");

  heard.dblclick();
  assert.equal(styles.size, 0);
  assert.deepEqual([...kept], [["plume.assistant-width", "40"], ["plume.chapters-hidden", "true"]]);
});

test("the column makes room for the assistant without a change to the choice kept for writing", t => {
  globalThis.ResizeObserver = class { observe() {} };
  t.after(() => { delete globalThis.ResizeObserver; });
  const kept = new Map();
  let isTight = false;
  const column = createChapterColumn({
    isTight: () => isTight, changed() {},
    storage: { getItem: key => kept.get(key) ?? null, setItem: (key, value) => kept.set(key, value), removeItem: key => kept.delete(key) },
    workspace: { getBoundingClientRect: () => ({ left: 0, width: 1440 }), classList: { toggle() {} }, style: { setProperty() {}, removeProperty() {} } },
    column: { offsetWidth: 270 }, handle: { addEventListener() {} },
  });
  assert.equal(column.isHidden(), false);
  isTight = true;
  assert.equal(column.isHidden(), true);
  assert.equal(kept.size, 0);
  column.toggle();
  assert.equal(column.isHidden(), false);
  assert.deepEqual([...kept], [["plume.chapters-beside-chat", "true"]]);
  isTight = false;
  column.toggle();
  assert.equal(column.isHidden(), true);
  isTight = true;
  assert.equal(column.isHidden(), false);
});
