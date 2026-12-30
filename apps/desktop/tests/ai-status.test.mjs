import assert from "node:assert/strict";
import test from "node:test";
import { english } from "./english.mjs";

globalThis.document ??= { addEventListener() {} };
globalThis.window ??= { addEventListener() {} };
globalThis.setInterval = () => 0;
const { connectionView, createAiStatus, modelsInUse, savedModels } = await import("../frontend/ai-status.mjs");

english();

const local = { enabled: true, provider: "local", endpoint: "http://127.0.0.1:8080", model: "writer", models: null };

test("tasks are grouped by the model that really runs them", () => {
  const ai = { ...local, models: { rewrite: null, review: "critic", question: "gone" } };
  assert.deepEqual(modelsInUse(ai), [
    { id: "writer", tasks: ["rewrite"], missing: [] },
    { id: "critic", tasks: ["review"], missing: [] },
    { id: "gone", tasks: ["question", "page"], missing: [] },
  ]);
  // The server runs what it has loaded: the connection's model, else the first one.
  assert.deepEqual(modelsInUse(ai, [{ id: "critic" }, { id: "writer" }]), [
    { id: "writer", tasks: ["rewrite", "question", "page"], missing: ["gone"] },
    { id: "critic", tasks: ["review"], missing: [] },
  ]);
  assert.deepEqual(modelsInUse(local, [{ id: "other" }]), [
    { id: "other", tasks: ["rewrite", "review", "question", "page"], missing: ["writer"] },
  ]);
  assert.deepEqual(modelsInUse(local, []), []);
});

test("every model of the settings is listed with its state", () => {
  const show = models => models.map(({ id, tasks, own, state }) => [id, tasks.join(), own, state]);
  const ai = { ...local, provider: "chatgpt", model: "plan-new", models: { rewrite: "writer", review: "plan-old", question: "writer" } };
  assert.deepEqual(show(savedModels(ai, "connected", modelsInUse(ai), ["plan-new", "plan-old"])), [
    ["writer", "rewrite,question,page", false, "error"],
    ["plan-old", "review", false, "connected"],
    ["plan-new", "", true, "connected"],
  ]);
  // The local server runs another model in place of an absent one, which stays listed.
  const loaded = [{ id: "writer" }];
  const mixed = { ...local, models: { review: "critic" } };
  assert.deepEqual(show(savedModels(mixed, "connected", modelsInUse(mixed, loaded), ["writer"])), [
    ["writer", "rewrite,review,question,page", true, "connected"],
    ["critic", "", false, "error"],
  ]);
  // When the connection does not answer, none of them can run.
  assert.deepEqual(show(savedModels(mixed, "error", [])), [
    ["writer", "rewrite,question,page", true, "error"],
    ["critic", "review", false, "error"],
  ]);
});

function setup(ai, answers) {
  const node = () => ({ addEventListener() {}, setAttribute() {}, focus() {} });
  const root = { hidden: true, open: false, dataset: {}, addEventListener() {}, querySelector: node, contains: () => false };
  const label = { textContent: "" };
  const calls = [];
  const screen = { ai, root, label, calls, key: false };
  const status = createAiStatus({
    root, label, contents: { replaceChildren() {} }, element: node, settings: () => screen.ai,
    hasApiKey: () => screen.key, openSettings() {},
    async invoke(command, args) {
      calls.push([command, args]);
      return answers[command](args);
    },
  });
  return Object.assign(screen, { check: status.check, read: () => [root.dataset.state, label.textContent] });
}

test("the status bar tells what the connection answers", async () => {
  let loaded = [{ id: "writer", context_window: 32768 }];
  const screen = setup({ ...local, enabled: false }, {
    local_models: () => { if (!loaded) throw "stopped"; return loaded; },
    plan_status: () => ({ signed_in: true, plan_usage: true }),
    plan_models: () => [{ slug: "plan-model" }],
  });
  await screen.check();
  assert.equal(screen.root.hidden, true);
  assert.deepEqual(screen.calls, []);

  screen.ai = local;
  await screen.check();
  assert.equal(screen.root.hidden, false);
  assert.deepEqual(screen.read(), ["connected", "Local server · writer"]);
  // Drawing the window again asks nothing. A later check finds what changed.
  await screen.check();
  assert.equal(screen.calls.length, 1);
  loaded = [];
  await screen.check(true);
  assert.deepEqual(screen.read(), ["attention", "AI not ready"]);
  loaded = null;
  await screen.check(true);
  assert.deepEqual(screen.read(), ["error", "AI not available"]);

  screen.ai = { ...local, provider: "chatgpt", model: "plan-model" };
  await screen.check();
  assert.deepEqual(screen.read(), ["connected", "ChatGPT plan · plan-model"]);
  assert.deepEqual(screen.calls.slice(-2), [["plan_status", { provider: "openai" }], ["plan_models", { provider: "openai" }]]);
  // The list is kept: a later check only reads the sign-in.
  await screen.check(true);
  assert.equal(screen.calls.at(-1)[0], "plan_status");
  // A model the plan does not offer shows before a request fails.
  screen.ai = { ...screen.ai, models: { question: "writer" } };
  await screen.check();
  assert.deepEqual(screen.read(), ["attention", "ChatGPT plan · plan-model, writer"]);

  // The metered API is never contacted to know its state.
  const asked = screen.calls.length;
  screen.ai = { ...local, provider: "openai", model: "paid-model" };
  await screen.check();
  assert.deepEqual(screen.read(), ["error", "AI not available"]);
  screen.key = true;
  await screen.check(true);
  assert.deepEqual(screen.read(), ["ready", "OpenAI API · paid-model"]);
  screen.ai = { ...local, provider: null };
  await screen.check();
  assert.deepEqual(screen.read(), ["attention", "AI not ready"]);
  assert.equal(screen.calls.length, asked);
});

test("each connection in use answers for its own tasks", async () => {
  const ai = { ...local, connections: { review: "chatgpt" }, models: { review: "plan-model" } };
  assert.deepEqual(modelsInUse(connectionView(ai, "local"), [{ id: "writer" }]), [{ id: "writer", tasks: ["rewrite", "question", "page"], missing: [] }]);
  assert.deepEqual(savedModels(connectionView(ai, "chatgpt"), "connected", modelsInUse(connectionView(ai, "chatgpt")), ["plan-model"]),
    [{ id: "plan-model", tasks: ["review"], own: false, missing: false, state: "connected" }]);
  let isRunning = true;
  const screen = setup(ai, {
    local_models: () => { if (!isRunning) throw "stopped"; return [{ id: "writer" }]; },
    plan_status: () => ({ signed_in: true, plan_usage: true }),
    plan_models: () => [{ slug: "plan-model" }],
  });
  await screen.check();
  assert.deepEqual(screen.read(), ["connected", "Local server, ChatGPT plan"]);
  // One connection that does not answer shows, and the other one still works.
  isRunning = false;
  await screen.check(true);
  assert.deepEqual(screen.read(), ["error", "ChatGPT plan · plan-model"]);
});

test("a late answer about the former connection is ignored", async () => {
  let answer;
  const screen = setup(local, {
    local_models: ({ endpoint }) => endpoint.endsWith("8080") ? new Promise(resolve => { answer = resolve; }) : [{ id: "new" }],
  });
  const first = screen.check();
  assert.deepEqual(screen.read(), ["checking", "Checking the connection…"]);
  screen.ai = { ...local, endpoint: "http://127.0.0.1:9090" };
  await screen.check();
  answer([{ id: "old" }]);
  await first;
  assert.deepEqual(screen.read(), ["connected", "Local server · new"]);
});
