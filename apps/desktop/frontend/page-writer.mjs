import { formatNumber, locale, t } from "./localization.mjs";
import { watchResearch } from "./research-activity.mjs";

const JOB = "page-text";
/** The texts of several pages, while they are estimated and once they are written. */
const PAGES = "page-texts";
const label = key => t(`page-write-${key}`);
const roles = ["reading", "writing"];

/** What a page asks of each connection: the one that takes notes, when some are missing, and the
    one that writes the text. */
export const pageStages = plan => roles.map(role => plan[role]).filter(Boolean);
const billed = plan => pageStages(plan).some(({ route }) => ["metered_api", "subscription_allowance"].includes(route.billing_mode));
export const pageRequests = plan => pageStages(plan).reduce((total, { requests }) => total + requests, 0);
/** The models of a page, under which its pace is kept. */
const paceKey = plan => [...new Set(pageStages(plan).map(({ model }) => model))].join(" + ");

/** Whether an agreement given for a page covers what its writing asks now. */
const covers = (agreed, plan) => Boolean(agreed) && roles.every(role => {
  const [given, asked] = [agreed[role], plan[role]];
  return !asked || Boolean(given) && given.model === asked.model && given.route.billing_mode === asked.route.billing_mode
    && asked.requests <= given.requests && asked.input_units <= given.input_units && asked.output_limit <= given.output_limit;
});

/** How long a wait is, in words. Nobody needs more than the nearest five minutes, ten after an
    hour and a half, or the nearest hour of a very long one. */
export function duration(milliseconds) {
  const minutes = milliseconds / 60_000;
  const say = (amount, unit, unitDisplay = "long") => new Intl.NumberFormat(locale, { style: "unit", unit, unitDisplay }).format(amount);
  if (minutes < 87.5) return say(Math.max(5, Math.round(minutes / 5) * 5), "minute");
  const near = Math.round(minutes / 10) * 10;
  const [hours, rest] = near < 300 ? [Math.floor(near / 60), near % 60] : [Math.round(minutes / 60), 0];
  return rest ? `${say(hours, "hour", "short")} ${say(rest, "minute", "short")}` : say(hours, "hour");
}

const sum = (plans, key) => plans.reduce((total, plan) => total + plan[key], 0);

/** What several pages ask of each connection together. */
export const pageTotals = plans => Object.fromEntries(roles.map(role => {
  const stages = plans.map(plan => plan[role]).filter(Boolean);
  return [role, stages.length ? { ...stages[0], requests: sum(stages, "requests"), input_units: sum(stages, "input_units") } : null];
}));

/** Has the model write the text of a page while the author keeps working, one page at a time. The
    others wait their turn: first those the author asked for by name, then those asked for together.
    `outdated` lists the pages the book has changed since and `unwritten` the main ones without a
    text. `drawOutdated` and `drawUnwritten` show how many there are. `choose` asks how many of the
    pages without a text to write, from what each would send. `pace` keeps how long a request
    of each model takes. */
export function createPageWriter({ request, approve, stop, progressOf, background, notify, save, chapterTitle, open, isShown, changed, outdated, unwritten, isEditing, drawOutdated, drawUnwritten, choose, pace }) {
  let running = null;
  /** The pages that wait: `{ project, page, name, again, plan, ready, group }`. `plan` is what the
      author agreed to and `ready` tells whether they did, when they are still asked. `group` is
      shared by pages asked for together: `{ total, written, done, ended }`. */
  let queue = [];
  /** The loop that empties the queue. */
  let worker = null;
  /** Pages asked for together, until the author has agreed to what they send. */
  let preparing = null;
  /** The jobs that are over and still shown. */
  const over = new Set();
  let asking = Promise.resolve();
  let pages = [];
  let missing = [];

  const isBusy = () => Boolean(worker || preparing);
  function draw() {
    const isTaken = Boolean(preparing || running?.group || queue.some(({ group }) => group));
    drawOutdated(pages, isTaken);
    drawUnwritten(missing, isTaken);
  }

  /** How long the pages that wait may take, when that is known for all of them. */
  function timeLeft() {
    const paces = queue.map(({ plan }) => plan && pace.of(paceKey(plan)));
    if (!paces.length || paces.includes(null)) return "";
    return `${label("left")} ${duration(queue.reduce((total, { plan }, index) => total + paces[index] * pageRequests(plan), 0))}`;
  }

  function showQueue() {
    background.plan({
      items: queue.map(({ page, name, project }) => ({ key: page, title: name, open: () => open(page, project), remove: () => remove(page) })),
      left: timeLeft(), clear: () => leave(() => true),
    });
    draw();
    changed(null, false);
  }

  function show(text, value = running.value) {
    Object.assign(running, { text, value });
    const { page, name, project, total } = running;
    background.job(JOB, {
      title: `${label("title")} · ${name}`, text, value, max: total, current: Math.min(value + 1, total),
      open: () => open(page, project), stop: running.stopping ? null : halt,
    });
    changed(page, false);
  }

  /** Keeps the end of a job in view until the author has seen it. */
  function end(key, shown) {
    const close = () => { over.delete(key); background.job(key, null); };
    over.add(key);
    background.job(key, { ...shown, close, open: shown.open && (() => { close(); shown.open(); }) });
  }

  /** Says what was written once no page of a group is left. */
  function endGroup(group) {
    if (!group || group.ended || running?.group === group || queue.some(task => task.group === group)) return;
    group.ended = true;
    if (group.done) end(PAGES, { title: label("title"), text: `${label(group.label)} ${formatNumber(group.written)}/${formatNumber(group.total)}` });
  }

  /** Takes the tasks out of the queue that `wanted` tells. */
  function leave(wanted) {
    const gone = queue.filter(wanted);
    if (!gone.length) return;
    queue = queue.filter(task => !gone.includes(task));
    for (const { group } of gone) endGroup(group);
    showQueue();
  }
  const remove = page => leave(task => task.page === page);

  /** Stops the page being written. The next one follows. */
  function halt() {
    if (!running || running.stopping) return;
    running.stopping = true;
    show(label("stopping"));
    if (running.id) void stop(running.id, running.project).catch(notify);
  }

  /** `again` writes every part again, also those that still tell the book as it is. `agreed` is
      what the author already said yes to. Tells whether the page now follows the book, "error"
      when something went wrong, "stopped", or null when the author refused. */
  async function run({ project, page, name, again, plan: agreed, group }) {
    const active = running = { id: null, project, page, name, group, total: 0, value: 0, text: "", stopping: false };
    let unwatch;
    let done = null;
    let text = "";
    const key = `${JOB} ${page}`;
    if (over.delete(key)) background.job(key, null);
    show(label("preparing"));
    try {
      if (!await save()) return null;
      const plan = await request("preview_article", { page, again }, project);
      if (running !== active || active.stopping) return "stopped";
      if (plan.up_to_date) { done = plan; text = label("current"); return true; }
      if (billed(plan) && !covers(agreed, plan) && !await agree(plan)) return active.stopping ? "stopped" : null;
      if (running !== active || active.stopping) return "stopped";
      const readings = plan.reading?.requests ?? 0;
      Object.assign(active, { id: plan.run_id, total: readings + 2 });
      show(label(readings ? "reading" : "writing"));
      unwatch = watchResearch(() => progressOf(plan.run_id, project), tools => {
        if (running !== active || active.stopping) return;
        const { tool, detail } = tools.at(-1);
        // However many requests check the text, they are one step.
        if (tool === "check_page") { show(label("checking"), readings + 1); return; }
        const [, file] = /^(.*) · \d+$/u.exec(detail) ?? [];
        show(["write_page", "complete_page"].includes(tool) ? label("writing")
          : `${label(tool === "check_notes" ? "checking-notes" : "reading")} ${formatNumber(tools.length)}/${formatNumber(readings)}${file ? ` · ${chapterTitle(file)}` : ""}`, tools.length - 1);
      });
      const start = Date.now();
      done = await request("run_article", { page, again, run_id: plan.run_id, approval: plan.approval }, project);
      const spent = Date.now() - start;
      if (done.written) pace.learn(paceKey(plan), spent / pageRequests(plan));
      const missed = done.failed + plan.too_long;
      text = [label(done.written ? "done" : "failed"), missed && `${label("missed")} ${formatNumber(missed)}`,
        done.unchecked_notes && `${label("unchecked-notes")} ${formatNumber(done.unchecked_notes)}`,
        done.written && done.unchecked && `${label("unchecked")} ${formatNumber(done.unchecked)}`].filter(Boolean).join(" ");
      return done.written;
    } catch (error) {
      if (running !== active || active.stopping) return "stopped";
      notify(error);
      return "error";
    } finally {
      unwatch?.();
      if (running === active) {
        running = null;
        background.job(JOB, null);
        // The end stays in view when nobody saw the page change. Pages asked for together end together.
        if (!group && done && (!done.written || done.unchecked || done.unchecked_notes || !isShown(page))) {
          end(key, { title: `${label("title")} · ${name}`, text, open: () => open(page, project) });
        }
        changed(page, true);
      }
    }
  }

  /** Looks for the pages the book has changed since, and for those without a text. */
  async function refresh(project) {
    const [found, without] = await Promise.all([outdated(project), unwritten(project)]);
    if (isBusy()) return;
    pages = found;
    missing = without;
    draw();
  }

  /** One question at a time, also when a page is asked for while another one starts. */
  function agree(plan) {
    const answer = asking.then(() => approve(plan));
    asking = answer.catch(() => {});
    return answer;
  }

  /** Writes the pages that wait, one after the other. */
  async function work(project) {
    if (worker) return;
    const active = worker = {};
    let errors = 0;
    try {
      while (worker === active && queue.length) {
        const [task] = queue;
        if (task.ready && !await task.ready) { leave(other => other === task); continue; }
        // The author may have taken it back, or asked for another one first.
        if (worker !== active || queue[0] !== task) continue;
        queue.shift();
        const { page, group } = task;
        // Their own changes to a page come first. It stays among those to write.
        if (isEditing(page)) { showQueue(); endGroup(group); continue; }
        const writing = run(task);
        showQueue();
        const result = await writing;
        if (worker !== active) return;
        if (group && result !== "stopped" && result !== null) {
          group.done += 1;
          if (result === true) group.written += 1;
        }
        if (result === true) missing = missing.filter(item => item.page !== page);
        errors = result === "error" ? errors + 1 : 0;
        // Refused: the pages asked for with this one would end the same way. One page can fail on
        // its own. After two in a row the model cannot be reached.
        leave(other => errors > 1 || result === null && group && other.group === group);
        endGroup(group);
      }
    } finally {
      if (worker === active) {
        worker = null;
        showQueue();
        await refresh(project).catch(draw);
      }
    }
  }

  /** Asks for what a page sends while another one is written, so that no question comes later. */
  async function prepare(task) {
    try {
      if (!await save()) return false;
      const plan = await request("preview_article", { page: task.page, again: task.again }, task.project);
      if (!queue.includes(task)) return false;
      if (!plan.up_to_date) {
        if (billed(plan) && !await agree(plan)) return false;
        task.plan = plan;
        showQueue();
      }
      return true;
    } catch (error) {
      if (queue.includes(task)) notify(error);
      return false;
    }
  }

  /** Writes a page now, or after the one being written. */
  async function write(project, page, name, again = false) {
    if (running?.page === page) return;
    const waiting = queue.find(task => task.page === page);
    if (waiting && !waiting.group) return;
    const task = waiting ?? { project, page, name, plan: null, group: null };
    task.again = again;
    queue = queue.filter(other => other !== task);
    const place = queue.findIndex(({ group }) => group);
    queue.splice(place < 0 ? queue.length : place, 0, task);
    if (worker && !task.plan) task.ready = prepare(task);
    if (worker) showQueue();
    await work(project);
  }

  /** Writes pages one after the other. `choice` gives those the author said yes to, with what each
      sends, or null. */
  async function writeAll(project, list, ended, choice) {
    if (preparing || running?.group || queue.some(({ group }) => group)) return;
    const active = preparing = { stopping: false };
    const goesOn = () => preparing === active && !active.stopping;
    draw();
    try {
      if (!await save()) return;
      const agreed = await choice((await list(project)).filter(({ page }) => !isEditing(page)), goesOn);
      if (!agreed || !goesOn()) return;
      const wanted = agreed.pages.filter(({ page }) => running?.page !== page && !queue.some(task => task.page === page));
      const group = { label: ended, total: wanted.length, written: 0, done: 0, ended: false };
      if (over.delete(PAGES)) background.job(PAGES, null);
      queue.push(...wanted.map(({ page, name }) => ({ project, page, name, again: false, plan: agreed.plans.get(page) ?? null, group })));
    } catch (error) {
      if (goesOn()) notify(error);
    } finally {
      if (preparing === active) {
        preparing = null;
        if (worker) showQueue();
        else await work(project);
      }
    }
  }

  /** Writes the outdated pages. One agreement covers what all of them ask. */
  const writeOutdated = project => writeAll(project, outdated, "all-done", async (wanted, goesOn) => {
    const plans = new Map();
    if (wanted.length > 1) {
      for (const { page } of wanted) {
        if (!goesOn()) return null;
        const plan = await request("preview_article", { page, again: false }, project);
        if (plan.up_to_date) continue;
        if (billed(plan)) plans.set(page, plan);
        // Connections without a bill need no agreement, so nothing is added up. A page whose notes
        // are there does not tell whether taking notes has one.
        else if (plan.reading) break;
      }
      const every = [...plans.values()];
      if (!goesOn() || every.length && !await agree({ pages: every.length, scenes: sum(every, "scenes"), ...pageTotals(every) })) return null;
    }
    return { pages: wanted, plans };
  });

  /** Writes the main pages without a text, as many as the author chooses once they know what it takes. */
  const writeUnwritten = project => writeAll(project, unwritten, "all-written", async (wanted, goesOn) => {
    const plans = new Map();
    for (const [index, { page }] of wanted.entries()) {
      if (!goesOn()) return null;
      background.job(PAGES, { title: label("title"), text: `${label("estimating")} ${formatNumber(index + 1)}/${formatNumber(wanted.length)}`,
        value: index, current: index + 1, max: wanted.length, stop: () => { preparing.stopping = true; background.job(PAGES, null); } });
      try {
        const plan = await request("preview_article", { page, again: false }, project);
        if (!plan.up_to_date) plans.set(page, plan);
      } catch (error) {
        // A page that cannot be prepared is left for later, unless it is the first of all.
        if (!plans.size) { background.job(PAGES, null); throw error; }
      }
    }
    if (goesOn()) background.job(PAGES, null);
    if (!goesOn() || !plans.size) return null;
    const every = [...plans.values()];
    const count = await choose(every, plan => pace.of(paceKey(plan)));
    const chosen = wanted.filter(({ page }) => plans.has(page)).slice(0, count);
    return count ? { pages: chosen, plans: new Map(chosen.map(({ page }) => [page, plans.get(page)])) } : null;
  });

  return {
    write, writeOutdated, writeUnwritten, refresh, isBusy,
    /** What is being done for a page: `{ text, stopping }`. One asked for with others can still be
        changed by the author while it waits. */
    stateOf(page) {
      if (running?.page === page) return running;
      const task = queue.find(other => other.page === page);
      return task ? { text: t("background-waiting"), stopping: false, isWaiting: true, isEditable: Boolean(task.group) } : null;
    },
    /** Stops the writing of a page, or takes it out of those that wait. */
    halt: page => running?.page === page ? halt() : remove(page),
    /** Another project is open. */
    reset() {
      const { id, project } = running ?? {};
      worker = preparing = running = null;
      queue = [];
      pages = [];
      missing = [];
      for (const key of [JOB, PAGES, ...over]) background.job(key, null);
      over.clear();
      showQueue();
      if (id) void stop(id, project).catch(() => {});
    },
  };
}
