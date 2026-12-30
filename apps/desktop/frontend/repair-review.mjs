import { errorText, named, t } from "./localization.mjs";

/** What a repair moved to a new version, and how much of its evidence followed. */
const moved = (kind, id, before, after, evidence, disclosures = 0, references = 0) =>
  `${named("impact-node", kind)} ${id}
${before.id} → ${after.id} · ${t("repair-rebound", { evidence, disclosures, references })}`;

export function createRepairReview({ request, action, confirmAction, element, button, detail, isBusy, afterWrite }) {
  const $ = (name) => document.getElementById(`impact-repair-${name}`);
  let preview, stage, author = "";

  function updateControls() {
    const active = preview?.review.status === "needs_review";
    $("stage").disabled = isBusy() || !active;
    $("file").disabled = isBusy() || !active;
  }

  function describeIssue(issue, groupNames, fileNames) {
    const group = (id) => groupNames.get(id) ?? id;
    const file = (id) => fileNames.get(id) ?? id;
    switch (issue.kind) {
      case "no_selected_repairs": return t("repair-none-selected");
      case "prerequisite_not_selected": return t("repair-needs-group", { group: group(issue.group), requires: group(issue.requires), disposition: named("value", issue.disposition) });
      case "group_has_no_effect": return t("repair-no-effect", { group: group(issue.group) });
      case "invalid_chapter_patch": return `${file(issue.document_id)} · ${errorText(issue.reason)}`;
      case "continuity": return t("repair-continuity", { relation: named("value", issue.relation), assessment: named("impact-assessment", issue.assessment) });
      case "chronology": return t("repair-chronology");
      case "candidate_evidence_needs_rebinding": return t("repair-rebind", { file: file(issue.document_id) });
      case "candidate_evidence_unresolved": return t("repair-unverified", { file: file(issue.document_id) });
      case "partial_coverage": return t("repair-partial", { untouched: issue.untouched_mentions, edited: issue.mentions_in_edited_blocks, ambiguous: issue.ambiguous_mentions });
      case "fact_links": return t("repair-links", { edited: issue.edited.length, untouched: issue.untouched.length, open: issue.uncertain.length });
      default: return named("value", issue.kind);
    }
  }

  function show(view) {
    if (view.stage.request.change_sha256 !== preview?.sha256) throw new Error(t("repair-other-preview"));
    stage = view;
    $("sha").value = view.stage_sha256;
    const area = $("result");
    const closed = ["cancelled", "committed_with_open_issues", "reverted"].includes(view.status);
    const status = !closed && preview.review.status === "stale" ? "stale" : view.status;
    area.replaceChildren(element("h4", named("repair-status", status)));
    const actions = element("div", undefined, "world-actions");
    actions.append(button(t("repair-recheck"), () => action(() => read(view.stage_sha256))));
    if (!closed) {
      actions.append(button(t("repair-cancel"), () => action(async () => {
        if (await confirmAction(t("repair-cancel-title"), t("repair-cancel-help"), t("repair-cancel"))) {
          show(await request("repair_cancel", { sha256: view.stage_sha256 }));
        }
      })));
    }
    const canCommit = status === "validated_with_open_issues";
    const canRevert = status === "committed_with_open_issues" && view.commit;
    if (canCommit || canRevert) {
      const activation = element("input");
      activation.type = "checkbox";
      const overlays = preview.review.report.overlay;
      const facts = overlays.some(({ active }) => active.node.kind === "fact");
      if (canCommit && facts) actions.append(element("p", t("repair-fact-apart"), "muted"));
      if (canCommit && overlays.length && !facts) {
        const label = element("label", undefined, "impact-check");
        label.append(activation, element("span", t("repair-activate")));
        actions.append(label);
      }
      const field = element("label", `${t("repair-author")} `);
      const name = element("input");
      name.autocomplete = "name";
      name.value = author;
      name.required = true;
      name.addEventListener("input", () => { author = name.value; });
      field.append(name);
      actions.append(field, button(canCommit ? t("repair-commit") : t("repair-revert"), () => {
        if (!name.reportValidity()) return;
        return action(async () => {
          const label = canCommit ? t("repair-commit-open") : t("repair-revert");
          const description = canCommit
            ? activation.checked
              ? t("repair-commit-all-help")
              : t("repair-commit-help")
            : t("repair-revert-help");
          if (!await confirmAction(t(canCommit ? "repair-commit-title" : "repair-revert-title"), description, label)) return;
          const result = canCommit
            ? await request("repair_commit", { sha256: view.stage_sha256, author: author.trim(), accept_open_issues: true, activate_worldbuilding: activation.checked })
            : await request("repair_revert", { sha256: view.stage_sha256, commit: view.commit.receipt_sha256, author: author.trim() });
          show(result);
          await afterWrite();
        });
      }, "primary"));
    }
    area.append(actions);
    for (const [label, receipt] of [[t("repair-commit-receipt"), view.commit], [t("repair-revert-receipt"), view.revert]]) {
      if (!receipt) continue;
      const { transaction, receipt_sha256 } = receipt;
      area.append(detail(label, [t("repair-by", { name: transaction.author }), `SHA-256 ${receipt_sha256}`,
        ...transaction.chapters.map(({ before, after }) => `${before.document_id}\n${before.revision_id} → ${after.revision_id}`),
        ...(transaction.decisions ?? []).map(({ decision_id, before, after, rebound_evidence, rebound_dependencies = 0 }) =>
          moved("decision", decision_id, before, after, rebound_evidence, 0, rebound_dependencies)),
        ...(transaction.entities ?? []).map(({ entity_id, before, after, rebound_evidence }) =>
          moved("entity", entity_id, before, after, rebound_evidence)),
        ...(transaction.canon ?? []).map(({ record_id, before, after, rebound_evidence, rebound_disclosures, rebound_dependencies = 0 }) =>
          moved("record", record_id, before, after, rebound_evidence, rebound_disclosures, rebound_dependencies))].join("\n")));
    }
    const groups = new Map(view.stage.request.groups.map((group) => [group.id, group]));
    const names = new Map([...groups].map(([id, group]) => [id, group.title]));
    const files = new Map(preview.review.report.coverage.manuscript.chapters.map(({ document_id, file_name }) => [document_id, file_name]));
    const batches = element("ol", undefined, "impact-list");
    for (const batch of view.stage.batches) {
      const item = element("li");
      if (batch.length > 1) item.append(element("strong", t("repair-mutual")));
      for (const id of batch) {
        const group = groups.get(id);
        const requirements = group.requires.map((requires) => names.get(requires)).join(", ");
        item.append(element("p", `${group.title} · ${named("value", group.disposition)}`), element("p", group.rationale, "muted"));
        if (requirements) item.append(element("p", t("repair-requires", { groups: requirements }), "muted"));
      }
      batches.append(item);
    }
    area.append(element("h4", t("repair-order")), batches);
    const issues = element("ul", undefined, "impact-list");
    for (const issue of view.stage.issues) issues.append(element("li", describeIssue(issue, names, files)));
    area.append(element("h4", t("repair-issues")), issues);
    for (const chapter of view.stage.chapters) {
      const disclosure = element("details", undefined, "impact-path");
      disclosure.append(element("summary", `${chapter.file_name} · ${t("repair-edits", { count: chapter.hunks.length })}`));
      disclosure.append(detail(t("repair-revisions"), [t("impact-source", { revision: chapter.base.revision_id }),
        t("repair-hashes", { before: chapter.base.sha256 }), t("repair-hash-after", { after: chapter.result_sha256 })].join("\n")));
      for (const { operation, before, after, byte_range } of chapter.hunks) {
        const compare = element("div", undefined, "impact-compare");
        for (const [label, text] of [[t("original"), before], [t("proposed"), after]]) {
          const pane = element("div");
          pane.append(element("h5", label), element("p", text, "world-prose"));
          compare.append(pane);
        }
        disclosure.append(element("p", `${named("repair", operation)} · ${t("byte-range", byte_range)}`, "muted"), compare);
      }
      area.append(disclosure);
    }
    updateControls();
  }

  async function read(hash) { show(await request("repair_show", { sha256: hash })); }

  $("form").addEventListener("submit", (event) => {
    event.preventDefault();
    void action(async () => {
      if (preview?.review.status !== "needs_review") return;
      const file = $("file").files[0];
      if (!file || file.size > 16 * 1024 * 1024) throw new Error(t("repair-bad-file"));
      const source = new TextDecoder("utf-8", { fatal: true }).decode(await file.arrayBuffer());
      const plan = JSON.parse(source);
      if (plan?.change_sha256 !== preview.sha256) throw new Error(t("repair-wrong-plan"));
      show(await request("repair_stage", { request: plan }));
    });
  });
  $("open").addEventListener("submit", (event) => {
    event.preventDefault();
    void action(() => read($("sha").value));
  });

  return {
    updateControls,
    bind(next) {
      const changed = next?.sha256 !== preview?.sha256;
      preview = next;
      if (changed) {
        stage = null;
        author = "";
        $("result").replaceChildren();
        $("file").value = $("sha").value = "";
      } else if (stage && preview.review.status === "stale") show(stage);
      updateControls();
    },
  };
}
