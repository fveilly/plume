import { updateSource } from "./buffer.mjs";
import { named, t } from "./localization.mjs";

export function createAuthoring({ request, dialog, element, detail, pin, buffer, readScope, setChapter, openExtraction, openImpact, onClose }) {
  const controls = dialog.querySelector("fieldset");
  const list = dialog.querySelector("select");
  const panel = dialog.querySelector("[data-session]");
  const notice = dialog.querySelector("[role=status]");
  let busy = false;
  let view;
  let documentId;
  let target;
  let appliedTarget;
  let postEdit;
  let continuity;

  function button(label, work, kind = "secondary") {
    const node = element("button", label, `button ${kind}`);
    node.type = "button";
    node.addEventListener("click", () => void run(work));
    return node;
  }

  function field(text, control) {
    const label = element("label", text);
    label.append(control);
    return label;
  }

  function textarea(rows, text = "") {
    const node = element("textarea");
    node.rows = rows;
    node.value = text;
    return node;
  }

  async function run(work) {
    if (busy) return;
    busy = true;
    controls.disabled = true;
    notice.textContent = "";
    try { await work(); }
    catch (error) { notice.textContent = String(error?.message ?? error); }
    finally { controls.disabled = false; busy = false; }
  }

  async function listSessions() {
    const sessions = await request("list", { document_id: documentId });
    const options = sessions.map(session => {
      const option = element("option", `${session.instruction.split("\n")[0]} · ${session.id.slice(0, 6)}`);
      option.value = session.id;
      return option;
    });
    list.replaceChildren(element("option", t("session-new")), ...options);
    list.options[0].value = "";
    list.value = view?.session.id ?? "";
  }

  const lines = input => input.value.split("\n").map(line => line.trim()).filter(Boolean);
  const budget = { input_cap: 6000, context_window: 8192, output_reserve: 1024 };

  function newSession() {
    const brief = textarea(3);
    const constraints = textarea(2);
    const references = textarea(2);
    const start = button(t("session-start"), async () => {
      if (!brief.value.trim()) throw new Error(t("session-need-instruction"));
      const tokens = lines(references);
      const pinned = await (target ? target.pin() : pin());
      view = await request(target ? "start_target" : "start", { options: {
        scope: pinned.scope_sha256,
        target_read_sha256: pinned.scope_sha256,
        instruction: brief.value,
        constraints: lines(constraints),
        references: tokens,
        ...(tokens.includes("@scene") ? { read_scope: readScope() } : {}),
        budget,
      } });
      render();
      await listSessions();
    }, "primary");
    panel.append(field(t("session-instruction"), brief), field(t("session-constraints"), constraints));
    if (target) panel.append(element("p", t("session-target-context")));
    else panel.append(field(t("session-references"), references));
    panel.append(start);
  }

  function turnControls(session, active, container) {
    const mode = element("select");
    for (const [value, label] of [["draft", t("session-draft")], ["manual", t("session-manual")],
      ["refine", t("session-refine")], ["regenerate", t("session-regenerate")]]) {
      if (!active && ["refine", "regenerate"].includes(value)) continue;
      const option = element("option", label);
      option.value = value;
      mode.append(option);
    }
    mode.value = active ? "manual" : "draft";
    const instruction = textarea(2);
    const replacement = textarea(4, active?.diff.hunks[0]?.after ?? "");
    const label = element("input");
    const context = element("div");
    let prepared;
    const turn = () => ({ mode: mode.value, instruction: instruction.value.trim() ? instruction.value : null });
    const preview = button(t("session-preview"), async () => {
      prepared = await request("preview", { id: session.id, turn: turn() });
      const snippets = [
        ...prepared.context.request.evidence.map(item => [named("value", item.role), item.text]),
        ...prepared.references.map(item => [item.reference, item.text]),
      ];
      context.replaceChildren(
        element("p", t("session-units", { used: prepared.input_units, cap: prepared.input_cap, reserve: prepared.context.output_reserve })),
        ...snippets.map(([title, text]) => detail(title, text)),
      );
    });
    for (const input of [mode, instruction]) {
      input.addEventListener("input", () => { prepared = null; context.replaceChildren(); });
    }
    const stage = button(t("session-save-draft"), async () => {
      if (!prepared) throw new Error(t("session-need-preview"));
      const evidence = prepared.context.request.evidence;
      const original = evidence.find(item => item.role === "draft_candidate")
        ?? evidence.find(item => item.role === "selected_text");
      view = await request("stage", {
        id: session.id, turn: turn(), approval: prepared.approval_sha256,
        replacement: updateSource(original?.text ?? "", replacement.value),
        label: label.value.trim() || null,
      });
      render();
      await listSessions();
    }, "primary");
    const constraints = textarea(2, session.effective_constraints.join("\n"));
    const saveConstraints = button(t("session-save-constraints"), async () => {
      view = await request("constraints", { id: session.id, constraints: lines(constraints) });
      render();
    });
    const constraintEditor = element("details", undefined, "detail");
    constraintEditor.append(element("summary", t("session-effective")), field(t("session-constraint-lines"), constraints), saveConstraints);
    container.append(constraintEditor, field(t("session-turn"), mode), field(t("session-follow-up"), instruction),
      preview, context, field(t("session-reply"), replacement),
      field(t("session-draft-name"), label), stage);
  }

  function render() {
    panel.replaceChildren();
    if (!view) {
      newSession();
      return;
    }
    const { session, candidates } = view;
    panel.append(element("p", session.request.instruction));
    if (Object.keys(view.references).length) {
      panel.append(detail(t("session-pinned"), JSON.stringify(view.references, null, 2)));
    }
    if (session.working_revision) {
      panel.append(element("p", view.undone_revision ? t("session-undone") :
        t("accepted-in", { revision: session.working_revision.revision_id.slice(0, 8) })));
      if (!target && !view.undone_revision) panel.append(button(t("session-undo"), async () => {
        setChapter(await request("undo", { id: session.id, buffer: buffer() }));
        view = await request("inspect", { id: session.id });
        postEdit = continuity = null;
        render();
      }));
      if (!target && !view.undone_revision) renderConsequences(session.id);
      if (appliedTarget?.reconciliation.pending_plan) {
        panel.append(detail(t("session-alignment"), JSON.stringify(appliedTarget.reconciliation.pending_plan, null, 2)));
      }
    }
    const active = candidates.find(candidate => candidate.reference.sha256 === session.active_candidate?.sha256);
    for (const candidate of candidates) {
      const proposal = candidate.reference.sha256;
      const chosen = candidate === active;
      const disposition = session.reviews.find(review => review.proposal.sha256 === proposal)?.disposition.status;
      const label = candidate.proposal.label ?? t("session-draft-id", { id: candidate.proposal.id.slice(0, 6) });
      const draft = element("details", undefined, "detail");
      draft.open = chosen || candidate === candidates.at(-1);
      draft.append(element("summary", `${label}${disposition ? ` · ${named("value", disposition)}` : chosen ? ` · ${t("session-chosen")}` : ""}`));
      for (const hunk of candidate.diff.hunks) {
        const diff = element("div", undefined, "diff");
        for (const part of ["before", "after"]) {
          const pane = element("div", undefined, part);
          pane.append(element("h4", part === "before" ? t("before") : t("after")),
            element("pre", hunk[part] || (part === "before" ? t("insertion-point") : t("selection-removed"))));
          diff.append(pane);
        }
        draft.append(diff);
      }
      if (!session.working_revision && !disposition) {
        if (!chosen) draft.append(button(t("session-choose"), async () => {
          view = await request("select", { id: session.id, proposal }); render();
        }));
        draft.append(button(t("session-reject"), async () => {
          view = await request("reject", { id: session.id, proposal }); render();
        }));
        if (chosen) draft.append(button(t("session-apply"), async () => {
          const applied = await request(target ? "apply_target" : "apply", {
            id: session.id, proposal, result: candidate.diff.result_sha256, buffer: target ? target.buffer() : buffer(),
          });
          if (target) {
            appliedTarget = applied;
            await target.setDraft(applied);
          } else setChapter(applied);
          view = await request("inspect", { id: session.id });
          render();
        }, "primary"));
      }
      panel.append(draft);
    }
    if (!session.working_revision) turnControls(session, active, panel);
  }

  function renderConsequences(id) {
    if (!postEdit) {
      panel.append(button(t("session-consequences"), async () => {
        postEdit = await request("impact", { id });
        render();
      }));
      return;
    }
    if (!postEdit.current) {
      panel.append(element("p", t("session-historical")));
      return;
    }
    const changed = postEdit.changed_scenes.length;
    const removed = postEdit.removed_scenes.length;
    panel.append(element("p", t("session-changed-scenes", { changed, removed })));
    if (postEdit.previous_source_approved && !postEdit.source_approved) {
      panel.append(element("p", t("session-approve-source")));
    }
    if (changed && postEdit.scene_layout_resolved) panel.append(button(t("session-extract"), async () => {
      const run = await request("reextract", { id, limits: { input_cap: 6000, output_cap: 4000 } });
      dialog.close();
      await openExtraction(run.plan.id);
    }));
    if (!postEdit.scene_layout_resolved) panel.append(element("p", t("session-boundaries")));
    panel.append(button(t("session-private"), async () => {
      continuity = await request("impact", { id, allow_private: true });
      render();
    }));
    if (continuity) {
      panel.append(element("p", t("session-to-review", { canon: continuity.canon.length, dependent: continuity.dependencies.records.length })));
      if (continuity.canon.length) {
        panel.append(detail(t("session-canon"), JSON.stringify({ canon: continuity.canon, dependencies: continuity.dependencies, coverage: continuity.dependency_coverage }, null, 2)));
        panel.append(button(t("session-open-impact"), async () => { dialog.close(); await openImpact(); }));
      }
    }
  }

  list.addEventListener("change", () => void run(async () => {
    view = list.value ? await request("inspect", { id: list.value }) : null;
    appliedTarget = null;
    postEdit = continuity = null;
    render();
  }));
  dialog.addEventListener("cancel", event => { if (busy) event.preventDefault(); });
  dialog.querySelector("[data-close]").addEventListener("click", () => { if (!busy) dialog.close(); });
  dialog.addEventListener("close", () => { if (!target) onClose(); });

  return {
    async open(id, targetOptions = null) {
      documentId = id;
      target = targetOptions;
      appliedTarget = null;
      postEdit = continuity = null;
      view = null;
      notice.textContent = "";
      dialog.querySelector("h2").textContent = t("revision-sessions");
      await listSessions();
      render();
      dialog.showModal();
    },
  };
}
