import { named, t } from "./localization.mjs";

const $ = (id) => document.getElementById(id);
const words = (value) => named("value", value);

export function createExtraction({ request, action, confirmAction, element, button, detail, isBusy, openEvidence }) {
  let project, report, selected;
  const queue = new Map();
  const statusText = ({ current, review_status }) => words(current ? review_status : "historical");
  const runId = () => report?.plan.id;
  const wrap = (work) => () => action(work);

  function option(value, label) {
    const node = element("option", label);
    node.value = value;
    return node;
  }

  function updateControls() {
    for (const control of $("extraction-view").querySelectorAll("button, input, select, textarea")) {
      control.disabled = isBusy() || control.dataset.unavailable === "true";
    }
    $("extraction-resume").disabled ||= !report?.estimate.runnable_scenes;
    $("extraction-refresh").disabled ||= !report;
    $("extraction-preview-review").disabled ||= queue.size === 0;
  }

  function reset() {
    project = report = selected = null;
    queue.clear();
  }

  async function loadRuns() {
    const ids = await request("list");
    const menu = $("extraction-run");
    menu.replaceChildren(option("", t("extraction-choose-plan")),
      ...ids.map((id) => option(id, t("extraction-plan", { id: id.slice(0, 8) }))));
    menu.value = runId() ?? "";
  }

  async function enter(workspace, requestedRun) {
    project = workspace;
    $("extraction-scope").replaceChildren(option("", t("extraction-whole")),
      ...workspace.chapters.map(({ file_name }, index) => option(index + 1, file_name)));
    if (requestedRun && requestedRun !== runId()) {
      report = await request("inspect", { id: requestedRun });
      queue.clear(); selected = null;
    } else if (runId()) report = await request("inspect", { id: runId() });
    if (selected) selected = await request("candidate", { id: runId(), sha256: selected.reference.sha256 });
    await loadRuns();
    render();
  }

  function entries() {
    return report?.reconciliation.groups.flatMap((group) => group.members.map((member) => ({ group, member }))) ?? [];
  }

  function render() {
    const coverage = report?.coverage ?? [];
    const counts = coverage.reduce((result, item) => {
      result[item.status] = (result[item.status] ?? 0) + 1;
      return result;
    }, {});
    const estimate = report?.estimate;
    const conflictLimit = report?.reconciliation.source_conflict_limit_reached ? ` · ${t("extraction-conflict-limit")}` : "";
    $("extraction-progress").textContent = estimate
      ? `${t("extraction-progress", { done: counts.completed ?? 0, total: coverage.length, ready: estimate.runnable_scenes,
        input: estimate.input_units, output: estimate.output_units_cap })}${conflictLimit}`
      : t("extraction-choose-scope");
    $("extraction-coverage").replaceChildren(...coverage.map((item) => {
      const chapters = project?.chapters ?? [];
      const chapter = chapters.find(({ document_id }) => document_id === item.scene.source.document_id);
      const scenes = report.plan.units.filter(({ scene }) => scene.source.document_id === item.scene.source.document_id);
      const index = scenes.findIndex(({ scene }) => scene.scene_id === item.scene.scene_id);
      const name = chapter?.file_name ?? t("extraction-historical-chapter");
      const reason = item.reason ? ` · ${words(item.reason)}` : "";
      return element("li", `${name}${index < 0 ? "" : ` · ${t("scan-scene", { number: index + 1 })}`} · ${words(item.status)}${reason}`);
    }));
    const category = $("extraction-category");
    const previous = category.value;
    category.replaceChildren(option("", t("extraction-all-categories")),
      ...(report?.plan.categories ?? []).map((value) => option(value, words(value))));
    category.value = [...category.options].some(({ value }) => value === previous) ? previous : "";
    $("extraction-preview-review").textContent = queue.size ? `${t("extraction-group-review")} (${queue.size})` : t("extraction-group-review");
    renderList();
    renderCandidate();
    updateControls();
  }

  function renderList() {
    const category = $("extraction-category").value;
    const status = $("extraction-status").value;
    const filtered = entries().filter(({ group, member }) => (!category || category === group.category)
      && (status === "all" || (status === "historical" ? !member.current
        : member.current && ["pending", "deferred"].includes(member.review_status))));
    $("extraction-candidates").replaceChildren(...filtered.map(({ group, member }) => {
      const sha256 = member.candidate.sha256;
      const node = element("button", undefined, "world-row");
      node.type = "button";
      node.setAttribute("aria-current", String(selected?.reference.sha256 === sha256));
      const labels = element("span");
      labels.append(element("span", group.label || t("extraction-unresolved"), "world-row-title"),
        element("span", `${words(group.category)} · ${statusText(member)}${queue.has(sha256) ? ` · ${t("extraction-queued")}` : ""}`, "world-row-note"));
      node.append(labels);
      node.addEventListener("click", wrap(async () => {
        selected = await request("candidate", { id: runId(), sha256 });
        render();
      }));
      return node;
    }));
    if (!filtered.length) $("extraction-candidates").append(element("p", t("extraction-none"), "world-empty"));
  }

  function renderCandidate() {
    const panel = $("extraction-candidate");
    panel.replaceChildren();
    if (!selected) {
      panel.append(element("p", t("extraction-select"), "world-empty"));
      return;
    }
    const sha256 = selected.reference.sha256;
    const row = entries().find(({ member }) => member.candidate.sha256 === sha256);
    const candidate = selected.candidate;
    const effective = selected.approved_edit ?? candidate;
    const finding = row?.member.finding ?? effective.finding;
    panel.append(element("h2", row?.group.label || words(candidate.finding.kind)),
      element("p", `${words(effective.category)} · ${words(effective.epistemic_status)} · ${statusText(selected)}`),
      detail(selected.approved_edit ? t("extraction-approved-edit") : t("extraction-finding"), JSON.stringify(finding, null, 2)),
      detail(t("extraction-story-time"), JSON.stringify({ ...effective.story_time, evidence: effective.time_qualification }, null, 2)));
    if (selected.approved_edit) panel.append(detail(t("extraction-original-finding"), JSON.stringify(candidate.finding, null, 2)));
    if (selected.review_reason) panel.append(element("p", selected.review_reason, "world-prose"));
    for (const [label, items] of [[t("extraction-source-evidence"), selected.evidence], [t("extraction-edited-evidence"), selected.approved_edit_evidence]]) {
      if (!items.length) continue;
      panel.append(element("h3", label));
      for (const item of items) {
        panel.append(element("blockquote", item.text, "world-prose"),
          element("p", `${item.file_name} · ${t("extraction-block", { number: item.block_number })} · ${item.source.revision_sha256.slice(0, 8)}`, "world-row-note"));
        if (selected.current) panel.append(button(t("editorial-go"), () => openEvidence(item)));
      }
    }
    for (const conflict of report.reconciliation.possible_canon_conflicts.filter(({ candidate }) => candidate.sha256 === sha256)) {
      panel.append(element("p", `${t("extraction-canon-conflict")} · ${words(conflict.kind)}${conflict.time_uncertain ? ` · ${t("extraction-time-uncertain")}` : ""}`, "world-empty"));
    }
    if (report.reconciliation.source_conflicts.some(({ asserted, denied }) => [asserted, denied].includes(row?.group.key_sha256))) {
      panel.append(element("p", t("extraction-opposite"), "world-empty"));
    }
    if (selected.current && ["pending", "deferred"].includes(selected.review_status)) {
      if (row?.group.kind === "identity_review") renderIdentity(panel, row.member);
      renderDisposition(panel, sha256);
    }
  }

  function renderIdentity(panel, member) {
    const controls = element("div", undefined, "extraction-editor");
    const choices = element("select");
    choices.setAttribute("aria-label", t("extraction-identity-choice"));
    choices.append(option("", t("extraction-keep-separate")));
    for (const choice of selected.identity_choices) {
      choices.append(option(choice.entity.entity_id, `${choice.name} · ${choice.entity.entity_id.slice(0, 8)}`));
    }
    controls.append(choices, button(t("extraction-record-identity"), wrap(async () => {
      report = await request("review_identity", {
        id: runId(), candidate: member.candidate.sha256, link_to: choices.value || null,
      });
      render();
    })));
    const latest = member.identity_reviews.at(-1);
    if (latest) controls.append(element("p", `${t("extraction-identity-saved")} · ${words(latest.resolution.kind)}`, "world-row-note"));
    panel.append(controls);
  }

  function renderDisposition(panel, sha256) {
    const controls = element("div", undefined, "extraction-editor");
    const disposition = element("select");
    disposition.setAttribute("aria-label", t("extraction-disposition"));
    disposition.append(option("approve", t("extraction-approve")), option("edit_and_approve", t("extraction-edit-approve")),
      option("reject", t("reject")), option("defer", t("defer")));
    const reason = element("input");
    reason.setAttribute("aria-label", t("extraction-reason"));
    reason.placeholder = t("extraction-reason-optional");
    reason.maxLength = 1000;
    const replacement = element("textarea");
    replacement.setAttribute("aria-label", t("extraction-replacement"));
    replacement.placeholder = t("extraction-replacement-help");
    const saved = queue.get(sha256);
    disposition.value = saved?.disposition.kind ?? "approve";
    reason.value = saved?.reason ?? "";
    replacement.value = saved?.disposition.replacement ? JSON.stringify(saved.disposition.replacement, null, 2) : "";
    replacement.hidden = disposition.value !== "edit_and_approve";
    disposition.addEventListener("change", () => { replacement.hidden = disposition.value !== "edit_and_approve"; });
    controls.append(disposition, reason, replacement,
      button(saved ? t("extraction-update-queued") : t("extraction-queue"), wrap(async () => {
        const change = { kind: disposition.value };
        if (change.kind === "edit_and_approve") change.replacement = JSON.parse(replacement.value);
        queue.set(sha256, { candidate_sha256: sha256, disposition: change, reason: reason.value.trim() || null });
        render();
      })));
    if (saved) controls.append(button(t("extraction-unqueue"), wrap(async () => { queue.delete(sha256); render(); })));
    panel.append(controls);
  }

  $("extraction-generate").addEventListener("submit", (event) => {
    event.preventDefault();
    void action(async () => {
      const scope = Number($("extraction-scope").value);
      report = await request("generate", { chapters: scope ? [scope] : [], limits: {
        input_cap: $("extraction-budget").valueAsNumber, output_cap: 4000,
      } });
      queue.clear(); selected = null;
      await loadRuns(); render();
    });
  });
  $("extraction-run").addEventListener("change", (event) => void action(async () => {
    report = event.target.value ? await request("inspect", { id: event.target.value }) : null;
    queue.clear(); selected = null; render();
  }));
  $("extraction-resume").addEventListener("click", wrap(async () => {
    report = await request("resume", { id: runId(), approve: report.plan_sha256 });
    render();
  }));
  $("extraction-refresh").addEventListener("click", wrap(async () => {
    report = await request("refresh", { id: runId() });
    queue.clear(); selected = null;
    await loadRuns(); render();
  }));
  $("extraction-category").addEventListener("change", renderList);
  $("extraction-status").addEventListener("change", renderList);
  $("extraction-preview-review").addEventListener("click", wrap(async () => {
    const id = runId();
    const spec = { schema_version: 1, author: "author", actions: [...queue.values()] };
    const preview = await request("preview_review", { id, spec });
    const list = element("ol");
    for (const { before, after, replacement_evidence } of preview.changes) {
      const item = element("li");
      const finding = before.candidate.finding;
      item.append(element("strong", `${words(after.status)} · ${finding.predicate ?? finding.title ?? finding.surface ?? t("extraction-mention")}`),
        element("p", before.evidence.map(({ file_name, text }) => `${file_name} · ${text}`).join("\n"), "world-prose"));
      if (after.reason) item.append(element("p", after.reason));
      if (after.edited) item.append(detail(t("extraction-approved-replacement"), JSON.stringify(after.edited.finding, null, 2)),
        element("p", replacement_evidence.map(({ text }) => text).join("\n"), "world-prose"));
      list.append(item);
    }
    if (!await confirmAction(t("extraction-group-title"), list, t("extraction-group-record"))) return;
    await request("apply_review", { id, spec, approve: preview.approval_sha256 });
    queue.clear(); selected = null;
    report = await request("inspect", { id });
    render();
  }));

  return { enter, reset, updateControls };
}
