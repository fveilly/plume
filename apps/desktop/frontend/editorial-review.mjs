import { evidenceMatches } from "./stylist.mjs";
import { formatNumber, locale, t } from "./localization.mjs";
import { researchSummary } from "./research-activity.mjs";

const categories = ["style", "character", "dialogue", "pacing", "structure", "consistency"];
export const initialEditorialScope = ({ selection }) => selection ? "selection" : "chapter";

export function editorialTarget(kind, context) {
  if (kind === "selection" && context.selection) {
    return { kind, scene_id: context.editScene, selection_utf16: context.selection };
  }
  if (kind === "scene" && context.sceneId) return { kind, scene_id: context.sceneId };
  return { kind: "chapter" };
}

export function scoreGrade(score) {
  if (score == null) return "unscored";
  if (score >= 90) return "excellent";
  if (score >= 80) return "convincing";
  if (score >= 70) return "solid";
  if (score >= 60) return "revision";
  if (score >= 40) return "weaknesses";
  return "rework";
}

const translated = (type, key) => t(`editorial-${type}-${key}`);
const describeScore = score => score == null ? "—" : formatNumber(score / 10);
export const editorialDate = stamp => new Intl.DateTimeFormat(locale, { dateStyle: "medium", timeStyle: "short" }).format(new Date(stamp));
const revision = scope => scope.source.revision_id.slice(0, 8);

function comparisonContent({ previous, compatible }, assessment, element) {
  const content = [
    element("p", t(compatible ? "editorial-comparison-caution" : "editorial-comparison-incompatible"), "muted"),
    element("p", `${t("editorial-revision")} ${revision(previous.scope)} · ${editorialDate(previous.created_at_unix_ms)}`, "muted"),
    element("p", previous.assessment.overall),
  ];
  if (compatible) {
    const scores = element("ul");
    for (const item of assessment.categories) {
      const earlier = previous.assessment.categories.find(row => row.category === item.category);
      if (earlier?.score != null && item.score != null) {
        scores.append(element("li", `${translated("category", item.category)} ${describeScore(earlier.score)} → ${describeScore(item.score)}`));
      }
    }
    if (scores.children.length) content.push(scores);
  }
  return content;
}

export function inlineEditorialReport({ review, comparison }, { element, disclosure, recommendation, metadata }) {
  const { assessment, configuration, scope } = review;
  const card = element("article", undefined, "assistant-report");
  const scored = assessment.global_score != null;
  const score = element("p", scored ? `${describeScore(assessment.global_score)} / 10` : t("editorial-grade-unscored"), "assistant-score");
  score.dataset.scored = String(scored);
  const header = element("div", undefined, "assistant-report-heading");
  // A review that weighs a council is its synthesis: a list of actions
  // first, with the grade left to the details.
  const synthesis = Boolean(configuration.council);
  const reviewed = ["selection", "scene", "chapter"].includes(scope.target?.kind) ? `editorial-review-${scope.target.kind}` : "editorial-review";
  header.append(element("h3", t(synthesis ? "assistant-council-synthesis" : reviewed)));
  if (!synthesis) header.append(score);
  card.append(header, metadata, element("p", assessment.overall, "assistant-report-summary"));
  if (!assessment.complete) card.append(element("p", t("editorial-partial"), "muted"));
  const detail = disclosure("assessment", t("assistant-assessment"));
  if (synthesis) detail.append(score);
  if (assessment.categories.length) {
    detail.append(element("h4", t("editorial-scores")));
    for (const item of assessment.categories) {
      const label = element("span", undefined, "assistant-category");
      label.append(element("span", translated("category", item.category)),
        element("span", item.score == null ? translated("coverage", item.status) : describeScore(item.score), "assistant-category-score"));
      const category = disclosure(`category-${item.category}`, label);
      category.append(element("p", item.reason || t("editorial-missing-category")));
      detail.append(category);
    }
  }
  if (assessment.strengths.length) {
    const list = element("ul");
    for (const strength of assessment.strengths) list.append(element("li", strength));
    detail.append(element("h4", t("editorial-strengths")), list);
  }
  const provenance = disclosure("analysis", t("editorial-analysis"));
  provenance.append(element("p", `${t("editorial-revision")} ${scope.source.revision_id}`),
    element("p", `${configuration.model} · ${t("editorial-rubric")} ${review.rubric_version}`),
    element("p", t("editorial-judgment")));
  if (configuration.unavailable_roles?.length) provenance.append(element("p", t("editorial-limited-perspectives")));
  if (configuration.include_canon) provenance.append(element("p", t(configuration.canon_sha256
    ? "editorial-canon-included" : "editorial-canon-unavailable")));
  const consulted = researchSummary(review.execution?.receipt?.research);
  if (consulted) provenance.append(element("p", consulted));
  detail.append(provenance);
  // The details of a grade stand under it. A synthesis keeps them for the end.
  if (!synthesis) card.append(detail);
  if (assessment.recommendations.length) {
    const list = element("ol", undefined, "assistant-recommendations");
    for (const item of assessment.recommendations) {
      const row = element("li");
      row.append(recommendation(item));
      list.append(row);
    }
    card.append(element("h4", `${t(synthesis ? "assistant-council-actions" : "editorial-recommendations")} · ${formatNumber(assessment.recommendations.length)}`), list);
  } else card.append(element("p", t("editorial-no-recommendation"), "muted"));
  if (synthesis) card.append(detail);
  if (comparison) {
    const differences = disclosure("comparison", t("editorial-comparison"), true);
    differences.append(...comparisonContent(comparison, assessment, element));
    card.append(differences);
  }
  return card;
}

export function createEditorialReview({
  $, element, button, context, save, request, legacyRequest, preview, run, stop, approve, jump, work,
  close, settings, scopedTitle, chapterTitle, resize, onReview, onAttach, onDiscuss, onModelTrial,
}) {
  const node = id => $(`editorial-${id}`);
  const scopeControl = node("scope");
  const focusControl = node("focus");
  const reportElement = node("report");
  const body = reportElement.closest(".editorial-body");
  let projectId, documentId, view, history, selected, running, expanded, error, comparison, legacy;
  let version = 0, pending = false, stopping = false, optionsOpen = false, historyOpen = false, wide = false;
  const questions = new Map();
  const discussions = new Set();
  const option = (value, label) => Object.assign(element("option", label), { value });
  const title = kind => translated("scope", kind);

  function reset() {
    version += 1;
    historyRequest += 1;
    projectId = documentId = view = history = selected = comparison = error = expanded = legacy = undefined;
    pending = optionsOpen = historyOpen = false;
    focusControl.value = "";
    node("canon").checked = false;
    questions.clear();
    discussions.clear();
    if (wide) toggleWidth();
    render();
  }

  function sync(reopen = false) {
    const active = context();
    if (!active.open) return;
    if (active.projectId !== projectId || active.chapter?.binding.document_id !== documentId) {
      reset();
      projectId = active.projectId;
      documentId = active.chapter?.binding.document_id;
    }
    if (reopen || !selected) selected = initialEditorialScope(active);
    render();
  }

  function current() {
    const active = context();
    return Boolean(view?.current && !active.dirty && evidenceMatches(active.chapter, view.review.scope.source));
  }

  function capture() {
    const active = context();
    return { ...active, scope: editorialTarget(selected ?? initialEditorialScope(active), active) };
  }

  function updateControls() {
    const active = capture();
    const activeRun = running?.project === active.projectId ? running : undefined;
    const generating = pending || Boolean(activeRun);
    const scope = active.scope.kind;
    node("scope-label").textContent = scopedTitle(active.scope);
    node("submit").textContent = translated("evaluate", scope);
    node("form").hidden = Boolean(view || legacy) && !optionsOpen;
    node("launch").hidden = Boolean(view || legacy);
    node("review-options").hidden = !optionsOpen;
    node("advanced").setAttribute("aria-expanded", String(optionsOpen));
    node("attach").hidden = !view || !onAttach;
    node("model-trial").hidden = !onModelTrial || !active.configured;
    node("model-trial").disabled = generating || active.busy || !active.available;
    node("history").setAttribute("aria-expanded", String(historyOpen));
    node("history-list").hidden = !historyOpen;
    node("submit").disabled = generating || active.busy || !active.available || !active.configured;
    node("settings").hidden = active.configured;
    node("reevaluate").hidden = !(view || legacy) || optionsOpen;
    node("reevaluate").disabled = node("submit").disabled;
    node("stop").hidden = !activeRun;
    node("stop").disabled = stopping;
    node("status").textContent = generating ? t("editorial-running") : !active.configured && active.open ? t("editorial-no-provider") : "";
    node("status").hidden = !node("status").textContent;
    node("error").textContent = error ?? "";
    node("error").hidden = !error;
    const currentSource = legacy ? legacy.current && !active.dirty && evidenceMatches(active.chapter, legacy.scene.source) : current();
    const freshness = reportElement.querySelector("[data-editorial-freshness]");
    if (freshness) freshness.textContent = t(currentSource ? "editorial-current" : "editorial-stale");
    for (const control of reportElement.querySelectorAll("[data-editorial-source]")) control.disabled = !currentSource || active.busy;
    for (const control of reportElement.querySelectorAll("[data-editorial-discuss]")) control.disabled = generating || !active.configured;
  }

  function selectOptions() {
    const active = context();
    const scopes = ["chapter", ...(active.sceneId ? ["scene"] : []), ...(active.selection ? ["selection"] : [])];
    scopeControl.replaceChildren(...scopes.map(kind => option(kind, title(kind))));
    scopeControl.value = scopes.includes(selected) ? selected : "chapter";
    const focus = focusControl.value;
    focusControl.replaceChildren(option("", t("editorial-balanced")), ...categories.map(key => option(key, translated("category", key))));
    focusControl.value = focus;
  }

  function choose(result) {
    const changed = view?.review.id !== result.review.id;
    if (changed) {
      expanded = undefined;
      questions.clear();
      discussions.clear();
    }
    view = result;
    legacy = undefined;
    comparison = result.comparison;
    render();
    if (changed) body.scrollTop = 0;
    else if (comparison) reportElement.querySelector(".editorial-comparison")?.scrollIntoView({ block: "nearest" });
  }

  async function generate(turn, jobVersion) {
    const project = projectId;
    const plan = await preview(turn, project);
    if (version !== jobVersion) return null;
    if (plan.cached) return plan.cached;
    if (["metered_api", "subscription_allowance"].includes(plan.route.billing_mode) && !await approve(plan)) return null;
    if (version !== jobVersion) return null;
    running = { id: plan.run_id, project, jobVersion };
    updateControls();
    return run(turn, plan, project);
  }

  async function operation(work, returnsReview = true) {
    if (pending || (running && running.project === projectId)) return;
    const jobVersion = version;
    pending = true;
    error = undefined;
    updateControls();
    try {
      const result = await work(jobVersion);
      if (version === jobVersion && result && returnsReview) choose(result);
    } catch (failure) {
      if (version === jobVersion) error = failure?.message ?? String(failure);
    } finally {
      if (running?.jobVersion === jobVersion) {
        stopping = false;
        running = undefined;
      }
      if (version === jobVersion) pending = false;
      updateControls();
    }
  }

  function evaluate(refresh) {
    return operation(async jobVersion => {
      const before = capture();
      if (!before.available || !before.configured || !await save()) return null;
      const active = capture();
      if (version !== jobVersion || !active.open || active.chapter.binding.document_id !== before.chapter.binding.document_id
        || active.raw !== before.raw || active.editScene !== before.editScene) return null;
      const result = await generate({ kind: "evaluate", binding: active.chapter.binding,
        scope: before.scope, focus: focusControl.value || null, refresh, include_canon: node("canon").checked,
        research: Boolean(active.research) }, jobVersion);
      if (result && version === jobVersion) {
        history = undefined;
        historyOpen = optionsOpen = false;
        if (onReview) await onReview(result, before.scope.kind);
      }
      return result;
    });
  }

  function discloseHistory() {
    if (historyOpen) { historyOpen = false; updateControls(); return; }
    historyOpen = true;
    updateControls();
    renderHistory();
    body.scrollTop = 0;
    const requested = ++historyRequest;
    void (async () => {
      try {
        const document = documentId;
        const [rows, earlier] = await Promise.all([
          request("history", { document_id: document }),
          legacyRequest("list", { document_id: document }).catch(() => []),
        ]);
        if (requested === historyRequest && context().chapter?.binding.document_id === documentId) {
          history = { rows, earlier };
          renderHistory();
        }
      } catch (failure) {
        if (requested === historyRequest) { error = failure?.message ?? String(failure); updateControls(); }
      }
    })();
  }
  let historyRequest = 0;

  function renderHistory() {
    const box = node("history-list");
    box.replaceChildren();
    if (!historyOpen) return;
    if (!history) { box.append(element("p", t("editorial-loading"), "muted")); return; }
    if (!history.rows.length && !history.earlier.length) { box.append(element("p", t("editorial-empty-history"), "muted")); return; }
    const list = element("ul", undefined, "editorial-history-rows");
    for (const row of history.rows) {
      const item = element("li");
      item.append(element("p", `${title(row.scope.target.kind)} · ${editorialDate(row.created_at_unix_ms)}`),
        element("p", `${t("editorial-revision")} ${revision(row.scope)}${row.simulated ? ` · ${t("editorial-simulation")}` : ""}`, "muted"));
      item.append(button(t("editorial-open"), () => void operation(async () => {
        const result = await request("show", { id: row.id });
        historyOpen = false;
        return result;
      })));
      if (view && row.id !== view.review.id) {
        item.append(button(t("editorial-compare"), () => void operation(async () => {
          const result = await request("show", { id: view.review.id, compare_to: row.id });
          historyOpen = false;
          return result;
        })));
      }
      list.append(item);
    }
    box.append(list);
    if (history.earlier.length) {
      const archive = element("details");
      archive.append(element("summary", t("editorial-legacy")));
      for (const row of history.earlier) {
        archive.append(button(`${editorialDate(row.created_at_unix_ms)} · ${revision(row.scene)}`, () => void operation(async jobVersion => {
          const result = await legacyRequest("show", { run: row.run_id });
          if (jobVersion !== version) return;
          legacy = result;
          view = comparison = undefined;
          historyOpen = false;
          render();
          body.scrollTop = 0;
        }, false)));
      }
      box.append(archive);
    }
  }

  function sourceAction(operation) {
    void (async () => {
      try { await operation(); }
      catch (failure) { error = failure?.message ?? String(failure); updateControls(); }
    })();
  }

  function recommendation(item) {
    const details = element("details", undefined, "editorial-recommendation");
    details.name = "editorial-recommendations";
    details.open = expanded === item.id;
    const summary = element("summary");
    summary.append(element("strong", item.title), element("small",
      `${translated("priority", item.priority)} · ${translated("category", item.category)}`), element("span", item.summary));
    details.append(summary, element("p", item.detail));
    for (const perspective of item.other_perspectives ?? []) details.append(element("p", perspective));
    details.addEventListener("toggle", () => {
      if (details.open) expanded = item.id;
      else if (expanded === item.id) expanded = undefined;
    });
    if (item.direction) details.append(element("p", item.direction, "editorial-direction"));
    for (const reference of item.references) {
      const line = element("div", undefined, "editorial-reference");
      const navigation = button(t("editorial-go"), () => sourceAction(() => jump(reference.source)));
      navigation.dataset.editorialSource = "";
      line.append(element("blockquote", reference.quote), navigation);
      if (item.direction) {
        const edit = button(t("editorial-work"), () => sourceAction(() => work(reference.source, item.direction)));
        edit.dataset.editorialSource = "";
        line.append(edit);
      }
      details.append(line);
    }
    if (item.unverified_references) details.append(element("p", t("editorial-unverified"), "muted"));
    const discussion = element("details", undefined, "editorial-discussion");
    discussion.open = discussions.has(item.id);
    discussion.addEventListener("toggle", () => {
      if (discussion.open) discussions.add(item.id); else discussions.delete(item.id);
    });
    discussion.append(element("summary", t("editorial-discuss")));
    for (const exchange of view.review.discussions.filter(row => row.recommendation === item.id)) {
      const question = element("strong", exchange.question);
      const answer = element("p", exchange.response.answer);
      const conclusion = element("p", [translated("conclusion", exchange.response.conclusion),
        exchange.configuration.route.provider === "mock" ? t("editorial-simulation") : null].filter(Boolean).join(" · "), "muted");
      discussion.append(question, answer, conclusion);
    }
    if (onDiscuss) {
      discussion.append(button(t("assistant-use-report"), () => onDiscuss(view, item)));
      details.append(discussion);
      return details;
    }
    const form = element("form", undefined, "editorial-discussion-form");
    const label = element("label", t("editorial-question"), "form-row");
    const input = element("textarea");
    input.rows = 2;
    input.maxLength = 1000;
    input.required = true;
    input.value = questions.get(item.id) ?? "";
    input.addEventListener("input", () => questions.set(item.id, input.value));
    label.append(input);
    const send = element("button", t("editorial-ask"), "button secondary compact");
    send.type = "submit";
    send.dataset.editorialDiscuss = "";
    form.append(label, send);
    form.addEventListener("submit", event => {
      event.preventDefault();
      const question = input.value.trim();
      if (!question) return;
      void operation(async jobVersion => {
        const result = await generate({ kind: "discuss", review: view.review.id, recommendation: item.id, question }, jobVersion);
        if (result && questions.get(item.id)?.trim() === question) questions.delete(item.id);
        return result;
      });
    });
    discussion.append(form);
    details.append(discussion);
    return details;
  }

  function heading(key) { return element("h3", t(`editorial-${key}`)); }

  function renderReport() {
    reportElement.replaceChildren();
    if (legacy) {
      const freshness = element("p", "", "muted");
      freshness.dataset.editorialFreshness = "";
      reportElement.append(heading("legacy"), freshness);
      if (legacy.execution?.route?.provider === "mock") reportElement.append(element("p", t("editorial-simulation"), "muted"));
      if (legacy.message) reportElement.append(element("p", legacy.message));
      for (const { finding, source } of legacy.findings) {
        const reference = element("div", undefined, "editorial-reference");
        const navigation = button(t("editorial-go"), () => sourceAction(() => jump(source)));
        navigation.dataset.editorialSource = "";
        reference.append(element("blockquote", finding.quote), element("p", finding.comment), navigation);
        reportElement.append(reference);
      }
      return;
    }
    if (!view) return;
    const { assessment, scope, configuration, title: chapter } = view.review;
    const label = element("h3", `${chapterTitle(chapter)} · ${title(scope.target.kind)}`);
    const status = element("span", "", "muted");
    status.dataset.editorialFreshness = "";
    const provenance = [configuration.route.provider === "mock" && t("editorial-simulation"), view.cached && t("editorial-cached")].filter(Boolean);
    const metadata = element("p", undefined, "editorial-provenance");
    metadata.append(status, ...provenance.map(value => element("span", value, "muted")));
    const score = element("p", undefined, "editorial-score");
    score.append(element("strong", assessment.global_score == null ? "—" : `${describeScore(assessment.global_score)} / 10`),
      element("span", translated("grade", scoreGrade(assessment.global_score))));
    reportElement.append(label, metadata, score, element("p", assessment.overall, "editorial-summary"));
    if (!assessment.complete) reportElement.append(element("p", t("editorial-partial"), "muted"));
    reportElement.append(heading("recommendations"));
    if (!assessment.recommendations.length) reportElement.append(element("p", t("editorial-no-recommendation"), "muted"));
    for (const item of assessment.recommendations) reportElement.append(recommendation(item));
    reportElement.append(heading("scores"));
    for (const item of assessment.categories) {
      const details = element("details", undefined, "editorial-category");
      const summary = element("summary", translated("category", item.category));
      summary.append(element("span", item.score == null ? translated("coverage", item.status) : describeScore(item.score), "muted"));
      details.append(summary, element("p", item.reason || t("editorial-missing-category")));
      reportElement.append(details);
    }
    if (assessment.strengths.length) {
      const strengths = element("ul");
      for (const strength of assessment.strengths) strengths.append(element("li", strength));
      reportElement.append(heading("strengths"), strengths);
    }
    const detail = element("details", undefined, "editorial-analysis");
    detail.append(element("summary", t("editorial-analysis")), element("p", `${t("editorial-revision")} ${scope.source.revision_id}`),
      element("p", `${configuration.model} · ${t("editorial-rubric")} ${view.review.rubric_version}`),
      element("p", t("editorial-judgment")));
    if (configuration.unavailable_roles?.length) detail.append(element("p", t("editorial-limited-perspectives"), "muted"));
    if (configuration.include_canon) detail.append(element("p", t(configuration.canon_sha256
      ? "editorial-canon-included" : "editorial-canon-unavailable"), "muted"));
    const consulted = researchSummary(view.review.execution?.receipt?.research);
    if (consulted) detail.append(element("p", consulted, "muted"));
    reportElement.append(detail);
    if (comparison) renderComparison();
  }

  function renderComparison() {
    const panel = element("section", undefined, "editorial-comparison");
    panel.append(heading("comparison"), ...comparisonContent(comparison, view.review.assessment, element));
    reportElement.append(panel);
  }

  function render() {
    selectOptions();
    renderHistory();
    renderReport();
    updateControls();
  }

  function toggleWidth() {
    wide = !wide;
    node("expand").setAttribute("aria-pressed", String(wide));
    resize(wide ? 630 : null);
  }

  node("form").addEventListener("submit", event => { event.preventDefault(); void evaluate(false); });
  node("reevaluate").addEventListener("click", () => void evaluate(true));
  node("close").addEventListener("click", close);
  node("attach").addEventListener("click", () => { if (view) onAttach?.(view); });
  node("settings").addEventListener("click", settings);
  node("history").addEventListener("click", discloseHistory);
  node("advanced").addEventListener("click", () => {
    optionsOpen = !optionsOpen;
    selectOptions();
    updateControls();
    if (optionsOpen) {
      body.scrollTop = 0;
      scopeControl.focus();
    }
  });
  node("expand").addEventListener("click", toggleWidth);
  node("model-trial").addEventListener("click", () => onModelTrial?.());
  scopeControl.addEventListener("change", () => { selected = scopeControl.value; updateControls(); });
  node("stop").addEventListener("click", async () => {
    if (!running || stopping) return;
    const active = running;
    stopping = true;
    updateControls();
    try { if (!await stop(active.id, active.project)) stopping = false; }
    catch { stopping = false; }
    updateControls();
  });
  return {
    reset, sync, render, updateControls,
    /** The scope and options a comparison of settings reuses. */
    modelTrialContext() {
      return { ...capture(), focus: focusControl.value || null, include_canon: node("canon").checked };
    },
    openOptions() {
      sync(true);
      optionsOpen = true;
      historyOpen = false;
      render();
      scopeControl.focus();
    },
  };
}
