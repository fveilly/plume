import { named, t } from "./localization.mjs";

const skippedScene = ({ scene_number, reason }) => `${t("scan-scene", { number: scene_number })} · ${named("scan-skipped", reason)}`;

export function createImpactScan({ request, runScan, cancelScan, action, element, detail, isBusy }) {
  const $ = (name) => document.getElementById(`impact-semantic-${name}`);
  let preview, plan, approval, cancelling = false, begun = false;

  function updateControls() {
    const active = Boolean(preview && preview.review.status === "needs_review");
    $("prepare").disabled = isBusy() || !active;
    $("run").hidden = !plan || Boolean(approval);
    $("run").disabled = isBusy() || !active || !plan?.plan.requests.length;
    $("cancel").hidden = !approval;
    $("cancel").disabled = !approval || cancelling || !begun;
  }

  function showPlan(planView) {
    plan = planView;
    const box = $("plan");
    box.hidden = !plan;
    box.replaceChildren();
    if (plan) {
      const { options, file_name, requests, chapter_scene_count, skipped, estimated_input_tokens, max_total_output_tokens } = plan.plan;
      box.append(element("h4", t("scan-plan")));
      box.append(element("p", `${options.connection.model} · ${options.connection.endpoint}`));
      box.append(element("p", `${file_name} · ${t("scan-eligible", { count: requests.length, all: chapter_scene_count })}`));
      box.append(element("p", t("scan-estimate", { input: estimated_input_tokens, output: max_total_output_tokens })));
      if (requests.length) box.append(element("p", t("scan-planned", { scenes: requests.map(({ scene_number }) => scene_number).join(", ") })));
      for (const entry of skipped) box.append(element("p", skippedScene(entry), "muted"));
      box.append(detail(t("scan-requests"), [plan.plan_sha256, ...requests.map(({ scene_number, request_sha256, excluded_blocks }) =>
        `${t("scan-scene", { number: scene_number })} · ${request_sha256} · ${t("scan-excluded", { count: excluded_blocks })}`)].join("\n")));
    }
    updateControls();
  }

  function showResult(view) {
    if (view.result.change_sha256 !== preview?.sha256) throw new Error(t("scan-other-preview"));
    $("sha").value = view.result_sha256;
    const { status, planned, scenes } = view.result;
    const reviewed = scenes.filter((scene) => scene.status === "reviewed").length;
    const box = $("result");
    box.replaceChildren(element("h4", `${named("scan-status", status)} · ${t("scan-reviewed", { count: reviewed, planned })}`));
    const { file_name, chapter_scene_count, skipped } = view.plan;
    box.append(element("p", `${file_name} · ${t("scan-chapter-scenes", { planned, all: chapter_scene_count })}`, "muted"));
    if (skipped.length) box.append(detail(t("scan-skipped"), skipped.map(skippedScene).join("\n")));
    if (view.stale) box.append(element("p", t("scan-historical"), "impact-coverage-summary"));
    if (scenes.length < planned) box.append(element("p", t("scan-left", { count: planned - scenes.length }), "muted"));
    for (const scene of scenes) {
      const row = element("details", undefined, "impact-path");
      row.append(element("summary", `${t("scan-scene", { number: scene.scene_number })} · ${named("scan-scene", scene.status)} · ${t("scan-impacts", { count: scene.findings.length })}`));
      if (scene.rejected_findings) row.append(element("p", t("scan-ungrounded", { count: scene.rejected_findings }), "muted"));
      if (scene.usage?.total_tokens != null) row.append(element("p", t("scan-tokens", { count: scene.usage.total_tokens }), "muted"));
      for (const { quote, concern, source } of scene.findings) {
        row.append(detail(`${t("scan-impact")} · ${t("byte-range", source.byte_range)}`,
          `${quote}\n\n${concern}\n\n${t("impact-source", { revision: source.revision_id })}\nSHA-256 ${source.revision_sha256}\n${t("impact-source-block", { block: source.block_id })}`));
      }
      box.append(row);
    }
    const onFacts = scenes.flatMap(({ findings }) => findings).filter(({ change }) => change.kind === "fact").length;
    if (onFacts && !view.stale) {
      const keep = element("button", t("scan-keep", { count: onFacts }), "button secondary");
      keep.type = "button";
      keep.addEventListener("click", () => action(async () => {
        const { added, skipped } = await request("semantic_keep", { sha256: view.result_sha256 });
        keep.replaceWith(element("p", t("scan-kept", { added, skipped }), "muted"));
      }));
      box.append(keep);
    }
  }

  $("form").addEventListener("input", () => { if (plan) showPlan(null); });
  $("form").addEventListener("submit", (event) => {
    event.preventDefault();
    void action(async () => {
      if (preview.review.status !== "needs_review") return;
      showPlan(await request("semantic_plan", { options: {
        change_sha256: preview.sha256, document_id: $("chapter").value,
        start_scene: $("start").valueAsNumber, max_scenes: $("count").valueAsNumber,
        input_budget: $("budget").valueAsNumber,
        connection: { endpoint: $("endpoint").value.trim(), model: $("model").value.trim(),
          context_window: $("window").valueAsNumber, max_output_tokens: $("output").valueAsNumber },
      }}));
    });
  });
  $("run").addEventListener("click", () => action(async () => {
    if (!plan?.plan.requests.length || preview.review.status !== "needs_review") return;
    approval = plan.plan_sha256;
    begun = false;
    cancelling = false;
    $("progress").textContent = t("scan-verifying");
    updateControls();
    try { showResult(await runScan(approval)); }
    finally {
      approval = null;
      $("progress").textContent = "";
      updateControls();
    }
  }));
  $("cancel").addEventListener("click", async () => {
    const active = approval;
    cancelling = true;
    $("progress").textContent = t("scan-cancelling");
    updateControls();
    try {
      if (!await cancelScan(active) && approval === active) $("progress").textContent = t("scan-finishing");
    }
    catch {
      if (approval === active) {
        cancelling = false;
        $("progress").textContent = t("scan-cancel-failed");
        updateControls();
      }
    }
  });
  $("open").addEventListener("submit", (event) => {
    event.preventDefault();
    void action(async () => showResult(await request("semantic_show", { sha256: $("sha").value })));
  });

  return {
    bind(next) {
      const changed = next?.sha256 !== preview?.sha256;
      preview = next;
      if (changed) {
        showPlan(null);
        $("result").replaceChildren();
        $("sha").value = "";
        const empty = element("option", t("scan-choose-chapter"));
        empty.value = "";
        $("chapter").replaceChildren(empty, ...(next?.review.report.coverage.manuscript.chapters ?? []).map(({ document_id, file_name }) => {
          const option = element("option", file_name);
          option.value = document_id;
          return option;
        }));
      }
      updateControls();
    },
    progress(event) {
      if (event.approval !== approval || cancelling) return;
      begun = event.phase !== "saving";
      $("progress").textContent = event.phase === "preparing" ? t("scan-verifying")
        : event.phase === "saving" ? t("scan-saving")
          : t("scan-running", { scene: event.current_scene, done: event.finished, planned: event.planned });
      updateControls();
    },
    updateControls,
  };
}
