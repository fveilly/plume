import assert from "node:assert/strict";
import test from "node:test";
import { createPageWriter, duration } from "../frontend/page-writer.mjs";

const stage = (model, requests, input_units, billing_mode = "metered_api") => ({ model, requests, input_units, output_limit: 50, route: { billing_mode } });
const plan = { run_id: "r", approval: "ok", scenes: 3, too_long: 0, up_to_date: false, reading: stage("m", 2, 40), writing: stage("m", 4, 60) };

function setup({ answers = {}, approved = true, shownPage = true, saved = true, outdated = [], unwritten = [], choice = plans => plans.length, editing = null } = {}) {
  const log = [];
  const asked = [];
  const counts = [];
  const left = [];
  const paces = {};
  const shown = [];
  const jobs = new Map();
  let planned = { items: [] };
  const writer = createPageWriter({
    request: async (operation, values) => {
      log.push([operation, values]);
      const answer = answers[operation] ?? { preview_article: plan, run_article: { failed: 0, unchecked: 0, unchecked_notes: 0, written: true } }[operation];
      if (answer instanceof Error) throw answer;
      return typeof answer === "function" ? answer(values) : answer;
    },
    approve: async plan => { asked.push(plan); return approved; }, stop: async id => log.push(["stop", id]), progressOf: async () => ({ tools: [] }),
    background: { job: (key, value) => { value ? jobs.set(key, value) : jobs.delete(key); shown.push(value?.text ?? null); }, plan: value => { planned = value; } }, notify: error => log.push(["error", error.message]),
    save: async () => saved, chapterTitle: file => file, open: () => log.push(["open"]), isShown: () => shownPage, changed: (page, over) => { if (over) log.push(["over", page]); },
    outdated: async () => [...outdated], isEditing: id => id === editing, drawOutdated: pages => counts.push(pages.length),
    unwritten: async () => unwritten.filter(({ page }) => !written(log).includes(page)), drawUnwritten: pages => left.push(pages.length),
    choose: async (plans, pace) => { asked.push({ plans, paces: plans.map(pace) }); return choice(plans); },
    pace: { of: model => paces[model] ?? null, learn: (model, ms) => { paces[model] = ms; } },
  });
  return { writer, log, asked, counts, left, paces, shown, edit: page => { editing = page; }, jobs, job: () => [...jobs.values()].at(-1) ?? null, planned: () => planned.items.map(({ title }) => title), plan: () => planned, names: () => log.map(([name]) => name) };
}

test("a page is written with the approval of its preview, then drawn again", async () => {
  const { writer, log, job, names } = setup();
  await writer.write("project", "page", "Nora");
  assert.deepEqual(names(), ["preview_article", "run_article", "over"]);
  assert.deepEqual(log[1][1], { page: "page", again: false, run_id: "r", approval: "ok" });
  assert.equal(job(), null);
  assert.equal(writer.isBusy(), false);
});

test("nothing is sent without the author's yes, or while the chapter is not saved", async () => {
  const refused = setup({ approved: false });
  await refused.writer.write("project", "page", "Nora");
  assert.deepEqual(refused.names(), ["preview_article", "over"]);
  const unsaved = setup({ saved: false });
  await unsaved.writer.write("project", "page", "Nora");
  assert.deepEqual(unsaved.names(), ["over"]);
});

test("the end stays in the footer when the page is not in view", async () => {
  const { writer, job, names } = setup({ shownPage: false });
  await writer.write("project", "page", "Nora");
  assert.equal(typeof job().close, "function");
  job().open();
  assert.equal(job(), null);
  assert.equal(names().at(-1), "open");
});

test("sentences that could not be checked are reported, even on the page in view", async () => {
  const { writer, job } = setup({ answers: { run_article: { failed: 0, unchecked: 12, written: true } } });
  await writer.write("project", "page", "Nora");
  assert.match(job().text, /12$/u);
  const notes = setup({ answers: { run_article: { failed: 0, unchecked: 0, unchecked_notes: 4, written: true } } });
  await notes.writer.write("project", "page", "Nora");
  assert.match(notes.job().text, /4$/u);
});

test("a writing that is stopped ends without an error", async () => {
  let fail;
  const { writer, log, names } = setup({ answers: { run_article: () => new Promise((_, no) => { fail = no; }) } });
  const run = writer.write("project", "page", "Nora");
  await new Promise(done => setImmediate(done));
  assert.equal(writer.stateOf("page").stopping, false);
  writer.halt("page");
  assert.deepEqual(log.at(-1), ["stop", "r"]);
  fail(new Error("stopped"));
  await run;
  assert.equal(names().includes("error"), false);
  assert.equal(writer.isBusy(), false);
});

const settle = async () => { for (let step = 0; step < 20; step += 1) await new Promise(done => setImmediate(done)); };
const pages = (...names) => names.map(name => ({ page: name, name }));
const written = log => log.filter(([name]) => name === "run_article").map(([, { page }]) => page);
const local = { ...plan, reading: stage("m", 2, 40, "local"), writing: stage("m", 4, 60, "local") };

test("outdated pages are written one by one, after one agreement for all of them", async () => {
  const outdated = pages("Nora", "Camille", "Port");
  const { writer, log, asked, counts, job } = setup({ outdated, editing: "Camille", shownPage: false, answers: { preview_article: plan } });
  await writer.refresh("project");
  // Nothing starts before the author asks.
  assert.deepEqual([counts, log], [[3], []]);
  await writer.writeOutdated("project");
  // The page the author is editing is left alone.
  assert.deepEqual(written(log), ["Nora", "Port"]);
  assert.equal(asked.length, 1);
  assert.deepEqual([asked[0].pages, asked[0].scenes, asked[0].reading, asked[0].writing], [2, 6, stage("m", 4, 80), stage("m", 8, 120)]);
  assert.match(job().text, /2\/2$/u);
  assert.equal(writer.isBusy(), false);
});

test("a page that asks more than was agreed is put to the author again", async () => {
  let previews = 0;
  const { writer, asked } = setup({ outdated: pages("Nora", "Port"), answers: { preview_article: () => ({ ...plan, writing: stage("m", 4, (previews += 1) > 3 ? 61 : 60) }) } });
  await writer.writeOutdated("project");
  assert.equal(asked.length, 2);
  assert.deepEqual([asked[1].pages, asked[1].writing.input_units], [undefined, 61]);
});

test("the text can go to another connection than the notes, and only that one asks for a yes", async () => {
  const mixed = { ...plan, reading: stage("reader", 2, 40, "local"), writing: stage("writer", 4, 60, "subscription_allowance") };
  const one = setup({ answers: { preview_article: mixed } });
  await one.writer.write("project", "page", "Nora");
  assert.equal(one.asked.length, 1);
  assert.deepEqual(Object.keys(one.paces), ["reader + writer"]);
  // Notes that a billed connection takes are not covered by a yes given without them.
  let previews = 0;
  const later = setup({ outdated: pages("Nora", "Port"), answers: { preview_article: () => (previews += 1) > 3 ? { ...mixed, reading: stage("reader", 2, 40) } : { ...mixed, reading: null } } });
  await later.writer.writeOutdated("project");
  assert.deepEqual([later.asked.length, later.asked[0].reading], [2, null]);
  // A page that needs no notes does not hide the bill of the next one.
  const notes = setup({ outdated: pages("Nora", "Port"), answers: { preview_article: ({ page }) => page === "Nora" ? { ...local, reading: null } : { ...local, reading: stage("m", 2, 40) } } });
  await notes.writer.writeOutdated("project");
  assert.deepEqual([notes.asked.length, notes.asked[0].pages], [1, 1]);
});

test("a refusal or two errors end the update of all the pages, and each can be taken out", async () => {
  const refused = setup({ approved: false, outdated: pages("Nora", "Port"), answers: { preview_article: plan } });
  await refused.writer.writeOutdated("project");
  assert.deepEqual([refused.asked.length, written(refused.log)], [1, []]);

  // One page can fail on its own, two in a row cannot.
  const offline = setup({ outdated: pages("Nora", "Port", "Suez"), answers: { preview_article: local, run_article: new Error("offline") } });
  await offline.writer.writeOutdated("project");
  assert.deepEqual(written(offline.log), ["Nora", "Port"]);
  assert.equal(offline.names().filter(name => name === "error").length, 2);

  let fail;
  const stopped = setup({ outdated: pages("Nora", "Port"), answers: { preview_article: local, run_article: () => new Promise((_, no) => { fail = no; }) } });
  const run = stopped.writer.writeOutdated("project");
  await settle();
  stopped.plan().items[0].remove();
  stopped.writer.halt("Nora");
  fail(new Error("stopped"));
  await run;
  assert.deepEqual(written(stopped.log), ["Nora"]);
  assert.equal(stopped.names().includes("error"), false);
  assert.deepEqual([stopped.asked.length, stopped.job(), stopped.writer.isBusy()], [0, null, false]);
});

test("the main pages without a text are written in order, as many as the author chooses", async () => {
  const unwritten = pages("Nora", "Camille", "Port");
  const { writer, log, asked, left, shown, paces, job } = setup({ unwritten, choice: () => 2, answers: { preview_article: local } });
  await writer.refresh("project");
  assert.deepEqual([left, log], [[3], []]);
  await writer.writeUnwritten("project");
  assert.deepEqual(written(log), ["Nora", "Camille"]);
  // Without a bill the author is asked as well: this can take hours.
  assert.deepEqual([asked.length, asked[0].plans.length, asked[0].paces], [1, 3, [null, null, null]]);
  assert.equal(left.at(-1), 1);
  assert.equal(typeof paces.m, "number");
  // The job leaves the list for the question.
  assert.ok(shown.includes(null));
  assert.match(job().text, /2\/2$/u);
});

test("giving up writes nothing, and a billed page is agreed to once", async () => {
  const none = setup({ unwritten: pages("Nora", "Port"), choice: () => 0, answers: { preview_article: plan } });
  await none.writer.writeUnwritten("project");
  assert.deepEqual([written(none.log), none.job(), none.writer.isBusy()], [[], null, false]);
  const paid = setup({ unwritten: pages("Nora", "Port"), answers: { preview_article: plan } });
  await paid.writer.writeUnwritten("project");
  assert.deepEqual([written(paid.log), paid.asked.length], [["Nora", "Port"], 1]);
});

test("one page that fails does not end the others, and what was written is said after a stop", async () => {
  const answers = { preview_article: local, run_article: ({ page }) => { if (page === "Camille") throw new Error("too long"); return { failed: 0, unchecked: 0, written: true }; } };
  const lefts = [];
  const { writer, log, job, plan: next } = setup({ unwritten: pages("Nora", "Camille", "Port"), answers: { ...answers, run_article: values => { lefts.push(next().left); return answers.run_article(values); } } });
  await writer.writeUnwritten("project");
  assert.deepEqual(written(log), ["Nora", "Camille", "Port"]);
  // Once a page is done, the pages after the current one have a time.
  assert.deepEqual(lefts, ["", "page-write-left 5 minutes", ""]);
  assert.match(job().text, /2\/3$/u);
});

/** Answers for a model that waits until the test lets it go on. */
function slow(preview = local) {
  const going = [];
  return { going, answers: { preview_article: preview, run_article: ({ page }) => new Promise((yes, no) => going.push({ page, done: () => yes({ failed: 0, unchecked: 0, unchecked_notes: 0, written: true }), fail: () => no(new Error("stopped")) })) } };
}

test("pages asked for while one is written follow in order, and each can be taken back", async () => {
  const { going, answers } = slow();
  const { writer, log, planned, plan: next, jobs, names } = setup({ answers, shownPage: false });
  const run = writer.write("project", "Fix", "Fix");
  await settle();
  for (const name of ["Aouda", "Bank", "Henrietta", "Aouda", "Fix"]) void writer.write("project", name, name);
  await settle();
  // Asked for twice, or being written: nothing more to do.
  assert.deepEqual(planned(), ["Aouda", "Bank", "Henrietta"]);
  assert.deepEqual([writer.stateOf("Bank").isWaiting, writer.stateOf("Bank").isEditable], [true, false]);
  writer.halt("Bank");
  assert.deepEqual([planned(), writer.stateOf("Bank")], [["Aouda", "Henrietta"], null]);
  going[0].done();
  await settle();
  assert.deepEqual([written(log), planned()], [["Fix", "Aouda"], ["Henrietta"]]);
  // Stopping one page leaves the next ones alone.
  writer.halt("Aouda");
  going[1].fail();
  await settle();
  assert.deepEqual([written(log), planned()], [["Fix", "Aouda", "Henrietta"], []]);
  next().clear();
  going[2].done();
  await run;
  // Each finished page stays in the list until it is seen or put away.
  assert.deepEqual([...jobs.keys()], ["page-text Fix", "page-text Henrietta"]);
  jobs.get("page-text Fix").close();
  assert.equal(jobs.size, 1);
  assert.deepEqual([names().includes("error"), writer.isBusy()], [false, false]);
});

test("a billed page is agreed to when it is asked for, not when its turn comes", async () => {
  const { going, answers } = slow(plan);
  const { writer, asked, log } = setup({ answers });
  const run = writer.write("project", "Fix", "Fix");
  await settle();
  void writer.write("project", "Aouda", "Aouda");
  await settle();
  assert.equal(asked.length, 2);
  going[0].done();
  await settle();
  assert.deepEqual([written(log), asked.length], [["Fix", "Aouda"], 2]);
  going[1].done();
  await run;

  const other = slow(plan);
  let yes = true;
  const refused = setup({ answers: other.answers, approved: { then: resolve => resolve(yes) } });
  const first = refused.writer.write("project", "Fix", "Fix");
  await settle();
  yes = false;
  void refused.writer.write("project", "Aouda", "Aouda");
  other.going[0].done();
  await first;
  assert.deepEqual([written(refused.log), refused.planned(), refused.writer.isBusy()], [["Fix"], [], false]);
});

test("a page asked for by name goes before those asked for together", async () => {
  const { going, answers } = slow();
  const { writer, log, planned, job } = setup({ answers, outdated: pages("Nora", "Port", "Suez") });
  const run = writer.writeOutdated("project");
  await settle();
  void writer.write("project", "Fix", "Fix");
  void writer.write("project", "Suez", "Suez");
  // Asking for all of them again adds nothing.
  await writer.writeOutdated("project");
  await settle();
  assert.deepEqual(planned(), ["Fix", "Suez", "Port"]);
  assert.equal(writer.stateOf("Port").isEditable, true);
  for (let turn = 0; turn < 4; turn += 1) { going[turn].done(); await settle(); }
  await run;
  assert.deepEqual(written(log), ["Nora", "Fix", "Suez", "Port"]);
  assert.match(job().text, /3\/3$/u);
});

test("a page the author edits when its turn comes is left for later", async () => {
  const { going, answers } = slow();
  const { writer, log, edit, job } = setup({ answers, outdated: pages("Nora", "Port", "Suez") });
  const run = writer.writeOutdated("project");
  await settle();
  edit("Port");
  going[0].done();
  await settle();
  going[1].done();
  await run;
  assert.deepEqual(written(log), ["Nora", "Suez"]);
  assert.match(job().text, /2\/3$/u);
});

test("another project leaves nothing in the list", async () => {
  const { going, answers } = slow();
  const { writer, log, jobs, planned } = setup({ answers, outdated: pages("Nora", "Port") });
  const run = writer.writeOutdated("project");
  await settle();
  writer.reset();
  assert.deepEqual([jobs.size, planned(), writer.isBusy(), log.at(-1)], [0, [], false, ["stop", "r"]]);
  const next = writer.write("second", "Emma", "Emma");
  going[0].fail();
  await run;
  await settle();
  going[1].done();
  await next;
  assert.deepEqual(written(log), ["Nora", "Emma"]);
  assert.equal(log.some(([name]) => name === "error"), false);
});

test("a wait is told in round numbers", () => {
  assert.deepEqual([1, 23, 85, 89, 98, 118, 500].map(minutes => duration(minutes * 60_000)), ["5 minutes", "25 minutes", "85 minutes", "1 hr 30 min", "1 hr 40 min", "2 hours", "8 hours"]);
});
