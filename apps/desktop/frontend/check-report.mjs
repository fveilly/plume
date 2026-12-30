import { t } from "./localization.mjs";

/** One contradiction: the words of the text, why, the fact, and the passage that tells it. `line`
    and `told` draw what the author can open, and `mark` is what they can do with it. */
export function problemRow(element, item, line, told, mark) {
  const row = element("div", undefined, "draft-check-item");
  // "relationship (Jeanne)" and "holder of the key" start with the word that has a translation.
  const word = item.label?.split(" ")[0];
  const label = word && t(`trait-${word}`, t(`analysis-change-${word}`, word)) + item.label.slice(word.length).replace(/^ of /u, " · ");
  const fact = element("p", [item.page.name, item.later && t("draft-check-later"), label, item.fact].filter(Boolean).join(" · "), "draft-check-fact");
  const lines = item.quotes.map((quote, index) => {
    if (!item.places?.[index]) return element("blockquote", quote);
    const shown = element("blockquote");
    shown.append(line(item.places[index], quote));
    return shown;
  });
  row.append(...(mark ? [mark] : []), ...lines, ...(item.reason ? [element("p", item.reason)] : []), fact, ...(item.told ? [told(item.told)] : []));
  return row;
}

/** Lets the author dismiss the points of a list. The last one leaves a line in its place to bring
    it back. `send(sceneId, item, dismissed)` saves the choice and `redraw` shows it. */
export function createDismissals({ element, button, send, redraw, notify }) {
  let last = null;
  let undo = null;

  async function set(sceneId, item, dismissed) {
    item.dismissed = dismissed;
    last = dismissed ? item : null;
    undo = null;
    redraw();
    // The cross that had the focus is gone.
    undo?.focus({ preventScroll: true });
    try { await send(sceneId, item, dismissed); }
    catch (error) {
      item.dismissed = !dismissed;
      if (last === item) last = null;
      redraw();
      notify(error);
    }
  }

  return {
    /** Whether a point still has a place in the list. */
    hasPlace: item => !item.dismissed || item === last,
    cross(sceneId, item) {
      const cross = button("×", () => void set(sceneId, item, true), "sheet-remove draft-check-cross");
      cross.title = t("checks-dismiss");
      cross.setAttribute("aria-label", t("checks-dismiss"));
      return cross;
    },
    restore: (sceneId, item) => button(t("checks-restore"), () => void set(sceneId, item, false), "text-button draft-check-cross"),
    gone(sceneId, item) {
      const line = element("p", t("checks-dismissed-one"), "draft-check-gone");
      undo = button(t("checks-undo"), () => void set(sceneId, item, false), "text-button");
      line.append(" ", undo);
      return line;
    },
  };
}
