import { plainTitle } from "./article.mjs";
import { isSaga, placeTitle } from "./books.mjs";
import { movedOffsets } from "./disk-changes.mjs";
import { formatNumber, locale, t } from "./localization.mjs";
import { createNoteMarks } from "./note-marks.mjs";
import { excerptOf } from "./passage-preview.mjs";

export const noteKinds = ["note", "idea", "intention", "instruction", "todo"];
const filters = ["all", "chapter", "todo"];
const titleLength = 90;

/** A text as the search reads it: without accents or capitals. */
export const folded = text => text.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase().replaceAll("œ", "oe").replaceAll("æ", "ae");

/** What names a note, and the rest of its text. Without a title, the first line is the name. */
export function noteWords({ title, body }) {
  if (title) return { title, rest: body.trim() };
  const lines = body.trim().split("\n");
  const first = plainTitle(lines[0].replace(/^\s*(?:#{1,6}|[-*+>]|\d+[.)])\s+/u, "").trim()) || lines[0].trim();
  // A first line too long for a name is still read whole in the text.
  return first.length > titleLength ? { title: excerptOf(first, titleLength), rest: body.trim() }
    : { title: first, rest: lines.slice(1).join("\n").trim() };
}

export const noteDocument = ({ scope }) => scope.document_id ?? scope.anchor?.saved.document_id ?? null;

/** A range without the empty space around its words, so that its mark stands on their first line. */
export function trimmedRange(text, { start, end }) {
  const words = text.slice(start, end);
  return words.trim() ? { start: start + words.search(/\S/u), end: start + words.trimEnd().length } : { start, end };
}

/** The sentence the cursor is in. On an empty line, the end of the text before it, else what comes
    after it. A sentence is short enough to be found again when the text around it is edited. */
export function sentenceAt(text, cursor) {
  const says = /[\p{L}\p{N}]/u;
  let start = text.lastIndexOf("\n", cursor - 1) + 1, at = cursor - start;
  const lineFrom = from => text.slice(from).split("\n", 1)[0];
  if (!says.test(lineFrom(start))) {
    const before = text.slice(0, start).split("\n"), after = text.slice(start).split("\n");
    const last = before.findLastIndex(line => says.test(line)), next = after.findIndex(line => says.test(line));
    if (last >= 0) { start = before.slice(0, last).join("\n").length + (last && 1); at = before[last].length; }
    else if (next >= 0) { start += after.slice(0, next).join("\n").length + (next && 1); at = 0; }
    else return null;
  }
  let found = null;
  for (const { index, segment } of new Intl.Segmenter(undefined, { granularity: "sentence" }).segment(lineFrom(start))) {
    if (found && index > at) break;
    if (says.test(segment)) found = { index, segment };
  }
  const first = start + found.index + found.segment.search(/\S/u);
  return { start: first, end: first + found.segment.trim().length };
}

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

/** The passages of the notes in the text typed since they were looked up. */
export function shownSpans(places, before, now) {
  const moved = movedOffsets(before, now);
  return Object.entries(places).flatMap(([id, place]) => {
    const range = place.state === "attached" && place.passage.selection_utf16;
    if (!range) return [];
    const start = moved(range.start), end = moved(range.end);
    return start < end ? [{ id, start, end }] : [];
  });
}

/** The notebook as a Markdown text of its own. */
export function notebookMarkdown(notes, { heading, notice, facts }) {
  const quoted = text => text.split("\n").map(line => `> ${line}`.trimEnd()).join("\n");
  const parts = notes.map(note => {
    const { title, rest } = noteWords(note);
    const { anchor } = note.scope;
    return [`## ${title}`, `*${facts(note)}*`, anchor && quoted(anchor.quote.replaceAll("\r\n", "\n")), rest].filter(Boolean).join("\n\n");
  });
  return `${[`# ${heading}`, notice, ...parts].join("\n\n")}\n`;
}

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
};

/** The author's notebook: the window that writes a note, the list beside the text, and the marks in
    the margin. Everything stays in the project, and nothing here calls a model. */
export function createNotebook({
  $, element, request, context, buffer, passage, onPage, renderMarkdown, confirm, notify, hint, menu, openPanel, showChapter, reveal, place: putCaret,
  attachments, openAssistant,
}) {
  let notes = [], unreadable = [], live = null, known = "", failure = null;
  let filter = "all", query = "", archives = false, openId = null, wide = false;
  let reading = 0, placing = 0, isShown = false, timer;
  const list = $("notebook-list"), search = $("notebook-search"), panel = $("notebook-panel");
  const dialog = $("note-dialog"), form = dialog.querySelector("form"), body = $("note-body");
  const byId = id => notes.find(note => note.id === id);
  const ask = (operation, values = {}, project = context().project?.project_id) =>
    request("notebook", { command: { operation, ...values } }, project);
  const reference = ({ id, sha256 }) => ({ id, sha256 });

  const icon = name => {
    const holder = element("span", undefined, "note-icon");
    holder.innerHTML = `<svg viewBox="0 0 16 16" aria-hidden="true"><path d="${icons[name]}"/></svg>`;
    return holder;
  };
  const tool = (name, label, run) => {
    const button = element("button", undefined, "assistant-icon");
    button.type = "button";
    button.innerHTML = `<svg viewBox="0 0 16 16" aria-hidden="true"><path d="${icons[name]}"/></svg>`;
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

  /** Where a note stands. In the open chapter, the text as it is typed says it. */
  const placeOf = note => live?.document === noteDocument(note) && live.places[note.id] || note.place;
  const placed = () => notes.map(note => ({ ...note, place: placeOf(note) }));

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
  function facts(note) {
    const kind = note.kind === "note" && note.scope.kind === "passage" ? t("note-scope-passage") : t(`note-kind-${note.kind}`);
    return [kind, scopeName(note), note.state === "done" && note.kind !== "todo" && t("note-state-done"),
      note.reveal && t("note-reveal-short"), note.ai !== "on_request" && t("note-ai-private")].filter(Boolean).join(" · ");
  }

  // The list -------------------------------------------------------------------------------------

  function originOf(note) {
    const anchor = note.scope.anchor ?? note.origin;
    if (!anchor) return null;
    const detail = element("details", undefined, "note-origin");
    detail.append(element("summary", t("note-origin")), element("blockquote", anchor.quote.trim()));
    return detail;
  }

  /** What the note is about when the text no longer says it alone. */
  function stray(note) {
    const box = element("div", undefined, "note-stray");
    const { state: found, passages = [], total = 0 } = note.place;
    box.append(element("p", t(`note-place-${found}`)));
    const choices = element("div", undefined, "note-candidates");
    passages.forEach((spot, index) => {
      const button = action(undefined, () => void go(note.id, index), "text-button");
      const words = note.scope.anchor.quote.trim();
      button.append(excerptOf(spot.before, 40, true), " ", element("mark", excerptOf(words, 60)), " ", excerptOf(spot.after, 40));
      choices.append(button);
    });
    if (passages.length) box.append(choices);
    if (total > passages.length) box.append(element("p", t("note-more-places", { count: total - passages.length }), "muted"));
    if (note.scope.kind === "passage") box.append(action(t("note-attach"), () => void attach(note.id)));
    return box;
  }

  function aiSetting(note) {
    const label = element("label", undefined, "note-ai");
    const select = element("select");
    const choices = ["on_request", "private"];
    if (!choices.includes(note.ai)) choices.push(note.ai);
    for (const value of choices) {
      select.append(new Option(t({ on_request: "note-ai-request", private: "note-ai-private" }[value] ?? "note-ai-unknown"), value, false, value === note.ai));
    }
    select.title = t("note-ai-help");
    select.addEventListener("change", () => void change(note.id, { ai: select.value }));
    label.append(element("span", t("note-ai")), select);
    return label;
  }

  function openedText(note, rest) {
    const text = element("div", rest, "note-text readable-markdown");
    if (rest) renderMarkdown(rest).then(html => {
      // The program escapes raw HTML and never loads a picture from the network.
      if (!text.isConnected || !html) return;
      text.innerHTML = html;
      text.classList.add("is-rendered");
      for (const link of text.querySelectorAll("a[href]")) {
        if (/^https?:/u.test(link.getAttribute("href"))) { link.target = "_blank"; link.rel = "noopener noreferrer"; }
        else link.removeAttribute("href");
      }
      for (const target of text.querySelectorAll("[id]")) target.removeAttribute("id");
    }).catch(() => {});
    text.addEventListener("dblclick", () => edit(note.id));
    return text;
  }

  function row(note) {
    const opened = note.id === openId;
    const { title, rest } = noteWords(note);
    const item = element("li", undefined, "note-row");
    item.dataset.noteId = note.id;
    item.classList.toggle("is-open", opened);
    item.classList.toggle("is-done", note.state === "done");
    const head = element("div", undefined, "note-head");
    if (note.kind === "todo" && note.state !== "archived") {
      const done = note.state === "done";
      const box = tool(done ? "done" : "todo", t(done ? "note-reopen" : "note-done"), () => void change(note.id, { state: done ? "open" : "done" }));
      box.className = "note-icon note-check";
      box.setAttribute("role", "checkbox");
      box.setAttribute("aria-checked", String(done));
      box.dataset.part = "check";
      head.append(box);
    } else head.append(icon(note.kind));
    const said = element("span", facts(note), "note-facts");
    said.title = said.textContent;
    head.append(said);
    if (isStray(note)) head.append(element("span", t("note-stray"), "note-flag"));
    const more = tool("more", t("note-actions"), () => menu(more));
    more.dataset.part = "more";
    more.setAttribute("aria-haspopup", "menu");
    more.setAttribute("aria-expanded", "false");
    more.setAttribute("aria-controls", "editor-context-menu");
    if (opened) {
      const pencil = tool("edit", t("note-edit"), () => edit(note.id));
      pencil.dataset.part = "edit";
      head.append(pencil);
    }
    head.append(more);
    const name = action(undefined, () => choose(opened ? null : note.id), "note-title");
    name.dataset.part = "title";
    name.setAttribute("aria-expanded", String(opened));
    name.append(element("strong", title));
    if (!opened && rest) name.append(element("span", excerptOf(rest.slice(0, 600), 170)));
    item.append(head, name);
    if (!opened) return item;
    if (rest) item.append(openedText(note, rest));
    if (isStray(note)) item.append(stray(note));
    else if (note.place.provisional) item.append(element("p", t("note-provisional"), "muted note-small"));
    const origin = originOf(note);
    if (origin) item.append(origin);
    const foot = element("div", undefined, "note-foot");
    foot.append(aiSetting(note));
    // Without the AI, the entry of the menu says how to turn it on.
    if (context().assisted) {
      const joining = action(t("note-join"), () => join(note.id), "button secondary compact");
      if (note.ai !== "on_request") {
        joining.setAttribute("aria-disabled", "true");
        joining.title = t("note-private-help");
      }
      foot.append(joining);
    }
    if (note.place.state === "attached") foot.append(action(t("note-go"), () => void go(note.id), "text-button"));
    item.append(foot);
    return item;
  }

  function draw() {
    if (!context().open) return;
    const { document } = context();
    const focused = panel.contains(globalThis.document.activeElement) ? globalThis.document.activeElement : null;
    const kept = focused?.dataset.part && [focused.closest("[data-note-id]").dataset.noteId, focused.dataset.part];
    const all = placed();
    const shown = listNotes(all, { filter, document, query, archives });
    const archived = listNotes(all, { query, archives: true }).length;
    for (const button of $("notebook-filters").children) {
      button.setAttribute("aria-pressed", String(!archives && button.dataset.filter === filter));
      if (button.dataset.filter === "chapter") button.disabled = !document;
    }
    const { scrollTop } = list.parentElement;
    list.replaceChildren(...shown.map(row));
    list.parentElement.scrollTop = scrollTop;
    if (kept) list.querySelector(`[data-note-id="${kept[0]}"] [data-part="${kept[1]}"]`)?.focus({ preventScroll: true });
    const empty = $("notebook-empty");
    empty.hidden = Boolean(shown.length) || Boolean(failure);
    empty.textContent = t(query ? "notebook-no-match" : archives ? "notebook-no-archive"
      : !notes.length ? "notebook-empty" : `notebook-empty-${filter}`);
    $("notebook-failure").hidden = !failure;
    $("notebook-failure-text").textContent = failure ?? "";
    const away = $("notebook-archives");
    away.hidden = !archives && !archived;
    away.textContent = archives ? t("notebook-back") : t("notebook-archives", { count: archived });
    const lost = $("notebook-unreadable");
    lost.hidden = !unreadable.length;
    lost.textContent = unreadable.length ? `${t("notebook-unreadable")} ${unreadable.join(", ")}` : "";
    $("notebook-count").textContent = shown.length === 1 ? t("notebook-count-one") : t("notebook-count", { count: shown.length });
    panel.classList.toggle("is-wide", wide);
    const size = $("notebook-wide");
    size.setAttribute("aria-pressed", String(wide));
    size.title = t(wide ? "notebook-reduce" : "notebook-enlarge");
    size.setAttribute("aria-label", size.title);
  }

  // The places in the open chapter ---------------------------------------------------------------

  function drawMarks(wait) {
    const { document, text } = context();
    const usable = live && live.document === document;
    const page = $("manuscript").value;
    const inUse = new Set(notes.filter(note => note.state !== "archived").map(({ id }) => id));
    marks.show(usable ? shownSpans(live.places, live.text, text).filter(({ id }) => inUse.has(id))
      .map(({ id, start, end }) => ({ id, ...trimmedRange(page, onPage({ start, end })) })).filter(({ start, end }) => start < end) : [], wait);
  }

  /** Looks up the passages in the text as it is typed. Nothing is saved for it. */
  async function locate() {
    clearTimeout(timer);
    const { project, document } = context();
    if (!document || !notes.some(note => note.scope.kind === "passage" && noteDocument(note) === document)) {
      live = null;
      drawMarks();
      return;
    }
    const turn = ++placing, asked = buffer();
    try {
      const { places } = await ask("place", { buffer: asked }, project.project_id);
      const now = context();
      if (turn !== placing || now.document !== document || now.project?.project_id !== project.project_id) return;
      const before = JSON.stringify(live?.document === document ? live.places : null);
      live = { document, text: asked.text, scene: asked.scene_id, places };
      drawMarks();
      if (before !== JSON.stringify(places)) draw();
    } catch {
      // The chapter changed meanwhile. The next look says where the notes are.
      if (turn === placing) { live = null; drawMarks(); }
    }
  }

  async function reload() {
    const { project } = context();
    const turn = ++reading;
    if (!project) { notes = []; unreadable = []; live = null; drawMarks(); return; }
    try {
      const found = await ask("list", {}, project.project_id);
      if (turn !== reading || context().project?.project_id !== project.project_id) return;
      ({ notes, unreadable } = found);
      failure = null;
      if (openId && !byId(openId)) choose(null);
      attachments.follow(notes, project.project_id);
    } catch (error) {
      if (turn !== reading) return;
      failure = String(error?.message ?? error);
    }
    draw();
    await locate();
  }

  /** Follows the open project, its chapters and the page. */
  function follow() {
    const { project, document, scene, revision } = context();
    const chapters = JSON.stringify([project?.project_id, project?.chapters.map(item => [item.document_id, item.file_name]), project?.books]);
    marks.setEnabled(context().marked);
    if (known !== chapters) {
      const isOther = JSON.parse(known || "[null]")[0] !== (project?.project_id ?? null);
      known = chapters;
      if (isOther) {
        attachments.follow([], project?.project_id ?? null);
        notes = []; unreadable = []; live = null; failure = null;
        filter = "all"; query = search.value = ""; archives = wide = false; openId = null;
        marks.light(null);
      }
      void reload();
    }
    draw();
    const seen = `${document}/${scene}/${revision}`;
    if (follow.seen === seen) return;
    follow.seen = seen;
    clearTimeout(timer);
    timer = setTimeout(locate, 0);
  }

  /** The text changed. The marks move with it, and the passages are looked up again after a pause. */
  function edited() {
    if (!live) return;
    drawMarks(120);
    clearTimeout(timer);
    timer = setTimeout(locate, 500);
  }

  // What the author does with a note ---------------------------------------------------------------

  /** Opens one note at a time. The light on its passage is not a selection. */
  function choose(id) {
    openId = id;
    const note = byId(id);
    if (note) archives = note.state === "archived";
    marks.light(id);
    draw();
    const span = note && live && shownSpans(live.places, live.text, context().text).find(item => item.id === id);
    if (span) { const range = onPage(span); if (range.start < range.end) reveal(range); }
  }

  /** Opens a note from the page, with the list around it. */
  function openNote(id) {
    if (!byId(id)) return;
    if (!listNotes(placed(), { filter, document: context().document, query, archives }).some(note => note.id === id)) {
      filter = "all";
      query = search.value = "";
    }
    if (!context().open) openPanel(true);
    choose(id);
    const shown = list.querySelector(`[data-note-id="${id}"]`);
    shown?.scrollIntoView({ block: "nearest" });
    shown?.querySelector("[data-part=title]").focus({ preventScroll: true });
  }
  /** A note as its mark shows it. `leave` puts the card away before the note is changed. */
  function preview(id, leave) {
    const note = byId(id);
    if (!note) return null;
    const { title, rest } = noteWords(note);
    const item = element("article");
    item.dataset.noteId = id;
    const head = element("div", undefined, "note-head");
    head.append(icon(note.kind), element("span", facts(note), "note-facts"),
      tool("edit", t("note-edit"), () => { leave(); edit(id); }),
      tool("delete", t("note-delete"), () => { leave(); void remove(id); }));
    item.append(head);
    // A long first line is a name cut short: the whole text already begins with it.
    if (note.title || rest !== note.body.trim()) item.append(element("strong", title));
    if (rest) item.append(openedText(note, rest));
    return item;
  }
  const marks = createNoteMarks({
    editor: $("manuscript"), layer: $("note-marks"), card: $("note-card"), pick: openNote, preview,
    label: ids => ids.length > 1 ? t("note-marks", { count: ids.length, title: noteWords(byId(ids[0])).title })
      : t("note-mark", { title: byId(ids[0]) ? noteWords(byId(ids[0])).title : "" }),
  });

  /** Goes to the passage of a note, or to one of those it could be about, which it selects. */
  async function go(id, index = null) {
    const document = noteDocument(byId(id));
    if (!await showChapter(document, false)) return;
    const find = async () => {
      await locate();
      const place = live?.document === document && live.places[id];
      const spot = !place ? null : index === null ? place.passage : place.passages?.[index];
      return spot?.selection_utf16 ?? null;
    };
    let range = await find();
    if (!range && await showChapter(document, true)) range = await find();
    if (!range) { hint(t("note-place-changed")); return; }
    putCaret(onPage(range), index !== null);
  }

  /** Writes a change of a note that is not in the window. */
  async function change(id, changes) {
    const note = byId(id);
    if (!note) return;
    try {
      const { outcome } = await ask("update", { expected: reference(note), draft: noteDraft(note, changes) });
      if (outcome === "changed") hint(t("note-changed-elsewhere"));
    } catch (error) { notify(error); }
    await reload();
  }

  async function attach(id) {
    const chosen = passage();
    if (!chosen) { hint(t("passage-select-first")); return; }
    const content = element("div");
    content.append(element("p", t("note-attach-help")), element("blockquote", excerptOf(chosen.text, 400)));
    if (!await confirm(t("note-attach"), content, t("note-attach-confirm"))) return;
    await change(id, { scope: { kind: "passage", buffer: chosen.buffer, selection_utf16: chosen.range } });
    choose(id);
  }

  /** Prepares a request with this note. The author still has to write it and send it. */
  function join(id) {
    const note = byId(id);
    if (note.ai !== "on_request") { hint(t("note-private-help")); return; }
    if (!openAssistant()) return;
    attachments.add(placed().find(item => item.id === id));
    $("rewrite-instruction").focus({ preventScroll: true });
  }

  async function remove(id) {
    const note = byId(id);
    const isFromPanel = panel.contains(globalThis.document.activeElement);
    const content = element("div");
    content.append(element("p", noteWords(note).title), element("p", t("note-delete-help")));
    if (!await confirm(t("note-delete-title"), content, t("note-delete-confirm"))) return;
    try {
      const { outcome } = await ask("delete", { expected: reference(note) });
      if (outcome === "changed") hint(t("note-changed-elsewhere"));
    } catch (error) { notify(error); }
    await reload();
    if (isFromPanel) (list.querySelector("[data-part=title]") ?? search).focus({ preventScroll: true });
    else $("manuscript").focus({ preventScroll: true });
  }

  function commands(id) {
    const note = placed().find(item => item.id === id);
    if (!note) return [];
    const command = (label, run, disabled = false) => ({ label: t(label), run, disabled });
    return [
      command("note-edit", () => edit(id)),
      command("note-join", () => join(id)),
      ...note.place.state === "attached" ? [command("note-go", () => go(id))] : [],
      command("note-attach", () => attach(id), !passage()),
      ...note.scope.kind === "free" ? [] : [command("note-detach", () => change(id, { scope: { kind: "free" } }))],
      {},
      ...note.state === "archived" ? [command("note-restore", () => change(id, { state: "open" }))] : [
        note.state === "done" ? command("note-reopen", () => change(id, { state: "open" })) : command("note-done", () => change(id, { state: "done" })),
        command("note-archive", () => change(id, { state: "archived" })),
      ],
      command("note-delete", () => remove(id)),
    ];
  }

  // The window that writes a note ------------------------------------------------------------------

  let writing = null;
  const fields = { kind: $("note-kind"), scope: $("note-scope"), title: $("note-title-field"), reveal: $("note-reveal"), ai: $("note-ai-field") };
  const typed = () => JSON.stringify([body.value, fields.title.value, fields.kind.value, fields.scope.value, fields.reveal.checked, fields.ai.value]);
  const saidNothing = () => !body.value.trim() && !fields.title.value.trim();

  function scopeChoices(first) {
    const { project, chapter, scenes } = context();
    const saga = isSaga(project);
    const choices = [
      ...first ? [first] : [],
      ["free", t("note-scope-free")],
      ...saga ? project.books.map(({ id, title }) => [`book:${id}`, title]) : [["book", t("note-scope-book")]],
    ];
    if (chapter && scenes.length > 1) for (const scene of scenes) choices.push([`scene:${chapter}:${scene.id}`, `${chapterName(chapter)} · ${sceneName(scene)}`]);
    for (const { document_id } of project.chapters) choices.push([`chapter:${document_id}`, chapterName(document_id)]);
    return choices;
  }
  const scopeValue = scope => scope.kind === "free" ? "free" : scope.kind === "book" ? scope.book_id ? `book:${scope.book_id}` : "book"
    : scope.kind === "chapter" ? `chapter:${scope.document_id}` : scope.kind === "scene" ? `scene:${scope.document_id}:${scope.scene_id}` : "passage";
  function chosenScope() {
    const [kind, first, second] = fields.scope.value.split(":");
    if (kind === "keep") return null;
    if (kind === "passage") return { kind, buffer: writing.passage.buffer, selection_utf16: writing.passage.range };
    if (kind === "book") return first ? { kind, book_id: first } : { kind };
    if (kind === "chapter") return { kind, document_id: first };
    if (kind === "scene") return { kind, document_id: first, scene_id: second };
    return { kind: "free" };
  }

  function say(message = "", other = null) {
    $("note-error").textContent = message;
    $("note-error").hidden = !message;
    $("note-other").hidden = !other;
    $("note-other-text").textContent = other ? [other.title, other.body].filter(Boolean).join("\n\n") : "";
    $("note-save").textContent = t(writing?.apart ? "note-keep-both" : message ? "note-retry" : "note-save");
  }

  function openForm({ note = null, chosen = null, scope = { kind: "free" }, message = "" }) {
    const { activeElement } = globalThis.document;
    const editor = $("manuscript");
    writing = {
      id: note?.id ?? crypto.randomUUID(), note, passage: chosen, project: context().project.project_id, apart: false, saving: false,
      back: { control: activeElement, start: editor.selectionStart, end: editor.selectionEnd, top: editor.scrollTop, inPanel: panel.contains(activeElement) },
    };
    $("note-dialog-title").textContent = t(note ? "note-edit-title" : "note-add");
    body.value = note?.body ?? "";
    fields.title.value = note?.title ?? "";
    fields.kind.value = note?.kind ?? (chosen ? "note" : "idea");
    fields.reveal.checked = Boolean(note?.reveal);
    fields.ai.replaceChildren(new Option(t("note-ai-request"), "on_request"), new Option(t("note-ai-private"), "private"));
    if (note && !["on_request", "private"].includes(note.ai)) fields.ai.append(new Option(t("note-ai-unknown"), note.ai));
    fields.ai.value = note?.ai ?? "on_request";
    const current = note ? scopeValue(note.scope) : chosen ? "passage" : scopeValue(scope);
    const choices = scopeChoices(chosen ? ["passage", t(chosen.isCursor ? "note-scope-cursor" : "note-scope-selection")] : null);
    if (note && !choices.some(([value]) => value === current)) choices.unshift(["keep", note.scope.kind === "passage" ? `${t("note-scope-passage")} · ${scopeName(note)}` : scopeName(note)]);
    fields.scope.replaceChildren(...choices.map(([value, label]) => new Option(label, value)));
    fields.scope.value = choices.some(([value]) => value === current) ? current : choices[0][0];
    $("note-options").open = Boolean(note && (note.title || note.reveal || note.ai !== "on_request"));
    const quote = chosen?.text ?? note?.scope.anchor?.quote;
    writing.quote = quote ? excerptOf(quote, 220) : "";
    showQuote();
    $("note-message").textContent = message;
    $("note-message").hidden = !message;
    say();
    writing.start = typed();
    dialog.showModal();
    body.focus();
    body.setSelectionRange(body.value.length, body.value.length);
  }
  function showQuote() {
    $("note-quote").hidden = !writing.quote || !["passage", "keep"].includes(fields.scope.value);
    $("note-quote").textContent = writing.quote;
  }
  fields.scope.addEventListener("change", showQuote);

  /** Writes down a thought. It is about the words selected in the text, or else the sentence of the
      cursor. The button of the panel takes them too, though the author has just left the text. */
  async function add(scope, isFromPanel = false) {
    const { project, document } = context();
    if (!project || dialog.open) return;
    const chosen = scope ? null : passage(isFromPanel ? "panel" : "text");
    if (!chosen) { openForm({ scope }); return; }
    try {
      const { outcome } = await ask("passage", { buffer: chosen.buffer, selection_utf16: chosen.range });
      if (dialog.open) return;
      if (outcome === "passage") openForm({ chosen });
      else openForm({ scope: { kind: "chapter", document_id: document }, message: t("note-several-scenes") });
    } catch (error) {
      if (!dialog.open) openForm({ scope: { kind: "chapter", document_id: document }, message: String(error?.message ?? error) });
    }
  }
  function edit(id) {
    const note = placed().find(item => item.id === id);
    if (note && !dialog.open) openForm({ note });
  }

  function leaveForm(saved = null) {
    const { back } = writing;
    writing = null;
    dialog.close();
    const editor = $("manuscript");
    if (saved && context().open && back.inPanel) { openNote(saved); return; }
    if (back.control?.isConnected) back.control.focus({ preventScroll: true });
    if (back.control === editor) {
      editor.setSelectionRange(back.start, back.end);
      editor.scrollTop = back.top;
    }
  }

  async function save() {
    if (writing.saving) return;
    if (saidNothing()) { body.focus(); return; }
    const current = writing;
    current.saving = true;
    $("note-save").disabled = true;
    say();
    const scope = chosenScope();
    const draft = noteDraft({
      title: fields.title.value.trim() || null, body: body.value, kind: fields.kind.value,
      state: current.note?.state ?? "open", reveal: fields.reveal.checked, ai: fields.ai.value,
    }, scope ? { scope } : {});
    // A note kept apart cannot take the passage of the other one, which still has it.
    if (current.apart && !scope) {
      const document = noteDocument(current.note);
      draft.scope = chapterName(document) ? { kind: "chapter", document_id: document } : { kind: "free" };
    }
    try {
      let result = current.note && !current.apart
        ? await ask("update", { expected: reference(current.note), draft }, current.project)
        : await ask("create", { id: current.id, draft }, current.project);
      // The first try was written, though its answer was an error.
      if (result.outcome === "changed" && result.note && (!current.note || current.apart)) {
        result = await ask("update", { expected: reference(result.note), draft }, current.project);
      }
      if (writing !== current) return;
      if (result.outcome === "saved") {
        const isHere = context().open;
        await reload();
        if (writing !== current) return;
        leaveForm(result.note.id);
        if (!isHere) hint(t("note-saved"));
        return;
      }
      current.apart = true;
      current.id = crypto.randomUUID();
      say(t(result.note ? "note-conflict" : "note-conflict-deleted"), result.note);
    } catch (error) {
      if (writing === current) say(String(error?.message ?? error));
    } finally {
      current.saving = false;
      $("note-save").disabled = false;
    }
  }

  async function cancel() {
    if (!writing || writing.saving) return;
    const isUnchanged = writing.note ? typed() === writing.start : saidNothing();
    if (isUnchanged || await confirm(t("note-leave-title"), t("note-leave-help"), t("note-leave"))) { if (writing) leaveForm(); }
    else body.focus({ preventScroll: true });
  }
  form.addEventListener("submit", event => { event.preventDefault(); void save(); });
  dialog.addEventListener("keydown", event => {
    if (event.isComposing || event.key !== "Enter" || !(event.ctrlKey || event.metaKey) || event.altKey) return;
    event.preventDefault();
    if (!event.repeat) void save();
  });
  dialog.addEventListener("cancel", event => { event.preventDefault(); void cancel(); });
  $("note-cancel").addEventListener("click", () => void cancel());

  // The panel --------------------------------------------------------------------------------------

  search.addEventListener("input", () => { query = search.value; draw(); });
  $("notebook-add").addEventListener("click", () => void add(undefined, true));
  $("notebook-close").addEventListener("click", () => openPanel(false));
  $("notebook-wide").addEventListener("click", () => { wide = !wide; openPanel(true); });
  $("notebook-retry").addEventListener("click", () => void reload());
  $("notebook-archives").addEventListener("click", () => {
    archives = !archives;
    draw();
    (list.querySelector("[data-part=title]") ?? search).focus({ preventScroll: true });
  });
  for (const name of filters) {
    const button = action(t(`notebook-filter-${name}`), () => { filter = name; archives = false; draw(); }, "");
    button.dataset.filter = name;
    $("notebook-filters").append(button);
  }
  panel.addEventListener("keydown", event => {
    if (event.key !== "Escape" || event.isComposing || event.defaultPrevented) return;
    event.preventDefault();
    if (event.target === search && search.value) { search.value = query = ""; draw(); return; }
    context().leave();
  });
  list.addEventListener("keydown", event => {
    const step = { ArrowDown: 1, ArrowUp: -1 }[event.key];
    if (!step || event.target.dataset.part !== "title") return;
    const titles = [...list.querySelectorAll("[data-part=title]")];
    event.preventDefault();
    titles[titles.indexOf(event.target) + step]?.focus();
  });

  return {
    add, commands, edited, follow, reload, facts,
    /** The notes as they are now on the disk. */
    async read() {
      await reload();
      if (failure) throw new Error(failure);
      return placed();
    },
    isWide: () => wide,
    /** The panel is shown or put away. The note that was open keeps its place in the list. */
    shown(open) {
      if (open === isShown) return;
      isShown = open;
      if (open) { void reload(); marks.light(openId); }
      else { wide = false; marks.light(null); }
    },
    focus: () => search.focus({ preventScroll: true }),
    /** The labels of the filters follow the language. */
    localize() { for (const button of $("notebook-filters").children) button.textContent = t(`notebook-filter-${button.dataset.filter}`); },
    async markdown() {
      const { project } = context();
      const found = await ask("list", {}, project.project_id);
      const date = value => new Date(value).toLocaleDateString(locale);
      return notebookMarkdown(listNotes(found.notes, {}).concat(listNotes(found.notes, { archives: true })), {
        heading: `${t("notebook")} · ${project.name}`, notice: t("notebook-export-notice"),
        facts: note => [facts(note), note.state === "archived" && t("note-state-archived"), date(note.created_at_unix_ms)].filter(Boolean).join(" · "),
      });
    },
  };
}
