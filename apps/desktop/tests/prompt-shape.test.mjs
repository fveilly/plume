import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { needsRoom } from "../frontend/prompt-shape.mjs";

test("a message leaves the line of the buttons when it does not fit there", () => {
  const measure = text => text.length * 7;
  assert.equal(needsRoom("", 406, measure), false);
  assert.equal(needsRoom("x".repeat(44), 406, measure), false);
  assert.equal(needsRoom("x".repeat(45), 406, measure), true);
  // The same message fits a wider prompt, and a new line never does.
  assert.equal(needsRoom("x".repeat(45), 700, measure), false);
  assert.equal(needsRoom("a\nb", 700, measure), true);
  assert.equal(needsRoom("x".repeat(401), 9000, () => assert.fail()), true);
});

test("what is attached stands before the text of the message", () => {
  const html = readFileSync(new URL("../frontend/index.html", import.meta.url), "utf8");
  const form = html.slice(html.indexOf('<form id="rewrite-form">'), html.indexOf("</form>", html.indexOf('<form id="rewrite-form">')));
  const order = ['class="rewrite-context"', 'id="rewrite-clear-passage"', 'id="assistant-attached-review"', 'id="rewrite-actions"', 'id="rewrite-instruction"', 'id="rewrite-send"', 'id="rewrite-stop"'].map(part => form.indexOf(part));
  assert.ok(order.every((place, index) => place > (order[index - 1] ?? -1)));
  // Only the send button submits.
  for (const [button] of form.matchAll(/<button[^>]*>/g)) assert.match(button, button.includes('id="rewrite-send"') ? /type="submit"/ : /type="button"/);
});
