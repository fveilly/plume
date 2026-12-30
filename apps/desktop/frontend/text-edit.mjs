import { t } from "./localization.mjs";

const label = key => t(`sheet-${key}`);

/** What the author changed in the text of a page and has not saved yet. */
export function createTextDraft() {
  const parts = new Map();
  const isChanged = ({ title, text, first, back }) => back || title.trim() !== first.title || text.trim() !== first.text;
  return {
    /** The part as the author last wrote it. */
    of({ id, title, text }) {
      if (!parts.has(id)) parts.set(id, { id, title: title ?? "", text, back: false, first: { title: title ?? "", text } });
      return parts.get(id);
    },
    dirty: () => [...parts.values()].some(isChanged),
    /** A part without text leaves the page. One given back has none of its own. */
    values: page => [...parts.values()].filter(isChanged)
      .map(({ id, title, text, back }) => ({ page, id, title: title.trim() || null, text: back ? null : text.trim() })),
    /** Follows a page that was read again, and returns what was written in parts that are gone. */
    follow(now) {
      const lost = [];
      for (const [id, item] of parts) {
        if (now.some(part => part.id === id)) continue;
        if (isChanged(item)) lost.push({ title: item.text.trim().slice(0, 80), drop: () => parts.delete(id) });
        else parts.delete(id);
      }
      return lost;
    },
    clear: () => parts.clear(),
  };
}

/** One field for each part. `hold` keeps the page from being drawn again under the author. */
export function drawTexts({ element, draft, parts, names, hold }) {
  return parts.map(part => {
    const item = draft.of(part);
    const box = element("div", undefined, "sheet-text");
    const caption = part.kind === "relation" ? `${label("relations")} · ${names[part.about] ?? ""}` : label(part.kind);
    const text = element("textarea");
    Object.assign(text, { value: item.text, rows: 2, placeholder: label("text-out") });
    text.setAttribute("aria-label", caption);
    text.addEventListener("input", () => { item.text = text.value; });
    hold(text);
    const head = element("div", undefined, "sheet-text-head");
    head.append(element("small", caption, "muted"));
    let title = null;
    if (part.kind === "history") {
      title = element("input");
      Object.assign(title, { type: "text", value: item.title, maxLength: 100, placeholder: label("text-title") });
      title.setAttribute("aria-label", label("text-title"));
      title.addEventListener("input", () => { item.title = title.value; });
      hold(title);
      head.append(title);
    }
    if (part.written) {
      const back = element("button", undefined, "text-button");
      back.type = "button";
      const draw = () => {
        back.textContent = t(item.back ? "page-restore" : "sheet-give-back");
        text.disabled = item.back;
        if (title) title.disabled = item.back;
        box.toggleAttribute("data-back", item.back);
      };
      back.addEventListener("click", () => { item.back = !item.back; draw(); });
      draw();
      head.append(back);
    }
    box.append(head, text);
    return box;
  });
}
