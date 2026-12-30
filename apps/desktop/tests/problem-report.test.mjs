import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { errorPlain, localize } from "../frontend/localization.mjs";
import { callName, createProblemReport, createRecorder, reportText, windowError } from "../frontend/problem-report.mjs";

const texts = JSON.parse(readFileSync(new URL("../frontend/locales/errors.json", import.meta.url), "utf8"));
localize({ locale: "fr", messages: {}, errors: Object.fromEntries(Object.entries(texts).map(([english, { fr }]) => [english, fr])) },
  { documentElement: {}, querySelectorAll: () => [] });

test("an error enters the journal without the names and paths it tells", () => {
  const known = "could not reach the local server; check that it is running at this address";
  assert.equal(errorPlain(known), known);
  assert.equal(errorPlain("the local server refused to list its models (HTTP 503)"), "the local server refused to list its models (HTTP 503)");
  assert.equal(errorPlain("Le secret d'Élise (os error 5)"), "(os error 5)");
  assert.equal(errorPlain("Le secret d'Élise"), "(another message)");
  for (const english of Object.keys(texts)) {
    const filled = english.replace(/\{\w+\}/gu, "Le secret d'Élise");
    assert.ok(!errorPlain(filled).includes("Élise"), english);
  }
});

test("an error of the window keeps its place, not what it quotes", () => {
  let broken;
  try { JSON.parse("Élise ferma la porte"); } catch (error) { broken = windowError(error); }
  assert.match(broken, /^SyntaxError: /u);
  assert.ok(!broken.includes("ferma"), broken);
  assert.match(broken, /problem-report\.test\.mjs:\d+/u);
  assert.ok(!broken.includes("Users"), broken);
  assert.equal(windowError("Élise"), "(another message)");
});

test("the same failure is written once in ten minutes", () => {
  let time = 0;
  const sent = [], record = createRecorder((kind, text) => { sent.push(`${kind} ${text}`); return Promise.reject(new Error("full")); }, () => time);
  record("error", "a"); record("error", "a"); record("window", "a"); record("error", "b");
  time = 600000;
  record("error", "a");
  assert.deepEqual(sent, ["error a", "window a", "error b", "error a"]);
});

test("a call is named without its values", () => {
  assert.equal(callName("editor_request", { request: { action: "save", text: "Élise" } }), "save");
  assert.equal(callName("editor_request", { request: { action: "knowledge", command: { operation: "wiki", id: "x" } } }), "knowledge/wiki");
  assert.equal(callName("local_models", { endpoint: "http://127.0.0.1" }), "local_models");
});

test("the report has what helps, and no address, folder or book title", () => {
  const given = {
    said: "  The page stayed empty.  ", language: "fr", screen: "1440 x 900, scale 1", system: "Windows 19.0.0", date: "Wed Dec 30 2026",
    facts: { version: "0.1.0", installed: true, system: "windows x86_64", web_view: "140.0", journal: "2026-12-30 10:00:00 error save: x\n" },
    ai: { enabled: true, provider: "local", endpoint: "http://192.168.1.9:8080", model: "C:\\Users\\someone\\models\\qwen.gguf", output_limit: 1024 },
    book: { books: 1, chapters: 37, view: "manuscript write" },
  };
  const text = reportText(given);
  for (const part of ["Plume: 0.1.0\n", "The page stayed empty.\n", "rewrite: local qwen.gguf", "37 chapter(s)", "error save: x"]) assert.ok(text.includes(part), part);
  for (const part of ["192.168", "someone"]) assert.ok(!text.includes(part), part);
  const bare = reportText({ ...given, said: "", ai: { enabled: false }, book: null, facts: { ...given.facts, installed: false, journal: "" } });
  for (const part of ["development build", "AI: off", "none open", "(empty)"]) assert.ok(bare.includes(part), part);
});

test("the window closes once the report is saved, and stays when the author cancels", async () => {
  const parts = Object.fromEntries(["said", "shown", "status", "copy", "save"]
    .map(name => [name, Object.assign(new EventTarget(), { value: "", textContent: "", focus() {} })]));
  const dialog = { open: false, showModal() { this.open = true; }, close() { this.open = false; },
    querySelector: selector => parts[/"(\w+)"/u.exec(selector)[1]] };
  const told = [];
  let answer = false;
  const report = createProblemReport({ dialog, copy: async () => {}, saved: message => told.push(message),
    invoke: async () => answer,
    describe: async () => ({ facts: { version: "0.1.0", installed: true, system: "", web_view: "", journal: "" }, ai: null, book: null }) });
  await report.open();
  parts.said.value = "It stopped.";
  const save = async () => { parts.save.dispatchEvent(new Event("click")); await new Promise(resolve => setTimeout(resolve)); };
  await save();
  assert.deepEqual([dialog.open, parts.said.value, told.length], [true, "It stopped.", 0]);
  answer = true;
  await save();
  assert.deepEqual([dialog.open, parts.said.value, told.length], [false, "", 1]);
});
