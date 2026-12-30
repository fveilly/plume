import { assistantScope } from "./assistant.mjs";
import { editorText } from "./buffer.mjs";
import { t } from "./localization.mjs";
import { MIN_CONFIGURATIONS, initialRows, matchesTrialSource, nextComparisonConfiguration,
  previewTrialBatch, recordTrialConfigurations, settingsTask, trialConfigurations, trialSource } from "./model-trial.mjs";

/** A chip takes precedence over the live editor selection. Its offsets are in the captured buffer. */
export function comparisonDraft(instruction, active, attachment) {
  if (!active.available || !active.chapter) return { error: "model-trial-needs-chapter" };
  if (attachment && attachment.source !== active.raw) return { error: "rewrite-stale" };
  const command = /^(review|rewrite|continue)(?:\s*:\s*|$)/iu.exec(instruction);
  const direction = command ? instruction.slice(command[0].length).trim() : instruction;
  const { binding } = active.chapter;
  const range = attachment?.range ?? active.selection;
  if (attachment?.insert) {
    if (range.start !== range.end) return { error: "rewrite-stale" };
    return { source: { task: "insert", binding, scene_id: active.editScene, offset_utf16: range.start, instruction: direction },
      summary: attachment.excerpt && `${attachment.excerpt.before}│${attachment.excerpt.after}` };
  }
  const mode = command?.[1].toLowerCase();
  const selection = range && { kind: "selection", scene_id: active.editScene, selection_utf16: range };
  const kind = mode === "review" ? "review" : selection || mode === "rewrite" ? "replace" : mode === "continue" ? "continue" : "review";
  let scope = selection ?? assistantScope(direction, active);
  if (kind === "continue" && scope?.kind === "chapter") {
    const scene = active.sceneId ?? (active.scenes?.length === 1 ? active.scenes[0].id : null);
    if (scene) scope = { kind: "scene", scene_id: scene };
  }
  if (!scope) return { error: "assistant-scope-unavailable" };
  if (kind === "continue" && scope.kind !== "scene") return { error: "assistant-comparison-choose-scene" };
  const request = trialSource(kind, { ...active, scope, include_canon: false },
    direction || (kind === "replace" ? t("assistant-comparison-default-rewrite") : ""));
  return {
    ...request, scope,
    summary: scope.kind === "selection" ? editorText(active.raw).slice(range.start, range.end) : null,
  };
}

export function comparisonModels({ current, connections }) {
  const available = connections.filter(({ models }) => models.length);
  const saved = initialRows(current, available)[0];
  const selected = available.find(item => item.id === saved?.connection && item.models.includes(saved.model));
  const first = selected ? { ...saved, effort: selected.efforts.includes(saved.effort) ? saved.effort : null }
    : nextComparisonConfiguration(available, []);
  if (!first) return { connections: available, rows: [] };
  const second = nextComparisonConfiguration(available, [first]);
  return { connections: available, rows: second ? [first, second] : [first] };
}

export function createChatComparisons({ choices, create, preview, approve, run, read, context, save, updated, open, download, activity }) {
  const running = new Set();
  const runKey = (id, project) => `${project}/${id}`;
  const current = project => context().projectId === project;
  return {
    outside: (id, project) => running.has(runKey(id, project)),
    read, open, download,
    async prepare(instruction, before, attachment) {
      const request = comparisonDraft(instruction, before, attachment);
      if (request.error) throw new Error(t(request.error));
      const available = await choices(settingsTask(request.source.task));
      if (!current(before.projectId)) throw new Error(t("rewrite-stale"));
      return { ...request, ...comparisonModels(available), saved: available.current.connection, before };
    },
    async freeze(draft) {
      if (draft.rows.length < MIN_CONFIGURATIONS) throw new Error(t("model-trial-count"));
      const checked = trialConfigurations(draft.rows);
      if (checked.error) throw new Error(t(checked.error));
      if (!matchesTrialSource(draft.before, context()) || !await save()) throw new Error(t("model-trial-source-changed"));
      const saved = context();
      if (saved.dirty || !matchesTrialSource(draft.before, saved)) throw new Error(t("model-trial-source-changed"));
      const binding = saved.chapter.binding;
      const source = draft.source.task === "review" ? { ...draft.source, turn: { ...draft.source.turn, binding } }
        : { ...draft.source, binding };
      return create(source, recordTrialConfigurations(checked.configurations), checked.configurations[0], saved.projectId);
    },
    async start(trial, draft, project, changed) {
      const identity = runKey(trial.id, project);
      if (running.has(identity)) return;
      running.add(identity);
      activity?.start(trial, project);
      changed();
      try {
        const batch = await previewTrialBatch(trial, draft, preview, project, () => current(project));
        if (!batch) return null;
        activity?.phase(trial.id, project, "approval");
        if (!await approve(batch.results, batch.candidates) || !current(project)) return null;
        const runs = batch.order.map((index, i) => ({
          index, run_id: batch.results[i].run_id, approval: batch.results[i].approval, candidate: batch.candidates[i],
        }));
        activity?.phase(trial.id, project, "running");
        return await run(trial.id, trial.task, runs, project);
      } finally {
        running.delete(identity);
        activity?.finish(trial.id, project);
        changed();
        updated(trial.id, project);
      }
    },
  };
}
