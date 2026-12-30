import { formatNumber, t } from "./localization.mjs";
import { wordDiff } from "./rewrite.mjs";

const SHOWN = 3;
/** The characters a card can show at once and still be read. */
const READABLE = 1500;
const BAR = 56;

const clean = text => text.replace(/^\uFEFF/u, "").replace(/\r\n?/gu, "\n");
const paragraphs = text => clean(text).split(/\n{2,}/u).map(part => part.trim()).filter(Boolean);
const words = text => text.match(/[\p{L}\p{N}][\p{L}\p{M}\p{N}'’-]*/gu)?.length ?? 0;

/** One reviewable change: its word diffs, how many words it adds and
 * removes, and the first paragraph it touches. */
export function describeChange({ approved, changes }) {
  const diffs = changes.map(({ before, after }) => wordDiff(clean(before), clean(after)));
  const count = kind => diffs.flat().reduce((total, part) => total + (part.kind === kind ? words(part.text) : 0), 0);
  let excerpt;
  for (const { before, after } of changes) {
    const [old, next] = [paragraphs(before), paragraphs(after)];
    excerpt ??= next.find(part => !old.includes(part)) ?? old.find(part => !next.includes(part));
  }
  return { approved, diffs, added: count("ins"), removed: count("del"),
    excerpt: (excerpt ?? "").replace(/^#+\s+/u, "").replace(/\s+/gu, " ") };
}

/** Whether the card of a proposal shows every change in full. */
export function shownWhole(groups) {
  const length = groups.flatMap(({ changes }) => changes).reduce((total, { before, after }) => total + before.length + after.length, 0);
  return groups.length <= SHOWN && length <= READABLE;
}

/** The changes a card is about: once applied, only those the author kept. */
export function shownChanges(groups, status) {
  const all = groups.map(describeChange);
  const kept = ["applied", "undone"].includes(status) ? all.filter(change => change.approved) : all;
  return { changes: kept.length ? kept : all, total: all.length };
}

export function cardTitle(state, count, total) {
  const one = count === 1 ? "one" : "many";
  if (state === "ready") return `${formatNumber(count)} ${t(`proposal-ready-${one}`)}`;
  if (state !== "applied") return t(`proposal-${state}`);
  return count === total ? `${formatNumber(count)} ${t(`proposal-applied-${one}`)}`
    : `${formatNumber(count)} ${t("proposal-of")} ${formatNumber(total)} ${t("proposal-applied-many")}`;
}

/** A summary of a proposal's changes. `state` is its decision, or "earlier"
 * when a later proposal took its place; `remember` keeps what the author
 * opened, `open` shows the changes outside the conversation, and `decision`
 * holds the buttons that settle an undecided proposal. */
export function proposalCard({ element, button, remember }, { groups, state, open, decision }) {
  const { changes, total } = shownChanges(groups, state);
  const card = element("section", undefined, "proposal-card");
  card.dataset.state = state;
  const sum = kind => changes.reduce((result, change) => result + change[kind], 0);
  const title = [element("span", cardTitle(state, changes.length, total), "proposal-title"), ...counts(element, sum("added"), sum("removed"))];
  const show = button(t("proposal-show"), open, "text-button");

  const whole = state === "ready" && shownWhole(groups);
  const largest = Math.max(1, ...changes.map(change => change.added + change.removed));
  const row = (change, index) => {
    const panel = remember(`change-${index}`, "proposal-change", whole);
    const summary = element("summary");
    const bar = element("span", undefined, "proposal-bar");
    for (const kind of ["added", "removed"]) {
      if (!change[kind]) continue;
      const part = element("span", undefined, `proposal-${kind}`);
      part.style.width = `${Math.max(3, Math.round(BAR * change[kind] / largest))}px`;
      bar.append(part);
    }
    // Pointing at a change replaces its bar with the numbers.
    const size = element("span", undefined, "proposal-size");
    const numbers = element("span", undefined, "proposal-numbers");
    numbers.append(...counts(element, change.added, change.removed));
    size.append(bar, numbers);
    const excerpt = element("span", `${change.excerpt} …`, "proposal-excerpt");
    excerpt.title = t("proposal-excerpt");
    summary.append(excerpt, size);
    panel.append(summary);
    for (const parts of change.diffs) {
      const text = element("div", undefined, "proposal-text");
      for (const part of parts) text.append(element(part.kind === "same" ? "span" : part.kind, part.text));
      panel.append(text);
    }
    return panel;
  };
  const rows = element("div", undefined, "proposal-changes");
  rows.append(...changes.slice(0, SHOWN).map(row));
  if (changes.length > SHOWN) {
    const more = remember("more", "proposal-more");
    const hidden = changes.length - SHOWN;
    more.append(element("summary", `${formatNumber(hidden)} ${t(hidden === 1 ? "proposal-more-one" : "proposal-more-many")}`),
      ...changes.slice(SHOWN).map((change, index) => row(change, index + SHOWN)));
    rows.append(more);
  }
  if (["ready", "applied"].includes(state)) {
    const head = element("div", undefined, "proposal-head");
    head.append(...title, show);
    card.append(head, rows);
    if (decision) card.append(decision);
  } else {
    // Settled without a change to the text: one line, with the rest inside.
    const folded = remember("all", "proposal-folded");
    const summary = element("summary");
    summary.append(...title);
    const actions = element("div", undefined, "proposal-head");
    actions.append(show);
    folded.append(summary, rows, actions);
    card.append(folded);
  }
  return card;
}

function counts(element, added, removed) {
  return [["added", added, "+"], ["removed", removed, "−"]].filter(([, count]) => count).map(([kind, count, sign]) => {
    const node = element("span", `${sign}${formatNumber(count)}`, `proposal-count proposal-count-${kind}`);
    node.title = `${formatNumber(count)} ${t(`proposal-words-${kind}`)}`;
    return node;
  });
}
