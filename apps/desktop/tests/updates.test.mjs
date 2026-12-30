import assert from "node:assert/strict";
import test from "node:test";
import { changeLines, createUpdates } from "../frontend/updates.mjs";
import { english } from "./english.mjs";

english();
class Node extends EventTarget {
  hidden = false; disabled = false; textContent = ""; open = false; children = [];
  replaceChildren(...children) { this.children = children; }
  removeAttribute() { this.value = undefined; }
  focus() {}
  showModal() { this.open = true; }
  close() { this.open = false; }
  click() { this.dispatchEvent(new Event("click")); }
}
const version = { version: "0.2.0", current: "0.1.0", changes: "- Export to EPUB\n- Updates\n" };
const settle = () => new Promise(resolve => setImmediate(resolve));

function setup({ found = version, download = async () => true, look = async () => found, leave } = {}) {
  const parts = Object.fromEntries(["title", "current", "changes", "status", "progress", "now", "later"].map(name => [name, new Node()]));
  const dialog = Object.assign(new Node(), { querySelector: query => parts[/"(.+)"/u.exec(query)[1]] });
  const button = new Node(), log = [], timers = new Map();
  let next = 0;
  const updates = createUpdates({
    dialog, buttons: [button], element: (_, text) => text, look, channel: receive => receive,
    invoke: async (command, args) => {
      log.push(command);
      if (command === "check_update") return found;
      if (command === "download_update") return download(args.progress);
    },
    leave: leave ?? (install => install()), say: text => log.push(text),
    clock: { setInterval: run => { timers.set(++next, run); return next; }, clearInterval: id => timers.delete(id) },
  });
  return { updates, dialog, button, log, timers, ...parts };
}

test("the changes of a version are read from its list", () => {
  assert.deepEqual(changeLines("\r\n- One, with *stars*\r\n* Two\n\nThree\n"), ["One, with *stars*", "Two", "Three"]);
});

test("a version found at the start only shows its button", async () => {
  const { updates, dialog, button, log, title, current, changes } = setup();
  updates.watch(true);
  await settle();
  assert.deepEqual([button.hidden, button.textContent, dialog.open], [false, "Plume 0.2.0 is available", false]);
  assert.deepEqual(log, []);
  button.click();
  assert.equal(dialog.open, true);
  assert.deepEqual([title.textContent, current.textContent, changes.children], ["Plume 0.2.0 is available", "You have version 0.1.0.", ["Export to EPUB", "Updates"]]);
});

test("looking stops when the author no longer wants it, and says nothing without a connection", async () => {
  let looked = 0;
  const { updates, log, timers } = setup({ look: async () => { looked++; throw new Error("offline"); } });
  updates.watch(true); updates.watch(true);
  assert.deepEqual([looked, timers.size], [1, 1]);
  [...timers.values()][0]();
  await settle();
  updates.watch(false); updates.watch(false);
  assert.deepEqual([looked, timers.size, log], [2, 0, []]);
});

test("the author who asks always gets an answer", async () => {
  const none = setup({ found: null });
  await none.updates.check();
  assert.equal(none.log.at(-1), "You have the latest version of Plume.");
  assert.equal(none.dialog.open, false);
  const some = setup();
  await some.updates.check();
  assert.equal(some.dialog.open, true);
});

test("one click downloads, then leaves and installs", async () => {
  let left = 0;
  const { updates, dialog, now, log, progress } = setup({ download: async report => { report(40); return true; }, leave: install => { left++; return install(); } });
  await updates.check();
  now.click();
  assert.equal(now.disabled, true);
  await settle();
  assert.deepEqual([left, dialog.open, progress.value, progress.hidden], [1, false, 40, true]);
  assert.deepEqual(log.slice(-2), ["download_update", "install_update"]);
});

test("a download kept back by the author is not asked for twice", async () => {
  const { updates, now, button, log } = setup({ leave: async () => {} });
  await updates.check();
  now.click(); await settle();
  button.click(); now.click(); await settle();
  assert.equal(log.filter(name => name === "download_update").length, 1);
});

test("a cancelled download installs nothing, even when it was just complete", async () => {
  let finish;
  const { updates, dialog, now, later, log } = setup({ download: () => new Promise(resolve => { finish = resolve; }) });
  await updates.check();
  now.click(); await settle();
  assert.equal(later.textContent, "Cancel");
  later.click();
  finish(true); await settle();
  assert.ok(log.includes("cancel_update") && !log.includes("install_update"));
  assert.deepEqual([dialog.open, later.textContent, now.disabled], [true, "Later", false]);
});

test("a failed download says why and changes nothing", async () => {
  const { updates, dialog, now, status, log } = setup({ download: async () => { throw new Error("no connection"); } });
  await updates.check();
  now.click(); await settle();
  assert.deepEqual([status.textContent, dialog.open, now.disabled], ["no connection", true, false]);
  assert.ok(!log.includes("install_update"));
});
