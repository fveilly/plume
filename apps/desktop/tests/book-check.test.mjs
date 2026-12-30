import assert from "node:assert/strict";
import test from "node:test";
import { checkTarget, createBookCheck } from "../frontend/book-check.mjs";

let focused = null;
class Node {
  constructor(name, text, className = "") { Object.assign(this, { dataset: {}, style: { setProperty() {} }, name, className, children: text === undefined ? [] : [text], listeners: {}, disabled: false, open: false }); }
  append(...nodes) { this.children.push(...nodes); }
  replaceChildren(...nodes) { this.children = nodes; }
  setAttribute() {}
  focus() { focused = this; }
  addEventListener(name, listener) { this.listeners[name] = listener; }
  get textContent() { return this.children.map(child => child.textContent ?? child).join("|"); }
  set textContent(text) { this.children = [text]; }
  all(name) { return this.children.flatMap(child => child instanceof Node ? [...child.name === name ? [child] : [], ...child.all(name)] : []); }
}
const element = (name, text, className) => new Node(name, text, className);
const button = (text, act, className) => Object.assign(element("button", text, className), { click: act });

const problem = (quote, possible = false) => ({ quotes: [quote], places: [{ document_id: "a" }], reason: "why", possible, page: { name: "Nora" }, label: "condition", fact: "dead", later: false, told: { source: { document_id: "b" }, words: "she died" } });
const scene = (id, chapter, state = "new", problems = null) => ({ scene_id: id, number: 1, title: id.toUpperCase(), binding: { document_id: chapter }, state, input_units: 10, check: problems && { problems } });
const settle = async () => { for (let turn = 0; turn < 20; turn += 1) await new Promise(done => setImmediate(done)); };

function setup({ scenes, mode = "local", approved = true, answers = {}, agreed = true, shown = true, refuses = false } = {}) {
  const log = [];
  const jobs = [];
  const opened = [];
  const paces = {};
  const context = { projectId: "p", documentId: "a", sceneId: "s1", book: null };
  const checks = { scenes: structuredClone(scenes), unreadable: [], model: "m", route: { billing_mode: mode }, output_limit: 50 };
  const check = createBookCheck({
    element, button, notify: error => log.push(["error", error.message]), save: async () => true, chapterTitle: id => `Chapter ${id}`,
    request: async (operation, values) => {
      log.push([operation, values]);
      const answer = answers[operation]?.(values);
      if (answer !== undefined) return answer;
      const sceneId = values.turn?.scene_id;
      return { book_checks: () => structuredClone(checks), chapter: () => ({ binding: { document_id: values.document_id, revision_id: "now" }, layout_resolved: true, scenes: scenes.map(({ scene_id }) => ({ id: scene_id })) }),
        preview_editorial_review: () => ({ run_id: `run-${sceneId}`, approval: "ok", model: "m", route: { billing_mode: mode }, input_units: 10, output_limit: 50 }),
        run_editorial_review: () => {
          const check = { problems: [problem(`in ${sceneId}`)] };
          Object.assign(checks.scenes.find(({ scene_id }) => scene_id === sceneId), { state: "current", check });
          return { check };
        } }[operation]();
    },
    progressOf: async () => ({ sent_tokens: 10, reasoning_tokens: 300, output_tokens: 20 }), stop: async id => log.push(["stop", id]), agree: async plan => { log.push(["agree", plan.input_units]); return agreed; },
    approve: async (_, chosen) => { log.push(["approve", chosen.map(({ scene_id }) => scene_id)]); return approved; },
    context: () => context, dismiss: async (sceneId, item, dismissed) => { log.push(["dismiss", sceneId, item.quotes[0], dismissed]); if (refuses) throw new Error("disk"); }, openLine: async (source, quote) => opened.push([source.document_id, quote]), show: () => log.push(["show"]), isShown: () => shown,
    background: { job: (_, value) => jobs.push(value) }, pace: { of: model => paces[model] ?? null, learn: (model, time) => { paces[model] = time; } },
  });
  const { card } = check;
  const press = async (text, index = 0) => { card.all("button").filter(node => node.textContent.startsWith(text))[index].click(); await settle(); };
  return { check, log, jobs, opened, paces, context, card, press, names: () => log.map(([name]) => name) };
}

test("the scenes are checked one after the other, as the book has them now", async () => {
  const { check, log, jobs, card, names, paces } = setup({ scenes: [scene("s1", "a"), scene("s2", "b"), scene("s3", "b", "nothing")] });
  await check.open({ kind: "book" });
  const one = ["chapter", "preview_editorial_review", "run_editorial_review"];
  assert.deepEqual(names().slice(0, 8), ["book_checks", "approve", ...one, ...one]);
  assert.deepEqual(log[4][1], { turn: { kind: "check_scene", binding: { document_id: "a", revision_id: "now" }, scene_id: "s1" }, run_id: "run-s1", approval: "ok" });
  assert.equal(typeof paces.m, "number");
  assert.equal(check.isBusy(), false);
  // The author sees the results, so nothing is left in the footer.
  assert.equal(jobs.at(-1), null);
  assert.equal(jobs.filter(Boolean).at(-1).max, 2);
  assert.match(card.textContent, /draft-check · checks-book\|draft-check-many/u);
});

test("the tokens are followed while a scene is checked, then those the provider counted stand", async context => {
  // With the real clock, a timer of one second can fire at 999 ms and show 0 s.
  context.mock.timers.enable({ apis: ["setInterval", "setTimeout", "Date"] });
  const second = async () => { for (let step = 0; step < 10; step += 1) { await settle(); context.mock.timers.tick(100); } await settle(); };
  let answer;
  const { check, card } = setup({ scenes: [scene("s1", "a")], answers: { run_editorial_review: () => new Promise(done => { answer = done; }) } });
  const run = check.open({ kind: "book" });
  await second();
  assert.match(card.textContent, /Chapter a · S1\|1 s · ↑ 10 · ↓ 320 model-trial-tokens/u);
  assert.equal(card.all("progress").length, 0);
  answer({ check: { problems: [] }, usage: { input_tokens: 9_120, output_tokens: 400 } });
  await run;
  assert.match(card.textContent, /1 s · ↑ 9[.,]1.*k · ↓ 400 model-trial-tokens/iu);
});

test("nothing is sent when the author gives up", async () => {
  const { check, names } = setup({ scenes: [scene("s1", "a")], approved: false });
  await check.open({ kind: "book" });
  assert.deepEqual(names(), ["book_checks", "approve"]);
});

test("the author chooses the scene, the chapter or the book, and only what is new is sent", async () => {
  const { check, log, card, context, press, names, paces } = setup({ scenes: [scene("s1", "a"), scene("s2", "a", "current", [problem("known")]), scene("s3", "b")] });
  paces.m = 600_000;
  await check.open();
  assert.deepEqual(names(), ["book_checks"]);
  const offered = () => card.all("button").map(node => node.textContent).filter(text => /^checks-(scene|chapter|book)\|/u.test(text));
  assert.deepEqual(offered(), ["checks-scene| |≈ 10 minutes", "checks-chapter| |checks-count-one · ≈ 10 minutes", "checks-book| |checks-count-many · ≈ 20 minutes"]);
  // What is known already shows with the choice.
  assert.match(card.textContent, /known/u);
  // The choice follows the open chapter.
  Object.assign(context, { documentId: "b", sceneId: "s3" });
  check.follow();
  assert.deepEqual(offered().map(text => text.split("|")[0]), ["checks-chapter", "checks-book"]);
  Object.assign(context, { documentId: "a", sceneId: "s1" });
  await press("checks-chapter");
  assert.deepEqual(log.find(([name]) => name === "approve"), ["approve", ["s1"]]);
  assert.match(card.textContent, /draft-check · Chapter a\|.*in s1.*known/u);
  assert.equal(card.all("details").length, 0);
  // Nothing is left to check, so only an explicit demand sends it all again.
  log.length = 0;
  await press("check-scene-again");
  assert.deepEqual(log.find(([name]) => name === "approve"), ["approve", ["s1", "s2"]]);
});

test("a command names a scene, a chapter or the book", () => {
  const active = { chapter: { binding: { document_id: "a" } }, scenes: [{ id: "s1" }, { id: "s2" }], cursorScene: "s2", chapterAt: number => ["a", "b"][number - 1] };
  const book = { kind: "book" }, chapter = { kind: "chapter", documentId: "a" }, second = { kind: "scene", documentId: "a", sceneId: "s2" };
  for (const [text, target] of [["", null], ["something", null], ["book", book], ["tout le livre", book], ["chapitre", chapter], ["this chapter", chapter],
    ["Capítulo 2", { kind: "chapter", documentId: "b" }], ["chapter 9", null], ["scène", second], ["scene 1", { ...second, sceneId: "s1" }], ["scene 7", null], ["chapter 2 scene 1", null]]) {
    assert.deepEqual(checkTarget(text, active), target, text);
  }
});

test("a stop ends the request and keeps what was found", async () => {
  let fail;
  let count = 0;
  const { check, log, jobs, card, press } = setup({ scenes: [scene("s1", "a"), scene("s2", "a"), scene("s3", "a")],
    answers: { run_editorial_review: () => (count += 1) < 2 ? undefined : new Promise((_, no) => { fail = no; }) } });
  const run = check.open({ kind: "chapter", documentId: "a" });
  await settle();
  assert.match(card.textContent, /Chapter a · S2 · 2\/3/u);
  await press("×", 0);
  assert.deepEqual(log.at(-1), ["stop", "run-s2"]);
  assert.equal(jobs.at(-1).stop, null);
  assert.match(card.textContent, /checks-stopping.*in s1/u);
  fail(new Error("stopped"));
  await run;
  assert.equal(count, 2);
  assert.match(card.textContent, /checks-continue · checks-count-many/u);
  assert.ok(!log.some(([name]) => name === "error"));
});

test("the time left rests on the average of the scenes checked so far", async t => {
  let now = 0;
  t.mock.method(Date, "now", () => now);
  const minutes = { s1: 10, s2: 2, s3: 6 };
  const texts = [];
  const { check, card, paces } = setup({ scenes: ["s1", "s2", "s3", "s4"].map(id => scene(id, "a")),
    answers: { run_editorial_review: ({ turn }) => { texts.push(card.textContent); now += (minutes[turn.scene_id] ?? 6) * 60_000; } } });
  paces.m = 60_000;
  await check.open({ kind: "book" });
  // One scene of 10 minutes, then two of 10 and 2.
  assert.match(texts[1], /page-write-left 30 minutes/u);
  assert.match(texts[2], /page-write-left 10 minutes/u);
  assert.equal(paces.m, 360_000);
});

test("a stopped request teaches nothing about how long a scene takes", async () => {
  let answer;
  const { check, card, paces, press } = setup({ scenes: [scene("s1", "a"), scene("s2", "a")],
    answers: { run_editorial_review: () => new Promise(done => { answer = done; }) } });
  paces.m = 600_000;
  const run = check.open({ kind: "chapter", documentId: "a" });
  await settle();
  await press("×", 0);
  // The engine answers a cancelled run with nothing.
  answer(null);
  await run;
  assert.equal(paces.m, 600_000);
  assert.match(card.textContent, /checks-continue · checks-count-many/u);
});

test("two errors in a row end the check, and the card says so, or the footer", async () => {
  for (const shown of [true, false]) {
  const { check, jobs, card } = setup({ shown, scenes: ["s1", "s2", "s3", "s4"].map(id => scene(id, "a")),
    answers: { run_editorial_review: ({ turn }) => { if (turn.scene_id !== "s1") throw new Error("offline"); } } });
  await check.open({ kind: "book" });
  assert.match(card.textContent, /in s1/u);
  assert.match(card.textContent, /checks-failed 3 \(offline\)/u);
  if (shown) { assert.equal(jobs.at(-1), null); continue; }
  assert.match(jobs.at(-1).text, /checks-count-one · draft-check-one · ↑ 10 model-trial-tokens · checks-failed 3 \(offline\)/u);
  jobs.at(-1).close();
  assert.equal(jobs.at(-1), null);
  }
});

test("one agreement covers what the author saw, and nothing more", async () => {
  const scenes = [scene("s1", "a"), scene("s2", "a")];
  const within = setup({ scenes, mode: "metered_api" });
  await within.check.open({ kind: "book" });
  assert.ok(!within.names().includes("agree"));
  // The author wrote more in the second scene since.
  const longer = ({ turn }) => ({ run_id: turn.scene_id, approval: "ok", model: "m", route: { billing_mode: "metered_api" }, input_units: turn.scene_id === "s2" ? 25 : 10, output_limit: 50 });
  const beyond = setup({ scenes, mode: "metered_api", agreed: false, answers: { preview_editorial_review: longer } });
  await beyond.check.open({ kind: "book" });
  assert.deepEqual(beyond.log.filter(([name]) => name === "agree"), [["agree", 25]]);
  assert.equal(beyond.names().filter(name => name === "run_editorial_review").length, 1);
});

test("the results of a book are folded by chapter, the sure points first", async () => {
  const { check, card, opened } = setup({ scenes: [
    scene("s1", "a", "current", [problem("maybe", true), problem("sure one")]), scene("s2", "a", "current", []),
    scene("s3", "b", "changed", [problem("old one")]), scene("s4", "c")] });
  await check.open();
  const [first, second, ...others] = card.all("details");
  assert.equal(others.length, 0);
  assert.equal(first.open || second.open, false);
  assert.match(first.textContent, /^Chapter a\| \|draft-check-one · checks-possible-one\|S1\|.*sure one.*draft-check-possible.*maybe/u);
  // A chapter of one scene does not name it.
  assert.match(second.textContent, /^Chapter b\| \|draft-check-one\|+checks-scene-stale\|.*old one/u);
  assert.match(card.textContent, /draft-check-many\|checks-progress 3\/4\. checks-stale 1\./u);
  const links = first.all("button").filter(({ textContent }) => textContent !== "×");
  links[0].click();
  links[1].click();
  await settle();
  // The words of the text, then those that tell the fact.
  assert.deepEqual(opened, [["a", "sure one"], ["b", "she died"]]);
});

test("another project stops the check and clears the card", async () => {
  const { check, log, card, context } = setup({ scenes: [scene("s1", "a", "current", [problem("one")]), scene("s2", "a")],
    answers: { run_editorial_review: () => new Promise(() => {}) } });
  void check.open({ kind: "book" });
  await settle();
  context.projectId = "other";
  check.reset();
  assert.deepEqual(log.at(-1), ["stop", "run-s2"]);
  assert.doesNotMatch(card.textContent, /one/u);
  assert.equal(check.isBusy(), false);
});

test("a point the author dismisses leaves a line to undo it, then only the fold at the end", async () => {
  const { check, log, card, press } = setup({ scenes: [scene("s1", "a", "current", [problem("one"), problem("two"), problem("maybe", true)]), scene("s2", "b", "current", [problem("far")])] });
  await check.open();
  const gone = () => card.all("p").filter(({ className }) => className === "draft-check-gone");
  await press("×");
  assert.deepEqual(log.at(-1), ["dismiss", "s1", "one", true]);
  assert.match(gone()[0].textContent, /checks-dismissed-one/u);
  assert.equal(focused.textContent, "checks-undo");
  await press("checks-undo");
  assert.deepEqual(log.at(-1), ["dismiss", "s1", "one", false]);
  assert.equal(card.all("details").length, 2);
  // The next one takes the line of the first, and neither is counted any more.
  await press("×");
  await press("×", 1);
  assert.equal(gone().length, 1);
  const [chapter, , dismissed] = card.all("details");
  assert.match(chapter.textContent, /^Chapter a\| \|draft-check-one\|.*two/u);
  assert.match(dismissed.textContent, /checks-dismissed \(2\).*Chapter a.*checks-restore\|one.*maybe/u);
  await press("checks-restore", 1);
  assert.match(card.all("details")[0].textContent, /checks-possible-one/u);
});

test("a point comes back when it could not be dismissed", async () => {
  const { check, log, card, press } = setup({ refuses: true, scenes: [scene("s1", "a", "current", [problem("one")])] });
  await check.open();
  await press("×");
  assert.deepEqual(log.at(-1), ["error", "disk"]);
  assert.equal(card.all("details").length, 1);
  assert.match(card.textContent, /draft-check-one.*\|one\|/u);
});
