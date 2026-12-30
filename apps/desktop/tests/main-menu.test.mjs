import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { createMainMenu } from "../frontend/main-menu.mjs";

function setup({ entries = [], mac = false, invoke } = {}) {
  const kept = new Map(entries);
  const calls = [];
  const errors = [];
  const attributes = new Map();
  let time = 1000;
  const button = {
    hidden: false, addEventListener: (type, run) => { button[type] = run; },
    setAttribute: (name, value) => attributes.set(name, value),
    getBoundingClientRect: () => ({ left: 16, bottom: 42 }),
  };
  const menu = createMainMenu({
    button, mac, now: () => time, reportError: error => errors.push(error),
    storage: { getItem: name => kept.get(name) ?? null, setItem: (name, value) => kept.set(name, value), removeItem: name => kept.delete(name) },
    invoke: async (name, values) => { calls.push([name, values]); await invoke?.(name); },
  });
  return { menu, button, calls, errors, kept, attributes, wait: milliseconds => { time += milliseconds; } };
}

test("the menu is behind an icon until the author asks for the bar", async () => {
  const { menu, button, calls, kept } = setup();
  await menu.apply();
  assert.equal(button.hidden, false);
  await menu.choose(true);
  assert.equal(button.hidden, true);
  assert.deepEqual([...kept], [["plume.menu-bar", "shown"]]);
  await button.click();
  await menu.choose(true);
  await menu.choose(false);
  assert.equal(button.hidden, false);
  assert.equal(kept.size, 0);
  assert.deepEqual(calls, [false, true, false].map(shown => ["show_menu_bar", { shown }]));
});

test("the click that closes the menu does not open it again", async () => {
  let close;
  const { button, calls, attributes, wait } = setup({ invoke: () => new Promise(resolve => { close = resolve; }) });
  const first = button.click();
  await button.click();
  assert.deepEqual(calls, [["open_menu", { x: 16, y: 46 }]]);
  assert.equal(attributes.get("aria-expanded"), "true");
  close();
  await first;
  assert.equal(attributes.get("aria-expanded"), "false");
  await button.click();
  assert.equal(calls.length, 1);
  wait(300);
  const second = button.click();
  assert.equal(calls.length, 2);
  close();
  await second;
});

test("the text keeps the focus and its selection", () => {
  let prevented = false;
  setup().button.mousedown({ preventDefault: () => { prevented = true; } });
  assert.equal(prevented, true);
});

test("a menu that cannot open says so, and can be tried again", async () => {
  const { button, calls, errors, wait } = setup({ invoke: () => { throw new Error("no menu"); } });
  await button.click();
  wait(300);
  await button.click();
  assert.equal(errors.length, 2);
  assert.equal(calls.length, 2);
});

test("macOS keeps its menu at the top of the screen", async () => {
  const { menu, button, calls } = setup({ mac: true });
  await menu.apply();
  await menu.choose(false);
  await button.click();
  assert.equal(button.hidden, true);
  assert.deepEqual(calls, []);
});

test("the choice stays out of the settings file", () => {
  const html = readFileSync(new URL("../frontend/index.html", import.meta.url), "utf8");
  assert.doesNotMatch(/<input id="settings-menu-bar"[^>]*>/.exec(html)[0], /name=/);
});
