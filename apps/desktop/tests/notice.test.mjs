import assert from "node:assert/strict";
import test from "node:test";
import { createNotice, noticeTime } from "../frontend/notice.mjs";

function setup(focused = true) {
  const target = values => Object.assign(new EventTarget(), values);
  const classes = new Set();
  const root = target({ hidden: true, classList: { toggle: (name, on) => { if (on) classes.add(name); else classes.delete(name); } } }), text = { textContent: "" }, close = target({}), action = { hidden: true };
  const view = target({ document: { hasFocus: () => focused } });
  let pending = null;
  const clock = {
    setTimeout: (run, delay) => { pending = { run, delay }; return pending; },
    clearTimeout: handle => { if (handle === pending) pending = null; },
  };
  const notice = createNotice({ root, text, close, action, view, clock });
  return { notice, classes, root, close, action, view, waiting: () => pending, send: (to, type) => to.dispatchEvent(new Event(type)) };
}

test("a message leaves by itself, later when it is longer", () => {
  const { notice, root, waiting } = setup();
  notice.show("The local server does not answer");
  assert.equal(root.hidden, false);
  assert.equal(waiting().delay, noticeTime("The local server does not answer"));
  waiting().run();
  assert.equal(root.hidden, true);
  assert.ok(noticeTime("a".repeat(80)) > noticeTime("a"));
  assert.equal(noticeTime("a".repeat(5000)), 20000);
});

test("it waits for the author who points at it or is in another window", () => {
  const { notice, root, view, waiting, send } = setup();
  notice.show("Text");
  send(root, "pointerenter");
  assert.equal(waiting(), null);
  send(root, "pointerleave");
  assert.ok(waiting());
  send(view, "blur");
  assert.equal(waiting(), null);
  send(view, "focus");
  assert.ok(waiting());

  const away = setup(false);
  away.notice.show("Text");
  assert.equal(away.waiting(), null);
  away.send(away.view, "focus");
  assert.ok(away.waiting());
});

test("a new message starts its own time, and a closed one leaves nothing behind", () => {
  const { notice, root, close, waiting, send } = setup();
  notice.show("First");
  const first = waiting();
  notice.show("Second");
  assert.notEqual(waiting(), first);
  send(close, "click");
  assert.equal(root.hidden, true);
  assert.equal(waiting(), null);
});

test("only a message with something to do has a button", () => {
  const { notice, root, action } = setup();
  let done = 0;
  notice.show("A problem", () => { done++; });
  assert.equal(action.hidden, false);
  action.onclick();
  assert.equal(done, 1);
  assert.equal(root.hidden, true);
  notice.show("Another");
  assert.equal(action.hidden, true);
});

test("good news does not look like an error, and the next error does", () => {
  const { notice, classes } = setup();
  notice.show("Report saved", null, true);
  assert.ok(classes.has("good"));
  notice.show("A problem");
  assert.ok(!classes.has("good"));
});
