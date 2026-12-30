import { editorText } from "./buffer.mjs";
import { layoutOf, measureEditor, watchSize } from "./find.mjs";
import { formatNumber, t } from "./localization.mjs";
import { wordDiff } from "./rewrite.mjs";

const rules = ["adjacent", "nearby", "spaces", "french-spacing", "pattern", "long-sentence", "long-paragraph"];
const severities = ["error", "warning", "suggestion"];
const categories = ["repetition", "whitespace", "typography", "lexical", "readability", "spelling", "grammar", "continuity", "terminology", "translation"];
const countLabel = (label, count) => `${t(label)} ${formatNumber(count)}`;
const sameBinding = (left, right) => left?.document_id === right?.document_id && left?.revision_id === right?.revision_id
  && (left?.revision_sha256 ?? left?.sha256) === (right?.revision_sha256 ?? right?.sha256);

export function diagnosticVisible(item, revision) {
  return revision || item.severity === "error" || item.severity === "warning";
}

export function diagnosticFilter(rows, severity, category) {
  return rows.filter(({ item }) => (!severity || item.severity === severity) && (!category || item.category === category));
}

export function diagnosticStep(rows, current, step) {
  if (!rows.length) return undefined;
  const index = rows.findIndex(({ key }) => key === current);
  return rows[index < 0 ? (step < 0 ? rows.length - 1 : 0) : (index + step + rows.length) % rows.length];
}

// Let one request finish. A new generation immediately invalidates its result and replaces its queued successor.
export function createDiagnosticQueue(run, publish, fail, clock = {
  setTimeout: (callback, delay) => setTimeout(callback, delay),
  clearTimeout: handle => clearTimeout(handle),
}) {
  let generation = 0, timer, pending, running = false;
  function cancel() {
    generation += 1;
    clock.clearTimeout(timer);
    pending = undefined;
  }
  async function pump() {
    if (running || !pending) return;
    const job = pending;
    pending = undefined;
    running = true;
    try {
      const result = await run(job.input);
      if (job.generation === generation) publish(result, job.input);
    } catch (error) {
      if (job.generation === generation) fail(error, job.input);
    } finally {
      running = false;
      void pump();
    }
  }
  return {
    cancel,
    schedule(input, delay) {
      cancel();
      const job = { generation, input };
      timer = clock.setTimeout(() => { pending = job; void pump(); }, delay);
    },
  };
}

export function createDiagnostics({ $, element, button, editor, onPage, request, context, activate, approve, keep, close, setRevision, notify, hint }) {
  const node = id => $(`diagnostics-${id}`);
  const marks = node("marks"), popover = node("popover"), panel = node("panel");
  let scope = "chapter", active, inputs, issued, due = 0, analysis = "pending", revision = false;
  let dismissed = new Set(), selected, rows = [], visible = [], geometry = [], rectKey, lastRectKey, scheduledMark;
  let popup, hoverTimer, closeTimer, background, snapshots = [];
  const archived = new Map(), latestByDocument = new Map(), failed = new Set();
  let archivedFindings = 0;
  let settingsVersion = 0, ruleSettings;
  const localeKey = value => `${value.projectId}/${value.locale}`;
  const sameInput = (a, b) => a && b && localeKey(a) === localeKey(b) && a.buffer.scene_id === b.buffer.scene_id
    && sameBinding(a.buffer.saved, b.buffer.saved) && a.buffer.text === b.buffer.text;
  const docKey = (state, chapter) => `${localeKey(state)}/${chapter.document_id}/${chapter.revision_id}`;
  const activeQueue = createDiagnosticQueue(async input => {
    analysis = "analyzing";
    render();
    return request("analyze", { input: { source: "draft", buffer: input.buffer } });
  }, (report, input) => {
    if (!sameInput(input, inputs) || !sameBinding(report.binding, input.buffer.saved)) return;
    active = report;
    rectKey = {};
    analysis = report.complete ? "current" : "limited";
    if (input.buffer.text.length <= 1_000_000) {
      snapshots = [{ input, report }, ...snapshots.filter(entry => !sameInput(entry.input, input))].slice(0, 6);
    }
    if (!input.buffer.scene_id && !input.dirty) {
      remember(docKey(input, input.buffer.saved), report);
    }
    render();
    scheduleBackground();
  }, (_error, input) => {
    if (!sameInput(input, inputs)) return;
    analysis = "failed";
    render();
  });

  function remember(key, report) {
    const document = report.binding.document_id;
    const old = latestByDocument.get(document);
    if (old) {
      archivedFindings -= archived.get(old).findings.length;
      archived.delete(old);
    }
    latestByDocument.set(document, key);
    const findings = report.findings.slice(0, Math.min(400, 16_000 - archivedFindings));
    archivedFindings += findings.length;
    archived.set(key, { ...report, findings, findingsLimited: findings.length < report.findings.length });
  }

  function sync() {
    const state = context();
    const next = state.enabled && !state.conflict && !state.composing && state.buffer ? state : null;
    if (sameInput(next, inputs) || (!next && !inputs)) { refreshMarks(); return; }
    const justSaved = inputs?.buffer.text === next?.buffer.text && inputs?.dirty && !next?.dirty;
    if (!justSaved) due = performance.now() + state.delay;
    activeQueue.cancel();
    inputs = next;
    issued = null;
    active = null;
    hidePopover();
    dismissInvalid(state);
    if (!next) {
      analysis = state.enabled ? "pending" : "disabled";
    } else {
      const saved = snapshots.find(entry => sameInput(entry.input, next));
      active = saved?.report ?? null;
      analysis = active ? (active.complete ? "current" : "limited") : "pending";
      if (!active && !state.composing) {
        issued = next;
        activeQueue.schedule(next, Math.max(0, due - performance.now()));
      }
    }
    render();
    if (active) scheduleBackground();
  }

  function dismissInvalid(state) {
    if (dismissed.size > 2000 || !state.buffer) dismissed.clear();
  }

  function scopeChapters(state) {
    return scope === "book" ? state.chapters.filter(chapter => chapter.revision_id)
      : state.chapters.filter(chapter => chapter.revision_id && chapter.document_id === state.buffer?.saved.document_id);
  }

  function visits(state) {
    return scopeChapters(state).map(chapter => {
      const key = docKey(state, chapter);
      const activeChapter = chapter.document_id === state.buffer?.saved.document_id;
      const isDraft = activeChapter && state.dirty;
      const needsDraft = isDraft && !state.buffer.scene_id;
      const report = activeChapter && active && !active.scene_id ? active : needsDraft ? null : archived.get(key);
      return { chapter, key, report, isDraft, activeChapter };
    });
  }

  function scheduleBackground() {
    const state = context();
    if (!state.panel || !state.enabled || state.conflict || scope === "scene" || background || analysis === "pending" || analysis === "analyzing") return;
    const next = visits(state).find(entry => !entry.report && !failed.has(entry.key)
      && !(entry.activeChapter && !state.buffer.scene_id));
    if (!next) return;
    const token = { key: next.key, project: state.projectId };
    background = token;
    render();
    void request("analyze", { input: { source: "saved", document_id: next.chapter.document_id, scene_id: null } })
      .then(report => {
        if (background !== token) return;
        const current = context();
        const live = current.chapters.find(chapter => chapter.document_id === next.chapter.document_id);
        if (current.projectId === token.project && live && docKey(current, live) === next.key) {
          if (report.binding.revision_id === next.chapter.revision_id) remember(next.key, report);
          else failed.add(next.key);
        }
      }).catch(() => { if (background === token) failed.add(next.key); })
      .finally(() => {
        if (background !== token) return;
        background = null;
        render();
        setTimeout(scheduleBackground, 12);
      });
  }

  const occurrence = (report, item) => `${report.binding.document_id}/${item.id}`;
  function entries(report, chapter, accept = () => true) {
    return (report?.findings ?? []).filter(accept).map(item => ({ item, report, chapter,
      text: report === active ? inputs.buffer.text : null, key: occurrence(report, item) }))
      .filter(({ key }) => !dismissed.has(key));
  }

  function coverage(state, targets) {
    let analyzed = 0, pending = 0, stale = 0;
    const list = [];
    for (const { chapter, key, report, isDraft, activeChapter } of targets) {
      const count = chapter.scene_count || 1;
      const workingScene = isDraft && state.buffer.scene_id;
      const prior = latestByDocument.has(chapter.document_id);
      const currentCount = report?.complete ? count - (workingScene ? 1 : 0) : 0;
      const currentDraft = workingScene && active?.complete ? 1 : 0;
      const missing = count - currentCount - currentDraft;
      analyzed += currentCount + currentDraft;
      if (missing && (isDraft || (prior && !report))) stale += missing;
      else pending += missing;
      if (missing || failed.has(key)) {
        const status = failed.has(key) ? "failed" : report && !report.complete ? "limited"
          : isDraft || prior ? "stale" : background?.key === key ? "analyzing" : "pending";
        list.push(element("li", `${state.chapterName(chapter)} · ${t(`diagnostics-state-${status}`)}`));
      }
      if (activeChapter && report && !report.complete && !missing) list.push(element("li", t("diagnostics-state-limited")));
    }
    return { analyzed, pending, stale, list };
  }

  function render() {
    refreshMarks();
    if (panel.hidden) return;
    const state = context();
    node("mode").setAttribute("aria-pressed", String(revision));
    const targets = visits(state);
    let all = [];
    if (scope === "scene") {
      all = entries(active, targets[0]?.chapter, item => Boolean(active.scene_id) || item.scene_number === state.sceneNumber);
    } else {
      for (const { chapter, report, activeChapter } of targets) {
        const replaceScene = activeChapter && state.dirty && state.buffer.scene_id;
        const ignoreChapter = activeChapter && state.dirty && !state.buffer.scene_id && report !== active;
        if (!ignoreChapter) all.push(...entries(report, chapter, item => !replaceScene || item.scene_number !== state.sceneNumber));
        if (activeChapter && active?.scene_id && (!report || replaceScene)) all.push(...entries(active, chapter));
      }
    }
    rows = diagnosticFilter(all, node("severity").value, node("category").value);
    node("previous").disabled = node("next").disabled = !rows.length;
    const broad = scope !== "scene" && state.enabled;
    const { analyzed, pending, stale, list } = broad ? coverage(state, targets) : { list: [] };
    node("coverage").hidden = !broad;
    node("coverage").textContent = broad ? [
      countLabel("diagnostics-covered", analyzed), countLabel("diagnostics-pending", pending), countLabel("diagnostics-stale", stale),
    ].join(" · ") : "";
    node("coverage-detail").hidden = !list.length;
    node("coverage-list").replaceChildren(...list);
    const status = !state.enabled ? "disabled" : analysis === "pending" || analysis === "analyzing" || analysis === "failed" ? analysis
      : !broad ? analysis : background ? "analyzing" : targets.some(({ key }) => failed.has(key)) ? "failed"
        : targets.some(({ report }) => report && (!report.complete || report.findingsLimited)) ? "limited"
        : pending || stale ? "pending" : "current";
    node("status").textContent = `${countLabel("diagnostics-count", rows.length)} · ${t(`diagnostics-state-${status}`)}`;
    node("retry").hidden = status !== "failed";
    const content = [];
    let group;
    for (const row of rows.slice(0, 300)) {
      const { item, report, chapter, key } = row;
      const heading = `${report.binding.document_id}/${item.scene_number}`;
      if (scope !== "scene" && group !== heading) {
        group = heading;
        const label = state.sceneName(report.binding.document_id, item.scene_number);
        content.push(element("h3", scope === "book" ? `${state.chapterName(chapter)} · ${label}` : label));
      }
      const entry = button(undefined, () => void openRow(row, true));
      entry.className = "diagnostics-row";
      entry.dataset.severity = item.severity;
      entry.setAttribute("aria-current", String(selected === key));
      const message = element("span", t(item.message));
      const original = element("span", item.original, "muted diagnostics-quote");
      entry.append(message, original);
      content.push(entry);
    }
    if (rows.length > 300) content.push(element("p", t("diagnostics-narrow"), "muted"));
    if (targets.some(({ report }) => report?.findingsLimited)) content.push(element("p", t("diagnostics-list-limited"), "muted"));
    const findings = node("findings");
    const focused = document.activeElement?.dataset.diagnosticKey;
    content.filter(entry => entry.tagName === "BUTTON").forEach((entry, index) => { entry.dataset.diagnosticKey = rows[index].key; });
    findings.replaceChildren(...content);
    if (focused) [...findings.children].find(entry => entry.dataset.diagnosticKey === focused)?.focus({ preventScroll: true });
  }

  function refreshMarks() {
    const state = context();
    const display = Boolean(state.inline && active && sameInput(state, inputs));
    marks.hidden = !display;
    if (!display) { geometry = []; lastRectKey = null; hidePopover(); return; }
    if (scheduledMark) return;
    scheduledMark = requestAnimationFrame(() => {
      scheduledMark = 0;
      const latest = context();
      if (!latest.inline || !active || !sameInput(latest, inputs) || !editor.clientWidth) return;
      const layout = `${editor.clientHeight}/${layoutOf(editor)}`;
      if (lastRectKey !== rectKey || marks.dataset.layout !== layout) {
        lastRectKey = rectKey;
        marks.dataset.layout = layout;
        visible = entries(active).filter(({ item }) => diagnosticVisible(item, revision));
        geometry = measureEditor(editor, (_line, _height, selectionRects) => visible.slice(0, 750).flatMap(row => {
          const { start, end } = onPage(row.item.utf16);
          return start < end ? selectionRects(start, end).map(rect => ({ row, ...rect })) : [];
        }));
      }
      const body = marks.parentElement.getBoundingClientRect();
      const bounds = editor.getBoundingClientRect();
      Object.assign(marks.style, { left: `${bounds.left - body.left}px`, top: `${bounds.top - body.top}px`,
        width: `${editor.clientWidth}px`, height: `${editor.clientHeight}px` });
      const top = editor.scrollTop;
      const left = editor.scrollLeft;
      marks.replaceChildren(...geometry.filter(rect => rect.top + rect.height >= top && rect.top < top + editor.clientHeight).map(rect => {
        const fragment = element("span");
        fragment.dataset.severity = rect.row.item.severity;
        Object.assign(fragment.style, { left: `${rect.left - left}px`, top: `${rect.top + rect.height - top}px`, width: `${rect.width}px` });
        return fragment;
      }));
    });
  }

  function hit(event) {
    const box = editor.getBoundingClientRect();
    const x = event.clientX - box.left + editor.scrollLeft;
    const y = event.clientY - box.top + editor.scrollTop;
    return geometry.filter(rect => x >= rect.left && x <= rect.left + rect.width && y >= rect.top && y <= rect.top + rect.height)
      .sort((a, b) => severities.indexOf(a.row.item.severity) - severities.indexOf(b.row.item.severity)
        || a.width - b.width)[0]?.row;
  }

  function hidePopover() {
    clearTimeout(hoverTimer);
    clearTimeout(closeTimer);
    popover.hidden = true;
    popup = null;
  }

  function compare(item) {
    const comparison = node("comparison");
    comparison.hidden = item.replacement == null;
    comparison.replaceChildren();
    if (comparison.hidden) return;
    const parts = wordDiff(item.original, item.replacement);
    for (const [label, skip] of [["stylist-original", "ins"], ["stylist-proposed", "del"]]) {
      const body = element("pre");
      for (const { kind, text } of parts) {
        if (kind !== skip) body.append(kind === "same" ? text : element(kind, text));
      }
      comparison.append(element("span", t(label), "muted"), body);
    }
  }

  function showPopover(row, x, y, focus) {
    if (popup?.key === row.key && !focus) return;
    popup = row;
    const { item } = row;
    node("popover-title").textContent = t(item.message);
    node("explanation").hidden = !item.explanation;
    node("explanation").textContent = item.explanation ? t(item.explanation) : "";
    compare(item);
    const operations = [];
    if (item.replacement != null) operations.push(button(t("diagnostics-apply"), () => {
      hidePopover();
      void approve(row);
    }, "primary"));
    if (item.can_keep || context().dirty) operations.push(button(t("stylist-keep"), () => {
      hidePopover();
      void keep(row);
    }));
    operations.push(button(t("stylist-dismiss"), () => {
      dismissed.add(row.key);
      hidePopover();
      rectKey = {};
      render();
      editor.focus({ preventScroll: true });
    }));
    node("actions").replaceChildren(...operations);
    popover.hidden = false;
    popover.style.left = `${Math.max(8, Math.min(x, innerWidth - popover.offsetWidth - 8))}px`;
    popover.style.top = `${Math.max(8, y + popover.offsetHeight + 8 < innerHeight ? y + 6 : y - popover.offsetHeight - 22)}px`;
    if (focus) operations[0]?.focus({ preventScroll: true });
  }

  async function openRow(row, pop) {
    selected = row.key;
    const target = await activate(row);
    if (!target) { hint(t("diagnostics-source-changed")); return; }
    if (pop) showPopover(row, target.x, target.y, true);
  }

  function rebuildFilters() {
    for (const [key, values] of [["severity", severities], ["category", categories]]) {
      const field = node(key);
      const current = field.value;
      field.replaceChildren(new Option(t("diagnostics-all"), ""), ...values.map(value => new Option(t(`diagnostics-${value}`), value)));
      field.value = current;
    }
  }

  async function loadRules() {
    const version = ++settingsVersion;
    const form = node("rules-form");
    const doc = node("rules-scope").value === "chapter" ? context().buffer?.saved.document_id : null;
    ruleSettings = null;
    form.setAttribute("aria-busy", "true");
    try {
      const values = await request("preferences", { document_id: doc ?? null });
      if (version !== settingsVersion) return;
      node("patterns").value = values.patterns.join("\n");
      node("vocabulary").value = values.vocabulary.join("\n");
      node("enabled-rules").replaceChildren(...rules.map(rule => {
        const label = element("label");
        const field = element("input");
        field.type = "checkbox";
        field.value = rule;
        field.checked = !values.disabled.includes(rule);
        label.append(field, element("span", t(`diagnostic-rule-${rule}`)));
        return label;
      }));
      ruleSettings = { doc, values };
    } catch (error) { notify(error); }
    finally { if (version === settingsVersion) form.removeAttribute("aria-busy"); }
  }

  function invalidate() {
    activeQueue.cancel();
    inputs = issued = null;
    active = null;
    snapshots = [];
    archived.clear();
    archivedFindings = 0;
    latestByDocument.clear();
    failed.clear();
    background = null;
    rectKey = {};
    sync();
  }

  editor.addEventListener("pointermove", event => {
    if (event.buttons || !context().inline) return;
    const row = hit(event);
    clearTimeout(hoverTimer);
    if (!row) { clearTimeout(closeTimer); closeTimer = setTimeout(hidePopover, 200); return; }
    clearTimeout(closeTimer);
    hoverTimer = setTimeout(() => showPopover(row, event.clientX - 20, event.clientY + 13, false), 350);
  });
  editor.addEventListener("pointerleave", () => { clearTimeout(hoverTimer); clearTimeout(closeTimer); closeTimer = setTimeout(hidePopover, 220); });
  editor.addEventListener("click", event => {
    if (editor.selectionStart !== editor.selectionEnd) return;
    const row = hit(event);
    if (row && context().inline) showPopover(row, event.clientX - 20, event.clientY + 13, false);
  });
  editor.addEventListener("scroll", () => { hidePopover(); refreshMarks(); });
  watchSize(editor, refreshMarks);
  popover.addEventListener("pointerenter", () => clearTimeout(closeTimer));
  popover.addEventListener("pointerleave", () => { if (!popover.contains(document.activeElement)) hidePopover(); });
  document.addEventListener("pointerdown", event => { if (!popover.contains(event.target) && event.target !== editor) hidePopover(); });
  popover.addEventListener("keydown", event => {
    if (event.key === "Escape") { event.stopPropagation(); hidePopover(); editor.focus({ preventScroll: true }); }
  });
  node("close").addEventListener("click", close);
  node("mode").addEventListener("click", () => setRevision(!revision));
  node("scope").addEventListener("change", () => { scope = node("scope").value; render(); scheduleBackground(); });
  for (const filter of ["severity", "category"]) node(filter).addEventListener("change", render);
  function navigate(step) {
    const next = diagnosticStep(rows, selected, step);
    if (next) void openRow(next, false);
  }
  for (const [id, step] of [["previous", -1], ["next", 1]]) node(id).addEventListener("click", () => navigate(step));
  node("retry").addEventListener("click", invalidate);
  node("rules").addEventListener("toggle", () => { if (node("rules").open) void loadRules(); });
  node("rules-scope").addEventListener("change", () => void loadRules());
  node("rules-form").addEventListener("submit", async event => {
    event.preventDefault();
    if (!ruleSettings) return;
    const { doc, values } = ruleSettings;
    if (doc && doc !== context().buffer?.saved.document_id) { await loadRules(); return; }
    const lines = id => [...new Set(node(id).value.split("\n").map(line => line.trim()).filter(Boolean))];
    const disabled = [...node("enabled-rules").querySelectorAll("input:not(:checked)")].map(field => field.value);
    try {
      await request("save_preferences", { document_id: doc ?? null, expected: values,
        rules: { disabled, patterns: lines("patterns"), vocabulary: lines("vocabulary") } });
      invalidate();
      await loadRules();
    } catch (error) { notify(error); }
  });

  return {
    sync() {
      const before = active;
      sync();
      if (before !== active) { rectKey = {}; refreshMarks(); }
      if (!issued && inputs && !active && !context().composing) { issued = inputs; activeQueue.schedule(inputs, context().delay); }
    },
    render() { rectKey = {}; render(); scheduleBackground(); },
    updateControls() {
      const state = context();
      if (!panel.hidden) for (const entry of node("findings").querySelectorAll("button")) entry.disabled = state.busy;
      if (!popover.hidden) for (const entry of node("actions").querySelectorAll("button")) entry.disabled = state.busy;
    },
    reset() { dismissed.clear(); selected = null; hidePopover(); invalidate(); },
    invalidate,
    navigate,
    mode(enabled) { revision = enabled; rectKey = {}; render(); },
    localize() { rebuildFilters(); render(); },
    open(scene) { scope = scene ? "scene" : "chapter"; node("scope").value = scope; render(); scheduleBackground(); },
    hidePopover,
  };
}

export function sameDiagnosticPassage(item, previous) {
  return item.source === previous.source && item.rule === previous.rule && item.original === previous.original
    && item.replacement === previous.replacement && item.range.start === previous.range.start && item.range.end === previous.range.end;
}

export function diagnosticMatchesEditor(text, item) {
  return text.slice(item.utf16.start, item.utf16.end) === editorText(item.original);
}
