import assert from "node:assert/strict";
import test from "node:test";
import { english } from "./english.mjs";
import { createPlanUsage, openAiAttemptDetails } from "../frontend/provider-usage.mjs";

english();

test("the attempt display preserves zero and keeps project token limits distinct", () => {
  const detail = openAiAttemptDetails({
    provider: "openai_responses",
    result: { openai_response: {
      organization: "org-fixture",
      requests: { limit: 60, remaining: 0, reset_after: "1s" },
      tokens: { reset_after: "6m0s" },
      project_tokens: { remaining: 50 },
    } },
  });
  assert.deepEqual(detail, {
    organization: "org-fixture",
    windows: [
      ["Requests", "0 remaining · limit 60 · reset after 1s"],
      ["Tokens", "reset after 6m0s"],
      ["Project tokens", "50 remaining"],
    ],
  });
});

test("legacy and pending attempts have unknown API details, and local attempts have none", () => {
  const unavailable = { organization: "Unavailable", windows: [] };
  assert.deepEqual(openAiAttemptDetails({ provider: "openai_responses", result: null }), unavailable);
  assert.deepEqual(openAiAttemptDetails({ provider: "openai_responses", result: { usage: { input_tokens: 42 } } }), unavailable);
  assert.equal(openAiAttemptDetails({ provider: "llama_cpp", result: { usage: {} } }), null);
});

test("the plan usage panel reads local totals and leaves the external allowance page on demand", async () => {
  const element = (tag, text) => ({
    tag, text, children: [], events: {},
    append(...children) { this.children.push(...children); },
    replaceChildren(...children) { this.children = children; },
    addEventListener(event, callback) { this.events[event] = callback; },
  });
  const elements = new Map([
    ["#plan-usage-status", element("p")],
    ["#plan-usage-manage", element("button")],
    ["#plan-usage-table", { tBodies: [element("tbody")] }],
  ]);
  const dialog = Object.assign(element("dialog"), {
    querySelector: id => elements.get(id),
    showModal() { this.open = true; },
  });
  const calls = [];
  const day = (requests, input_tokens, output_tokens) => ({ requests, input_tokens, output_tokens });
  const open = createPlanUsage({ dialog, element, invoke: async (command, args) => {
    calls.push([command, args]);
    return { today: day(0, 0, 0), last_7_days: day(1, 25, 4), last_30_days: day(2, 55, 9) };
  } });
  assert.deepEqual(calls, []);
  await open("openai");
  assert.deepEqual(calls, [["plan_usage", { provider: "openai" }]]);
  const table = elements.get("#plan-usage-table");
  assert.equal(table.hidden, false);
  assert.deepEqual(table.tBodies[0].children.map(row => row.children.map(cell => cell.text)), [
    ["Today", "0", "0", "0"],
    ["7 days", "1", "25", "4"],
    ["30 days", "2", "55", "9"],
  ]);
  await elements.get("#plan-usage-manage").events.click();
  assert.deepEqual(calls.at(-1), ["plan_manage_usage", { provider: "openai" }]);
});
