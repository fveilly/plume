import { formatNumber, t } from "./localization.mjs";
import { noteWords } from "./note-parts.mjs";
import { notesAbout } from "./bible-model.mjs";

/** The notes of the author about the pages of the Story Bible, beside the page. They come from the
    notebook as they are: a note is never a fact, and a link gives nobody the right to read it. */
export function createBibleNotes({ $, element, store, tool, icon, edit, add, openWorkspace, offer, notify, changed }) {
  const panel = $("world-notes"), toggle = $("world-notes-toggle");
  let about = { pages: new Map(), all: [] }, page = null, isOpen = false, isAll = false, isAllowed = true, joined = {};

  const of = id => isAllowed ? about.pages.get(id) ?? [] : [];

  function item(note, page) {
    const row = element("div", undefined, "bible-note");
    const { title, rest } = noteWords(note);
    const open = element("button", undefined, "bible-note-words");
    open.type = "button";
    if (title) open.append(element("strong", title));
    if (rest) open.append(element("span", rest));
    open.addEventListener("click", () => edit(note.id));
    const links = (store.shelf(note.id).links ?? []).filter(({ kind }) => kind === "page");
    const names = links.filter(({ id }) => (joined[id] ?? id) !== page?.id).map(({ name }) => name);
    if (names.length) open.append(element("small", names.join(", "), "muted"));
    row.append(open);
    const tools = element("span", undefined, "bible-note-tools");
    tools.append(tool("open", t("notebook-open-in"), () => openWorkspace(note.id)));
    const link = page && links.find(({ id }) => (joined[id] ?? id) === page.id);
    if (link) tools.append(tool("close", t("bible-note-unlink"), () => void unlink(note.id, link).catch(notify)));
    row.append(tools);
    return row;
  }

  async function unlink(note, link) {
    await store.arrange({ change: "unlink", note, id: link.id });
    offer(t("bible-note-unlinked"), t("cancel"), () => void store.arrange({ change: "link", note, link }).catch(notify));
  }

  function draw() {
    const open = isAll ? null : page;
    const notes = open ? of(open.id) : isAllowed ? about.all : [];
    toggle.hidden = !isAllowed;
    toggle.setAttribute("aria-pressed", String(isOpen && isAllowed));
    const own = page ? of(page.id).length : isAllowed ? about.all.length : 0;
    $("world-notes-count").textContent = own ? formatNumber(own) : "";
    panel.hidden = !isOpen || !isAllowed;
    if (panel.hidden) { panel.replaceChildren(); return; }
    const head = element("header");
    head.append(element("h3", open ? open.name : t("bible-notes")));
    if (open) head.append(tool("plus", t("bible-note-add"), () => add(open)));
    head.append(tool("close", t("close"), () => show(false)));
    const list = element("div", undefined, "bible-note-list");
    const { failure } = store.held;
    if (failure) list.append(element("p", failure, "sheet-foot"));
    list.append(...notes.map(note => item(note, open)));
    if (!notes.length && !failure) list.append(element("p", t(open ? "bible-notes-none-page" : "bible-notes-none"), "sheet-foot"));
    panel.replaceChildren(head, list);
  }

  function show(open, all = false) {
    isOpen = open;
    isAll = all;
    draw();
    (open ? panel.querySelector("button") : toggle).focus({ preventScroll: true });
  }

  toggle.addEventListener("click", () => show(!isOpen));
  panel.addEventListener("keydown", event => {
    if (event.key !== "Escape" || event.defaultPrevented) return;
    event.preventDefault();
    show(false);
  });
  store.follow(held => {
    const before = about;
    about = notesAbout(held, joined);
    draw();
    const counts = ({ pages }) => [...pages].map(([id, notes]) => `${id}${notes.length}`).join();
    if (counts(before) !== counts(about)) changed();
  });

  return {
    of,
    showAll: () => show(!(isOpen && isAll), true),
    get count() { return isAllowed ? about.all.length : 0; },
    show,
    /** The page whose notes are shown, or none for all of them, and the pages that others took over. */
    follow(next, allowed, joins = {}) {
      if (next?.id !== page?.id) isAll = false;
      page = next;
      isAllowed = allowed;
      if (joins !== joined) {
        joined = joins;
        about = notesAbout(store.held, joined);
      }
      draw();
    },
    /** The small mark of a page that has notes. It opens them, and not the page. */
    mark(row, open) {
      const { length } = of(row.id);
      if (!length) return null;
      const text = `${t("bible-page-notes")} (${formatNumber(length)}) · ${row.name}`;
      const node = element("button", undefined, "bible-note-mark");
      node.type = "button";
      node.append(icon("note"));
      node.title = text;
      node.setAttribute("aria-label", text);
      node.addEventListener("click", event => { event.stopPropagation(); open(row); });
      return node;
    },
  };
}
