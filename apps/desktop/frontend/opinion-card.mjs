import { formatNumber, t } from "./localization.mjs";
import { wordDiff } from "./rewrite.mjs";

const SIGNS = [["gains", "+"], ["losses", "−"], ["conflicts", "!"]];

/** What each version of an opinion is called, and the author's exact words
 * apart when the first version corrects them. */
export function shownVersions(versions) {
  const items = versions.map((version, index) => ({ ...version, index }));
  const corrected = items.some(({ kind }) => kind === "corrected");
  const own = items.find(({ kind }) => kind === "yours");
  const shown = corrected ? items.filter(item => item !== own) : items;
  const others = shown.filter(({ kind }) => kind === "other");
  return {
    asWritten: corrected ? own : undefined,
    shown: shown.map(item => {
      const title = t(`opinion-version-${item.kind}`);
      return { ...item, title: item.kind === "other" && others.length > 1 ? `${title} ${formatNumber(others.indexOf(item) + 1)}` : title };
    }),
  };
}

/** What the author's version of a passage is worth, then the versions to
 * look at. `statusOf` says what became of a version, `preview` makes the buttons that
 * compare one with the manuscript, and `tools` gives what else can be done with its text. */
export function opinionCard(element, { opinion, statusOf, preview, tools }) {
  const parts = [element("p", opinion.opinion)];
  const points = SIGNS.flatMap(([kind, sign]) => opinion[kind].map(text => ({ kind, sign, text })));
  if (points.length) {
    const list = element("ul", undefined, "opinion-points");
    for (const { kind, sign, text } of points) {
      const item = element("li");
      item.dataset.kind = kind;
      const mark = element("span", sign, "opinion-sign");
      mark.title = t(`opinion-${kind}`);
      mark.setAttribute("aria-hidden", "true");
      item.append(mark, element("span", `${t(`opinion-${kind}`)} `, "sr-only"), element("span", text));
      list.append(item);
    }
    parts.push(list);
  }
  const { shown, asWritten } = shownVersions(opinion.versions);
  for (const [place, version] of shown.entries()) {
    const card = element("section", undefined, "proposal-card opinion-version");
    const head = element("div", undefined, "proposal-head");
    head.append(element("span", version.title, "proposal-title"));
    if (version.note) head.append(element("span", version.note, "opinion-note"));
    const text = element("div", undefined, "proposal-text");
    // A correction shows what it changed in the author's own words, which is
    // not what it would change in the manuscript.
    if (version.kind === "corrected" && asWritten) {
      head.append(element("span", t("opinion-draft-changes"), "opinion-compared"));
      for (const part of wordDiff(asWritten.text, version.text)) text.append(element(part.kind === "same" ? "span" : part.kind, part.text));
    } else text.textContent = version.text;
    const row = element("div", undefined, "proposal-decision");
    row.append(...tools(version));
    const choices = version.kind === "corrected" ? [asWritten, version] : [version];
    for (const choice of choices.filter(Boolean)) {
      const status = statusOf(choice.index);
      const settled = ["applied", "undone", "rejected"].includes(status);
      if (settled) row.append(element("span", t(`opinion-${choice === asWritten ? "as-written-" : ""}${status}`), "opinion-status"));
      if (status !== "applied") row.append(...preview(choice, choice === asWritten || place ? "secondary compact" : "primary compact"));
    }
    card.append(head, text, row);
    parts.push(card);
  }
  return parts;
}
