import { applyTextEdit } from "./editing.mjs";
import { t } from "./localization.mjs";

const usualKinds = ["character", "location", "institution", "object"];

/** The categories to choose from: the ones Plume creates, then the author's own. */
export function kindChoices(rows, current) {
  const own = new Set([...rows.map(row => row.kind), current].filter(kind => kind && !usualKinds.includes(kind)));
  return [...usualKinds, ...[...own].sort((left, right) => left.localeCompare(right))];
}

/** Links the selected words to a page, or writes its name where the caret is. */
export function pageLinkEdit(text, start, end, name) {
  const selected = text.slice(start, end);
  const words = selected.trim();
  const shown = words && words !== name && !/[[\]|\n]/.test(words) ? `|${words}` : "";
  const before = shown ? selected.slice(0, selected.indexOf(words)) : "";
  const after = shown ? selected.slice(before.length + words.length) : "";
  const value = `${before}[[${name}${shown}]]${after}`;
  return { from: start, to: end, value, start: start + value.length, end: start + value.length };
}

const lines = text => text.replace(/\r\n?/g, "\n");

/** Whether two readings of a page hold the same words, whatever Plume added around them. */
export const sameWords = (left, right) => left.body === right.body && left.entry.metadata.name === right.entry.metadata.name
  && left.entry.metadata.kind === right.entry.metadata.kind;

/** The form that takes the place of a page while its author writes it. */
export function createPageEditor({ element, button, kindName, format, save, cancel }) {
  let open = null;

  const values = () => ({
    name: open.name.value.trim(),
    kind: (open.kind.value || open.otherKind.value).trim(),
    body: open.body.value,
  });
  const dirty = () => {
    if (!open) return false;
    const now = values();
    return Object.keys(now).some(key => now[key] !== open.first[key]);
  };

  function toolbar(body, rows) {
    const tools = element("div", undefined, "format-toolbar");
    tools.setAttribute("role", "group");
    tools.setAttribute("aria-label", t("formatting"));
    for (const [kind, tag, text] of [["bold", "strong", "B"], ["italic", "em", "I"], ["heading"], ["bullets"], ["quote"]]) {
      const tool = button(tag ? "" : t(kind), () => format(kind, body), "secondary compact");
      if (tag) {
        tool.append(element(tag, text));
        tool.setAttribute("aria-label", t(kind));
        tool.title = t(kind);
      }
      // The selected words stay selected.
      tool.addEventListener("pointerdown", event => event.preventDefault());
      tools.append(tool);
    }
    if (rows.length) {
      const pages = element("select");
      pages.setAttribute("aria-label", t("page-link-insert"));
      pages.append(new Option(t("page-link-insert"), ""), ...rows.map(({ name }) => new Option(name, name)));
      pages.addEventListener("change", () => {
        const name = pages.value;
        pages.value = "";
        if (name) applyTextEdit(body, pageLinkEdit(body.value, body.selectionStart, body.selectionEnd, name));
      });
      tools.append(pages);
    }
    return tools;
  }

  return {
    dirty,
    values,
    isOpen: () => Boolean(open),
    get node() { return open?.form; },
    get page() { return open?.page; },
    /** Starts writing `page`, or a new one when it is null. `written` is a text that is proposed and
        not saved. */
    start(page, rows, written = null) {
      const { name: title = "", kind: current = usualKinds[0] } = page?.entry.metadata ?? {};
      const form = element("form", undefined, "page-editor");
      if (page) form.dataset.existing = "";
      form.setAttribute("aria-label", t(page ? "edit-wiki-page" : "new-wiki-page"));
      const name = element("input", undefined, "page-editor-title");
      Object.assign(name, { type: "text", required: true, value: title, placeholder: t("page-title") });
      name.setAttribute("aria-label", t("page-title"));
      const kind = element("select");
      kind.setAttribute("aria-label", t("category"));
      kind.append(...kindChoices(rows, current).map(value => new Option(kindName(value), value)), new Option(t("page-kind-other"), ""));
      kind.value = current;
      const otherKind = element("input");
      Object.assign(otherKind, { type: "text", hidden: true, placeholder: t("category") });
      otherKind.setAttribute("aria-label", t("category"));
      kind.addEventListener("change", () => {
        otherKind.hidden = Boolean(kind.value);
        otherKind.required = !kind.value;
        if (!kind.value) otherKind.focus();
      });
      const body = element("textarea");
      Object.assign(body, { value: page?.body ?? "", placeholder: t("wiki-placeholder"), spellcheck: true });
      body.setAttribute("aria-label", t("page-content"));
      const submit = element("button", t("save"), "button primary");
      submit.type = "submit";
      const bar = element("div", undefined, "page-editor-bar");
      const answers = element("div", undefined, "page-editor-actions");
      answers.append(button(t("cancel"), cancel, "secondary"), submit);
      bar.append(toolbar(body, rows.filter(row => row.id !== page?.entry.id)), answers);
      const category = element("div", undefined, "page-editor-kind");
      category.append(kind, otherKind);
      const error = element("p");
      error.setAttribute("role", "alert");
      error.hidden = true;
      form.append(bar, error, category, name, body);
      form.addEventListener("submit", event => { event.preventDefault(); void save(); });
      open = { page, form, name, kind, otherKind, body, error };
      open.first = values();
      if (written) { name.value = written.name; body.value = written.body; }
    },
    focus() {
      if (!open) return;
      const field = open.page ? open.body : open.name;
      field.focus({ preventScroll: true });
      if (field === open.body) field.setSelectionRange(0, 0);
      open.form.scrollIntoView({ block: "nearest" });
    },
    /** What to send: a text left alone keeps the line endings it had. */
    draft() {
      const now = values();
      if (open.page && lines(open.page.body) === now.body) now.body = open.page.body;
      return now;
    },
    lock(locked) { for (const field of open?.form.elements ?? []) field.disabled = locked; },
    fail(reason) {
      open.error.textContent = reason;
      open.error.hidden = !reason;
      if (reason) open.error.scrollIntoView({ block: "nearest" });
    },
    submit() { open?.form.requestSubmit(); },
    close() { open = null; },
  };
}
