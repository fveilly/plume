import assert from "node:assert/strict";
import test from "node:test";
import { createVersionsWindow } from "../frontend/versions.mjs";
import { english } from "./english.mjs";

english();

class Node extends EventTarget {
  children = []; dataset = {}; attributes = {}; textContent = ""; hidden = false; disabled = false;
  constructor(tag) { super(); this.tag = tag; }
  append(...nodes) { this.children.push(...nodes); }
  replaceChildren(...nodes) { this.children = nodes; }
  setAttribute(name, value) { this.attributes[name] = value; }
  removeAttribute(name) { delete this.attributes[name]; }
  querySelector() { return null; }
  querySelectorAll(tag) { return this.children.flatMap(node => [...(node.tag === tag ? [node] : []), ...node.querySelectorAll(tag)]); }
  click() { if (!this.disabled) this.dispatchEvent(new Event("click")); }
}
const element = (tag, text) => Object.assign(new Node(tag), text === undefined ? {} : { textContent: text });
const settle = () => new Promise(resolve => setImmediate(resolve));
const chapter = { binding: { document_id: "c1", revision_id: "now" }, text: "Now" };

function setup({ versions, restore = async () => {}, texts = {} }) {
  const parts = {}, dialog = new Node("dialog"), drawn = [], copied = [];
  dialog.querySelector = selector => parts[selector.match(/"(.+)"/u)[1]] ??= new Node("div");
  dialog.showModal = () => { dialog.open = true; };
  dialog.close = () => { dialog.open = false; dialog.dispatchEvent(new Event("close")); };
  const request = async (name, { revision_id }) => name === "chapter_versions" ? versions : texts[revision_id] ?? `Text ${revision_id}`;
  const view = createVersionsWindow({ dialog, element, request, restore, copy: async text => { copied.push(text); },
    draw: (_, __, before, after) => drawn.push([before, after]) });
  return { view, parts, dialog, drawn, copied, rows: () => parts.list.querySelectorAll("button") };
}
const version = (revision_id, minute, end = "pause") => ({ revision_id, recorded_at_unix_ms: new Date(2026, 4, 3, 9, minute).getTime(), end });

test("the newest version is compared first, and each says why it was kept", async () => {
  const { view, parts, dialog, drawn, copied, rows } = setup({ versions: [version("b", 40, "cut"), version("a", 5)] });
  await view.open(chapter, "The quay");
  assert.equal(dialog.open, true);
  assert.equal(parts.heading.textContent, "Earlier versions of “The quay”");
  assert.deepEqual(rows().map(row => row.children.slice(1).map(({ textContent }) => textContent)), [["Before a passage was removed"], []]);
  assert.deepEqual(drawn, [["Text b", "Now"]]);
  rows()[1].click();
  await settle();
  assert.deepEqual(drawn[1], ["Text a", "Now"]);
  assert.deepEqual(rows().map(row => row.attributes["aria-current"]), [undefined, "true"]);
  parts.copy.click();
  await settle();
  assert.deepEqual([copied, parts.copy.textContent], [["Text a"], "Text copied"]);
});

test("a slow version does not replace the one selected after it", async () => {
  let arrive;
  const { view, drawn, rows } = setup({ versions: [version("b", 40), version("a", 5)], texts: { b: new Promise(resolve => { arrive = resolve; }) } });
  const opened = view.open(chapter, "The quay");
  await settle();
  rows()[1].click();
  await settle();
  arrive("Late");
  await opened;
  assert.deepEqual(drawn, [["Text a", "Now"]]);
});

test("a version that cannot come back leaves the window open with the reason", async () => {
  let refuse = true;
  const asked = [];
  const { view, parts, dialog } = setup({ versions: [version("a", 5)], restore: async (from, { revision_id }) => {
    asked.push([from.binding.revision_id, revision_id]);
    if (refuse) throw new Error("The chapter changed");
  } });
  await view.open(chapter, "The quay");
  parts.restore.click();
  await settle();
  assert.deepEqual([dialog.open, parts.error.hidden, parts.error.textContent], [true, false, "The chapter changed"]);
  refuse = false;
  parts.restore.click();
  await settle();
  assert.equal(dialog.open, false);
  assert.deepEqual(asked, [["now", "a"], ["now", "a"]]);
});

test("a new chapter has nothing to bring back", async () => {
  const { view, parts } = setup({ versions: [] });
  await view.open(chapter, "The quay");
  assert.deepEqual([parts.empty.hidden, parts.body.hidden, parts.restore.hidden], [false, true, true]);
});
