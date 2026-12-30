import assert from "node:assert/strict";
import test from "node:test";
import { createDiagnosticQueue, diagnosticFilter, diagnosticMatchesEditor, diagnosticStep, diagnosticVisible, sameDiagnosticPassage } from "../frontend/diagnostics.mjs";

const flush = () => new Promise(resolve => setImmediate(resolve));

function timeline() {
  const timers = new Map();
  let time = 0;
  return {
    setTimeout(run, delay) { const id = {}; timers.set(id, { run, at: time + delay }); return id; },
    clearTimeout(id) { timers.delete(id); },
    advance(ms) {
      time += ms;
      for (const [id, { run, at }] of timers) if (at <= time) { timers.delete(id); run(); }
    },
  };
}

test("rapid edits debounce and obsolete analysis results cannot publish", async () => {
  const clock = timeline();
  const started = [];
  const complete = new Map();
  const reports = [];
  const queue = createDiagnosticQueue(input => {
    started.push(input);
    return new Promise(resolve => complete.set(input, resolve));
  }, result => reports.push(result), assert.fail, clock);
  queue.schedule("train", 750);
  clock.advance(500);
  queue.schedule("train train", 750);
  clock.advance(749);
  assert.deepEqual(started, []);
  clock.advance(1);
  assert.deepEqual(started, ["train train"]);
  queue.schedule("train again", 750);
  clock.advance(750);
  assert.deepEqual(started, ["train train"]);
  complete.get("train train")(["obsolete"]);
  await flush();
  assert.deepEqual(reports, []);
  assert.deepEqual(started, ["train train", "train again"]);
  complete.get("train again")([]);
  await flush();
  assert.deepEqual(reports, [[]]);
  queue.schedule("new scene", 750);
  queue.cancel();
  clock.advance(750);
  assert.deepEqual(started, ["train train", "train again"]);
});

test("severity visibility is independent of filtering and navigation wraps", () => {
  const rows = [
    { key: "a", item: { severity: "warning", category: "repetition" } },
    { key: "b", item: { severity: "suggestion", category: "typography" } },
    { key: "c", item: { severity: "error", category: "spelling" } },
  ];
  assert.deepEqual(rows.filter(({ item }) => diagnosticVisible(item, false)), [rows[0], rows[2]]);
  assert.equal(rows.filter(({ item }) => diagnosticVisible(item, true)).length, 3);
  assert.deepEqual(diagnosticFilter(rows, "suggestion", "typography"), [rows[1]]);
  assert.equal(diagnosticStep(rows, "a", -1), rows[2]);
  assert.equal(diagnosticStep(rows, "c", 1), rows[0]);
  assert.equal(diagnosticStep(diagnosticFilter(rows, "error", "typography"), "a", 1), undefined);
});

test("passage revalidation includes offsets, original bytes and replacement", () => {
  const item = { source: "stylist", rule: "adjacent", original: "vite vite", replacement: "vite",
    range: { start: 17, end: 26 }, utf16: { start: 14, end: 23 } };
  assert.equal(diagnosticMatchesEditor("🦊 Maëlle dit vite vite", item), true);
  assert.equal(diagnosticMatchesEditor("🦊 Maëlle ditvite vite", item), false);
  assert.equal(sameDiagnosticPassage({ ...item, id: "successor" }, item), true);
  assert.equal(sameDiagnosticPassage({ ...item, replacement: "lentement" }, item), false);
  assert.equal(sameDiagnosticPassage({ ...item, range: { start: 18, end: 27 } }, item), false);
});
