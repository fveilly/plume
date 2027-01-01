import { formatNumber, locale, t } from "./localization.mjs";

/** The documents the author keeps beside the book. Plume reads them and never writes in them: to
    work on a text, the author takes a copy of it, which is a note of its own. */
export function createReferences({ element, parts, ask, add, confirm, notify, copy, redraw }) {
  const { action, icon, tool } = parts;
  let documents = [], unreadable = [], isRead = false, opened = null, text = null;
  const date = value => new Date(value).toLocaleDateString(locale, { dateStyle: "medium" });
  const known = id => {
    const document = documents.find(item => item.id === id);
    return document && { ...document, name: document.title };
  };

  async function read() {
    try { ({ documents, unreadable } = await ask("references")); isRead = true; } catch (error) { notify(error); }
  }
  /** Whether a section has words of its own to copy, with the headings it stands under. */
  const written = ({ sections }) => sections.map(({ headings = [], page, text: words }) =>
    [headings.length ? `## ${headings.join(" / ")}` : page ? `## ${t("carnet-reference-page", { number: page })}` : "", words.trim()].filter(Boolean).join("\n\n")).join("\n\n");

  async function open(id) {
    const document = known(id);
    opened = opened === id ? null : id;
    text = null;
    redraw();
    if (!opened || !document) return;
    try {
      const answer = await ask("reference", { id, sha256: document.sha256 });
      if (opened === id) text = answer.text;
    } catch (error) { notify(error); opened = null; }
    redraw();
  }
  async function remove(document) {
    const content = element("div");
    content.append(element("p", document.title), element("p", t("carnet-reference-remove-help")));
    if (!await confirm(t("carnet-reference-remove"), content, t("carnet-reference-remove"))) return;
    try { await ask("remove_reference", { id: document.id, sha256: document.sha256 }); opened = null; await read(); redraw(); } catch (error) { notify(error); }
  }
  async function choose() {
    try {
      const made = await add();
      if (!made) return;
      await read();
      redraw();
      await open(made.id);
    } catch (error) { notify(error); }
  }

  function row(document) {
    const item = element("li", undefined, "carnet-row"), isOpen = opened === document.id;
    const button = action(undefined, () => void open(document.id), "carnet-note");
    button.setAttribute("aria-expanded", String(isOpen));
    button.append(element("strong", document.title), element("small", [document.file_name ?? document.web?.publisher ?? document.web?.url, date(document.added_at_unix_ms)].filter(Boolean).join(" · ")));
    item.append(button);
    if (!isOpen) return item;
    if (!text) { item.append(element("p", t("carnet-reference-loading"), "muted note-small")); return item; }
    const body = element("div", undefined, "carnet-reference-text");
    for (const { headings = [], page, text: words } of text.sections) {
      const name = [headings.join(" / "), page && t("carnet-reference-page", { number: page })].filter(Boolean).join(" · ");
      if (name) body.append(element("h4", name));
      body.append(element("p", words));
    }
    const answers = element("div", undefined, "carnet-row-actions");
    answers.append(action(t("carnet-reference-copy"), () => void copy({ title: document.title, body: written(text), document }), "text-button"),
      action(t("carnet-reference-remove"), () => void remove(document), "text-button"));
    item.append(element("small", [document.format.toUpperCase(), text.sections.length === 1 ? "" : t("carnet-reference-sections", { count: formatNumber(text.sections.length) })].filter(Boolean).join(" · ")),
      answers, body);
    return item;
  }

  return {
    read, known, open,
    isRead: () => isRead,
    async list() { await read(); return documents.map(({ id, title }) => ({ id, name: title })); },
    draw(head) {
      const list = element("ul", undefined, "carnet-list");
      list.append(...documents.map(row));
      head.append(tool("plus", t("carnet-reference-add"), () => void choose()));
      return [head, element("p", t("carnet-references-help"), "muted note-small"), list,
        ...isRead && !documents.length ? [element("p", t("carnet-none-references"), "muted")] : [],
        ...unreadable.length ? [element("p", `${t("carnet-reference-unreadable")} ${unreadable.join(", ")}`, "muted note-small")] : []];
    },
    reset() { documents = []; unreadable = []; isRead = false; opened = text = null; },
  };
}
