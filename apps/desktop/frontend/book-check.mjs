import { createDismissals, problemRow } from "./check-report.mjs";
import { formatNumber, t } from "./localization.mjs";
import { duration } from "./page-writer.mjs";
import { fillWorkLine, tokensOf, watchRun, workMeter } from "./research-activity.mjs";

const JOB = "scene-checks";
/** How long the author's last change rests before the scenes are looked at again. */
const REST = 1_500;
/** The shortest wait worth an estimate, since the estimates count in steps of five minutes. */
const SHORT = 3 * 60_000;
const isBilled = ({ route }) => ["metered_api", "subscription_allowance"].includes(route.billing_mode);
const sum = (rows, key) => rows.reduce((total, row) => total + row[key], 0);

/** The scenes a check can read. */
export const checkable = checks => checks.scenes.filter(({ state }) => state !== "nothing" && state !== "too_long");

const fold = text => text.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase().trim();

/** What `/check` is about: a scene, a chapter or the book. Null lets the author choose. */
export function checkTarget(instruction, active) {
  const phrase = fold(instruction);
  if (/\b(?:book|livre|libro)\b/u.test(phrase)) return { kind: "book" };
  const open = active.chapter?.binding.document_id;
  const [, isChapter, chapter] = /\b(chapter|chapitre|capitulo)\b(?:\s+(\d+))?/u.exec(phrase) ?? [];
  const documentId = chapter ? active.chapterAt?.(Number(chapter)) : open;
  if (!documentId) return null;
  const [, isScene, scene] = /\b(scene|escena)\b(?:\s+(\d+))?/u.exec(phrase) ?? [];
  if (isScene) {
    // The scenes of another chapter are not known here.
    if (documentId !== open) return null;
    const sceneId = scene ? active.scenes?.[Number(scene) - 1]?.id
      : active.editScene ?? active.cursorScene ?? (active.scenes?.length === 1 ? active.scenes[0].id : null);
    return sceneId ? { kind: "scene", documentId, sceneId } : null;
  }
  return isChapter ? { kind: "chapter", documentId } : null;
}

/** Compares scenes with the story bible, one after the other, while the author keeps working. The
    `card` offers what to check, follows the progress and shows what the last check of each scene
    found. The conversation gives it a place, and `show` brings it there. `context` gives the open
    project, chapter and scene. `approve` asks about all the requests of a series and `agree` about
    one that this does not cover. `openLine` shows words of the book. `dismiss` saves that a point
    is no problem. `progressOf` tells what a request has received so far. `pace` keeps how long a scene takes with each model. */
export function createBookCheck({ element, button, request, notify, save, stop, progressOf, approve, agree, context, openLine, dismiss, chapterTitle, show, isShown, background, pace }) {
  const card = element("div", undefined, "assistant-answer scene-check");
  /** What was read last: `{ project, book, checks }`. */
  let known = null;
  let running = null;
  /** The series being prepared. */
  let starting = null;
  let reading = null;
  /** The book whose scenes could not be read, until the author asks again. */
  let unread = null;
  let timer;
  let isOver = false;
  /** What the author chose to check. Without it the card shows the whole book and offers a choice. */
  let scope = null;
  /** Why the last series left scenes out. */
  let failure = null;
  /** How long the last series took and what it used. */
  let spent = "";
  /** The chapter and the scene the choice is drawn for. */
  let drawnAt = "";
  /** The folds the author opened or closed: chapters, and what was dismissed. */
  const folds = new Map();

  const nameOf = scene => scene.title || `${t("scene")} ${formatNumber(scene.number)}`;
  const problemsOf = scene => scene.check?.problems ?? [];
  const count = (scenes, possible) => scenes.flatMap(problemsOf).filter(item => Boolean(item.possible) === possible && !item.dismissed).length;
  const dismissals = createDismissals({ element, button, notify, redraw: () => draw(), send: async (sceneId, item, dismissed) => {
    await dismiss(sceneId, item, dismissed);
    // What is being read may not have it yet.
    if (reading) refresh();
  } });
  const isIn = target => ({ binding, scene_id }) => !target || target.kind === "book"
    || (target.kind === "chapter" ? binding.document_id === target.documentId : scene_id === target.sceneId);
  const isPending = ({ state }) => state !== "current";
  const at = () => { const { documentId, sceneId } = context(); return `${documentId} ${sceneId}`; };
  const isKnown = () => known && known.project === context().projectId && known.book === context().book;

  /** One reading serves all who ask while it runs, unless something changed since it started. */
  function read() {
    const { projectId: project, book, documentId } = context();
    if (!project || !documentId) return Promise.resolve(null);
    if (reading?.project !== project || reading.book !== book) {
      reading = { project, book };
      reading.result = load(reading, documentId);
    }
    return reading.result;
  }

  async function load(ticket, documentId) {
    const { project, book } = ticket;
    let checks;
    try { checks = await request("book_checks", { document_id: documentId }, project); }
    catch (error) {
      if (reading === ticket) [reading, unread] = [null, ticket];
      throw error;
    }
    if (reading === ticket) {
      reading = null;
      known = { project, book, checks };
      draw();
      // The author may have opened another book meanwhile.
      follow();
    }
    return checks;
  }

  /** Reads the scenes again once nothing has changed for a moment, if the author sees them. */
  function refresh() {
    clearTimeout(timer);
    reading = unread = null;
    if (!isShown()) known = null;
    if (isShown()) timer = setTimeout(() => void (isShown() && read().catch(fail)), REST);
  }

  function fail(error) {
    draw();
    notify(error);
  }

  function follow() {
    const { projectId, book } = context();
    // A reading that failed is not tried again at every move of the caret.
    const is = seen => seen?.project === projectId && seen.book === book;
    if (!isShown()) return;
    if (isKnown() || is(reading) || is(unread)) {
      // The choice names the open chapter.
      if (!scope && !running && drawnAt !== at()) draw();
      return;
    }
    if (known && !running) scope = null;
    known = null;
    void read().catch(fail);
    draw();
  }

  /** The points of some scenes that `wanted` tells, under the name of each scene. */
  function scenesWith(scenes, wanted, title, mark = dismissals.cross) {
    return scenes.flatMap(scene => {
      const problems = problemsOf(scene).filter(wanted);
      if (!problems.length) return [];
      const name = title(scene);
      const head = element("h4", name);
      if (scene.state !== "current") head.append(name ? " " : "", element("small", t("checks-scene-stale"), "muted"));
      const line = (source, quote) => {
        const link = button(quote, () => void openLine(source, quote).catch(notify), "draft-check-line");
        link.title = t("editorial-go");
        return link;
      };
      const told = ({ source, words }) => {
        const link = button(chapterTitle(source.document_id) || t("editorial-go"), () => void openLine(source, words).catch(notify), "text-button");
        if (words) link.title = words;
        return link;
      };
      return [...name || scene.state !== "current" ? [head] : [], ...problems.map(item => item.dismissed && mark === dismissals.cross ? dismissals.gone(scene.scene_id, item)
        : problemRow(element, item, line, told, mark(scene.scene_id, item)))];
    });
  }

  function foldOf(key, title, note, content, isOpen = false) {
    const fold = element("details", undefined, "checks-fold");
    fold.open = folds.get(key) ?? isOpen;
    const summary = element("summary", title);
    // A click comes before the fold moves. Only what the author did is remembered.
    summary.addEventListener("click", () => folds.set(key, !fold.open));
    if (note) summary.append(" ", element("small", note));
    fold.append(summary, ...content);
    return fold;
  }

  const tally = scenes => {
    const [sure, possible] = [count(scenes, false), count(scenes, true)];
    return [sure && t(sure === 1 ? "draft-check-one" : "draft-check-many", { count: sure }),
      possible && t(possible === 1 ? "checks-possible-one" : "checks-possible-many", { count: possible })].filter(Boolean).join(" · ");
  };

  /** What was found in some scenes, by chapter. Only a list of several chapters is folded. */
  function results(scenes, ofBook) {
    const all = Map.groupBy(known.checks.scenes, ({ binding }) => binding.document_id);
    const name = scene => all.get(scene.binding.document_id).length > 1 && scope?.kind !== "scene" ? nameOf(scene) : "";
    const chapters = [...Map.groupBy(scenes, ({ binding }) => binding.document_id)].flatMap(([id, scenes]) => {
      const listed = possible => scenesWith(scenes, item => Boolean(item.possible) === possible && dismissals.hasPlace(item), name);
      const [sure, possible] = [listed(false), listed(true)];
      if (possible.length) possible.unshift(element("strong", t("draft-check-possible"), "draft-check-possible"));
      const rows = [...sure, ...possible];
      return rows.length ? [{ id, scenes, rows }] : [];
    });
    const lists = ofBook ? chapters.map(({ id, scenes, rows }) => foldOf(id, chapterTitle(id), tally(scenes), rows, chapters.length === 1 && !running))
      : chapters.flatMap(({ rows }) => rows);
    const where = scene => [ofBook && chapterTitle(scene.binding.document_id), name(scene)].filter(Boolean).join(" · ");
    const gone = scenesWith(scenes, item => item.dismissed, where, dismissals.restore);
    const total = scenes.flatMap(problemsOf).filter(item => item.dismissed).length;
    return [...lists, ...gone.length ? [foldOf("dismissed", `${t("checks-dismissed")} (${formatNumber(total)})`, "", gone)] : []];
  }

  /** What the checks could not compare. */
  function notes(scenes, unreadable) {
    const all = key => [...new Set(scenes.flatMap(({ check }) => check?.[key] ?? []))];
    const tooLong = known.checks.scenes.filter(isIn(scope)).filter(({ state }) => state === "too_long").length;
    const dropped = scenes.reduce((total, { check }) => total + (check?.dropped ?? 0), 0);
    return [
      ["draft-check-left-out", all("left_out").join(", ")], ["draft-check-changed", all("changed").join(", ")],
      ["checks-too-long", tooLong && formatNumber(tooLong)], ["checks-unreadable", unreadable.map(chapterTitle).join(", ")],
    ].filter(([, text]) => text).map(([id, text]) => `${t(id)} ${text}`)
      .concat(dropped ? [t("draft-check-dropped", { count: formatNumber(dropped) })] : [])
      .map(text => element("small", text));
  }

  /** About how long some scenes take, once one was timed. A short wait needs no estimate. */
  function timeFor(model, scenes) {
    const each = pace.of(model);
    return each && each * scenes >= SHORT ? duration(each * scenes) : "";
  }

  function choices(ready) {
    // What is open is looked up again on a click, since the caret may have moved.
    const target = kind => { const { documentId, sceneId } = context(); return { scene: { kind, documentId, sceneId }, chapter: { kind, documentId } }[kind] ?? { kind }; };
    const here = ready.filter(isIn(target("chapter")));
    const options = [here.length > 1 && "scene", here.length && "chapter", ready.length > here.length && "book"]
      .filter(Boolean).map(kind => ({ kind, scenes: ready.filter(isIn(target(kind))) })).filter(({ scenes }) => scenes.length);
    const row = element("div", undefined, "assistant-choices");
    row.setAttribute("role", "group");
    row.setAttribute("aria-label", t("checks-scope"));
    row.append(...options.map(({ kind, scenes }) => {
      const left = scenes.filter(isPending).length;
      const node = button(t(`checks-${kind}`), () => void launch(target(kind)), "secondary compact");
      const time = timeFor(known.checks.model, left);
      const note = !left ? t("checks-current") : [kind !== "scene" && scenesText(left), time && `≈ ${time}`].filter(Boolean).join(" · ");
      if (note) node.append(" ", element("small", note));
      node.disabled = Boolean(starting);
      return node;
    }));
    const isFirst = known.checks.route.billing_mode === "local" && !pace.of(known.checks.model) && ready.length > 1;
    return [element("p", t("checks-scope"), "checks-ask"), row, ...isFirst ? [element("small", t("checks-time-unknown"))] : []];
  }

  const scenesText = total => t(total === 1 ? "checks-count-one" : "checks-count-many", { count: formatNumber(total) });

  /** Where the series is, with a way to stop it. */
  function progress() {
    const { total, value, stopping, meter } = running;
    const row = element("div", undefined, "checks-progress");
    const working = element("span", progressText(), "work-text");
    working.dataset.working = "true";
    const line = element("div", undefined, "work-line");
    fillWorkLine(line, value, total);
    row.append(working, meter, line);
    if (!stopping) {
      const cross = button("×", halt, "background-cross");
      cross.title = t("analysis-stop");
      cross.setAttribute("aria-label", t("analysis-stop"));
      row.append(cross);
    }
    return row;
  }

  /** The time and the tokens of a series, those of the request under way included. */
  const measure = ({ started, used, live }) => workMeter(Date.now() - started, tokensOf(used, live));

  function progressText() {
    const { total, value, scene, stopping } = running;
    if (stopping) return t("checks-stopping");
    const left = timeFor(running.model, total - value);
    return [scene && placeOf(scene), total > 1 && `${formatNumber(Math.min(value + 1, total))}/${formatNumber(total)}`,
      left && `${t("page-write-left")} ${left}`].filter(Boolean).join(" · ");
  }

  const placeOf = scene => [chapterTitle(scene.binding.document_id), nameOf(scene)].filter(Boolean).join(" · ");

  function title(checks) {
    const scene = scope?.kind === "scene" && checks?.scenes.find(isIn(scope));
    const about = !scope ? "" : scope.kind === "book" ? t("checks-book") : scene ? placeOf(scene) : chapterTitle(scope.documentId);
    return [t("draft-check"), about].filter(Boolean).join(" · ");
  }

  function draw() {
    drawnAt = at();
    const checks = isKnown() ? known.checks : null;
    const parts = [element("strong", title(checks), "scene-check-title")];
    if (running) parts.push(progress());
    if (!checks) {
      if (reading || starting) parts.push(element("small", t("checks-loading")));
      else if (!running) parts.push(button(t("check-scene-again"), () => void open(scope), "secondary compact"));
      card.replaceChildren(...parts);
      return;
    }
    const ready = checkable(checks);
    const all = ready.filter(isIn(scope));
    const checked = all.filter(({ check }) => check);
    const ofBook = !scope || scope.kind === "book";
    if (checks.route?.provider === "mock") parts.push(element("small", t("editorial-simulation")));
    if (checked.length) {
      const sure = count(checked, false);
      parts.push(element("strong", sure ? t(sure === 1 ? "draft-check-one" : "draft-check-many", { count: formatNumber(sure) })
        : t(count(checked, true) ? "draft-check-none-clear" : checked.length === all.length ? "draft-check-none" : "checks-none-so-far"), "checks-verdict"));
      const stale = checked.filter(isPending).length;
      const status = [all.length > 1 && !running && `${t("checks-progress")} ${formatNumber(checked.length)}/${formatNumber(all.length)}.`,
        stale && `${t("checks-stale")} ${formatNumber(stale)}.`].filter(Boolean).join(" ");
      if (status) parts.push(element("small", status));
    } else if (!all.length) parts.push(element("p", t("checks-nothing")));
    if (spent && scope && !running) parts.push(element("small", spent, "work-meter"));
    if (failure) parts.push(element("small", failure, "checks-failure"));
    parts.push(...results(all, ofBook), ...notes(checked, ofBook ? checks.unreadable : []));
    if (!running) {
      if (!scope) { if (all.length) parts.push(...choices(ready)); }
      else if (all.length) {
        const left = all.filter(isPending).length;
        const again = button(left ? `${t("checks-continue")} · ${scenesText(left)}` : t("check-scene-again"), () => void launch(scope, !left), "secondary compact");
        again.disabled = Boolean(starting);
        parts.push(again);
      }
    }
    card.replaceChildren(...parts);
  }

  function showJob() {
    const { total, value } = running;
    background.job(JOB, {
      title: t("draft-check"), value, max: total, current: Math.min(value + 1, total), text: progressText(),
      open: show, stop: running.stopping ? null : halt,
    });
  }

  function halt() {
    if (!running || running.stopping) return;
    running.stopping = true;
    showJob();
    draw();
    if (running.id) void stop(running.id, running.project).catch(notify);
  }

  /** Says how it ended where the author looks: on the card, or in the status bar until they saw it. */
  function end({ project, done, failed, error }) {
    background.job(JOB, null);
    failure = failed ? `${t("checks-failed")} ${formatNumber(failed)}${error ? ` (${error.message ?? error})` : ""}` : null;
    if (isShown()) return;
    const close = () => { isOver = false; background.job(JOB, null); };
    isOver = true;
    background.job(JOB, {
      title: t("draft-check"), close, open: context().projectId === project ? () => { close(); show(); } : undefined,
      text: [scenesText(done.length), tally(done), spent, failure].filter(Boolean).join(" · "),
    });
  }

  /** Checks a scene as the book has it now. False when it is gone, or when the author refused. */
  async function check(active, scene) {
    const { project, agreed } = active;
    const chapter = await request("chapter", { document_id: scene.binding.document_id }, project);
    if (!chapter.layout_resolved || !chapter.scenes.some(({ id }) => id === scene.scene_id)) return false;
    const turn = { kind: "check_scene", binding: chapter.binding, scene_id: scene.scene_id };
    const plan = await request("preview_editorial_review", { turn }, project);
    if (running !== active || active.stopping) return false;
    if (isBilled(plan)) {
      const covers = plan.model === agreed.model && plan.route.billing_mode === agreed.mode
        && plan.output_limit <= agreed.output_limit && plan.input_units <= agreed.left;
      if (!covers && !await agree(plan)) { active.stopping = true; return false; }
      if (covers) agreed.left -= plan.input_units;
      if (running !== active || active.stopping) return false;
    }
    active.id = plan.run_id;
    const start = Date.now();
    const unwatch = watchRun(() => progressOf(plan.run_id, project), live => { active.live = live; });
    let result;
    try { result = await request("run_editorial_review", { turn, run_id: plan.run_id, approval: plan.approval }, project); }
    finally {
      unwatch();
      const live = tokensOf(active.live);
      const { input_tokens: sent = 0, output_tokens: received = 0 } = result?.usage ?? {};
      // The provider only counts the last request, and a reply that cannot be read is asked again.
      active.used = tokensOf(active.used, { sent: live.sent > plan.input_units ? live.sent : sent || live.sent || (result ? plan.input_units : 0), received: Math.max(received, live.received) });
      active.live = null;
    }
    // A stopped request says nothing of a scene, nor of how long one takes.
    if (!result) return false;
    // Some scenes take twice as long as others, so the time of the last one alone says little.
    if (active.model !== plan.model) active.times = [];
    active.model = plan.model;
    active.times.push(Date.now() - start);
    pace.learn(plan.model, active.times.reduce((total, time) => total + time, 0) / active.times.length);
    Object.assign(scene, { state: "current", check: result.check, binding: chapter.binding });
    return true;
  }

  async function run(project, scenes, { model, route, output_limit }) {
    const active = running = { project, model, id: null, total: scenes.length, value: 0, scene: null, stopping: false, done: [], failed: 0, error: null,
      started: Date.now(), times: [], used: null, live: null, meter: element("small", "", "work-meter"),
      agreed: { model, mode: route.billing_mode, output_limit, left: sum(scenes, "input_units") } };
    isOver = false;
    active.clock = setInterval(() => { active.meter.textContent = measure(active); }, 1_000);
    active.clock.unref?.();
    let errors = 0;
    try {
      for (const scene of scenes) {
        active.scene = scene;
        active.id = null;
        showJob();
        draw();
        try {
          if (await check(active, scene)) active.done.push(scene);
          errors = 0;
        } catch (error) {
          if (running !== active) return;
          if (!active.stopping) {
            active.failed += 1;
            active.error = error;
            errors += 1;
          }
        }
        if (running !== active) return;
        active.value += 1;
        // One scene can fail on its own. After two in a row the model cannot be reached.
        if (active.stopping || errors > 1) break;
        // What the card shows may have been read again since.
        const shown = known?.checks.scenes.find(({ scene_id }) => scene_id === scene.scene_id);
        if (shown) Object.assign(shown, scene);
      }
      active.failed += errors > 1 ? scenes.length - active.value : 0;
    } finally {
      clearInterval(active.clock);
      if (running === active) {
        running = null;
        spent = measure(active);
        end(active);
        draw();
        if (isShown()) void read().catch(fail);
      }
    }
  }

  /** Checks the scenes of a target that changed or have new facts, or all of them `again`. */
  async function launch(target, again = false) {
    if (running || starting) return;
    const ticket = starting = {};
    if (scope !== target) folds.clear();
    scope = target;
    failure = null;
    spent = "";
    draw();
    try {
      if (!await save()) return;
      clearTimeout(timer);
      const { projectId: project } = context();
      const checks = await read();
      const isStill = () => starting === ticket && context().projectId === project;
      if (!checks || !isStill()) return;
      const scenes = checkable(checks).filter(isIn(target)).filter(scene => again || isPending(scene));
      if (!scenes.length || !await approve(checks, scenes) || !isStill()) return;
      starting = null;
      await run(project, scenes, checks);
    } catch (error) { if (starting === ticket || !starting) fail(error); }
    finally {
      if (starting === ticket) starting = null;
      draw();
    }
  }

  /** Shows the card for a target and checks it, or shows the book and what can be checked. */
  async function open(target = null) {
    if (running || starting) { draw(); return; }
    if (target) { await launch(target); return; }
    scope = failure = null;
    folds.clear();
    unread = null;
    try {
      if (!await save()) return;
      const reads = read();
      draw();
      await reads;
      // The choice stands below what is known already.
      card.lastElementChild?.scrollIntoView({ block: "nearest" });
    } catch (error) { fail(error); }
  }

  return {
    card, open, refresh, follow, isBusy: () => Boolean(running),
    /** Another project is open. */
    reset() {
      const { id, project } = running ?? {};
      clearTimeout(timer);
      if (running || isOver) background.job(JOB, null);
      running = starting = known = reading = unread = scope = failure = null;
      isOver = false;
      folds.clear();
      draw();
      if (id) void stop(id, project).catch(() => {});
    },
  };
}
