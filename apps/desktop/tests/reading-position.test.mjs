import assert from "node:assert/strict";
import test from "node:test";
import { keepEnd, readingPosition, restoreReading } from "../frontend/reading-position.mjs";

/** A view 100 high on messages of the given heights. */
function transcript(heights, scrollTop) {
  let top = scrollTop;
  const total = () => heights.reduce((sum, height) => sum + height, 0);
  const view = {
    clientHeight: 100, getBoundingClientRect: () => ({ top: 0 }),
    get scrollHeight() { return total(); },
    get scrollTop() { return top; },
    set scrollTop(value) { top = Math.max(0, Math.min(value, total() - 100)); },
  };
  const messages = { get children() {
    return heights.map((height, index) => ({ getBoundingClientRect: () => {
      const start = heights.slice(0, index).reduce((sum, item) => sum + item, 0) - top;
      return { top: start, bottom: start + height };
    } }));
  } };
  return { view, messages, change(next, place) {
    const before = readingPosition(view, messages);
    heights = next;
    restoreReading(view, messages, before, place);
    return top;
  } };
}

test("an answer that arrives leaves the author where they read", () => {
  assert.equal(transcript([200, 200], 50).change([200, 200, 300], "answer"), 50);
  assert.equal(transcript([200, 200], 50).change([200, 200, 300], "follow"), 50);
});

test("an author at the end follows, and reads a long answer from its first line", () => {
  assert.equal(transcript([200, 200], 300).change([200, 200, 60], "answer"), 360);
  assert.equal(transcript([200, 200], 290).change([200, 200, 300], "answer"), 392);
  // The redraw that ends the request does not take them to the last line.
  assert.equal(transcript([200, 200, 300], 392).change([200, 200, 300], "follow"), 392);
});

test("what the author asks for is shown wherever they were reading", () => {
  assert.equal(transcript([200, 200], 10).change([200, 200, 50], "end"), 350);
});

test("a message that grows above does not move the one being read", () => {
  assert.equal(transcript([200, 400], 250).change([260, 400]), 310);
  assert.equal(transcript([200, 400], 250).change([200, 500]), 250);
});

test("the end stays in sight while the prompt grows, and only the end", t => {
  let resized;
  let scrolled;
  globalThis.ResizeObserver = class { constructor(run) { resized = run; } observe() {} };
  t.after(() => { delete globalThis.ResizeObserver; });
  const view = { clientHeight: 100, scrollHeight: 400, top: 300, addEventListener: (_, run) => { scrolled = run; },
    get scrollTop() { return this.top; }, set scrollTop(value) { this.top = Math.min(value, this.scrollHeight - this.clientHeight); } };
  keepEnd(view);
  view.clientHeight = 40;
  resized();
  assert.equal(view.top, 360);
  view.top = 120;
  scrolled();
  view.clientHeight = 20;
  resized();
  assert.equal(view.top, 120);
});
