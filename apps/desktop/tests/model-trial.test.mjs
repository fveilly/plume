import test from "node:test";
import assert from "node:assert/strict";
import {
  trialConfigurations, initialRows, sameRequest, trialConnection, connectionOf, trialSource, runOrder, wordDiff, settingsTask,
  sourceOptions, defaultSource, scopeOf, matchesTrialSource,
} from "../frontend/model-trial.mjs";
import { connectionsInUse, serverOf, sourcesOf, taskConfiguration, taskConnection, withTaskConfiguration } from "../frontend/ai-settings.mjs";

test("a run adds one to four distinct configurations with a model each", () => {
  const row = (model, effort = null, connection = "local") => ({ connection, model, effort });
  assert.equal(trialConfigurations([row("a")]).error, undefined);
  assert.equal(trialConfigurations([]).error, "model-trial-add-count");
  assert.equal(trialConfigurations([row("a"), row("b"), row("c"), row("d"), row("e")]).error, "model-trial-add-count");
  assert.equal(trialConfigurations([row("a"), row("  ")]).error, "model-trial-model-required");
  assert.equal(trialConfigurations([row("a", "high"), row(" a ", "high")]).error, "model-trial-duplicate");
  assert.deepEqual(trialConfigurations([row(" a ", ""), row("a", "high")]).configurations,
    [{ connection: "local", model: "a", effort: null }, { connection: "local", model: "a", effort: "high" }]);
  // The same settings on two connections are two configurations.
  assert.equal(trialConfigurations([row("a", "high"), row("a", "high", "chatgpt")]).error, undefined);
});

test("each task offers the sources it can read and freezes its own request", () => {
  const chapter = { binding: { document_id: "doc" }, scenes: [{ id: "s1", title: "Quai" }, { id: "s2" }] };
  const selection = { start: 3, end: 9 };
  const open = { chapter, sceneId: "s2", editScene: "s2", selection: null, include_canon: true };
  assert.deepEqual(sourceOptions("review", open).map(option => option.value), ["chapter", "scene:s1", "scene:s2"]);
  assert.deepEqual(sourceOptions("replace", open), [], "replacing needs a selection");
  assert.deepEqual(sourceOptions("continue", open).map(option => option.value), ["scene:s1", "scene:s2"]);
  assert.equal(defaultSource("continue", open), "scene:s2", "the scene at the caret comes first");
  assert.equal(defaultSource("review", open), "chapter");
  const selected = { ...open, selection };
  assert.equal(defaultSource("replace", selected), "selection");
  assert.equal(defaultSource("continue", selected), "scene:s2");
  assert.deepEqual(scopeOf("selection", selected), { kind: "selection", scene_id: "s2", selection_utf16: selection });
  assert.deepEqual(scopeOf("scene:s1", open), { kind: "scene", scene_id: "s1" });
  assert.deepEqual(sourceOptions("review", { chapter: null }), []);

  const review = trialSource("review", { ...open, scope: { kind: "chapter" } }, "  ");
  assert.equal(review.source.turn.kind, "evaluate");
  assert.equal(review.source.turn.instruction, null);
  assert.equal(review.source.turn.include_canon, true);
  const scope = scopeOf("selection", selected);
  assert.equal(trialSource("replace", { ...open, scope: { kind: "chapter" } }, "Plus sobre.").error, "model-trial-source-replace-unavailable");
  assert.equal(trialSource("replace", { ...open, scope }, " ").error, "model-trial-instruction-required-error");
  assert.deepEqual(trialSource("replace", { ...open, scope }, " Plus sobre. ").source,
    { task: "replace", binding: chapter.binding, scope, instruction: "Plus sobre." });
  assert.equal(trialSource("continue", { ...open, scope: { kind: "chapter" } }, "").error, "model-trial-source-continue-unavailable");
  assert.equal(trialSource("continue", { ...open, scope: scopeOf("scene:s1", open) }, "").source.scene_id, "s1");
  assert.equal(trialSource("review", { chapter: null }, "").error, "model-trial-needs-chapter");
  assert.equal(settingsTask("continue"), "rewrite");
  assert.equal(settingsTask("review"), "review");
});

test("waiting runs go in settings order, so the list does not reveal the labels", () => {
  const variant = (model, finished = false) => ({ finished, configuration: finished ? undefined : { connection: "local", model, effort: null } });
  assert.deepEqual(runOrder([variant("c"), variant("a", true), variant("a"), variant("b")]), [2, 3, 0]);
});

test("a captured scene selection survives only an autosave of the exact captured text", () => {
  const prefix = "\uFEFF# Quai éclairé\r\n\r\n";
  const original = "La cloche sonne.\r\n";
  const suffix = "\r\n***\r\n\r\nLe port ferme.\r\n";
  const binding = { document_id: "doc", revision_id: "before", revision_sha256: "old-hash" };
  const scene = { id: "s1", byte_range: { start: Buffer.byteLength(prefix), end: Buffer.byteLength(prefix + original) } };
  const captured = {
    available: true, projectId: "project", dirty: true, editScene: "s1",
    raw: "La cloche se tait.\r\n",
    chapter: { binding, text: prefix + original + suffix, scenes: [scene] },
  };
  const saved = {
    ...captured, dirty: false,
    chapter: { ...captured.chapter, text: prefix + captured.raw + suffix,
      binding: { ...binding, revision_id: "after", revision_sha256: "new-hash" } },
  };
  assert.equal(matchesTrialSource(captured, captured), true);
  assert.equal(matchesTrialSource(captured, saved), true);
  assert.equal(matchesTrialSource(captured, { ...saved, dirty: true }), false);
  assert.equal(matchesTrialSource(captured, { ...saved, raw: original }), false);
  assert.equal(matchesTrialSource(captured, { ...saved, editScene: null }), false);
  assert.equal(matchesTrialSource(captured, { ...saved, projectId: "other" }), false);
  assert.equal(matchesTrialSource(captured, { ...saved, chapter: { ...saved.chapter, text: prefix + captured.raw } }), false);
  assert.equal(matchesTrialSource({ ...captured, dirty: false }, saved), false);
});

test("word changes keep the shared words and mark the others", () => {
  assert.deepEqual(wordDiff("Le porteur traverse le quai.", "Le porteur passe le quai."), [
    { kind: "same", text: "Le porteur " },
    { kind: "removed", text: "traverse" },
    { kind: "added", text: "passe" },
    { kind: "same", text: " le quai." },
  ]);
  assert.deepEqual(wordDiff("", "Nouveau."), [{ kind: "added", text: "Nouveau." }]);
});

test("plan connections are recorded by kind and read back as the Settings connection", () => {
  assert.equal(trialConnection("chatgpt"), "subscription");
  assert.equal(trialConnection("local"), "local");
  assert.equal(connectionOf("subscription", "local"), "chatgpt");
  assert.equal(connectionOf(null, "local"), "local", "older records follow the saved connection");
  // A record says "local". The server that has the model runs it, the saved one first.
  const servers = [{ id: "local", models: ["small", "both"] }, { id: "local-2", models: ["large", "both"] }];
  assert.equal(trialConnection("local-2"), "local");
  assert.equal(connectionOf("local", "local", servers, "large"), "local-2");
  assert.equal(connectionOf("local", "local-2", servers, "both"), "local-2");
  assert.equal(connectionOf("local", "chatgpt", servers, "gone"), "local");
});

test("previews must share one provider-independent request", () => {
  assert.equal(sameRequest([]), false);
  assert.equal(sameRequest([{}, {}]), false);
  assert.equal(sameRequest([{ prompt_sha256: "x" }, { prompt_sha256: "x" }]), true);
  assert.equal(sameRequest([{ prompt_sha256: "x" }, { prompt_sha256: "y" }]), false);
});

test("the first rows start from the saved review settings and another effort", () => {
  const local = { id: "local", efforts: ["low", "medium", "high"], models: ["served"] };
  assert.deepEqual(initialRows({ connection: "local", model: "m", effort: "low" }, [local]),
    [{ connection: "local", model: "m", effort: "low" }, { connection: "local", model: "m", effort: "medium" }]);
  assert.equal(initialRows({ connection: "local", model: "m", effort: "high" }, [local])[1].effort, "medium");
  assert.equal(initialRows({ connection: "local", model: "m", effort: null }, [local])[1].effort, "medium");
  // A local server that chooses its model starts from the first loaded one.
  assert.deepEqual(initialRows({ connection: "local", model: "", effort: null }, [{ ...local, efforts: [] }]),
    [{ connection: "local", model: "served", effort: null }, { connection: "local", model: "served", effort: null }]);
  // Without the saved connection, the first available one starts at its default effort.
  assert.deepEqual(initialRows({ connection: "mock", model: "x", effort: "high" }, [local])[0],
    { connection: "local", model: "served", effort: null });
  assert.deepEqual(initialRows({ connection: "local", model: "m", effort: null }, []), []);
});

test("a chosen configuration changes only the review task and keeps legacy effort for the others", () => {
  const settings = { theme: "dark", ai: { provider: "openai", model: "base", effort: "medium" } };
  assert.deepEqual(taskConfiguration(settings.ai, "review"), { model: "base", effort: "medium" });
  const next = withTaskConfiguration(settings, "review", { model: "large", effort: "high" });
  assert.equal(next.theme, "dark");
  assert.deepEqual(next.ai.efforts, { rewrite: "medium", review: "high", question: "medium", page: "medium" });
  assert.deepEqual(next.ai.models, { rewrite: null, review: "large", question: null, page: null });
  assert.deepEqual(taskConfiguration(next.ai, "review"), { model: "large", effort: "high" });
  assert.deepEqual(taskConfiguration(next.ai, "rewrite"), { model: "base", effort: "medium" });
  // Choosing the connection model stores no override, so the task follows the connection.
  const back = withTaskConfiguration(next, "review", { model: "base", effort: null });
  assert.equal(back.ai.models.review, null);
  assert.equal(back.ai.efforts.review, null);
  assert.equal(settings.ai.models, undefined, "the original settings are unchanged");
});

test("a task can keep its own connection, with its own model", () => {
  const settings = { ai: { provider: "local", model: "served", models: null, efforts: null } };
  const next = withTaskConfiguration(settings, "review", { connection: "chatgpt", model: "plan-large", effort: "high" });
  assert.deepEqual(next.ai.connections, { rewrite: null, review: "chatgpt", question: null, page: null });
  assert.deepEqual(connectionsInUse(next.ai), ["local", "chatgpt"]);
  assert.equal(taskConnection(next.ai, "review"), "chatgpt");
  assert.deepEqual(taskConfiguration(next.ai, "review"), { model: "plan-large", effort: "high" });
  assert.deepEqual(taskConfiguration(next.ai, "question"), { model: "served", effort: null });
  // The main connection's model is never used on another one.
  assert.equal(taskConfiguration({ ...next.ai, models: null }, "review").model, "");
  const back = withTaskConfiguration(next, "review", { connection: "local", model: "served", effort: null });
  assert.equal(back.ai.connections, null);
  assert.equal(back.ai.models.review, null);
  // The same name on another connection is a choice, not the default.
  assert.equal(withTaskConfiguration(settings, "review", { connection: "chatgpt", model: "served", effort: null }).ai.models.review, "served");
});

test("the text of a page follows the questions until it has its own choice", () => {
  const ai = { provider: "chatgpt", model: "main", connections: { question: "local" }, models: { question: "small" }, efforts: { question: "high" } };
  assert.deepEqual([taskConnection(ai, "page"), taskConfiguration(ai, "page")], ["local", { model: "small", effort: "high" }]);
  // On the main connection, the model of the questions means nothing.
  const apart = { ...ai, connections: { question: "local", page: "chatgpt" } };
  assert.deepEqual([taskConnection(apart, "page"), taskConfiguration(apart, "page").model], ["chatgpt", "main"]);
  assert.equal(taskConfiguration({ ...apart, models: { question: "small", page: "writer" } }, "page").model, "writer");
});

test("the sources of older settings are those in use and a server whose address was entered", () => {
  const ai = { provider: "chatgpt", model: "main", endpoint: "http://127.0.0.1:8080" };
  assert.deepEqual(sourcesOf(ai), ["chatgpt"]);
  assert.deepEqual(sourcesOf({ ...ai, endpoint: "http://127.0.0.1:9000" }), ["local", "chatgpt"]);
  assert.deepEqual(sourcesOf({ ...ai, connections: { review: "openai" } }), ["chatgpt", "openai"]);
  // Once they are listed, only the author adds one.
  assert.deepEqual(sourcesOf({ ...ai, endpoint: "http://127.0.0.1:9000", sources: ["chatgpt", "openai"] }), ["chatgpt", "openai"]);
});

test("each local server has its own address, and older settings have one", () => {
  const older = { provider: "local", model: "small", endpoint: "http://127.0.0.1:9000", context_window: 8192, output_limit: 1024 };
  assert.deepEqual(serverOf(older, "local"), { id: "local", name: "", endpoint: "http://127.0.0.1:9000",
    models: ["small"], context_window: 8192, output_limit: 1024 });
  const servers = [{ id: "local", name: "", endpoint: "http://127.0.0.1:9000" }, { id: "local-2", name: "Strata", endpoint: "http://127.0.0.1:9100" }];
  const ai = { ...older, servers, sources: ["chatgpt", "local-2", "local"] };
  assert.equal(serverOf(ai, "local-2").endpoint, "http://127.0.0.1:9100");
  assert.equal(serverOf(ai, "local-3").endpoint, "", "a server that is not saved never borrows an address");
  assert.deepEqual(sourcesOf(ai), ["local", "local-2", "chatgpt"]);
});
