import { aiTasks, taskConfiguration, taskConnection } from "./ai-settings.mjs";
import { errorPlain, t } from "./localization.mjs";

/** The same failure is written once in this time: a stopped local server is asked again and again. */
const SAME = 600000;
/** A local server can name a model by its file. The folders say nothing of the problem. */
const modelName = id => id.split(/[\\/]/u).at(-1);
/** What an error of the window says, without what it quotes. */
const unquoted = text => text.split(/["`«“]/u)[0].trim();

/** Where an error of the window happened: the functions and lines of Plume's own files. */
export function windowError(error) {
  if (!(error instanceof Error)) return errorPlain(String(error));
  const frames = [...(error.stack ?? "").matchAll(/^\s*at (?:([^(\n]+) \()?\S*?([\w.-]+\.m?js:\d+):\d+\)?$/gmu)]
    .slice(0, 4).map(([, name, place]) => name ? `${name} ${place}` : place);
  return [`${error.name}: ${unquoted(error.message)}`, ...frames].join(" < ");
}

/** Sends what failed to the journal. A failure of the journal itself is left alone. */
export function createRecorder(send, now = Date.now) {
  const seen = new Map();
  return (kind, text) => {
    const key = `${kind} ${text}`;
    if (now() - (seen.get(key) ?? -Infinity) < SAME) return;
    seen.set(key, now());
    void Promise.resolve(send(kind, text)).catch(() => {});
  };
}

/** The name of a call to the program, without its values. */
export const callName = (command, args) => [args?.request?.action ?? command, args?.request?.command?.operation]
  .filter(part => typeof part === "string").join("/");

/** The report. It is for whoever repairs Plume, so it is always in English. */
export function reportText({ said, facts, ai, language, screen, system, book, date }) {
  const model = task => {
    const { model, effort } = taskConfiguration(ai, task);
    return `${task}: ${[taskConnection(ai, task) ?? "none", model && modelName(model), effort].filter(Boolean).join(" ")}`;
  };
  return [
    "Plume problem report",
    `Date: ${date}`,
    `Plume: ${facts.version}${facts.installed ? "" : " (development build)"}`,
    `System: ${[system, facts.system].filter(Boolean).join(", ")}`,
    `Web view: ${facts.web_view}`,
    `Window: ${screen}`,
    `Language: ${language}`,
    `Book: ${book ? `${book.books} book(s), ${book.chapters} chapter(s), ${book.view}` : "none open"}`,
    `AI: ${ai?.enabled ? aiTasks.map(model).join("; ") : "off"}`,
    "", "What happened", said.trim() || "(nothing written)",
    "", "Journal", facts.journal.trim() || "(empty)", "",
  ].join("\n");
}

/** The window where the author describes a problem and saves the report. Nothing is sent. It closes
    once the report is saved, and `saved` tells the author. */
export function createProblemReport({ dialog, invoke, describe, copy, saved }) {
  const part = name => dialog.querySelector(`[data-part="${name}"]`);
  const said = part("said"), shown = part("shown"), status = part("status");
  let known;

  const text = () => reportText({ ...known, said: said.value });
  const draw = () => { if (known) shown.textContent = text(); };
  const say = message => { status.textContent = message; };
  const run = work => async () => {
    try { await work(); } catch (error) { say(String(error?.message ?? error)); }
  };
  said.addEventListener("input", () => { say(""); draw(); });
  part("copy").addEventListener("click", run(async () => { await copy(text()); say(t("problem-copied")); }));
  part("save").addEventListener("click", run(async () => {
    if (!await invoke("save_problem_report", { text: text() })) return;
    said.value = "";
    dialog.close();
    saved(t("problem-saved"));
  }));

  return {
    open: async () => {
      if (dialog.open) return;
      say("");
      known = null;
      shown.textContent = "";
      for (const name of ["copy", "save"]) part(name).disabled = true;
      dialog.showModal();
      said.focus();
      await run(async () => {
        known = await describe();
        draw();
        for (const name of ["copy", "save"]) part(name).disabled = false;
      })();
    },
  };
}
