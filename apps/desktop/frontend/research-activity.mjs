import { elapsedTime, formatNumber, formatShort, t } from "./localization.mjs";

/** What the model is consulting in the book, for a run's progress line. */
export function researchProgress(tools) {
  const last = tools?.at(-1);
  if (!last) return "";
  const step = t(`research-${last.tool.replaceAll("_", "-")}`, last.tool);
  const detail = last.detail ? ` « ${last.detail} »` : "";
  return `${t("research-progress")} · ${step}${detail} (${formatNumber(tools.length)})`;
}

/** One line about what a finished run consulted, or "" when it read nothing. */
export function researchSummary(research) {
  const calls = research?.calls?.filter(call => !call.error) ?? [];
  if (!calls.length && !research?.without_tools) return "";
  if (!calls.length) return t("research-unsupported");
  const steps = [...new Set(calls.map(call => {
    const step = t(`research-${call.tool.replaceAll("_", "-")}`, call.tool);
    return call.detail ? `${step} « ${call.detail} »` : step;
  }))];
  return `${t("research-consulted")} : ${steps.join(" · ")}`;
}

/** The approval line for a run that may consult the book. */
export function researchCeiling(plan) {
  if (!plan) return "";
  const others = (plan.books ?? []).filter(book => !book.open);
  const books = others.length ? ` · ${t("saga-other-books")} : ${others.map(book => book.title).join(", ")}` : "";
  return `${t("research-ceiling")} ${formatNumber(plan.rounds)} · ${t("passage-estimate")} ≤ ${formatNumber(plan.input_ceiling)} · ${t("ai-output-limit")} ≤ ${formatNumber(plan.output_ceiling)}${books}`;
}

/** Polls a run until stopped, reporting what it has sent, received and looked up so far. */
export function watchRun(read, onProgress, interval = 700) {
  let stopped = false;
  let timer;
  const wait = () => {
    timer = setTimeout(tick, interval);
    timer.unref?.();
  };
  const tick = async () => {
    if (stopped) return;
    try {
      const progress = await read();
      if (!stopped && progress) onProgress(progress);
    } catch { /* A finished run has no progress. */ }
    if (!stopped) wait();
  };
  wait();
  return () => { stopped = true; clearTimeout(timer); };
}

/** Reports only the book lookups of a run, each time there are more. */
export function watchResearch(read, onTools, interval) {
  let seen = 0;
  return watchRun(read, ({ tools }) => {
    if (!(tools?.length > seen)) return;
    seen = tools.length;
    onTools(tools);
  }, interval);
}

const count = (live, ...keys) => keys.reduce((total, key) => total + (live?.[key] ?? 0), 0);

/** The tokens of several runs together, as `{ sent, received }`. */
export const tokensOf = (...runs) => ({
  sent: runs.reduce((total, live) => total + count(live, "sent", "sent_tokens"), 0),
  received: runs.reduce((total, live) => total + count(live, "received", "reasoning_tokens", "output_tokens"), 0),
});

/** The second line of any task under way: its time, then the tokens it sent and received. A model
    may think for minutes before its server tells anything, so nothing received is not shown. */
export function workMeter(milliseconds, { sent, received }) {
  const tokens = [sent && `↑ ${formatShort(sent)}`, received && `↓ ${formatShort(received)}`].filter(Boolean).join(" · ");
  return [elapsedTime(milliseconds), tokens && `${tokens} ${t("model-trial-tokens")}`].filter(Boolean).join(" · ");
}

/** The line below it. A light runs along it, and it fills up when the steps are known. */
export function fillWorkLine(line, value = 0, max = 0) {
  line.style.setProperty("--done", String(max ? value / max : 0));
}
