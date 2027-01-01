import { isSaga } from "./books.mjs";
import { movedOffsets } from "./disk-changes.mjs";
import { measureEditor } from "./find.mjs";
import { locale, t } from "./localization.mjs";
import { forgetTyping } from "./field-history.mjs";
import { createNoteMarks } from "./note-marks.mjs";
import { isStray, listNotes, noteDocument, noteDraft, noteWords, shownWords } from "./note-parts.mjs";
import { excerptOf } from "./passage-preview.mjs";

const filters = ["here", "all", "todo"];
/** A longer text is written in the notebook, where there is room for it. */
const shortBytes = 16 * 1024;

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

/** The notes about what is open, the nearest first: the passage, its scene, the chapter, the volume.
    Each note is in one group. `here` tells what is open. */
export function nearGroups(notes, { document, scene = null, caret = null, book = null }) {
  const groups = { passage: [], scene: [], chapter: [], book: [] };
  for (const note of notes) {
    if (note.scope.kind === "book") {
      if (!note.scope.book_id || note.scope.book_id === book) groups.book.push(note);
      continue;
    }
    if (!document || noteDocument(note) !== document) continue;
    const range = note.place.state === "attached" && note.place.passage.selection_utf16;
    if (range && caret && range.start <= caret.end && caret.start <= range.end) groups.passage.push(note);
    else if (scene && (note.place.scene ?? note.place.passage?.scene)?.id === scene) groups.scene.push(note);
    else groups.chapter.push(note);
  }
  return Object.entries(groups).filter(([, found]) => found.length);
}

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

/** Where the window of a note goes: under its passage, or above when there is more room. The side near
    the passage stays in place while the text grows, up to `most`. Null when no side has `least`. */
export function besidePassage({ top, bottom, left }, { width, most, least, view }) {
  const gap = 10, edge = 8;
  const below = view.height - edge - bottom - gap, above = top - gap - edge;
  const isUnder = below >= most || below >= above, room = Math.min(most, isUnder ? below : above);
  if (room < least) return null;
  return { room, left: Math.max(edge, Math.min(left, view.width - width - edge)),
    ...isUnder ? { top: bottom + gap } : { bottom: view.height - top + gap } };
}

/** What a note can be about from where the author is, in a few words. What it is already about stays
    first when none of them says it. */
export function aboutChoices({ isText, document, scene, scenes, book, isSaga }, current = null) {
  const choices = [];
  if (isText && scenes > 1 && scene) choices.push([`scene:${document}:${scene}`, "note-this-scene"]);
  if (isText && document) choices.push([`chapter:${document}`, "note-this-chapter"]);
  if (!isSaga || book) choices.push([isSaga ? `book:${book}` : "book", "note-this-book"]);
  choices.push(["free", "note-scope-none"]);
  if (current && !choices.some(([value]) => value === current)) choices.unshift([current, null]);
  return choices;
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

/** The author's notebook: the window that writes a note, the list beside the text, and the marks in
    the margin. Everything stays in the project, and nothing here calls a model. */
export function createNotebook({
  $, element, store, parts, context, buffer, passage, onPage, confirm, notify, hint, offer, menu, openPanel, showChapter, reveal, place: putCaret,
  attachments, openAssistant, openWorkspace,
}) {
  const { icon, tool, action, facts, sceneName, chapterName, scopeName } = parts;
  let live = null, known = "";
  let filter = "all", query = "", archives = false, openId = null, pointed = [];
  let placing = 0, isShown = false, timer;
  const list = $("notebook-list"), search = $("notebook-search"), panel = $("notebook-panel");
  const dialog = $("note-dialog"), form = dialog.querySelector("form"), body = $("note-body");
  const { ask, byId } = store;
  const reference = ({ id, sha256 }) => ({ id, sha256 });

  /** Where a note stands. In the open chapter, the text as it is typed says it. */
  const placeOf = note => live?.document === noteDocument(note) && live.places[note.id] || note.place;
  const placed = () => store.held.notes.map(note => ({ ...note, place: placeOf(note) }));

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

  function openedText(note, rest) {
    const text = element("div", rest, "note-text readable-markdown");
    void (async () => {
      let words = rest;
      if (note.cut) {
        const whole = await store.whole(note.id).catch(() => null);
        if (!whole) return;
        words = shownWords(whole, true).rest;
        if (text.isConnected) text.textContent = words;
      }
      if (words && text.isConnected) await parts.format(text, words);
    })();
    text.addEventListener("dblclick", () => void edit(note.id));
    return text;
  }

  function row(note) {
    const opened = note.id === openId;
    const { title, rest, isCut } = shownWords(note, opened);
    const item = element("li", undefined, "note-row");
    item.dataset.noteId = note.id;
    item.classList.toggle("is-open", opened);
    item.classList.toggle("is-done", note.state === "done");
    item.classList.toggle("is-pointed", pointed.includes(note.id));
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
    const more = parts.more(t("note-actions"), menu);
    if (opened) {
      const pencil = tool("edit", t("note-edit"), () => void edit(note.id));
      pencil.dataset.part = "edit";
      head.append(pencil);
    }
    head.append(more);
    const name = action(undefined, () => choose(opened ? null : note.id), "note-title");
    name.dataset.part = "title";
    name.setAttribute("aria-expanded", String(opened));
    name.append(element("strong", title, opened && isCut ? "is-sentence" : undefined));
    if (!opened && rest) name.append(element("span", excerptOf(rest.slice(0, 600), 170)));
    item.append(head, name);
    if (!opened) return item;
    if (rest) item.append(openedText(note, rest));
    if (isStray(note)) item.append(stray(note));
    else if (note.place.provisional) item.append(element("p", t("note-provisional"), "muted note-small"));
    const origin = originOf(note);
    if (origin) item.append(origin);
    const foot = element("div", undefined, "note-foot");
    foot.append(action(t("notebook-open-in"), () => openWorkspace(note.id)));
    // Without the AI, the entry of the menu says how to turn it on.
    if (context().assisted) {
      const joining = action(t("note-join"), () => join(note.id), "button secondary compact");
      if (!attachments.allows(note)) {
        joining.setAttribute("aria-disabled", "true");
        joining.title = t("note-private-help");
      }
      foot.append(joining);
    }
    if (note.place.state === "attached") foot.append(action(t("note-go"), () => void go(note.id), "text-button"));
    item.append(foot);
    return item;
  }

  /** The rows of a list, in their groups when the list is about what is open. */
  function rows(shown) {
    if (filter !== "here" || archives) return shown.map(row);
    return nearGroups(shown, context().here()).flatMap(([name, group]) =>
      [element("li", t(`notebook-near-${name}`), "note-group"), ...group.map(row)]);
  }

  function draw() {
    if (!context().open) return;
    const { document, here } = context();
    const focused = panel.contains(globalThis.document.activeElement) ? globalThis.document.activeElement : null;
    const kept = focused?.dataset.part && [focused.closest("[data-note-id]").dataset.noteId, focused.dataset.part];
    const { notes, failure, unreadable } = store.held;
    const all = placed();
    const wanted = listNotes(all, { filter, document, query, archives });
    const isHere = filter === "here" && !archives;
    const shown = isHere ? nearGroups(wanted, here()).flatMap(([, group]) => group) : wanted;
    const archived = listNotes(all, { query, archives: true }).length;
    for (const button of $("notebook-filters").children) {
      button.setAttribute("aria-pressed", String(!archives && button.dataset.filter === filter));
    }
    const { scrollTop } = list.parentElement;
    list.replaceChildren(...rows(shown));
    list.parentElement.scrollTop = scrollTop;
    drawn = isHere ? near(shown) : "";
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
  }
  let drawn = "", following;
  const near = shown => JSON.stringify(nearGroups(shown, context().here()).map(([name, group]) => [name, group.map(({ id }) => id)]));
  /** The cursor went elsewhere: the notes near it change, unless the author is in the list. */
  function moved() {
    clearTimeout(following);
    if (filter !== "here" || archives || !context().open) return;
    following = setTimeout(() => {
      if (!context().open || panel.contains(globalThis.document.activeElement)) return;
      if (near(listNotes(placed(), { query })) !== drawn) draw();
    }, 250);
  }

  // The places in the open chapter ---------------------------------------------------------------

  function drawMarks(wait) {
    const { document, text } = context();
    const usable = live && live.document === document;
    const page = $("manuscript").value;
    const inUse = new Set(store.held.notes.filter(note => note.state !== "archived").map(({ id }) => id));
    marks.show(usable ? shownSpans(live.places, live.text, text).filter(({ id }) => inUse.has(id))
      .map(({ id, start, end }) => ({ id, ...trimmedRange(page, onPage({ start, end })) })).filter(({ start, end }) => start < end) : [], wait);
  }

  /** Looks up the passages in the text as it is typed. Nothing is saved for it. */
  async function locate() {
    clearTimeout(timer);
    const { project, document } = context();
    if (!document || !store.held.notes.some(note => note.scope.kind === "passage" && noteDocument(note) === document)) {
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

  const { reload } = store;
  store.follow(({ notes }) => {
    if (openId && !byId(openId)) openId = null;
    attachments.follow(notes, context().project?.project_id ?? null);
    draw();
    void locate();
  });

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
        live = null;
        filter = "all"; query = search.value = ""; archives = false; openId = null;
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
    const wanted = listNotes(placed(), { filter, query, archives });
    const isListed = filter === "here" ? nearGroups(wanted, context().here()).some(([, group]) => group.some(note => note.id === id))
      : wanted.some(note => note.id === id);
    if (!isListed) {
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
    const { title, rest, isCut } = shownWords(note, true);
    const item = element("article");
    item.dataset.noteId = id;
    const head = element("div", undefined, "note-head");
    head.append(icon(note.kind), element("span", facts(note), "note-facts"),
      tool("edit", t("note-edit"), () => { leave(); void edit(id); }),
      tool("delete", t("note-delete"), () => { leave(); void remove(id); }));
    item.append(head);
    item.append(element("strong", title, isCut ? "is-sentence" : undefined));
    if (rest) item.append(openedText(note, rest));
    return item;
  }
  const marks = createNoteMarks({
    editor: $("manuscript"), layer: $("note-marks"), card: $("note-card"), preview,
    pick: id => context().open ? openNote(id) : void edit(id),
    /** With the list open, the row of the note says it all. */
    point(ids) {
      if (!context().open) return false;
      pointed = ids ?? [];
      for (const item of list.querySelectorAll("[data-note-id]")) item.classList.toggle("is-pointed", pointed.includes(item.dataset.noteId));
      if (ids && !panel.contains(globalThis.document.activeElement)) list.querySelector(".is-pointed")?.scrollIntoView({ block: "nearest" });
      return true;
    },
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

  /** Changes what is said of a note, and not its text. */
  async function change(id, changes) {
    try { if (!await store.amend(id, changes)) hint(t("note-changed-elsewhere")); }
    catch (error) { notify(error); }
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
  async function join(id) {
    const note = byId(id);
    if (!attachments.allows(note)) { hint(t("note-private-help")); return; }
    if (!openAssistant()) return;
    const whole = await store.whole(id).catch(notify);
    if (whole) attachments.add({ ...whole, place: placeOf(whole) });
    $("rewrite-instruction").focus({ preventScroll: true });
  }

  /** Puts a note in the bin, from where it comes back the same. */
  async function remove(id) {
    const note = byId(id);
    const isFromPanel = panel.contains(globalThis.document.activeElement);
    try {
      const { outcome } = await store.move("bin", note);
      if (outcome === "changed") { hint(t("note-changed-elsewhere")); return; }
      offer(t("note-binned"), t("note-undo"), () => void store.move("unbin", note).catch(notify));
    } catch (error) { notify(error); return; }
    if (isFromPanel) (list.querySelector("[data-part=title]") ?? search).focus({ preventScroll: true });
    else if (context().document) $("manuscript").focus({ preventScroll: true });
  }

  function commands(id) {
    const note = placed().find(item => item.id === id);
    if (!note) return [];
    const command = (label, run, disabled = false) => ({ label: t(label), run, disabled });
    return [
      command("note-edit", () => edit(id)),
      command("notebook-open-in", () => openWorkspace(id)),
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
  const scopeField = $("note-scope"), manuscript = $("manuscript");
  // Once the window is closed, Ctrl+Z belongs to the text behind it.
  dialog.addEventListener("close", () => forgetTyping(body));
  const typed = () => JSON.stringify([body.value, scopeField.value]);
  const isUnchanged = () => Boolean(writing.note) && !writing.apart && typed() === writing.start;
  const saidNothing = () => !body.value.trim() && !writing.note?.title;

  function chosenScope() {
    const { value } = scopeField;
    if (value === "keep") return null;
    return value === "passage" ? { kind: value, buffer: writing.passage.buffer, selection_utf16: writing.passage.range } : parts.scopeOf(value);
  }

  function say(message = "", other = null) {
    $("note-error").textContent = message;
    $("note-error").hidden = !message;
    $("note-other").hidden = !other;
    $("note-other").textContent = other ? [other.title, other.body].filter(Boolean).join("\n\n") : "";
    $("note-save-label").textContent = t(writing?.apart ? "note-keep-both" : message ? "note-retry" : "note-save");
    fit();
  }

  const isTextField = control => control instanceof HTMLTextAreaElement || control instanceof HTMLInputElement && control.type !== "checkbox";
  /** Where the author was, whatever part of Plume that is. */
  function placeNow() {
    const control = globalThis.document.activeElement;
    return { control, inPanel: panel.contains(control), ...isTextField(control)
      && { start: control.selectionStart, end: control.selectionEnd, way: control.selectionDirection, top: control.scrollTop } };
  }
  function goBack({ control, start, end, way, top }) {
    if (!control?.isConnected) return;
    control.focus({ preventScroll: true });
    if (start === undefined) return;
    if (start !== null) control.setSelectionRange(start, end, way);
    control.scrollTop = top;
  }

  function openForm({ note = null, chosen = null, scope = { kind: "free" }, message = "", about = null }) {
    const { project, document, isText, scenes, here } = context(), spot = here();
    writing = { id: note?.id ?? crypto.randomUUID(), note, about, passage: chosen, project: project.project_id, apart: false, saving: false, back: placeNow() };
    const current = note ? note.scope.kind === "passage" ? "keep" : parts.scopeValue(note.scope) : chosen ? "passage" : parts.scopeValue(scope);
    const isHere = note && isText && noteDocument(note) === document;
    const name = current === "passage" || current === "keep" && isHere ? t("note-this-passage")
      : current === "keep" ? `${t("note-scope-passage")} · ${scopeName(note)}`
        : note ? scopeName(note) : parts.scopeChoices().find(([value]) => value === current)?.[1];
    scopeField.replaceChildren(...aboutChoices({ isText, document, scene: spot.scene, scenes: scenes.length, book: spot.book, isSaga: isSaga(project) }, current)
      .map(([value, label]) => new Option(label ? t(label) : name, value)));
    scopeField.value = current;
    dialog.setAttribute("aria-label", t(note ? "note-edit-title" : chosen ? "note-annotate" : scope.kind === "free" && !message ? "note-new" : "note-add"));
    body.value = note?.body ?? "";
    $("note-name").textContent = note?.title ?? "";
    $("note-name").hidden = !note?.title;
    // A passage from the Story Bible can be in a chapter that is not open: its words are quoted.
    writing.range = about ? null : chosen ? onPage(chosen.range) : isHere ? rangeOf(note) : null;
    writing.quote = excerptOf(chosen?.text ?? note?.scope.anchor?.quote ?? "", 220);
    writing.start = typed();
    $("note-message").textContent = message;
    $("note-message").hidden = !message;
    askToLeave(false);
    say();
    dialog.showModal();
    settle();
    showPlace();
    body.focus({ preventScroll: true });
    body.setSelectionRange(body.value.length, body.value.length);
    body.scrollTop = body.scrollHeight;
  }
  /** The passage of a note on the page, as it is typed now. */
  function rangeOf(note) {
    const span = live && shownSpans(live.places, live.text, context().text).find(({ id }) => id === note.id);
    const range = span && trimmedRange(manuscript.value, onPage(span));
    return range && range.start < range.end ? range : null;
  }

  // The window stands near the words it is about, and never over them.
  const most = () => Math.round(innerHeight * .4);
  function settle() {
    const { range, passage: chosen } = writing;
    let place = range && manuscript.clientHeight ? findPlace(range, Boolean(chosen)) : null;
    writing.isBeside = Boolean(place);
    place ??= { room: most(), left: (innerWidth - dialog.offsetWidth) / 2, top: innerHeight * .3 };
    writing.room = place.room;
    for (const side of ["left", "top", "bottom"]) dialog.style[side] = place[side] === undefined ? "auto" : `${Math.round(place[side])}px`;
    fit();
  }
  /** A place beside the passage. The text only moves to show a passage that the author just chose. */
  function findPlace(range, canScroll) {
    const box = manuscript.getBoundingClientRect(), view = { width: innerWidth, height: innerHeight };
    const [first, last] = measureEditor(manuscript, lineAt => [lineAt(range.start), lineAt(range.end)]);
    if (!first || !last) return null;
    const beside = () => {
      const top = box.top + first.top - manuscript.scrollTop, bottom = box.top + last.bottom - manuscript.scrollTop;
      if (top < box.top - 1 || bottom > Math.min(box.bottom, innerHeight) + 1) return null;
      return besidePassage({ top, bottom, left: box.left + first.left }, { width: dialog.offsetWidth, most: most(), least: 150, view });
    };
    const found = beside();
    if (found || !canScroll) return found;
    const height = last.bottom - first.top, { scrollTop, clientHeight } = manuscript;
    manuscript.scrollTop = first.top - Math.max(16, Math.min(clientHeight / 3, clientHeight - height - most() - 20));
    const moved = beside();
    if (!moved) manuscript.scrollTop = scrollTop;
    return moved;
  }
  /** Gives the field the height of its text. The actions stay in sight, and the window in Plume. */
  function fit() {
    if (!dialog.open || !writing) return;
    const { scrollTop } = body, line = parseFloat(getComputedStyle(body).lineHeight);
    body.style.height = "0";
    const wanted = body.scrollHeight, room = Math.max(line * 3, writing.room - dialog.offsetHeight);
    body.style.height = `${Math.min(Math.max(wanted, line * 3), room)}px`;
    body.style.overflowY = wanted > room ? "auto" : "hidden";
    body.scrollTop = scrollTop;
    // A message can need more room than there is beside the passage.
    const { offsetTop, offsetHeight } = dialog;
    if (offsetTop < 8 || offsetTop + offsetHeight > innerHeight - 8) {
      dialog.style.top = `${Math.max(8, innerHeight - 8 - offsetHeight)}px`;
      dialog.style.bottom = "auto";
    }
  }
  /** Says what the note is about: on the page when its words are there, else with these words. */
  function showPlace() {
    const { value } = scopeField, isPassage = ["passage", "keep"].includes(value);
    marks.hold(isPassage && writing.range ? { ...writing.range, isNew: value === "passage" } : null);
    $("note-quote").textContent = writing.quote;
    $("note-quote").hidden = !isPassage || !writing.quote || writing.isBeside;
    $("note-where").textContent = value === "free" && !store.shelf(writing.id).folder ? t("notebook-view-unfiled") : scopeField.selectedOptions[0].textContent;
    parts.paint($("note-about-icon"), isPassage ? "note" : value === "free" ? "inbox" : "book");
    fit();
  }
  scopeField.addEventListener("change", () => { showPlace(); body.focus({ preventScroll: true }); });
  body.addEventListener("input", fit);
  addEventListener("resize", () => { if (writing) { settle(); showPlace(); } });

  // What is typed here is kept in case Plume stops, and goes once it is saved or given up.
  let keeping;
  form.addEventListener("input", () => {
    clearTimeout(keeping);
    const current = writing;
    keeping = setTimeout(() => void keep(current), 800);
  });
  async function keep(current) {
    if (!current || writing !== current || current.saving || !body.value.trim()) return;
    current.isKept = true;
    await ask("keep_unsaved", { id: current.id, base: current.note?.sha256 ?? null, title: current.note?.title ?? null, body: body.value }, current.project)
      .catch(() => {});
  }

  /** Writes down an idea, wherever the author is. It is never about what is selected. */
  function capture() {
    if (context().project && !dialog.open) openForm({});
  }
  /** Writes a note about the words selected in the text, or else the sentence of the cursor. */
  async function annotate() {
    const { project, document } = context();
    if (!project || dialog.open) return;
    const chosen = passage("text");
    if (!chosen) { hint(t("note-annotate-first")); return; }
    try {
      const { outcome } = await ask("passage", { buffer: chosen.buffer, selection_utf16: chosen.range });
      if (dialog.open) return;
      if (outcome === "passage") openForm({ chosen });
      else openForm({ scope: { kind: "chapter", document_id: document }, message: t("note-several-scenes") });
    } catch (error) {
      if (!dialog.open) openForm({ scope: { kind: "chapter", document_id: document }, message: String(error?.message ?? error) });
    }
  }
  /** Writes a note about a chapter, a scene or a volume the author named. */
  function add(scope) {
    if (context().project && !dialog.open) openForm({ scope });
  }
  /** Writes a note about a page of the Story Bible. It stays a note of the author. */
  const addAbout = ({ id, name }, more = {}) => {
    if (context().project && !dialog.open) openForm({ about: { id, name }, message: `${t("bible-note-linked")} « ${name} »`, ...more });
  };
  /** Writes a note on the passage of an event, about this page. */
  async function addAt(chosen, page) {
    if (!chosen) { addAbout(page, { message: t("bible-note-no-passage") }); return; }
    const { outcome } = await ask("passage", { buffer: chosen.buffer, selection_utf16: chosen.range });
    if (outcome === "passage") addAbout(page, { chosen });
    else addAbout(page, { scope: { kind: "chapter", document_id: chosen.buffer.saved.document_id }, message: t("note-several-scenes") });
  }
  async function edit(id) {
    const listed = placed().find(item => item.id === id);
    if (!listed || dialog.open) return;
    if (listed.bytes > shortBytes) { openWorkspace(id); return; }
    try {
      const note = listed.cut ? { ...await store.whole(id), place: listed.place } : listed;
      if (!dialog.open && context().project) openForm({ note });
    } catch (error) { notify(error); }
  }

  function leaveForm(saved = null) {
    const { back } = writing;
    writing = null;
    clearTimeout(keeping);
    dialog.close();
    marks.hold(undefined);
    if (saved && context().open && back.inPanel) { openNote(saved); return; }
    goBack(back);
  }

  /** Saves the note, once whatever the keys repeat. `isDeveloped` goes on with it in the notebook. */
  async function save(isDeveloped = false) {
    if (writing.saving) return;
    if (saidNothing()) {
      if (isDeveloped) { leaveForm(); openWorkspace(null); }
      else body.focus();
      return;
    }
    if (isUnchanged()) {
      const { id } = writing;
      giveUp();
      if (isDeveloped) openWorkspace(id, true);
      return;
    }
    const current = writing;
    current.saving = true;
    $("note-save").disabled = $("note-develop").disabled = true;
    askToLeave(false);
    say();
    const scope = chosenScope();
    // What this window does not show stays as it is: the title, the kind, the AI setting, the reveal.
    const draft = noteDraft(current.note ?? { kind: current.passage ? "note" : "idea", state: "open", ai: "on_request" },
      { body: body.value, ...scope ? { scope } : {} });
    // A note kept apart cannot take the passage of the other one, which still has it.
    if (current.apart && !scope) {
      const document = noteDocument(current.note);
      draft.scope = chapterName(document) ? { kind: "chapter", document_id: document } : { kind: "free" };
    }
    try {
      const result = await store.inTurn(async () => {
        const first = current.note && !current.apart
          ? await ask("update", { expected: reference(current.note), draft }, current.project)
          : await ask("create", { id: current.id, draft }, current.project);
        // The first try was written, though its answer was an error.
        return first.outcome === "changed" && first.note && (!current.note || current.apart)
          ? ask("update", { expected: reference(first.note), draft }, current.project) : first;
      });
      if (writing !== current) return;
      if (result.outcome === "saved") {
        const isHere = context().open;
        // The link says what the note is about. It gives the assistant no right to read it.
        if (current.about) {
          const { id, name } = current.about;
          await store.arrange({ change: "link", note: result.note.id, link: { kind: "page", id, name: name.slice(0, 120) } }).catch(notify);
        }
        if (current.apart) void ask("drop_unsaved", { id: current.note.id }, current.project).catch(() => {});
        await reload();
        if (writing !== current) return;
        leaveForm(isDeveloped ? null : result.note.id);
        if (isDeveloped) openWorkspace(result.note.id, true);
        else if (!isHere) hint(t("note-saved"));
        return;
      }
      current.apart = true;
      current.id = crypto.randomUUID();
      say(t(result.note ? "note-conflict" : "note-conflict-deleted"), result.note);
    } catch (error) {
      if (writing === current) say(String(error?.message ?? error));
    } finally {
      current.saving = false;
      $("note-save").disabled = $("note-develop").disabled = false;
      if (writing === current) void keep(current);
    }
  }

  /** The author leaves a text that is not saved: nothing goes before they say what becomes of it. */
  function askToLeave(isAsking) {
    $("note-leaving").hidden = !isAsking;
    $("note-actions").hidden = isAsking;
    fit();
    if (isAsking) $("note-leave-save").focus();
  }
  function cancel() {
    if (!writing || writing.saving) return;
    if (!$("note-leaving").hidden) { askToLeave(false); body.focus({ preventScroll: true }); return; }
    if (writing.note ? isUnchanged() : saidNothing()) giveUp();
    else askToLeave(true);
  }
  function giveUp() {
    const { id, project, isKept } = writing;
    leaveForm();
    if (isKept) void ask("drop_unsaved", { id }, project).catch(() => {});
  }
  form.addEventListener("submit", event => { event.preventDefault(); void save(); });
  dialog.addEventListener("keydown", event => {
    if (event.isComposing || event.key !== "Enter" || !(event.ctrlKey || event.metaKey) || event.altKey) return;
    event.preventDefault();
    if (!event.repeat) void save();
  });
  dialog.addEventListener("cancel", event => { event.preventDefault(); cancel(); });
  // A click outside is a way to leave, as Escape is.
  dialog.addEventListener("pointerdown", event => {
    const { left, right, top, bottom } = dialog.getBoundingClientRect(), { clientX: x, clientY: y } = event;
    if (event.target !== dialog || x >= left && x <= right && y >= top && y <= bottom) return;
    event.preventDefault();
    cancel();
  });
  $("note-develop").addEventListener("click", () => void save(true));
  $("note-leave-stay").addEventListener("click", cancel);
  $("note-leave-save").addEventListener("click", () => void save());
  $("note-leave-discard").addEventListener("click", giveUp);

  // The panel --------------------------------------------------------------------------------------

  search.addEventListener("input", () => { query = search.value; draw(); });
  $("notebook-add").addEventListener("click", capture);
  $("notebook-close").addEventListener("click", () => openPanel(false));
  $("notebook-wide").addEventListener("click", () => openWorkspace(openId));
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
    add, addAbout, addAt, annotate, capture, edit, commands, edited, follow, go, join, moved, reload,
    /** Whether a note is being written in the window. Leaving Plume asks what becomes of it. */
    isWriting: () => Boolean(writing),
    /** The notes as they are now on the disk. */
    async read() {
      await reload();
      if (store.held.failure) throw new Error(store.held.failure);
      return placed();
    },
    /** The panel is shown or put away. The note that was open keeps its place in the list. */
    shown(open) {
      if (open === isShown) return;
      isShown = open;
      if (open) { void reload(); marks.light(openId); }
      else marks.light(null);
    },
    focus: () => search.focus({ preventScroll: true }),
    /** The labels of the filters follow the language. */
    localize() { for (const button of $("notebook-filters").children) button.textContent = t(`notebook-filter-${button.dataset.filter}`); },
    /** The whole notebook as one file. `has` says which notes go in it. */
    async markdown(has = () => true) {
      const { project } = context();
      const found = await ask("list", { whole: true }, project.project_id);
      const date = value => new Date(value).toLocaleDateString(locale);
      const notes = found.notes.filter(has);
      return notebookMarkdown(listNotes(notes, {}).concat(listNotes(notes, { archives: true })), {
        heading: `${t("notebook")} · ${project.name}`, notice: t("notebook-export-notice"),
        facts: note => [facts(note), note.state === "archived" && t("note-state-archived"), date(note.created_at_unix_ms)].filter(Boolean).join(" · "),
      });
    },
  };
}
