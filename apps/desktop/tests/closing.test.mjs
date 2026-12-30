import assert from "node:assert/strict";
import test from "node:test";
import { createClosing, dismiss } from "../frontend/closing.mjs";

class Dialog extends EventTarget {
  open = true;
  close() { this.open = false; }
}
function setup(options = {}) {
  const list = options.dialogs ?? [], log = [];
  const closing = createClosing({
    dialogs: () => list.filter(dialog => dialog.open), busy: options.busy ?? (() => false),
    confirmStop: async () => { log.push("stop?"); return options.stop ?? true; },
    canLeave: options.canLeave ?? (async () => { log.push("leave?"); return options.leave ?? true; }),
    close: async () => { log.push("closed"); }, pause: 1, patience: 20,
  });
  return { closing, log };
}

test("an open dialog no longer keeps the window open", async () => {
  const dialogs = [new Dialog(), new Dialog()], { closing, log } = setup({ dialogs });
  await closing();
  assert.deepEqual(dialogs.map(dialog => dialog.open), [false, false]);
  assert.deepEqual(log, ["leave?", "closed"]);
});

test("a dialog that answers Escape by itself is left too", () => {
  const dialog = new Dialog();
  let steps = 0;
  dialog.addEventListener("cancel", event => { event.preventDefault(); if (++steps === 2) dialog.close(); });
  assert.equal(dismiss(dialog), true);
  assert.equal(steps, 2);
});

test("a short task ends first, and the author is not asked", async () => {
  let checks = 0;
  const { closing, log } = setup({ busy: () => ++checks < 4 });
  await closing();
  assert.deepEqual(log, ["leave?", "closed"]);
});

test("a long task is stopped only when the author agrees", async () => {
  const kept = setup({ busy: () => true, stop: false });
  await kept.closing();
  assert.deepEqual(kept.log, ["stop?"]);
  const stopped = setup({ busy: () => true });
  await stopped.closing();
  assert.deepEqual(stopped.log, ["stop?", "leave?", "closed"]);
});

test("a dialog that is saving asks before closing", async () => {
  const dialog = new Dialog();
  dialog.addEventListener("cancel", event => event.preventDefault());
  const { closing, log } = setup({ dialogs: [dialog], stop: false });
  await closing();
  assert.equal(dialog.open, true);
  assert.deepEqual(log, ["stop?"]);
});

test("unsaved text keeps the window open, and the author can ask again", async () => {
  let answer, asked = 0;
  const { closing, log } = setup({ canLeave: () => { asked++; return new Promise(resolve => { answer = resolve; }); } });
  const first = closing();
  await closing();
  assert.equal(asked, 1);
  answer(false);
  await first;
  assert.deepEqual(log, []);
  const second = closing();
  answer(true);
  await second;
  assert.deepEqual(log, ["closed"]);
});
