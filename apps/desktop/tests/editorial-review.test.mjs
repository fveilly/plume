import test from "node:test";
import assert from "node:assert/strict";
import { createEditorialReview, editorialTarget, initialEditorialScope, inlineEditorialReport, scoreGrade } from "../frontend/editorial-review.mjs";

test("the launch scope defaults to the chapter and uses exact offsets when text is selected", () => {
  const context = { sceneId: "scene", editScene: "scene", selection: null };
  assert.equal(initialEditorialScope(context), "chapter");
  assert.deepEqual(editorialTarget("scene", context), { kind: "scene", scene_id: "scene" });
  context.selection = { start: 5, end: 14 };
  assert.equal(initialEditorialScope(context), "selection");
  assert.deepEqual(editorialTarget("selection", context), {
    kind: "selection", scene_id: "scene", selection_utf16: context.selection,
  });
  context.selection = null;
  assert.deepEqual(editorialTarget("selection", context), { kind: "chapter" });
});

test("editorial grade bands use tenths with explicit coverage for missing scores", () => {
  assert.deepEqual([null, 39, 40, 59, 60, 69, 70, 79, 80, 89, 90, 100].map(scoreGrade),
    ["unscored", "rework", "weaknesses", "weaknesses", "revision", "revision", "solid",
      "solid", "convincing", "convincing", "excellent", "excellent"]);
});

class NodeStub {
  constructor(text) { this.textContent = text; }
  children = [];
  dataset = {};
  value = "";
  events = {};
  setAttribute() {}
  focus() {}
  append(...children) { this.children.push(...children); }
  replaceChildren(...children) { this.children = children; }
  addEventListener(event, callback) { this.events[event] = callback; }
  closest() { return this; }
  querySelector() { return null; }
  querySelectorAll() { return []; }
}

function panel({ billing = "unmetered", configured = true, consent = false, finish = async () => null } = {}) {
  const events = [];
  const nodes = new Map();
  const $ = id => {
    if (!nodes.has(id)) nodes.set(id, new NodeStub());
    return nodes.get(id);
  };
  const chapter = { binding: { document_id: "chapter" } };
  const review = createEditorialReview({
    $, element: (_, text) => new NodeStub(text), button: () => new NodeStub(),
    context: () => ({ chapter, projectId: "book", open: true, available: true, configured, raw: "text" }),
    save: async () => { events.push("save"); return true; },
    preview: async turn => { events.push(turn.scope.kind); return { run_id: "run", route: { billing_mode: billing } }; },
    run: async () => { events.push("run"); return finish(); },
    stop: async id => { events.push(id); return true; },
    approve: async () => { events.push("consent"); return consent; },
    scopedTitle: scope => scope.kind,
  });
  review.sync();
  return {
    events,
    error: () => $("editorial-error").textContent,
    disabled: () => $("editorial-submit").disabled,
    stop: () => $("editorial-stop").events.click(),
    submit: async () => {
      $("editorial-form").events.submit({ preventDefault() {} });
      await new Promise(resolve => setImmediate(resolve));
    },
  };
}

test("opening the panel is passive and one action evaluates the chapter", async () => {
  const ui = panel();
  assert.deepEqual(ui.events, []);
  await ui.submit();
  assert.deepEqual(ui.events, ["save", "chapter", "run"]);
});

test("metered evaluation is gated and an unconfigured connection stays idle", async () => {
  const metered = panel({ billing: "metered_api" });
  await metered.submit();
  assert.deepEqual(metered.events, ["save", "chapter", "consent"]);
  const absent = panel({ configured: false });
  assert.equal(absent.disabled(), true);
  await absent.submit();
  assert.deepEqual(absent.events, []);
});

test("a provider failure allows retry and stop targets the explicit run", async () => {
  const failing = panel({ finish: async () => { throw new Error("Connection unavailable"); } });
  await failing.submit();
  assert.equal(failing.error(), "Connection unavailable");
  assert.equal(failing.disabled(), false);
  const reply = Promise.withResolvers();
  const running = panel({ finish: () => reply.promise });
  await running.submit();
  assert.equal(running.disabled(), true);
  await running.stop();
  assert.deepEqual(running.events, ["save", "chapter", "run", "run"]);
  reply.resolve(null);
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(running.disabled(), false);
  assert.equal(running.error(), "");
});

test("a review in the chat names what it read and never makes up a grade", () => {
  const all = node => [node, ...node.children.flatMap(all)];
  const report = (kind, assessment) => {
    const stub = {
      element: (tag, text, className) => Object.assign(new NodeStub(text), { tag, className }), metadata: new NodeStub(""),
      disclosure: (key, label) => { const panel = new NodeStub(typeof label === "string" ? label : ""); if (typeof label !== "string") panel.append(label); return panel; },
      recommendation: item => new NodeStub(item.title),
    };
    return all(inlineEditorialReport({ review: { rubric_version: 1, scope: { target: { kind }, source: { revision_id: "r" } }, configuration: { model: "m" },
      assessment: { global_score: null, overall: "", complete: true, strengths: [], categories: [], recommendations: [], ...assessment } } }, stub));
  };
  const score = nodes => nodes.find(node => node.className === "assistant-score");
  const texts = nodes => nodes.map(node => node.textContent);

  const partial = report("scene", { complete: false, global_score: 69, recommendations: [{ title: "one" }, { title: "two" }],
    categories: [{ category: "style", score: 72, status: "evaluated" }, { category: "dialogue", score: null, status: "not_applicable" }] });
  assert.ok(texts(partial).includes("editorial-review-scene") && texts(partial).includes("editorial-partial"));
  assert.match(score(partial).textContent, /^6.9 \/ 10$/);
  assert.equal(score(partial).dataset.scored, "true");
  const categories = partial.filter(node => node.className === "assistant-category-score").map(node => node.textContent);
  assert.match(categories[0], /^7.2$/);
  assert.equal(categories[1], "editorial-coverage-not_applicable");
  assert.ok(["editorial-recommendations · 2", "one", "two"].every(text => texts(partial).includes(text)));

  const unscored = report("selection", {});
  assert.equal(score(unscored).textContent, "editorial-grade-unscored");
  assert.equal(score(unscored).dataset.scored, "false");
  assert.ok(texts(unscored).includes("editorial-no-recommendation"));
});
