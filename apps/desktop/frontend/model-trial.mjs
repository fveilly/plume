import { errorText, formatNumber, t } from "./localization.mjs";
import { editorialDate, editorialTarget, scoreGrade } from "./editorial-review.mjs";
import { isLocal, planProviders } from "./ai-settings.mjs";
import { byteRangeText, editorText } from "./buffer.mjs";

export const MIN_CONFIGURATIONS = 2;
export const MAX_CONFIGURATIONS = 4;
export const MAX_VARIANTS = 8;
export const TASKS = ["review", "replace", "continue"];
const categories = ["style", "character", "dialogue", "pacing", "structure", "consistency"];
const describeScore = score => score == null ? "—" : formatNumber(score / 10);

/** The comparison record names a connection by its kind. */
export const trialConnection = id => (id in planProviders ? "subscription" : isLocal(id) ? "local" : id ?? null);
/** The Settings connection behind a recorded kind; old records name none. Among several local servers
    it is one that has the model, the saved one first. */
export function connectionOf(kind, fallback, connections = [], model = "") {
  if (kind === "subscription") return Object.keys(planProviders)[0];
  if (kind !== "local") return kind ?? fallback;
  const servers = connections.filter(({ id }) => isLocal(id)).sort((a, b) => (b.id === fallback) - (a.id === fallback));
  return (servers.find(({ models }) => models.includes(model)) ?? servers[0])?.id ?? (isLocal(fallback) ? fallback : kind);
}
/** The saved settings a task starts from and that its winner replaces. */
export const settingsTask = task => (task === "review" ? "review" : "rewrite");

const settingsKey = ({ connection, model, effort }) => `${trialConnection(connection) ?? ""}\u0000${model}\u0000${effort ?? ""}`;

/** Trimmed rows, or an error key when the set cannot run. */
export function trialConfigurations(rows) {
  const configurations = rows.map(({ connection, model, effort }) => ({ connection, model: model.trim(), effort: effort || null }));
  if (configurations.length < 1 || configurations.length > MAX_CONFIGURATIONS) return { error: "model-trial-add-count" };
  if (configurations.some(({ model }) => !model)) return { error: "model-trial-model-required" };
  if (new Set(configurations.map(settingsKey)).size !== configurations.length) return { error: "model-trial-duplicate" };
  return { configurations };
}

/** Every preview must carry the same provider-independent request. */
export const sameRequest = plans => Boolean(plans[0]?.prompt_sha256)
  && plans.every(plan => plan.prompt_sha256 === plans[0].prompt_sha256);

/** Starting rows: the saved settings, then the same model at another effort. */
export function initialRows(current, connections) {
  const home = connections.find(({ id }) => id === current.connection) ?? connections[0];
  if (!home) return [];
  const saved = home.id === current.connection;
  const first = { connection: home.id, model: (saved && current.model) || home.models[0] || "", effort: saved ? current.effort : null };
  return [first, { ...first, effort: nextEffort(home.efforts, first.effort) }];
}

/** The level after `effort`, or medium after the default, so the second row differs. */
function nextEffort(levels, effort) {
  if (effort == null) return levels.includes("medium") ? "medium" : levels[0] ?? null;
  const index = levels.indexOf(effort);
  return levels[index + 1] ?? levels[index - 1] ?? null;
}

/**
 * The sources a task of `kind` may read in the open chapter: the whole
 * chapter, one scene, or the passage captured from the editor.
 */
export function sourceOptions(kind, active) {
  const options = [];
  if (!active.chapter) return options;
  const selection = active.selection ? [{ value: "selection" }] : [];
  const scenes = (active.chapter.scenes ?? []).map((scene, index) => ({ value: `scene:${scene.id}`, scene, number: index + 1 }));
  if (kind === "review") options.push({ value: "chapter" }, ...scenes, ...selection);
  else if (kind === "replace") options.push(...selection);
  else options.push(...scenes);
  return options;
}

/**
 * The option to start from: the selection, then the whole chapter for a
 * review, or the scene at the caret for a continuation.
 */
export function defaultSource(kind, active) {
  const options = sourceOptions(kind, active);
  const scene = active.editScene ?? active.sceneId;
  return (options.find(option => option.value === "selection" && kind !== "continue")
    ?? options.find(option => kind === "continue" && option.value === `scene:${scene}`)
    ?? options[0])?.value ?? null;
}

/** The editorial scope behind a source option. */
export function scopeOf(value, active) {
  if (value === "selection") return editorialTarget("selection", active);
  if (value?.startsWith("scene:")) return { kind: "scene", scene_id: value.slice(6) };
  return { kind: "chapter" };
}

/** What a new task of `kind` freezes, or an error key. */
export function trialSource(kind, active, instruction) {
  const text = instruction.trim();
  if (!active.chapter) return { error: "model-trial-needs-chapter" };
  const { scope } = active;
  if (kind === "review") {
    return { source: { task: kind, turn: {
      kind: "evaluate", binding: active.chapter.binding, scope, focus: active.focus ?? null, refresh: true,
      include_canon: Boolean(active.include_canon), instruction: text || null,
    } } };
  }
  if (kind === "replace") {
    if (scope?.kind !== "selection") return { error: "model-trial-source-replace-unavailable" };
    if (!text) return { error: "model-trial-instruction-required-error" };
    return { source: { task: kind, binding: active.chapter.binding, scope, instruction: text } };
  }
  if (!scope?.scene_id) return { error: "model-trial-source-continue-unavailable" };
  return { source: { task: kind, binding: active.chapter.binding, scene_id: scope.scene_id, instruction: text } };
}

/** A captured selection remains valid through an autosave of those exact bytes. */
export function matchesTrialSource(captured, current) {
  const { chapter, editScene, raw } = captured;
  if (!chapter || !current.available || current.projectId !== captured.projectId
    || current.chapter?.binding.document_id !== chapter.binding.document_id
    || current.editScene !== editScene || current.raw !== raw) return false;
  const before = chapter.binding;
  const after = current.chapter.binding;
  if (before.revision_id === after.revision_id && before.revision_sha256 === after.revision_sha256) return true;
  if (!captured.dirty || current.dirty) return false;
  if (!editScene) return current.chapter.text === raw;
  const scene = chapter.scenes.find(({ id }) => id === editScene);
  if (!scene) return false;
  const { start, end } = scene.byte_range;
  return current.chapter.text === byteRangeText(chapter.text, { start: 0, end: start })
    + raw + byteRangeText(chapter.text, { start: end });
}

/**
 * The variants still waiting for a result, in an order of their settings,
 * so the running list does not reveal which label each one will get.
 */
export function runOrder(variants) {
  return variants
    .map((variant, index) => ({ variant, index }))
    .filter(({ variant }) => !variant.finished && variant.configuration)
    .sort((left, right) => settingsKey(left.variant.configuration).localeCompare(settingsKey(right.variant.configuration)))
    .map(({ index }) => index);
}

export const recordTrialConfigurations = configurations => configurations.map(({ connection, model, effort }) =>
  ({ connection: trialConnection(connection), model, effort }));

export function trialLiveText(live, limit) {
  if (!live) return t("model-trial-waiting");
  const parts = [];
  if (live.reasoning_tokens) parts.push(`${t("model-trial-reasoning")} ≈ ${formatNumber(live.reasoning_tokens)}`);
  if (live.output_tokens || live.reasoning_tokens) {
    parts.push(`${t("model-trial-answer")} ≈ ${formatNumber(live.output_tokens)}${limit ? ` / ${formatNumber(limit)}` : ""} ${t("model-trial-tokens")}`);
  } else parts.push(t("model-trial-waiting"));
  const seconds = Math.floor(live.elapsed_ms / 1000);
  parts.push(`${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}`);
  return parts.join(" · ");
}

export function nextComparisonConfiguration(connections, rows) {
  const options = connections.flatMap(({ id, models, efforts }) => models.flatMap(model =>
    [null, ...efforts].map(effort => ({ connection: id, model, effort }))));
  // The record cannot tell two servers with the same model apart.
  const sameModel = (a, b) => trialConnection(a.connection) === trialConnection(b.connection) && a.model === b.model;
  return options.find(option => !rows.some(row => sameModel(row, option)))
    ?? options.find(option => !rows.some(row => sameModel(row, option) && (row.effort ?? null) === option.effort));
}

/** `saved` is the connection of the settings, and `connections` those a comparison can use. */
export async function previewTrialBatch(trial, { saved, connections }, preview, projectId, current = () => true) {
  const order = runOrder(trial.variants);
  const candidates = order.map(index => {
    const { connection, model, effort } = trial.variants[index].configuration;
    return { connection: connectionOf(connection, saved, connections, model), model, effort: effort ?? null };
  });
  const results = [];
  for (const [position, index] of order.entries()) {
    results.push(await preview(trial.id, index, trial.task, candidates[position], projectId));
    if (!current()) return null;
  }
  if (!sameRequest(results) || (trial.prompt_sha256 && trial.prompt_sha256 !== results[0].prompt_sha256)) {
    throw new Error(t("model-trial-different-request"));
  }
  return { projectId, order, candidates, results };
}

/** Word-level changes from `before` to `after`, as same, added and removed runs. */
export function wordDiff(before, after) {
  const split = text => text.match(/\s+|[^\s]+/g) ?? [];
  const a = split(before), b = split(after);
  // Too long for a table: show the whole text as one change.
  if (a.length * b.length > 4_000_000) return [{ kind: "removed", text: before }, { kind: "added", text: after }];
  const lengths = Array.from({ length: a.length + 1 }, () => new Uint32Array(b.length + 1));
  for (let i = a.length - 1; i >= 0; i -= 1) {
    for (let j = b.length - 1; j >= 0; j -= 1) {
      lengths[i][j] = a[i] === b[j] ? lengths[i + 1][j + 1] + 1 : Math.max(lengths[i + 1][j], lengths[i][j + 1]);
    }
  }
  const parts = [];
  const push = (kind, text) => {
    const last = parts.at(-1);
    if (last?.kind === kind) last.text += text; else parts.push({ kind, text });
  };
  let i = 0, j = 0;
  while (i < a.length || j < b.length) {
    if (i < a.length && j < b.length && a[i] === b[j]) { push("same", a[i]); i += 1; j += 1; }
    // Removed words come before the words that replace them.
    else if (i < a.length && (j === b.length || lengths[i + 1][j] >= lengths[i][j + 1])) { push("removed", a[i]); i += 1; }
    else { push("added", b[j]); j += 1; }
  }
  return parts;
}

/**
 * The comparison dock keeps the manuscript available for selecting a source.
 * Saved tasks can be reopened from its history.
 */
export function createModelTrial({
  dialog, element, button, context, chapterTitle, choices, create, preview, run, stop, progressOf, approve, request: requestTrial, save, apply, focusManuscript,
  backgroundRunning = () => false,
  confirm = async () => true, copy = text => navigator.clipboard.writeText(text),
}) {
  const body = dialog.querySelector("#model-trial-body");
  const error = dialog.querySelector("#model-trial-error");
  const historyButton = dialog.querySelector("#model-trial-history");
  const newButton = dialog.querySelector("#model-trial-new");
  const picker = dialog.querySelector("#model-trial-picker");
  const footer = dialog.querySelector("#model-trial-actions");
  const status = dialog.querySelector("#model-trial-status");
  const closeButton = dialog.querySelector("#model-trial-close");
  // Screens: "tasks", "define" and "task". A task shows the "models" or "report" tab.
  let screen = "tasks", tab = "models", tasks = null, view = null, active = null, version = 0;
  let draft = null, rows = [], connections = [], saved = null, plans = null, progress = null;
  let chosen = null, notes = "", states = new Map(), ticker = null, showDiff = false;
  let picking = false, preparing = false, lastScreen = null;
  const request = (operation, values) => requestTrial(operation, values, active.projectId);

  const fail = reason => {
    error.textContent = reason ? String(reason?.message ?? reason) : "";
    error.hidden = !reason;
  };
  const effortLabel = effort => effort ? t(`chatgpt-effort-${effort}`, effort) : t("chatgpt-effort-default");
  const connectionLabel = id => connectionFor(id)?.name ?? t(`model-trial-connection-${id}`, id);
  const settingsLabel = ({ connection, model, effort }) =>
    [connection && connectionLabel(connectionOf(connection, saved, connections, model)), model, effortLabel(effort)].filter(Boolean).join(" · ");
  const connectionFor = id => connections.find(item => item.id === id);
  const running = () => Boolean(progress);
  const finishedCount = () => view.variants.filter(variant => variant.finished).length;
  const taskLabel = row => row.name || [t(`model-trial-task-${row.task ?? "review"}`), row.title].filter(Boolean).join(" · ");
  const sourceLabel = option => {
    if (option.value === "selection") return t("model-trial-source-selection");
    if (option.scene) {
      const title = option.scene.title ?? option.scene.heading;
      return `${t("model-trial-source-scene")} ${formatNumber(option.number)}${title ? ` · ${title}` : ""}`;
    }
    return t("model-trial-source-chapter");
  };

  function field(label, control) {
    const wrapper = element("label", undefined, "form-row");
    wrapper.append(element("span", label), control);
    return wrapper;
  }

  async function open(kind) {
    if (dialog.open) { dialog.querySelector("#model-trial-close").focus(); return; }
    version += 1;
    active = context();
    view = plans = progress = draft = null;
    picking = preparing = false;
    lastScreen = null;
    tasks = null;
    states = new Map();
    screen = "tasks";
    fail();
    dialog.show();
    if (active.available && active.chapter) await startDefining(kind ?? (active.selection ? "replace" : "review"));
    else { render(); await loadTasks(version); }
  }

  async function loadTasks(job) {
    try {
      const list = await request("list", {});
      if (job === version) { tasks = list; if (screen === "tasks") render(); }
    } catch (reason) { if (job === version) fail(reason); }
  }

  async function openSaved(id) {
    if (preparing || running()) return;
    if (!dialog.open) {
      active = context();
      version += 1;
      view = plans = progress = draft = tasks = null;
      lastScreen = null;
      screen = "tasks";
      dialog.show();
    }
    picking = false;
    await show(id, true);
  }

  async function loadChoices(kind, job = version) {
    const choice = await choices(settingsTask(kind));
    if (job !== version) return;
    connections = choice.connections;
    saved = choice.current.connection;
    rows = initialRows(choice.current, connections);
  }

  // ----- Tasks -----

  function renderTasks() {
    body.append(element("h3", t("model-trial-history")));
    if (tasks == null) return;
    if (!tasks.length) { body.append(element("p", t("model-trial-no-tasks"), "muted")); return; }
    const list = element("ul", undefined, "model-trial-tasks");
    for (const row of tasks) {
      const item = element("li");
      const open = button(taskLabel(row), () => void show(row.id), "model-trial-task-open");
      const state = row.decided ? t("model-trial-decided")
        : `${formatNumber(row.completed)} ${t(row.completed === 1 ? "model-trial-result-one" : "model-trial-result-many")}`;
      // An unnamed task already shows its kind and chapter in its label.
      const meta = [row.name && t(`model-trial-task-${row.task ?? "review"}`), t(`editorial-scope-${row.scope.target.kind}`), row.name && row.title,
        editorialDate(row.created_at_unix_ms), state].filter(Boolean).join(" · ");
      const text = element("span", undefined, "model-trial-task-text");
      text.append(open, element("small", meta, "muted"));
      const deleteTask = button(t("model-trial-delete"), () => void remove(row.id));
      deleteTask.disabled ||= backgroundRunning(row.id, active.projectId);
      item.append(text, deleteTask);
      list.append(item);
    }
    body.append(list);
  }

  /** Removes a comparison from the list; its reviews stay in the review history. */
  async function remove(id) {
    if (backgroundRunning(id, active.projectId)) return;
    await prepare(async job => {
      if (!await confirm(t("model-trial-delete-title"), t("model-trial-delete-message"), t("model-trial-delete")) || job !== version) return;
      await request("delete", { id });
      if (job !== version) return;
      tasks = tasks?.filter(row => row.id !== id) ?? null;
      if (view?.id === id) { view = null; screen = "tasks"; lastScreen = null; }
      await loadTasks(job);
    });
  }

  // ----- Define -----

  async function startDefining(kind = "review") {
    const current = context();
    if (!current.chapter || !current.available || current.projectId !== active.projectId) return;
    active = current;
    draft = { kind, source: defaultSource(kind, active), name: "", instruction: "", include_canon: Boolean(active.include_canon) };
    lastScreen = null;
    screen = "define";
    view = null;
    rows = [];
    connections = [];
    fail();
    await prepare(() => loadChoices(kind));
    if (dialog.open && screen === "define") body.querySelector("textarea")?.focus({ preventScroll: true });
  }

  function showTasks() {
    if (screen === "tasks" && lastScreen) {
      screen = lastScreen;
      lastScreen = null;
      fail();
      render();
      return;
    }
    if (screen !== "tasks") lastScreen = screen;
    screen = "tasks";
    fail();
    render();
    void loadTasks(version);
  }

  function showPicker() {
    picking = true;
    fail();
    render();
    focusManuscript();
  }

  function cancelPicker() {
    picking = false;
    fail();
    render();
    body.querySelector(".model-trial-pick-source")?.focus({ preventScroll: true });
  }

  function useSource(selection) {
    const current = context();
    if (!current.available || !current.chapter || current.projectId !== active.projectId) {
      fail(t("model-trial-needs-chapter"));
      return;
    }
    if (selection && !current.selection) {
      fail(t("model-trial-source-replace-unavailable"));
      return;
    }
    const previousDocument = active.chapter.binding.document_id;
    active = current;
    if (selection) draft.source = "selection";
    else if (active.chapter.binding.document_id !== previousDocument || draft.source === "selection"
      || !sourceOptions(draft.kind, active).some(option => option.value === draft.source)) {
      draft.source = defaultSource(draft.kind, active);
    }
    picking = false;
    fail();
    render();
    body.querySelector("textarea")?.focus({ preventScroll: true });
  }

  function renderDefine() {
    const modes = element("div", undefined, "model-trial-modes");
    modes.setAttribute("role", "group");
    modes.setAttribute("aria-label", t("model-trial-task"));
    for (const kind of TASKS) {
      const mode = button(t(`model-trial-mode-${kind}`), async () => {
        if (kind === draft.kind) return;
        const changeSettings = settingsTask(kind) !== settingsTask(draft.kind);
        draft.kind = kind;
        draft.source = defaultSource(kind, active);
        if (changeSettings) await prepare(() => loadChoices(kind));
        else render();
      }, "secondary compact");
      mode.setAttribute("aria-pressed", String(kind === draft.kind));
      modes.append(mode);
    }
    body.append(modes);

    const sourceRow = element("div", undefined, "model-trial-source-row");
    const options = sourceOptions(draft.kind, active);
    if (options.length && draft.kind !== "replace") {
      const source = element("select");
      source.append(...options.map(option => new Option(sourceLabel(option), option.value)));
      source.value = draft.source;
      source.addEventListener("change", () => { draft.source = source.value; render(); });
      sourceRow.append(field(t("model-trial-source"), source));
    }
    if (draft.kind !== "continue") sourceRow.append(button(t("model-trial-pick-source"), showPicker, "secondary compact model-trial-pick-source"));
    if (draft.kind !== "replace") sourceRow.append(button(t("model-trial-update-source"), () => useSource(false), "text-button"));
    body.append(element("p", chapterTitle(active.chapter.file_name), "muted"), sourceRow);
    if (draft.source === "selection" && active.selection) {
      const { start, end } = active.selection;
      const passage = editorText(active.raw || "").slice(start, end).trim();
      body.append(element("blockquote", passage.length > 200 ? passage.slice(0, 199) + "…" : passage, "model-trial-selection"));
    } else if (!options.length && draft.kind === "continue") {
      body.append(element("p", t("model-trial-source-continue-unavailable"), "muted"));
    }

    const instruction = element("textarea");
    instruction.rows = 3;
    instruction.maxLength = 4000;
    instruction.value = draft.instruction;
    instruction.placeholder = t(`model-trial-instruction-${draft.kind}-placeholder`);
    instruction.addEventListener("input", () => { draft.instruction = instruction.value; });
    body.append(field(t(draft.kind === "replace" ? "model-trial-instruction-required" : "model-trial-instruction"), instruction));

    const optionsPanel = element("details", undefined, "model-trial-options");
    optionsPanel.append(element("summary", t("model-trial-options")));
    if (draft.kind === "review") {
      const canon = element("label", undefined, "model-trial-pick");
      const box = Object.assign(element("input"), { type: "checkbox", checked: draft.include_canon });
      box.addEventListener("change", () => { draft.include_canon = box.checked; });
      canon.append(box, element("span", t("model-trial-include-canon")));
      optionsPanel.append(canon);
    }

    const name = Object.assign(element("input"), { type: "text", maxLength: 100, value: draft.name });
    name.placeholder = [t(`model-trial-task-${draft.kind}`), options.length ? sourceLabel(options.find(option => option.value === draft.source) ?? options[0]) : ""]
      .filter(Boolean).join(" · ");
    name.addEventListener("input", () => { draft.name = name.value; });
    optionsPanel.append(field(t("model-trial-name"), name));
    body.append(optionsPanel, element("h3", t("model-trial-tab-models")));
    if (connections.length) body.append(...configurationGrid());
    else if (!preparing) body.append(element("p", t("model-trial-needs-connection"), "muted"));

    const submit = button(t("model-trial-compare"), () => void prepare(define), "primary");
    submit.disabled = preparing || !draft.source || rows.length < MIN_CONFIGURATIONS;
    footer.append(submit);
    footer.hidden = false;
  }

  /** Freezes the chosen source only when the author is ready to compare. */
  async function define(job) {
    if (rows.length < MIN_CONFIGURATIONS) { fail(t("model-trial-count")); return; }
    const checked = trialConfigurations(rows);
    if (checked.error) { fail(t(checked.error)); return; }
    if (!sourceIsCurrent(context()) || !await save() || job !== version) return;
    const current = context();
    if (!sourceIsCurrent(current) || current.dirty) return;
    const scoped = { ...active, chapter: current.chapter, scope: scopeOf(draft.source, active), include_canon: draft.include_canon, focus: null };
    const built = trialSource(draft.kind, scoped, draft.instruction);
    if (built.error) { fail(t(built.error)); return; }
    const created = await create(built.source, draft.name.trim(), active.projectId);
    if (job !== version) return;
    draft = null;
    tasks = null;
    setTrial(created, "models");
    await addAndPreview(job);
  }

  function sourceIsCurrent(current) {
    if (matchesTrialSource(active, current)) return true;
    fail(t("model-trial-source-changed"));
    return false;
  }

  // ----- Task -----

  function show(id, preferResults = false) {
    return prepare(async job => {
      const result = await request("show", { id });
      if (job !== version) return;
      lastScreen = null;
      setTrial(result, finishedFor(result) >= (preferResults ? 1 : MIN_CONFIGURATIONS) ? "report" : "models");
      await loadChoices(result.task, job);
      if (job === version) rows = rows.slice(0, finishedFor(result) ? 1 : 2);
    });
  }

  const finishedFor = trial => trial.variants.filter(variant => variant.finished).length;

  function setTrial(trial, initial) {
    view = trial;
    chosen = trial.verdict?.chosen ?? null;
    notes = trial.verdict?.notes ?? "";
    showDiff = false;
    plans = null;
    states = new Map();
    tab = initial;
    screen = "task";
    fail();
  }

  function renderTask() {
    const head = element("div", undefined, "model-trial-task-head");
    head.append(element("h3", taskLabel(view)),
      element("p", [view.name && t(`model-trial-task-${view.task}`), t(`editorial-scope-${view.scope.target.kind}`)]
        .filter(Boolean).join(" · "), "muted"));
    body.append(head);
    renderRequest();
    const tabs = element("div", undefined, "tabs model-trial-tabs");
    tabs.setAttribute("role", "tablist");
    for (const [key, label] of [["models", t("model-trial-tab-models")], ["report", `${t("model-trial-tab-report")} (${formatNumber(finishedCount())})`]]) {
      const item = button(label, () => { tab = key; fail(); render(); }, "tab");
      item.setAttribute("role", "tab");
      item.setAttribute("aria-selected", String(tab === key));
      item.disabled = running() && tab !== key;
      tabs.append(item);
    }
    if (finishedCount() || tab === "report") body.append(tabs);
    if (tab === "models") renderModels(); else renderReport();
  }

  /** The frozen request, folded: the source text and the instruction. */
  function renderRequest() {
    if (!view.runnable) { body.append(element("p", t("model-trial-legacy"), "muted")); return; }
    if (view.task === "review" && !view.instruction) return;
    const details = element("details", undefined, "model-trial-source");
    const sourceKey = { replace: "model-trial-original", continue: "model-trial-scene-end", insert: "rewrite-insertion-point" };
    details.append(element("summary", t(sourceKey[view.task] ?? "model-trial-request")));
    if (view.instruction) details.append(element("p", `${t("model-trial-instruction-label")} ${view.instruction}`, "muted"));
    if (view.source) details.append(element("div", view.source, "model-trial-text"));
    body.append(details);
  }

  // ----- Models tab -----

  function renderModels() {
    if (running()) { renderRunning(); return; }
    if (backgroundRunning(view.id, active.projectId)) {
      body.append(element("p", t("assistant-comparison-running"), "muted"));
      return;
    }
    const waiting = runOrder(view.variants);
    const summary = element("p", undefined, "model-trial-scope");
    summary.textContent = view.variants.length
      ? `${formatNumber(finishedCount())} ${t(finishedCount() === 1 ? "model-trial-result-one" : "model-trial-result-many")} · ${formatNumber(waiting.length)} ${t("model-trial-waiting-runs")}`
      : t("model-trial-no-runs");
    if (view.variants.length) body.append(summary);
    const failures = [...states.values()].filter(state => state.reason);
    if (failures.length) {
      const list = element("ul", undefined, "model-trial-failures");
      for (const state of failures) list.append(element("li", state.reason));
      body.append(element("p", t("model-trial-failed-runs"), "model-trial-run-error"), list);
    }
    if (waiting.length) {
      const list = element("ul", undefined, "model-trial-runs");
      for (const index of waiting) {
        const item = element("li", undefined, "model-trial-run pending");
        item.append(element("span", settingsLabel(view.variants[index].configuration)), element("span", t("model-trial-run-pending"), "model-trial-run-state"));
        list.append(item);
      }
      body.append(list);
    }
    if (!view.runnable) return;
    if (!connections.length) { body.append(element("p", t("model-trial-needs-connection"))); return; }
    if (view.variants.length >= MAX_VARIANTS) {
      body.append(element("p", t("model-trial-max"), "muted"));
    } else {
      body.append(element("h4", t("model-trial-add-models")), ...configurationGrid());
    }
    if (waiting.length) footer.append(button(t("model-trial-run-remaining"), () => void prepare(previewPending)));
    if (view.variants.length < MAX_VARIANTS) {
      footer.append(button(t("model-trial-compare"), () => void prepare(addAndPreview), "primary"));
    }
    footer.hidden = !footer.childElementCount;
  }

  /** The configuration rows. */
  function configurationGrid() {
    const grid = element("div", undefined, "model-trial-configs");
    grid.setAttribute("role", "group");
    grid.setAttribute("aria-label", t("model-trial-configurations"));
    for (const key of ["", "model-trial-connection", "model-trial-model", "model-trial-effort", ""]) {
      grid.append(element("span", key && t(key), "model-trial-head"));
    }
    rows.forEach((row, index) => {
      const number = formatNumber(index + 1);
      const labelled = (control, key) => {
        control.setAttribute("aria-label", `${t(key)} ${number}`);
        return control;
      };
      const connection = labelled(element("select"), "model-trial-connection");
      connection.append(...connections.map(({ id }) => new Option(connectionLabel(id), id)));
      connection.value = row.connection;
      connection.addEventListener("change", () => {
        const next = connectionFor(connection.value);
        row.connection = next.id;
        if (!next.models.includes(row.model)) row.model = next.models[0] ?? "";
        if (!next.efforts.includes(row.effort)) row.effort = null;
        render();
      });
      const model = labelled(modelControl(row), "model-trial-model");
      const effort = labelled(element("select"), "model-trial-effort");
      const levels = connectionFor(row.connection)?.efforts ?? [];
      effort.append(new Option(effortLabel(null), ""), ...levels.map(level => new Option(effortLabel(level), level)));
      effort.value = row.effort ?? "";
      effort.addEventListener("change", () => { row.effort = effort.value || null; });
      const remove = button("×", () => { rows.splice(index, 1); render(); }, "model-trial-remove");
      remove.title = `${t("model-trial-remove")} ${number}`;
      remove.setAttribute("aria-label", remove.title);
      remove.disabled = rows.length <= 1;
      const line = element("div", undefined, "model-trial-config");
      line.append(element("span", number, "model-trial-index"), connection, model, effort, remove);
      grid.append(line);
    });
    const parts = [grid];
    if (rows.length < MAX_CONFIGURATIONS && (view?.variants.length ?? 0) + rows.length < MAX_VARIANTS) {
      parts.push(button(`+ ${t("model-trial-add")}`, () => {
        const last = rows.at(-1) ?? initialRows({ connection: saved }, connections)[0];
        rows.push({ ...last, effort: nextEffort(connectionFor(last.connection)?.efforts ?? [], last.effort) });
        render();
      }, "text-button"));
    }
    return parts;
  }

  /** A list of the connection's models, or a text field when it reports none. */
  function modelControl(row) {
    const listed = connectionFor(row.connection)?.models ?? [];
    if (!listed.length) {
      const input = Object.assign(element("input"), { type: "text", value: row.model, autocomplete: "off", spellcheck: false });
      input.placeholder = t("model-trial-model");
      input.addEventListener("input", () => { row.model = input.value; });
      return input;
    }
    // A saved model the connection no longer lists stays selectable.
    const values = !row.model || listed.includes(row.model) ? listed : [row.model, ...listed];
    const select = element("select");
    select.append(...values.map(value => new Option(value, value)));
    select.value = row.model || values[0];
    row.model = select.value;
    select.addEventListener("change", () => { row.model = select.value; });
    return select;
  }

  /** Adds the rows to the task, then previews every waiting run. */
  async function addAndPreview(job) {
    const checked = trialConfigurations(rows);
    if (checked.error) { fail(t(checked.error)); return; }
    const configurations = recordTrialConfigurations(checked.configurations);
    if (view.variants.length + configurations.length > MAX_VARIANTS) { fail(t("model-trial-max")); return; }
    const known = new Set(view.variants.filter(variant => variant.configuration).map(variant => settingsKey(variant.configuration)));
    // Finished results are blind, so the server decides what counts as a repeat.
    let repeat = configurations.some(item => known.has(settingsKey(item)));
    if (repeat && !await confirm(t("model-trial-repeat-title"), t("model-trial-repeat-message"), t("model-trial-repeat-confirm"))) return;
    if (job !== version) return;
    fail();
    try {
      let added;
      try {
        added = await request("add", { id: view.id, configurations, repeat });
      } catch (reason) {
        if (repeat || job !== version || !String(reason?.message ?? reason).includes(errorText("These settings are already in the comparison."))
          || !await confirm(t("model-trial-repeat-title"), t("model-trial-repeat-message"), t("model-trial-repeat-confirm"))) throw reason;
        if (job !== version) return;
        repeat = true;
        added = await request("add", { id: view.id, configurations, repeat });
      }
      if (job !== version) return;
      view = added;
      await previewPending(job);
    } catch (reason) { if (job === version) fail(reason); }
  }

  /** Previews every waiting run for one approval. */
  async function previewPending(job) {
    try {
      const batch = await previewTrialBatch(view, { saved, connections }, preview, active.projectId, () => job === version);
      if (!batch || job !== version) return;
      plans = batch;
      await runAll(job);
    } catch (reason) { if (job === version) { fail(reason); render(); } }
  }

  async function runAll(job) {
    const { projectId, order, candidates, results } = plans;
    try {
      const approved = await approve(results, candidates);
      if (job !== version) return;
      if (!approved) { plans = null; return; }
      states = new Map(order.map(index => [index, { status: "pending" }]));
      for (const [position, index] of order.entries()) {
        if (job !== version) return;
        const plan = results[position];
        progress = { index, position, run_id: plan.run_id, projectId, limit: plan.output_limit, live: null };
        states.set(index, { status: "active" });
        render();
        watch(job);
        let result;
        try {
          result = await run(view.id, index, view.task, plan, candidates[position], projectId);
        } catch (reason) {
          if (job !== version) return;
          // One failed configuration leaves the others to run.
          states.set(index, { status: "failed", reason: String(reason?.message ?? reason) });
          continue;
        } finally {
          if (job === version) unwatch();
        }
        if (job !== version) return;
        // A stopped run returns nothing; the finished results stay comparable.
        if (!result) { states.set(index, { status: "stopped" }); break; }
        view = result;
        states.set(index, { status: "done", live: progress.live });
      }
      if (job !== version) return;
      progress = plans = null;
      const latest = await request("show", { id: view.id });
      if (job !== version) return;
      view = latest;
      rows = rows.slice(0, 1);
      // With two results or more, the report is the next step.
      if (finishedCount() >= MIN_CONFIGURATIONS && ![...states.values()].some(state => state.reason)) tab = "report";
      render();
    } catch (reason) {
      if (job !== version) return;
      fail(reason);
      progress = plans = null;
      render();
    }
  }

  /** Reads the active run's streamed counts twice a second. */
  function watch(job) {
    unwatch();
    const tick = async () => {
      const current = progress;
      if (!current || job !== version) return;
      try {
        const live = await progressOf(current.run_id, current.projectId);
        if (live && current === progress && job === version) { current.live = live; updateLive(); }
      } catch {
        // The run itself reports any failure.
      }
    };
    ticker = setInterval(() => void tick(), 500);
  }

  function unwatch() {
    clearInterval(ticker);
    ticker = null;
  }

  function updateLive() {
    const node = body.querySelector(".model-trial-live");
    if (node && progress) node.textContent = trialLiveText(progress.live, progress.limit);
  }

  function renderRunning() {
    const head = element("div", undefined, "model-trial-progress");
    head.append(element("p", `${t("model-trial-running")} ${formatNumber(progress.position + 1)} / ${formatNumber(plans.order.length)}`, "model-trial-scope"),
      button(t("rewrite-stop"), () => void stop(progress.run_id, progress.projectId)));
    const list = element("ol", undefined, "model-trial-runs");
    plans.order.forEach((index, position) => {
      const state = states.get(index) ?? { status: "pending" };
      const item = element("li", undefined, `model-trial-run ${state.status}`);
      item.append(element("span", settingsLabel(plans.candidates[position])), element("span", t(`model-trial-run-${state.status}`), "model-trial-run-state"));
      if (state.status === "active") item.append(element("span", trialLiveText(progress.live, progress.limit), "model-trial-live"));
      else if (state.status === "done" && state.live) item.append(element("span", trialLiveText(state.live), "muted"));
      else if (state.reason) item.append(element("span", state.reason, "model-trial-run-error"));
      list.append(item);
    });
    body.append(head, list);
  }

  // ----- Report tab -----

  function scoreTable(variants) {
    const table = element("table", undefined, "model-trial-scores");
    const head = element("tr");
    head.append(element("th", ""), ...variants.map(variant => element("th", `${t("model-trial-report")} ${variant.label}`)));
    const overall = element("tr");
    overall.append(element("th", t("model-trial-overall")), ...variants.map(variant => element("td", variant.assessment
      ? `${describeScore(variant.assessment.global_score)} · ${t(`editorial-grade-${scoreGrade(variant.assessment.global_score)}`)}` : "—")));
    table.append(head, overall);
    for (const category of categories) {
      const line = element("tr");
      line.append(element("th", t(`editorial-category-${category}`)), ...variants.map(variant => {
        const item = variant.assessment?.categories.find(row => row.category === category);
        return element("td", item ? (item.score == null ? t(`editorial-coverage-${item.status}`) : describeScore(item.score)) : "—");
      }));
      table.append(line);
    }
    return table;
  }

  function assessmentParts(column, assessment) {
    column.append(element("p", assessment.overall));
    if (!assessment.complete) column.append(element("p", t("editorial-partial"), "muted"));
    if (assessment.recommendations.length) {
      const list = element("ol");
      for (const item of assessment.recommendations) {
        const entry = element("li");
        entry.append(element("strong", item.title), element("small", ` · ${t(`editorial-priority-${item.priority}`)}`), element("p", item.summary));
        list.append(entry);
      }
      column.append(element("h4", t("editorial-recommendations")), list);
    } else column.append(element("p", t("editorial-no-recommendation"), "muted"));
    if (assessment.strengths.length) {
      const list = element("ul");
      for (const strength of assessment.strengths) list.append(element("li", strength));
      column.append(element("h4", t("editorial-strengths")), list);
    }
  }

  function textParts(column, text) {
    const block = element("div", undefined, "model-trial-text");
    if (view.task === "replace" && showDiff) {
      for (const part of wordDiff(view.source ?? "", text)) {
        block.append(part.kind === "same" ? document.createTextNode(part.text)
          : element(part.kind === "added" ? "ins" : "del", part.text));
      }
    } else block.textContent = text;
    const copied = button(t("model-trial-copy"), async () => {
      try { await copy(text); copied.textContent = t("model-trial-copied"); } catch (reason) { fail(reason); }
    }, "text-button");
    column.append(block, copied);
  }

  function result(variant, index, comparable) {
    const { revealed } = view;
    const column = element("section", undefined, "model-trial-report");
    column.classList.toggle("chosen", chosen === index);
    column.append(element("h3", `${t("model-trial-report")} ${variant.label}`));
    if (revealed && variant.configuration) {
      const facts = [settingsLabel(variant.configuration)];
      if (variant.repeat) facts.push(t("model-trial-repeated"));
      if (variant.actual_model && variant.actual_model !== variant.configuration.model) facts.push(variant.actual_model);
      if (variant.usage) facts.push(`${formatNumber((variant.usage.input_tokens ?? 0) + (variant.usage.output_tokens ?? 0))} ${t("model-trial-tokens")}`);
      if (variant.latency_ms != null) facts.push(`${formatNumber(Math.round(variant.latency_ms / 100) / 10)} ${t("model-trial-seconds")}`);
      if (variant.simulated) facts.push(t("editorial-simulation"));
      column.append(element("p", facts.join(" · "), "model-trial-settings"));
    }
    if (variant.assessment) assessmentParts(column, variant.assessment);
    else if (variant.text != null) textParts(column, variant.text);
    if (!comparable) return column;
    const pick = element("label", undefined, "model-trial-pick");
    const radio = Object.assign(element("input"), { type: "radio", name: "model-trial-choice", checked: chosen === index });
    radio.addEventListener("change", () => { chosen = index; render(); });
    pick.append(radio, element("span", t(view.verdict?.chosen === index && revealed ? "model-trial-chosen" : "model-trial-prefer")));
    column.append(pick);
    if (revealed && variant.configuration) {
      const connection = connectionOf(variant.configuration.connection, saved, connections, variant.configuration.model);
      if (connection === saved || connections.some(({ id }) => id === connection)) {
        column.append(button(t(`model-trial-use-${settingsTask(view.task)}`), () => void useSettings(variant.configuration),
          view.verdict?.chosen === index ? "primary" : "secondary"));
      } else column.append(element("p", t("model-trial-use-elsewhere"), "muted"));
    }
    return column;
  }

  function renderReport() {
    const finished = view.variants.map((variant, index) => ({ variant, index })).filter(({ variant }) => variant.finished);
    if (!finished.length) {
      body.append(element("p", t("model-trial-report-needs-two"), "muted"));
      const go = button(t("model-trial-tab-models"), () => { tab = "models"; render(); });
      body.append(go);
      return;
    }
    const { revealed, verdict } = view;
    const comparable = finished.length >= MIN_CONFIGURATIONS;
    body.append(element("p", t(!comparable ? "model-trial-report-needs-two"
      : revealed ? "model-trial-revealed" : verdict ? "model-trial-hidden-again" : "model-trial-blind"), "muted"));
    if (view.task === "replace") {
      const toggle = element("label", undefined, "model-trial-pick");
      const box = Object.assign(element("input"), { type: "checkbox", checked: showDiff });
      box.addEventListener("change", () => { showDiff = box.checked; render(); });
      toggle.append(box, element("span", t("model-trial-show-diff")));
      body.append(toggle);
    }
    if (view.task === "review") body.append(scoreTable(finished.map(({ variant }) => variant)));
    const grid = element("div", undefined, "model-trial-grid");
    for (const { variant, index } of finished) grid.append(result(variant, index, comparable));
    body.append(grid);
    if (!comparable) return;
    if (verdict?.earlier?.length) {
      const earlier = verdict.earlier.map(item => `${view.variants[item.chosen]?.label ?? "?"} (${editorialDate(item.decided_at_unix_ms)})`);
      body.append(element("p", `${t("model-trial-earlier")} ${earlier.join(", ")}`, "muted"));
    }
    const box = element("textarea");
    box.rows = 2;
    box.maxLength = 2000;
    box.value = notes;
    box.setAttribute("aria-label", t("model-trial-notes"));
    box.addEventListener("input", () => { notes = box.value; decide.disabled = unchanged(); });
    const notePanel = element("details", undefined, "model-trial-options");
    notePanel.open = Boolean(notes);
    notePanel.append(element("summary", t("model-trial-notes")), box);
    body.append(notePanel);
    const actions = element("div", undefined, "dialog-actions");
    const unchanged = () => chosen == null || (revealed && chosen === verdict?.chosen && notes.trim() === (verdict?.notes ?? ""));
    const decide = button(t(verdict ? "model-trial-change" : "model-trial-decide"), () => void choose(), "primary");
    decide.disabled = unchanged();
    actions.append(button(t("model-trial-delete"), () => void remove(view.id)), decide);
    body.append(actions);
  }

  async function choose() {
    const job = version;
    try {
      const result = await request("decide", { id: view.id, chosen, notes });
      if (job === version) { view = result; render(); }
    } catch (reason) { if (job === version) fail(reason); }
  }

  async function useSettings(configuration) {
    try {
      const target = settingsTask(view.task);
      await apply(target, { connection: connectionOf(configuration.connection, saved, connections, configuration.model), model: configuration.model, effort: configuration.effort ?? null });
      fail();
      const status = dialog.querySelector("#model-trial-status");
      status.textContent = `${t(`model-trial-applied-${target}`)} ${settingsLabel(configuration)}`;
      status.hidden = false;
    } catch (reason) { fail(reason); }
  }

  function render() {
    body.replaceChildren();
    footer.replaceChildren();
    footer.hidden = true;
    footer.inert = preparing;
    dialog.classList.toggle("picking", picking);
    dialog.classList.toggle("reporting", screen === "task" && tab === "report" && finishedCount() > 0);
    picker.hidden = !picking;
    body.parentElement.hidden = picking;
    body.inert = preparing && !running();
    closeButton.disabled = preparing || running();
    historyButton.hidden = picking;
    newButton.hidden = picking || screen === "define";
    historyButton.disabled = preparing || running();
    historyButton.setAttribute("aria-pressed", String(screen === "tasks"));
    newButton.disabled = preparing || running() || !context().chapter;
    status.hidden = !preparing || running();
    status.textContent = status.hidden ? "" : t("model-trial-preparing");
    if (picking) return;
    if (screen === "define") renderDefine();
    else if (screen === "task") renderTask();
    else renderTasks();
  }

  async function prepare(work) {
    if (preparing || running()) return;
    const job = version;
    preparing = true;
    fail();
    render();
    try { await work(job); }
    catch (reason) { if (job === version) fail(reason); }
    finally {
      if (job === version) { preparing = false; render(); }
    }
  }

  function reset() {
    version += 1;
    if (progress) void stop(progress.run_id, progress.projectId).catch(() => {});
    unwatch();
    progress = plans = null;
    preparing = picking = false;
    if (dialog.open) dialog.close();
  }

  closeButton.addEventListener("click", () => { if (!closeButton.disabled) reset(); });
  historyButton.addEventListener("click", showTasks);
  newButton.addEventListener("click", () => void startDefining());
  dialog.querySelector("#model-trial-use-selection").addEventListener("click", () => useSource(true));
  dialog.querySelector("#model-trial-cancel-pick").addEventListener("click", cancelPicker);
  dialog.addEventListener("cancel", event => {
    event.preventDefault();
    if (picking) cancelPicker();
    else if (!closeButton.disabled) reset();
  });
  return { open, openSaved, reset, refresh(id, projectId) {
    if (!dialog.open || active?.projectId !== projectId || preparing || running()) return;
    if (screen === "tasks") void loadTasks(version);
    else if (view?.id === id) void show(id, tab === "report");
  } };
}
