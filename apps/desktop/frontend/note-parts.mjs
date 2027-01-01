import { plainTitle } from "./article.mjs";
import { bookOf, isSaga, placeTitle } from "./books.mjs";
import { formatNumber, t } from "./localization.mjs";
import { excerptOf } from "./passage-preview.mjs";

/** What the panel beside the text, the card of a mark, the picker and the notebook all say of a
    note, in the same words. */
export const noteKinds = ["note", "idea", "intention", "instruction", "todo"];
const titleLength = 90;

/** A text as the search reads it: without accents or capitals. */
export const folded = text => text.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase().replaceAll("œ", "oe").replaceAll("æ", "ae");

/** What names a note, and the rest of its text. Without a title, the first line is the name. When
    that line is too long for a name, `isCut` says that the rest begins with it again. */
export function noteWords({ title, body }) {
  if (title) return { title, rest: body.trim(), isCut: false };
  const lines = body.trim().split("\n");
  const first = firstLine(lines);
  return first.length > titleLength ? { title: excerptOf(first, titleLength), rest: body.trim(), isCut: true }
    : { title: first, rest: lines.slice(1).join("\n").trim(), isCut: false };
}
const firstLine = lines => plainTitle(lines[0].replace(/^\s*(?:#{1,6}|[-*+>]|\d+[.)])\s+/u, "").trim()) || lines[0].trim();

/** The same for a page that shows both, so that no word is read twice. */
export function shownWords(note, isOpen = false) {
  const words = noteWords(note);
  if (!words.isCut) return words;
  const lines = note.body.trim().split("\n");
  return { ...words, title: isOpen ? firstLine(lines) : words.title, rest: isOpen ? lines.slice(1).join("\n").trim() : "" };
}

export const noteDocument = ({ scope }) => scope.document_id ?? scope.anchor?.saved.document_id ?? null;

/** Whether the author has to say again what the note is about. */
export const isStray = ({ place }) => ["candidates", "missing", "removed"].includes(place.state);

/** The notes a filter and a search leave, the last written first. */
export function listNotes(notes, { filter = "all", document = null, query = "", archives = false }) {
  const words = folded(query).split(/\s+/u).filter(Boolean);
  return notes.filter(note => {
    if ((note.state === "archived") !== archives) return false;
    if (!archives && filter === "chapter" && (!document || noteDocument(note) !== document)) return false;
    if (!archives && filter === "todo" && (note.state !== "open" || note.kind !== "todo" && !isStray(note))) return false;
    const text = words.length ? folded(`${note.title ?? ""}\n${note.body}\n${note.scope.anchor?.quote ?? ""}`) : "";
    return words.every(word => text.includes(word));
  }).sort((left, right) => right.created_at_unix_ms - left.created_at_unix_ms || left.id.localeCompare(right.id));
}

/** What is written for a note: everything it says, with the changes. Its place stays unless given. */
export const noteDraft = ({ title = null, body, kind, state, reveal = false, ai }, changes = {}) =>
  ({ title, body, kind, state, reveal, ai, ...changes });

const icons = {
  note: "M4 2.75h8a1.75 1.75 0 0 1 1.75 1.75v5A1.75 1.75 0 0 1 12 11.25H7.75l-3 2.5v-2.5H4A1.75 1.75 0 0 1 2.25 9.5v-5A1.75 1.75 0 0 1 4 2.75Z",
  idea: "M8 1.9a4.35 4.35 0 0 0-2.5 7.9c.5.35.8.8.8 1.4h3.4c0-.6.3-1.05.8-1.4A4.35 4.35 0 0 0 8 1.9ZM6.5 13.8h3",
  intention: "M8 2.25a5.75 5.75 0 1 0 0 11.5 5.75 5.75 0 0 0 0-11.5ZM8 5.9a2.1 2.1 0 1 0 0 4.2 2.1 2.1 0 0 0 0-4.2Z",
  instruction: "M3 4h10M3 8h10M3 12h6",
  todo: "M4.25 2.75h7.5a1.5 1.5 0 0 1 1.5 1.5v7.5a1.5 1.5 0 0 1-1.5 1.5h-7.5a1.5 1.5 0 0 1-1.5-1.5v-7.5a1.5 1.5 0 0 1 1.5-1.5Z",
  done: "M4.25 2.75h7.5a1.5 1.5 0 0 1 1.5 1.5v7.5a1.5 1.5 0 0 1-1.5 1.5h-7.5a1.5 1.5 0 0 1-1.5-1.5v-7.5a1.5 1.5 0 0 1 1.5-1.5ZM5.25 8.1l2 2 3.5-4",
  more: "M3.5 8h.01M8 8h.01M12.5 8h.01",
  delete: "M3 4.5h10M6.5 4.5V3h3v1.5M4.5 4.5l.6 8.5h5.8l.6-8.5",
  edit: "M10.9 2.9a1.55 1.55 0 0 1 2.2 2.2L5.6 12.6l-2.9.7.7-2.9 7.5-7.5Z",
  open: "M9.25 2.75h4v4M13.25 2.75l-4.5 4.5M6.75 13.25h-4v-4M2.75 13.25l4.5-4.5",
  inbox: "M2.5 9 4.3 3.5h7.4L13.5 9v3.5h-11V9ZM2.5 9h3.3l.9 1.6h2.6l.9-1.6h3.3",
  recent: "M8 2.25a5.75 5.75 0 1 0 0 11.5 5.75 5.75 0 0 0 0-11.5ZM8 4.75V8l2.2 1.4",
  favorite: "m8 2.4 1.7 3.5 3.8.5-2.8 2.7.7 3.8L8 11.1l-3.4 1.8.7-3.8-2.8-2.7 3.8-.5Z",
  all: "M3 4h10M3 8h10M3 12h10",
  book: "M8 4.1C6.7 3.1 4.8 2.75 2.25 2.9v9.3c2.55-.15 4.45.2 5.75 1.2 1.3-1 3.2-1.35 5.75-1.2V2.9C11.2 2.75 9.3 3.1 8 4.1ZM8 4.1v9.3",
  folder: "M2.25 4.5a1 1 0 0 1 1-1h3l1.5 1.75h5a1 1 0 0 1 1 1v5.25a1 1 0 0 1-1 1h-9.5a1 1 0 0 1-1-1Z",
  tag: "M2.75 3v4.4l6 6 4.6-4.6-6-6H2.95ZM5.4 5.4h.01",
  archive: "M2.5 3.5h11v2.75h-11ZM3.5 6.25v6.25h9V6.25M6.5 8.75h3",
  reference: "M3.5 2.75h6.25L12.5 5.5v7.75h-9ZM9.5 2.75V5.75h3M5.75 8.25h4.5M5.75 10.5h4.5",
  rescued: "M3 8a5 5 0 1 0 1.6-3.7M4.5 2.5v2.25h2.25M8 5.5V8l1.75 1",
  back: "M9.75 3.5 5.25 8l4.5 4.5",
  close: "M3.75 3.75l8.5 8.5M12.25 3.75l-8.5 8.5",
  plus: "M8 3v10M3 8h10",
  preview: "M1.75 8S4 3.75 8 3.75 14.25 8 14.25 8 12 12.25 8 12.25 1.75 8 1.75 8ZM8 6.25a1.75 1.75 0 1 0 0 3.5 1.75 1.75 0 0 0 0-3.5Z",
  find: "M7 2.75a4.25 4.25 0 1 0 0 8.5 4.25 4.25 0 0 0 0-8.5ZM10.1 10.1l3.15 3.15",
  properties: "M8 2.25a5.75 5.75 0 1 0 0 11.5 5.75 5.75 0 0 0 0-11.5ZM8 7.25v3.5M8 5.1h.01",
};

export function createNoteParts({ element, context, renderMarkdown }) {
  const svg = name => `<svg viewBox="0 0 16 16" aria-hidden="true"><path d="${icons[name]}"/></svg>`;
  const paint = (holder, name) => { holder.innerHTML = svg(name); return holder; };
  const icon = name => paint(element("span", undefined, "note-icon"), name);
  const tool = (name, label, run) => {
    const button = paint(element("button", undefined, "assistant-icon"), name);
    button.type = "button";
    button.title = label;
    button.setAttribute("aria-label", label);
    button.addEventListener("click", run);
    return button;
  };
  const action = (label, run, kind = "button secondary compact") => {
    const button = element("button", label, kind);
    button.type = "button";
    button.addEventListener("click", run);
    return button;
  };
  /** A button that opens the menu of what is around it. */
  const more = (label, menu) => {
    const button = tool("more", label, () => menu(button));
    button.dataset.part = "more";
    button.setAttribute("aria-haspopup", "menu");
    button.setAttribute("aria-expanded", "false");
    button.setAttribute("aria-controls", "editor-context-menu");
    return button;
  };

  function chapterName(id) {
    const { project, title } = context();
    const chapter = project?.chapters.find(item => item.document_id === id);
    return chapter ? placeTitle(project, chapter.file_name, title) : null;
  }
  const sceneName = ({ number, title }) => title ?? `${t("scene")} ${formatNumber(number)}`;
  function scopeName(note) {
    const { scope } = note, { project } = context();
    if (scope.kind === "free") return t("note-scope-free");
    if (scope.kind === "book") {
      if (note.place.state === "removed") return t("note-book-removed");
      return isSaga(project) ? project.books.find(({ id }) => id === scope.book_id)?.title ?? t("note-scope-book") : t("note-scope-book");
    }
    const chapter = chapterName(noteDocument(note));
    if (!chapter) return t("note-chapter-removed");
    return scope.kind === "scene" && note.place.scene ? `${chapter} · ${sceneName(note.place.scene)}` : chapter;
  }
  /** Nothing is called private unless the author made it so. */
  const aiName = ai => t({ on_request: "note-ai-request", automatic: "note-ai-automatic", private: "note-ai-private" }[ai] ?? "note-ai-unknown");
  function facts(note) {
    const kind = note.kind === "note" && note.scope.kind === "passage" ? t("note-scope-passage") : t(`note-kind-${note.kind}`);
    return [kind, scopeName(note), note.state === "done" && note.kind !== "todo" && t("note-state-done"),
      note.reveal && t("note-reveal-short"), note.ai !== "on_request" && aiName(note.ai)].filter(Boolean).join(" · ");
  }
  function aiChoices(ai) {
    const choices = ["on_request", "private"];
    if (!choices.includes(ai)) choices.push(ai);
    return choices.map(value => new Option(aiName(value), value, false, value === ai));
  }

  /** What a note can be about, without a passage: that one is chosen in the text. */
  function scopeChoices() {
    const { project, chapter, scenes } = context();
    const choices = [["free", t("note-scope-free")],
      ...isSaga(project) ? project.books.map(({ id, title }) => [`book:${id}`, title]) : [["book", t("note-scope-book")]]];
    if (chapter && scenes.length > 1) for (const scene of scenes) choices.push([`scene:${chapter}:${scene.id}`, `${chapterName(chapter)} · ${sceneName(scene)}`]);
    for (const { document_id } of project.chapters) choices.push([`chapter:${document_id}`, chapterName(document_id)]);
    return choices;
  }
  const scopeValue = scope => scope.kind === "free" ? "free" : scope.kind === "book" ? scope.book_id ? `book:${scope.book_id}` : "book"
    : scope.kind === "chapter" ? `chapter:${scope.document_id}` : scope.kind === "scene" ? `scene:${scope.document_id}:${scope.scene_id}` : "passage";
  function scopeOf(value) {
    const [kind, first, second] = value.split(":");
    if (kind === "book") return first ? { kind, book_id: first } : { kind };
    if (kind === "chapter") return { kind, document_id: first };
    if (kind === "scene") return { kind, document_id: first, scene_id: second };
    return { kind: "free" };
  }
  /** The volume a note is about. Null when it is about none. */
  const bookId = note => note.scope.book_id ?? (() => {
    const { project } = context();
    const chapter = project?.chapters.find(item => item.document_id === noteDocument(note));
    return chapter ? bookOf(project, chapter.file_name)?.id ?? null : null;
  })();

  /** Puts the formatted text of a note in `box`. The program escapes raw HTML and never loads a
      picture from the network. A link of a note opens outside, or not at all. */
  async function format(box, text) {
    const html = await renderMarkdown(text).catch(() => null);
    if (!html) return false;
    box.innerHTML = html;
    box.classList.add("is-rendered");
    for (const link of box.querySelectorAll("a[href]")) {
      if (/^https?:/u.test(link.getAttribute("href"))) { link.target = "_blank"; link.rel = "noopener noreferrer"; }
      else link.removeAttribute("href");
    }
    for (const target of box.querySelectorAll("[id]")) target.removeAttribute("id");
    return true;
  }
  return { icon, paint, tool, action, more, chapterName, sceneName, scopeName, aiName, aiChoices, facts, scopeChoices, scopeValue, scopeOf, bookId, format };
}
