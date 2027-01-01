import { applyTextEdit } from "./editing.mjs";
import { forgetTyping } from "./field-history.mjs";
import { createFindMark, revealMatch, scanMatches } from "./find.mjs";
import { formatNumber, locale, t } from "./localization.mjs";
import { noteDocument, noteDraft, noteKinds, noteWords, shownWords } from "./note-parts.mjs";
import { createSaver } from "./note-saver.mjs";
import { backlinks, folderPath, folderRows, folderTargets, relatedNotes, sifted, tagCounts, variantsOf, viewNotes, views } from "./note-views.mjs";
import { excerptOf } from "./passage-preview.mjs";

const viewIcons = { unfiled: "inbox", recent: "recent", favorite: "favorite", todo: "todo", all: "all", book: "book" };
const mostPlaces = 40;

/** What the notebook shows again when the author comes back to a project. Only names and places. */
export function keptPlaces(places, id, place) {
  const kept = Object.entries(places).filter(([known]) => known !== id).slice(1 - mostPlaces);
  return Object.fromEntries([...kept, [id, place]]);
}

/** Whether two readings of a note say the same thing to its author. */
const sameText = (left, right) => (left.title ?? "") === (right.title ?? "") && left.body === right.body;
const wordsOf = ({ title, body }) => ({ title: title ?? "", body });
const isEmpty = ({ title, body }) => !title.trim() && !body.trim();

/** The author's notebook as a place to write: the lists, the page of one note, and what goes with it
    on request. The page saves by itself. Nothing here writes in a chapter, and nothing calls a model. */
export function createCarnet({ $, element, store, parts, context, storage, confirm, notify, hint, offer, menu, format, pages, references, openPage, goTo, join, leave, layout, transfer, assistant }) {
  const { icon, paint, tool, action, facts } = parts;
  const title = $("carnet-title"), body = $("carnet-body"), reading = $("carnet-preview"), side = $("carnet-side"), column = $("carnet-nav");
  let doc = null, project = null, view = null, sift = { kind: "", book: "" }, query = "", found = null;
  let panel = null, isPreview = false, isShown = false, isFocused = false, turn = 0, places = {};
  const { ask, byId, shelf } = store;
  const reference = ({ id, sha256 }) => ({ id, sha256 });
  const now = () => wordsOf({ title: title.value, body: body.value });
  const date = value => new Date(value).toLocaleString(locale, { dateStyle: "medium", timeStyle: "short" });

  // The note on the page -----------------------------------------------------------------------------

  const draftOf = text => ({ title: text.title.trim() || null, body: text.body });
  const saver = createSaver({
    isEmpty,
    write(text) { const page = doc; return store.inTurn(() => write(page, text)); },
    keep: text => doc ? ask("keep_unsaved", { id: doc.id, base: doc.note?.sha256 ?? null, ...draftOf(text) }, doc.project) : Promise.resolve(),
    changed(status) { if (status === "saved" && doc?.note) drawPage(); else drawState(); },
  });

  /** Writes the text in the note it was typed in, and in no other. */
  async function write(page, text) {
    const draft = draftOf(text);
    if (page.note) return replace(page, draft, text);
    const made = await ask("create", { id: page.id, draft: noteDraft({ ...draft, kind: "idea", state: "open", ai: "on_request" }, { scope: { kind: "free" } }) }, page.project);
    if (made.outcome !== "saved") {
      // The first try was written, though its answer was an error.
      if (!made.note) return "conflict";
      page.note = made.note;
      return replace(page, draft, text);
    }
    page.note = made.note;
    if (page.folder) await arrangeNew(page);
    await store.absorb(made.note);
    return "saved";
  }
  async function arrangeNew({ id, folder, project: of }) {
    await ask("arrange", { changes: [{ change: "file", notes: [id], folder }] }, of).catch(notify);
  }
  async function replace(page, draft, text) {
    for (let again = 0; again < 2; again += 1) {
      const answer = await ask("update", { expected: reference(page.note), draft: noteDraft(page.note, draft) }, page.project);
      if (answer.outcome === "saved") {
        page.note = answer.note;
        await store.absorb(answer.note);
        return "saved";
      }
      page.other = answer.note;
      // Another part of Plume changed what is said of the note, and not its text.
      if (!answer.note || !sameText(answer.note, draftOf(saver.saved ?? text))) return "conflict";
      page.note = answer.note;
    }
    return "conflict";
  }

  /** Follows the note when it changes outside this page. What the author typed is never replaced. */
  let shelved = "";
  store.follow(({ notes, shelves }) => {
    if (!isShown && !doc) return;
    draw();
    // A folder, a tag or a link changes what the page says around the text.
    const arranged = JSON.stringify(shelves);
    if (doc && arranged !== shelved) drawPage();
    shelved = arranged;
    if (!doc?.note || store.project !== doc.project) return;
    const page = doc, known = notes.find(({ id }) => id === page.id);
    if (known?.sha256 === page.note.sha256 || saver.status === "saving") return;
    const meet = latest => {
      if (doc !== page) return;
      if (latest && sameText(latest, draftOf(saver.saved))) { page.note = latest; drawPage(); return; }
      if (!saver.isDirty()) {
        if (!latest) { close(); return; }
        page.note = latest;
        fill(wordsOf(latest));
        drawPage();
      } else if (saver.status !== "conflict") {
        page.other = latest;
        void saver.dispute();
      }
    };
    if (known && !known.cut) meet(known);
    else void store.whole(page.id).then(meet).catch(notify);
  });

  function fill(text) {
    const { selectionStart, selectionEnd, scrollTop } = body;
    title.value = text.title;
    body.value = text.body;
    forgetTyping(title);
    forgetTyping(body);
    saver.open(doc?.note ? text : null);
    body.setSelectionRange(selectionStart, selectionEnd);
    body.scrollTop = scrollTop;
  }

  /** Whether the page can be left. What could not be saved is kept apart, and the author is asked. */
  async function settle() {
    if (!doc) return true;
    remember();
    if (await saver.flush()) return true;
    if (saver.status === "empty") {
      if (doc.note) hint(t("carnet-empty-kept"));
      return true;
    }
    const text = element("div");
    text.append(element("p", t(saver.status === "conflict" ? "carnet-leave-conflict" : "carnet-leave-failed")), ...saver.message ? [element("p", saver.message, "muted")] : []);
    if (!await confirm(t("carnet-leave-title"), text, t("carnet-leave"))) return false;
    await store.reload();
    return true;
  }
  /** A text that waits to be recovered, and is not the one on the page. */
  const isLeftBehind = ({ id }) => id !== doc?.id || saver.status === "saved";

  function remember() {
    if (!doc) return;
    places = keptPlaces(places, doc.id, { start: body.selectionStart, end: body.selectionEnd, top: body.scrollTop });
    keepState();
  }
  const keyOf = id => `plume.notebook.${id}`;
  function keepState() {
    if (project) storage.setItem(keyOf(project), JSON.stringify({ note: doc?.note ? doc.id : null, view, sift, panel, isPreview, places }));
  }

  function show(note, { folder = null, focus = true } = {}) {
    turn += 1;
    doc = { id: note?.id ?? crypto.randomUUID(), note, folder, project: store.project, other: null };
    fill(wordsOf(note ?? { title: "", body: "" }));
    const { start = 0, end = 0, top = 0 } = places[doc.id] ?? {};
    body.setSelectionRange(start, end);
    hideFind();
    if (!note) isPreview = false;
    drawPage();
    draw();
    body.scrollTop = top;
    if (isPreview) void drawPreview();
    if (focus) (isPreview ? reading : body).focus({ preventScroll: true });
    assistant.changed(doc?.note ?? null);
    keepState();
  }
  function close() {
    turn += 1;
    doc = null;
    saver.open(null);
    title.value = body.value = "";
    drawPage();
    draw();
    assistant.changed(doc?.note ?? null);
    keepState();
  }

  /** Opens a note, once the one on the page is safe. */
  async function open(id, options) {
    if (doc?.id === id) { (isPreview ? reading : body).focus({ preventScroll: true }); return true; }
    const mine = ++turn;
    if (!await settle() || mine !== turn) return false;
    try {
      const note = await store.whole(id);
      if (mine !== turn) return false;
      if (!note) { hint(t("carnet-gone")); await store.reload(); return false; }
      show(note, options);
      return true;
    } catch (error) { notify(error); return false; }
  }
  /** Starts a note. It reaches the disk with its first words. */
  async function create(folder = null) {
    if (doc && !doc.note && isEmpty(now()) && doc.folder === folder) { body.focus(); return; }
    if (!await settle()) return;
    show(null, { folder });
  }

  function typed() {
    if (!doc) return;
    saver.typed(now());
    if (isPreview) return;
    drawFind();
  }
  for (const field of [title, body]) {
    field.addEventListener("input", event => { if (!event.isComposing) typed(); });
    field.addEventListener("compositionend", typed);
  }
  title.addEventListener("keydown", event => {
    if (event.key !== "Enter" || event.isComposing) return;
    event.preventDefault();
    body.focus();
  });

  function drawState() {
    const { status, message } = saver, line = $("carnet-state");
    const isWrong = status === "failed" || status === "conflict";
    line.textContent = !doc ? "" : status === "saved" && !doc.note ? t("carnet-blank") : t(status === "empty" ? "carnet-empty-state" : `carnet-${status}`);
    line.title = message;
    line.classList.toggle("is-wrong", isWrong);
    const box = $("carnet-trouble");
    box.hidden = !doc || !isWrong;
    if (box.hidden) return;
    const { other } = doc;
    const parts = [element("p", status === "failed" ? `${t("carnet-failed-help")} ${message}` : t(other ? "note-conflict" : "note-conflict-deleted"))];
    if (status === "conflict" && other) {
      const theirs = element("details");
      theirs.append(element("summary", t("carnet-other")), element("pre", [other.title, other.body].filter(Boolean).join("\n\n")));
      parts.push(theirs);
    }
    parts.push(status === "failed" ? action(t("note-retry"), () => void saver.flush()) : action(t("note-keep-both"), () => void keepBoth()));
    box.replaceChildren(...parts);
  }
  /** Makes a note of its own with the text of this page. The one on the disk stays as it is. */
  async function keepBoth() {
    const page = doc, text = now(), { scope } = page.note ?? { scope: { kind: "free" } };
    const document = noteDocument({ scope });
    const draft = noteDraft({ ...page.note ?? { kind: "idea", state: "open", ai: "on_request" }, ...draftOf(text) },
      { scope: scope.kind === "passage" ? parts.chapterName(document) ? { kind: "chapter", document_id: document } : { kind: "free" } : scope });
    try {
      const made = await store.inTurn(() => ask("create", { id: crypto.randomUUID(), draft }, page.project));
      if (made.outcome !== "saved" || doc !== page) return;
      await ask("drop_unsaved", { id: page.id }, page.project);
      saver.open(text);
      show(made.note);
      await store.reload();
    } catch (error) { notify(error); }
  }

  function drawPage() {
    const note = doc?.note;
    $("carnet-empty").hidden = Boolean(doc);
    $("carnet-document").hidden = !doc;
    for (const id of ["carnet-find-open", "carnet-show-preview", "carnet-properties", "carnet-history", "carnet-assistant", "carnet-more", "carnet-focus"]) $(id).hidden = !doc;
    $("carnet-assistant").hidden = !doc || !context().assisted;
    const where = $("carnet-where");
    where.replaceChildren();
    if (doc) {
      const folder = note ? shelf(doc.id).folder : doc.folder;
      const path = folder ? folderPath(store.held.shelves.folders, folder).join(" / ")
        : note && note.scope.kind !== "free" ? parts.scopeName({ place: byId(doc.id)?.place ?? { state: "here" }, ...note }) : t("notebook-view-unfiled");
      where.textContent = path;
      where.title = path;
    }
    body.hidden = isPreview;
    reading.hidden = !isPreview;
    $("carnet-format").hidden = isPreview || !doc || !context().toolbar;
    const button = $("carnet-show-preview");
    button.setAttribute("aria-pressed", String(isPreview));
    drawState();
    drawSide();
    assistant.changed(note ?? null);
  }

  async function drawPreview() {
    const page = doc, text = body.value;
    reading.replaceChildren();
    if (!text.trim()) return;
    reading.textContent = text;
    await parts.format(reading, text);
    if (doc !== page) reading.replaceChildren();
  }
  function togglePreview() {
    if (!doc) return;
    const share = (pane => pane.scrollHeight ? pane.scrollTop / pane.scrollHeight : 0)(isPreview ? reading : body);
    isPreview = !isPreview;
    hideFind();
    drawPage();
    keepState();
    if (!isPreview) { body.scrollTop = share * body.scrollHeight; body.focus({ preventScroll: true }); return; }
    void drawPreview().then(() => { reading.scrollTop = share * reading.scrollHeight; });
    reading.focus({ preventScroll: true });
  }

  // Find in the note ---------------------------------------------------------------------------------

  const findText = $("carnet-find-text"), findBar = $("carnet-find"), findMark = createFindMark(body, $("carnet-find-mark"));
  let findFrom = 0;
  function drawFind(way) {
    if (findBar.hidden) { findMark.show(null); return; }
    const scan = () => scanMatches(body.value, findText.value, body.selectionStart, body.selectionEnd);
    let matches = scan();
    const match = matches[way];
    if (match) {
      body.setSelectionRange(match.start, match.end);
      revealMatch(body, match);
      matches = scan();
    }
    findMark.show(matches.current && document.activeElement !== body ? { start: body.selectionStart, end: body.selectionEnd } : null);
    $("carnet-find-count").textContent = !findText.value ? "" : matches.current ? `${formatNumber(matches.current)} ${t("of")} ${formatNumber(matches.count)}`
      : `${formatNumber(matches.count)} ${t(matches.count === 1 ? "match" : "matches")}`;
  }
  function hideFind() {
    if (findBar.hidden) return;
    findBar.hidden = true;
    findText.value = "";
    drawFind();
  }
  function find() {
    if (!doc) { $("carnet-search").focus(); return; }
    if (isPreview) togglePreview();
    const selected = body.value.slice(body.selectionStart, body.selectionEnd);
    if (selected && !selected.includes("\n")) findText.value = selected;
    findFrom = body.selectionStart;
    findBar.hidden = false;
    findText.focus();
    findText.select();
    drawFind();
  }
  findText.addEventListener("input", () => { body.setSelectionRange(findFrom, findFrom); drawFind("next"); });
  findBar.addEventListener("submit", event => { event.preventDefault(); drawFind("next"); });
  findBar.addEventListener("keydown", event => {
    if (event.isComposing) return;
    if (event.key === "Enter" && event.target === findText) { event.preventDefault(); drawFind(event.shiftKey ? "previous" : "next"); }
    if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); hideFind(); body.focus(); }
  });
  $("carnet-find-previous").addEventListener("click", () => drawFind("previous"));
  $("carnet-find-close").addEventListener("click", () => { hideFind(); body.focus(); });

  // The lists ----------------------------------------------------------------------------------------

  const viewName = name => name.startsWith("folder:") ? folderPath(store.held.shelves.folders, name.slice(7)).at(-1) ?? t("carnet-folders")
    : name.startsWith("tag:") ? name.slice(4) : name === "bin" ? t("carnet-bin") : name === "references" ? t("carnet-references") : t(`notebook-view-${name}`);

  function place(name, label, count, mark, extra = {}) {
    const button = action(undefined, () => look(name), "carnet-place");
    button.dataset.view = name;
    const number = element("span", count ? formatNumber(count) : "", "carnet-count");
    button.append(icon(mark), element("span", label, "carnet-name"), number);
    Object.assign(button.dataset, extra.data ?? {});
    if (extra.depth) button.style.setProperty("--depth", extra.depth);
    return button;
  }

  function drawPlaces() {
    const { notes, shelves, binned, unsaved, areShelvesLost } = store.held;
    const size = name => viewNotes(notes, shelves, name).length;
    const rescued = unsaved.filter(isLeftBehind);
    const nodes = [];
    if (rescued.length) nodes.push(place("rescued", t("carnet-rescued"), rescued.length, "rescued"));
    nodes.push(...views.map(name => place(name, t(`notebook-view-${name}`), name === "recent" ? 0 : size(name), viewIcons[name])));
    const head = element("div", undefined, "carnet-group");
    head.append(element("h2", t("carnet-folders")), ...areShelvesLost ? [] : [tool("plus", t("carnet-folder-new"), () => void newFolder(null))]);
    nodes.push(head);
    if (areShelvesLost) nodes.push(element("p", t("carnet-shelves-lost"), "muted note-small"));
    nodes.push(...folderRows(shelves.folders).map(({ id, name, depth }) => place(`folder:${id}`, name, size(`folder:${id}`), "folder", { depth, data: { folderId: id } })));
    const tags = tagCounts(notes, shelves);
    if (tags.length) nodes.push(element("h2", t("carnet-tags"), "carnet-group"), ...tags.map(({ name, count }) => place(`tag:${name}`, name, count, "tag")));
    nodes.push(element("hr"), place("references", t("carnet-references"), 0, "reference"),
      place("archive", t("notebook-view-archive"), size("archive"), "archive"), place("bin", t("carnet-bin"), binned, "delete"));
    return nodes;
  }

  /** One note in a list: its name, where it is, and the beginning of its text or the words found. */
  function row(note, excerpt = null) {
    const { title: name, rest } = shownWords(note);
    const item = element("li", undefined, "carnet-row");
    item.dataset.noteId = note.id;
    const button = action(undefined, () => void open(note.id), "carnet-note");
    if (note.id === doc?.id) button.setAttribute("aria-current", "true");
    const words = excerpt ?? excerptOf(rest.slice(0, 400), 110);
    button.append(element("strong", name), ...words ? [element("span", words)] : [], element("small", [facts(note), shelf(note.id).favorite && t("carnet-favorite")].filter(Boolean).join(" · ")));
    item.append(button, parts.more(t("note-actions"), menu));
    return item;
  }

  function drawList() {
    const { notes, shelves } = store.held, { project: book } = context();
    const head = element("div", undefined, "carnet-list-head");
    const back = tool("back", t("carnet-back"), () => look(null));
    back.dataset.part = "back";
    const shown = sifted(viewNotes(notes, shelves, view), sift, parts.bookId);
    head.append(back, element("h2", viewName(view)));
    const choose = element("select");
    choose.setAttribute("aria-label", t("note-kind"));
    choose.append(new Option(t("carnet-any-kind"), ""), ...noteKinds.map(kind => new Option(t(`note-kind-${kind}`), kind)));
    choose.value = sift.kind;
    choose.addEventListener("change", () => { sift = { ...sift, kind: choose.value }; keepState(); draw(); });
    const filters = element("div", undefined, "carnet-sift");
    filters.append(choose);
    if ((book?.books?.length ?? 0) > 1) {
      const volume = element("select");
      volume.setAttribute("aria-label", t("carnet-volume"));
      volume.append(new Option(t("carnet-any-volume"), ""), ...book.books.map(({ id, title: name }) => new Option(name, id)));
      volume.value = sift.book;
      volume.addEventListener("change", () => { sift = { ...sift, book: volume.value }; keepState(); draw(); });
      filters.append(volume);
    }
    const list = element("ul", undefined, "carnet-list");
    list.append(...shown.map(note => row(note)));
    return [head, filters, list, ...shown.length ? [] : [element("p", t(sift.kind || sift.book ? "notebook-no-match" : `carnet-none-${view.split(":")[0]}`), "muted")]];
  }

  const listHead = name => {
    const head = element("div", undefined, "carnet-list-head");
    const back = tool("back", t("carnet-back"), () => look(null));
    back.dataset.part = "back";
    head.append(back, element("h2", name));
    return head;
  };
  let binnedNotes = [];
  function drawBin() {
    const list = element("ul", undefined, "carnet-list");
    list.append(...binnedNotes.map(note => {
      const item = element("li", undefined, "carnet-row is-away"), name = noteWords(note).title;
      const answers = element("div", undefined, "carnet-row-actions");
      answers.append(action(t("note-restore"), () => void restore(note), "text-button"), action(t("note-forget"), () => void forget(note), "text-button"));
      item.append(element("strong", name), element("small", date(note.modified_at_unix_ms)), answers);
      return item;
    }));
    return [listHead(t("carnet-bin")), list, ...binnedNotes.length ? [] : [element("p", t("carnet-none-bin"), "muted")]];
  }
  async function readBin() {
    try { binnedNotes = (await ask("binned")).notes; } catch (error) { notify(error); return; }
    if (view === "bin") draw();
  }
  async function restore(note) {
    try { await store.move("unbin", note); await readBin(); } catch (error) { notify(error); }
  }
  async function forget(note) {
    const text = element("div");
    text.append(element("p", noteWords(note).title), element("p", t("note-delete-help")));
    if (!await confirm(t("note-delete-title"), text, t("note-delete-confirm"))) return;
    try { await store.move("forget", note); await readBin(); } catch (error) { notify(error); }
  }

  /** The texts that were typed and never saved, each one whole. The author says what becomes of it. */
  function drawRescued() {
    const list = element("ul", undefined, "carnet-list");
    const drafts = store.held.unsaved.filter(isLeftBehind);
    list.append(...drafts.map(draft => {
      const item = element("li", undefined, "carnet-row is-away"), known = byId(draft.id);
      const all = element("details");
      all.append(element("summary", t("carnet-rescued-read")), element("pre", draft.body));
      const answers = element("div", undefined, "carnet-row-actions");
      answers.append(action(t("carnet-rescued-keep"), () => void rescue(draft), "text-button"), action(t("carnet-rescued-drop"), () => void drop(draft), "text-button"));
      item.append(element("strong", noteWords(draft).title), element("small", [date(draft.kept_at_unix_ms), t(known ? "carnet-rescued-known" : "carnet-rescued-new")].join(" · ")), all, answers);
      return item;
    }));
    return [listHead(t("carnet-rescued")), element("p", t("carnet-rescued-help"), "muted note-small"), list];
  }
  /** Puts a recovered text in its note when that one did not change since, else in a note of its own. */
  async function rescue(draft) {
    if (!await settle()) return;
    const known = byId(draft.id), of = store.project;
    const words = { title: draft.title, body: draft.body };
    try {
      const made = await store.inTurn(() => known && known.sha256 === draft.base
        ? ask("update", { expected: reference(known), draft: noteDraft(known, words) }, of)
        : ask("create", { id: known ? crypto.randomUUID() : draft.id, draft: noteDraft({ ...words, kind: known?.kind ?? "idea", state: "open", ai: known?.ai ?? "on_request" }) }, of));
      if (made.outcome !== "saved") { hint(t("note-changed-elsewhere")); await store.reload(); return; }
      if (made.note.id !== draft.id) await ask("drop_unsaved", { id: draft.id }, of);
      await store.reload();
      view = store.held.unsaved.length ? view : null;
      show(made.note);
    } catch (error) { notify(error); }
  }
  async function drop(draft) {
    if (!await confirm(t("carnet-rescued-drop"), t("carnet-rescued-drop-help"), t("carnet-rescued-drop"))) return;
    try { await ask("drop_unsaved", { id: draft.id }); await store.reload(); if (!store.held.unsaved.length) look(null); } catch (error) { notify(error); }
  }

  function drawFound() {
    const list = element("ul", undefined, "carnet-list");
    const known = found.flatMap(({ id, excerpt }) => { const note = byId(id); return note ? [[note, excerpt]] : []; });
    list.append(...known.map(([note, excerpt]) => row(note, excerpt)));
    return [element("p", known.length === 1 ? t("notebook-count-one") : t("notebook-count", { count: known.length }), "muted carnet-found"), list,
      ...known.length ? [] : [element("p", t("notebook-no-match"), "muted")]];
  }

  function draw() {
    if (!isShown) return;
    const list = $("carnet-lists"), focused = list.contains(document.activeElement) ? document.activeElement : null;
    const kept = focused && (focused.closest("[data-note-id]")?.dataset.noteId ?? focused.dataset.view), part = focused?.dataset.part;
    const { scrollTop } = list;
    const { failure, unreadable } = store.held;
    const nodes = query.trim() && found ? drawFound() : !view ? drawPlaces() : view === "bin" ? drawBin() : view === "rescued" ? drawRescued()
      : view === "references" ? references.draw(listHead(t("carnet-references"))) : drawList();
    if (failure) nodes.unshift(element("p", failure, "note-stray"), action(t("note-retry"), () => void store.reload()));
    if (unreadable.length) nodes.push(element("p", `${t("notebook-unreadable")} ${unreadable.join(", ")}`, "muted note-small"));
    list.replaceChildren(...nodes);
    list.scrollTop = scrollTop;
    if (!focused) return;
    const again = [...list.querySelectorAll(part ? `[data-part="${part}"]` : "button")]
      .find(button => (button.closest("[data-note-id]")?.dataset.noteId ?? button.dataset.view) === kept);
    (again ?? list.querySelector("button"))?.focus({ preventScroll: true });
  }
  /** Shows a list, or the places to look when `name` is null. */
  function look(name) {
    const before = view;
    view = name;
    query = $("carnet-search").value = "";
    found = null;
    $("carnet-lists").scrollTop = 0;
    draw();
    keepState();
    if (name === "bin") void readBin();
    if (name === "references") void references.read().then(draw);
    const list = $("carnet-lists");
    (name ? list.querySelector(".carnet-note") ?? list.querySelector("button") : list.querySelector(`[data-view="${CSS.escape(before ?? "")}"]`) ?? list.querySelector("button"))?.focus({ preventScroll: true });
  }

  let searching, searches = 0;
  $("carnet-search").addEventListener("input", event => {
    query = event.target.value;
    clearTimeout(searching);
    if (!query.trim()) { found = null; draw(); return; }
    searching = setTimeout(async () => {
      const mine = ++searches, words = query;
      try {
        const answer = await ask("find", { words });
        // The words changed while the notes were read.
        if (mine !== searches || words !== query) return;
        found = answer.found;
        draw();
      } catch (error) { if (mine === searches) notify(error); }
    }, 120);
  });
  column.addEventListener("keydown", event => {
    if (event.isComposing) return;
    if (event.key === "Escape") {
      if (query) { event.preventDefault(); query = $("carnet-search").value = ""; found = null; draw(); $("carnet-search").focus(); }
      else if (view) { event.preventDefault(); look(null); }
      return;
    }
    const step = { ArrowDown: 1, ArrowUp: -1 }[event.key];
    if (!step || event.target.matches("select, [data-part=more]")) return;
    const stops = [$("carnet-search"), ...$("carnet-lists").querySelectorAll(".carnet-place, .carnet-note")];
    const at = stops.indexOf(event.target);
    if (at < 0) return;
    event.preventDefault();
    stops[at + step]?.focus();
  });

  // Folders, tags and links ----------------------------------------------------------------------------

  const askDialog = $("carnet-ask"), askField = $("carnet-ask-field");
  /** Asks for a name. What the program refuses is said in the window, which stays. */
  /** The words of a command, over the window that it opens. */
  const asTitle = words => words.replace(/…$/u, "");
  function askName(heading, value, run) {
    $("carnet-ask-title").textContent = asTitle(heading);
    askField.value = value;
    $("carnet-ask-error").hidden = true;
    askDialog.querySelector("form").onsubmit = async event => {
      event.preventDefault();
      if (!askField.value.trim()) return;
      try { await run(askField.value.trim()); askDialog.close(); }
      catch (error) { $("carnet-ask-error").textContent = String(error?.message ?? error); $("carnet-ask-error").hidden = false; askField.focus(); }
    };
    askDialog.showModal();
    askField.select();
  }
  $("carnet-ask-cancel").addEventListener("click", () => askDialog.close());

  const picker = $("carnet-pick"), pickSearch = $("carnet-pick-search");
  let picked = null, choices = [];
  function drawChoices() {
    const words = pickSearch.value.trim().toLocaleLowerCase(locale);
    $("carnet-pick-list").replaceChildren(...choices.filter(({ label }) => label.toLocaleLowerCase(locale).includes(words)).slice(0, 200).map(choice => {
      const item = element("li"), button = action(undefined, () => { picked = choice; picker.close(); }, "carnet-choice");
      button.append(element("span", choice.label), ...choice.detail ? [element("small", choice.detail)] : []);
      if (choice.depth) button.style.setProperty("--depth", choice.depth);
      item.append(button);
      return item;
    }));
  }
  /** Lets the author choose one thing in a list. Null when they leave it. */
  function pick(heading, list) {
    picked = null;
    choices = list;
    $("carnet-pick-title").textContent = asTitle(heading);
    pickSearch.value = "";
    drawChoices();
    picker.showModal();
    pickSearch.focus();
    return new Promise(resolve => picker.addEventListener("close", () => resolve(picked), { once: true }));
  }
  pickSearch.addEventListener("input", drawChoices);
  $("carnet-pick-cancel").addEventListener("click", () => picker.close());

  const newFolder = (parent, then = null) => askName(t("carnet-folder-new"), "", async name => {
    const id = crypto.randomUUID();
    await store.arrange({ change: "add_folder", id, name, parent });
    await then?.(id);
  });
  const atTop = () => ({ id: null, label: t("carnet-folder-top") });
  async function moveFolder(id) {
    const { folders } = store.held.shelves;
    const choice = await pick(t("carnet-folder-move"), [atTop(), ...folderTargets(folders, id).map(({ id: to, name, depth }) => ({ id: to, label: name, depth }))]);
    if (choice) await store.arrange({ change: "move_folder", id, parent: choice.id }).catch(notify);
  }
  async function removeFolder(id) {
    const { folders } = store.held.shelves, folder = folders.find(item => item.id === id);
    const count = viewNotes(store.held.notes, store.held.shelves, `folder:${id}`).length;
    const inside = folders.filter(({ parent }) => parent === id).length;
    const to = folderPath(folders, folder.parent).at(-1);
    const text = element("div");
    text.append(element("p", folder.name), element("p", t("carnet-folder-remove-help", { notes: count, folders: inside, place: to ?? t("notebook-view-unfiled") })));
    if (!await confirm(asTitle(t("carnet-folder-remove")), text, t("carnet-folder-remove-confirm"))) return;
    try { await store.arrange({ change: "remove_folder", id }); if (view === `folder:${id}`) look(null); } catch (error) { notify(error); }
  }
  async function file(id) {
    if (!await saver.flush() && doc?.id === id) return;
    const rows = folderRows(store.held.shelves.folders).map(({ id: to, name, depth }) => ({ id: to, label: name, depth }));
    const choice = await pick(t("carnet-file"), [{ id: null, label: t("carnet-file-none") }, ...rows, { id: "new", label: t("carnet-folder-new") }]);
    if (!choice) return;
    const put = folder => store.arrange({ change: "file", notes: [id], folder });
    if (choice.id === "new") newFolder(null, put);
    else await put(choice.id).catch(notify);
  }
  function folderCommands(id) {
    const command = (label, run) => ({ label: t(label), run });
    return [
      command("carnet-folder-note", () => create(id)),
      command("carnet-folder-new", () => newFolder(id)),
      command("carnet-folder-rename", () => askName(t("carnet-folder-rename"), store.held.shelves.folders.find(folder => folder.id === id).name,
        name => store.arrange({ change: "rename_folder", id, name }))),
      command("carnet-folder-move", () => moveFolder(id)),
      {},
      command("carnet-folder-remove", () => removeFolder(id)),
    ];
  }

  async function link(id) {
    const [rows, documents] = await Promise.all([pages().catch(() => []), references.list().catch(() => [])]);
    const notes = store.held.notes.filter(note => note.id !== id && note.state !== "archived");
    const choice = await pick(t("carnet-link-add"), [
      ...notes.map(note => ({ kind: "note", id: note.id, label: noteWords(note).title, detail: facts(note) })),
      ...rows.map(({ id: page, name }) => ({ kind: "page", id: page, label: name, detail: t("story-bible") })),
      ...documents.map(({ id: document, name }) => ({ kind: "document", id: document, label: name, detail: t("carnet-references") })),
    ]);
    if (choice) await store.arrange({ change: "link", note: id, link: { kind: choice.kind, id: choice.id, name: choice.label.slice(0, 120) } }).catch(notify);
  }

  /** Another way to write the same idea. Neither one replaces the other, or becomes a fact. */
  async function variant(id) {
    if (!await saver.flush()) return;
    const note = await store.whole(id), made = crypto.randomUUID();
    const { title: name } = noteWords(note);
    try {
      const answer = await store.inTurn(() => ask("create", { id: made, draft: noteDraft({ ...note, state: "open", title: excerptOf(`${name} (${t("carnet-variant-name")})`, 200) },
        { scope: note.scope.kind === "passage" ? { kind: "free" } : note.scope }) }, store.project));
      if (answer.outcome !== "saved") return;
      const { variant_of: first, folder } = shelf(id);
      await store.arrange({ change: "variant", note: made, of: first ?? id }, ...folder ? [{ change: "file", notes: [made], folder }] : []);
      await store.reload();
      show(answer.note);
      writeOn();
    } catch (error) { notify(error); }
  }
  async function compare(id, other) {
    const [left, right] = await Promise.all([store.whole(id), store.whole(other)]);
    if (!left || !right) return;
    $("carnet-compare-texts").replaceChildren(...[left, right].map(note => {
      const text = element("article");
      text.append(element("h3", noteWords(note).title), element("pre", note.body));
      return text;
    }));
    $("carnet-compare").showModal();
  }
  $("carnet-compare-close").addEventListener("click", () => $("carnet-compare").close());

  /** Puts a note in the bin. It comes back the same, with its folder and its links. */
  async function bin(id) {
    if (doc?.id === id && !await saver.flush() && saver.status !== "empty") return;
    const note = byId(id);
    if (!note) { if (doc?.id === id) close(); return; }
    try {
      if (doc?.id === id) close();
      const { outcome } = await store.move("bin", note);
      if (outcome === "changed") { hint(t("note-changed-elsewhere")); return; }
      offer(t("note-binned"), t("note-undo"), () => void store.move("unbin", note).catch(notify));
    } catch (error) { notify(error); }
  }
  /** Changes what is said of a note, after what was typed in it. */
  async function amend(id, change) {
    if (doc?.id === id && !await saver.flush()) return;
    try { if (!await store.amend(id, change)) hint(t("note-changed-elsewhere")); } catch (error) { notify(error); }
  }

  function commands(id) {
    const note = byId(id);
    if (!note) return [];
    const command = (label, run, disabled = false) => ({ label: t(label), run, disabled });
    const own = shelf(id), ready = run => async () => { if (doc?.id !== id || await saver.flush()) await run(); };
    return [
      command(own.favorite ? "carnet-unstar" : "carnet-star", () => store.arrange({ change: "favorite", note: id, favorite: !own.favorite }).catch(notify)),
      command("carnet-file", () => file(id)),
      command("carnet-link-add", () => link(id)),
      command("carnet-variant", () => variant(id)),
      ...note.place.state === "attached" ? [command("note-go", () => goTo(id))] : [],
      command("note-join", ready(() => join(id))),
      {},
      ...transfer.kinds.map(kind => command(`carnet-send-${kind}`, ready(async () => transfer.start(kind, await store.whole(id), doc?.id === id ? selected() : null)))),
      {},
      ...note.state === "archived" ? [command("note-restore", () => amend(id, { state: "open" }))] : [
        note.state === "done" ? command("note-reopen", () => amend(id, { state: "open" })) : command("note-done", () => amend(id, { state: "done" })),
        command("note-archive", () => amend(id, { state: "archived" })),
      ],
      command("note-delete", () => bin(id)),
    ];
  }
  const selected = () => isPreview || body.selectionStart === body.selectionEnd ? null : body.value.slice(body.selectionStart, body.selectionEnd);

  // What goes with the note, on request ------------------------------------------------------------------

  function field(label, control, help = "") {
    const line = element("label", undefined, "carnet-field");
    line.append(element("span", label), control, ...help ? [element("small", help)] : []);
    return line;
  }
  const choice = (options, value, run) => {
    const select = element("select");
    select.append(...options);
    select.value = value;
    select.addEventListener("change", () => void run(select.value));
    return select;
  };
  const tick = (label, isOn, run) => {
    const line = element("label", undefined, "note-check-field"), box = element("input");
    box.type = "checkbox";
    box.checked = isOn;
    box.addEventListener("change", () => void run(box.checked));
    line.append(box, " ", element("span", label));
    return line;
  };
  /** One line that leads somewhere, with what it is, and the way to take it off. */
  function lead(label, detail, run, away = null) {
    const item = element("li", undefined, "carnet-lead");
    const button = run ? action(label, run, "text-button") : element("span", label, "muted");
    item.append(button, ...detail ? [element("small", detail)] : [], ...away ? [tool("close", `${t("note-take-off")} · ${label}`, away)] : []);
    return item;
  }
  const section = (name, rows, extra = []) => {
    const box = element("section"), list = element("ul", undefined, "carnet-leads");
    list.append(...rows);
    box.append(element("h3", name), ...rows.length ? [list] : [], ...extra);
    return box;
  };

  let knownPages = null;
  function properties() {
    const { note, id } = doc;
    if (!note) return [element("p", t("carnet-blank-help"), "muted")];
    const own = shelf(id), { notes, shelves } = store.held;
    const scope = parts.scopeValue(note.scope), scopes = parts.scopeChoices();
    const placed = { ...note, place: byId(id)?.place ?? { state: "here" } };
    if (!scopes.some(([value]) => value === scope)) scopes.unshift([scope, note.scope.kind === "passage" ? `${t("note-scope-passage")} · ${parts.scopeName(placed)}` : parts.scopeName(placed)]);
    const tags = element("input");
    Object.assign(tags, { type: "text", value: own.tags.join(", "), placeholder: t("carnet-tags-placeholder"), autocomplete: "off" });
    tags.addEventListener("change", () => void store.arrange({ change: "tags", note: id, tags: tags.value.split(",").map(tag => tag.trim()).filter(Boolean) })
      .catch(error => { notify(error); tags.value = own.tags.join(", "); }));
    const folder = action(own.folder ? folderPath(shelves.folders, own.folder).join(" / ") : t(note && note.scope.kind !== "free" ? "carnet-file-none" : "notebook-view-unfiled"), () => void file(id));
    const made = [
      tick(t("carnet-favorite"), own.favorite, favorite => store.arrange({ change: "favorite", note: id, favorite }).catch(notify)),
      field(t("carnet-folder"), folder),
      field(t("carnet-tags"), tags),
      field(t("note-kind"), choice(noteKinds.map(kind => new Option(t(`note-kind-${kind}`), kind)), note.kind, kind => amend(id, { kind }))),
      field(t("note-scope"), choice(scopes.map(([value, label]) => new Option(label, value)), scope, value => amend(id, { scope: parts.scopeOf(value) }))),
      field(t("note-ai"), choice(parts.aiChoices(note.ai), note.ai, ai => amend(id, { ai })), t("note-ai-short-help")),
      tick(t("note-reveal"), Boolean(note.reveal), reveal => amend(id, { reveal })),
    ];
    const anchor = note.scope.anchor ?? note.origin;
    if (anchor) {
      const quote = element("details", undefined, "note-origin");
      quote.append(element("summary", t("note-origin")), element("blockquote", anchor.quote.trim()));
      made.push(quote);
    }
    if (placed.place.state === "attached") made.push(action(t("note-go"), () => void goTo(id), "text-button"));
    const noteOf = other => byId(other);
    const rows = own.links.map(({ kind, id: to, name }) => {
      const away = () => void store.arrange({ change: "unlink", note: id, id: to }).catch(notify);
      const other = kind === "note" ? noteOf(to) : kind === "page" ? knownPages?.find(page => page.id === to) : references.known(to);
      const isGone = !other && (kind !== "page" || knownPages) && (kind !== "document" || references.isRead());
      const label = kind === "note" && other ? noteWords(other).title : other?.name ?? name;
      const open = { note: () => void openNote(to), page: () => void openPage(to), document: () => { look("references"); void references.open(to); } }[kind];
      return lead(label, isGone ? t("carnet-link-lost") : kind === "note" ? "" : t(kind === "page" ? "story-bible" : "carnet-references"), isGone ? null : open, away);
    });
    made.push(section(t("carnet-links"), rows, [action(t("carnet-link-add"), () => void link(id), "text-button")]));
    const back = backlinks(notes, shelves, id);
    if (back.length) made.push(section(t("carnet-backlinks"), back.map(other => lead(noteWords(other).title, "", () => void openNote(other.id)))));
    const family = variantsOf(notes, shelves, id).filter(other => other.id !== id);
    if (family.length) made.push(section(t("carnet-variants"), family.map(other => {
      const line = lead(noteWords(other).title, "", () => void openNote(other.id));
      line.append(action(t("carnet-compare"), () => void compare(id, other.id), "text-button"));
      return line;
    })));
    const near = relatedNotes(placed, notes, shelves, parts.bookId);
    if (near.length) made.push(section(t("carnet-related"), near.map(({ note: other, reason }) =>
      lead(noteWords(other).title, t(`carnet-related-${reason.name}`, { words: reason.words?.join(", ") ?? "" }), () => void openNote(other.id)))));
    return made;
  }
  const openNote = id => open(id);

  let versions = null;
  async function readVersions() {
    const page = doc;
    if (!page?.note) { versions = []; return; }
    try {
      const answer = await ask("versions", { id: page.id }, page.project);
      if (doc === page) { versions = { of: page.note.revision, list: answer.versions }; drawSide(); }
    } catch (error) { notify(error); }
  }
  function history() {
    if (!versions || doc?.note && versions.of !== doc.note.revision) { void readVersions(); return [element("p", t("carnet-history-help"), "muted note-small")]; }
    const list = element("ul", undefined, "carnet-versions");
    list.append(...(versions.list ?? []).map(({ revision, modified_at_unix_ms: at }) => {
      const item = element("li"), all = element("details"), text = element("pre");
      all.append(element("summary", date(at)), text);
      all.addEventListener("toggle", async () => {
        if (!all.open || text.textContent) return;
        try { const { note } = await ask("version", { id: doc.id, revision }); text.textContent = [note.title, note.body].filter(Boolean).join("\n\n"); } catch (error) { notify(error); }
      });
      item.append(all, action(t("carnet-version-restore"), () => void bringBack(revision), "text-button"));
      return item;
    }));
    return [element("p", t("carnet-history-help"), "muted note-small"), list, ...list.children.length ? [] : [element("p", t("carnet-none-history"), "muted")]];
  }
  async function bringBack(revision) {
    if (!await saver.flush()) return;
    try {
      const { outcome } = await store.move("restore_version", doc.note, { revision });
      hint(t(outcome === "saved" ? "carnet-version-back" : "note-changed-elsewhere"));
    } catch (error) { notify(error); }
  }

  const panels = { properties, history };
  function drawSide() {
    const isOpen = Boolean(doc && panel && (panel !== "assistant" || context().assisted)) && !isFocused;
    side.hidden = !isOpen;
    $("notebook-view").classList.toggle("has-side", isOpen);
    for (const name of ["properties", "history", "assistant"]) $(`carnet-${name}`).setAttribute("aria-expanded", String(isOpen && panel === name));
    assistant.show(isOpen && panel === "assistant");
    if (!isOpen) return;
    $("carnet-side-title").textContent = t(`carnet-${panel}`);
    const box = $("carnet-side-body");
    box.hidden = panel === "assistant";
    if (box.hidden || box.contains(document.activeElement) && document.activeElement.matches("input[type=text]")) return;
    const index = [...box.querySelectorAll("button, input, select")].indexOf(document.activeElement);
    const { scrollTop } = box;
    box.replaceChildren(...panels[panel]());
    box.scrollTop = scrollTop;
    if (index >= 0) box.querySelectorAll("button, input, select")[index]?.focus({ preventScroll: true });
  }
  function toggleSide(name) {
    panel = panel === name ? null : name;
    versions = null;
    drawSide();
    keepState();
    if (!panel) { body.focus({ preventScroll: true }); return; }
    if (panel === "assistant") { assistant.focus(); return; }
    $("carnet-side-close").focus({ preventScroll: true });
    if (panel !== "properties") return;
    void Promise.all([pages().then(rows => { knownPages = rows; }).catch(() => {}), references.read()]).then(() => { if (panel === "properties") drawSide(); });
  }
  for (const name of ["properties", "history", "assistant"]) $(`carnet-${name}`).addEventListener("click", () => toggleSide(name));
  $("carnet-side-close").addEventListener("click", () => toggleSide(panel));
  side.addEventListener("keydown", event => {
    if (event.key !== "Escape" || event.isComposing || event.defaultPrevented) return;
    event.preventDefault();
    toggleSide(panel);
  });

  for (const button of $("notebook-view").querySelectorAll("[data-icon]")) paint(button, button.dataset.icon);
  $("carnet-find-open").addEventListener("click", find);
  $("carnet-show-preview").addEventListener("click", togglePreview);
  $("carnet-more").addEventListener("click", () => menu($("carnet-more")));
  $("carnet-new").addEventListener("click", () => void create(view?.startsWith("folder:") ? view.slice(7) : null));
  $("carnet-write").addEventListener("click", () => void create());
  $("carnet-leave").addEventListener("click", leave);
  $("carnet-focus").addEventListener("click", () => toggleFocus());
  $("carnet-format").addEventListener("click", event => {
    const kind = event.target.closest("[data-format]")?.dataset.format;
    if (kind) format(kind, body);
  });
  // The words selected in the page stay selected.
  $("carnet-format").addEventListener("pointerdown", event => { if (event.target.closest("button")) event.preventDefault(); });

  function toggleFocus(isOn = !isFocused) {
    const { selectionStart, selectionEnd, scrollTop } = body;
    isFocused = isOn && Boolean(doc);
    $("notebook-view").classList.toggle("is-focused", isFocused);
    layout();
    $("carnet-focus").setAttribute("aria-pressed", String(isFocused));
    $("carnet-focus").title = `${t(isFocused ? "focus-leave" : "focus-mode")} (F11)`;
    drawSide();
    if (!isFocused) draw();
    if (!doc) return;
    (isPreview ? reading : body).focus({ preventScroll: true });
    body.setSelectionRange(selectionStart, selectionEnd);
    body.scrollTop = scrollTop;
  }

  /** Goes on with a text that was started elsewhere. */
  function writeOn() {
    if (isPreview) togglePreview();
    body.focus({ preventScroll: true });
    body.setSelectionRange(body.textLength, body.textLength);
  }

  return {
    /** The fields that undo together with this one. */
    typedWith: field => field === title || field === body ? [title, body] : [field],
    commands, folderCommands, find, open, create, look, togglePreview, toggleFocus,
    save: () => saver.flush(), settle,
    isFocused: () => isFocused,
    /** The note on the page as it is on the disk, once everything typed in it is there. */
    async ready() { return doc && await saver.flush() && doc.note ? { ...doc.note, selection: selected(), start: body.selectionStart, end: body.selectionEnd } : null; },
    current: () => doc?.note ?? null,
    /** Puts an accepted text in the page, where Ctrl+Z takes it back. */
    apply(from, to, value) {
      if (isPreview) togglePreview();
      applyTextEdit(body, { from, to, value, start: from, end: from + value.length });
      typed();
    },
    text: () => body.value,
    /** The notebook comes on the screen. `id` is the note to open, and null is a new one. */
    async enter(id) {
      isShown = true;
      if (project !== store.project || !project) await arrive();
      else await store.reload();
      drawPage();
      draw();
      if (id === null) await create();
      else if (id) await open(id);
      else if (doc) { const place = places[doc.id]; body.focus({ preventScroll: true }); if (place) { body.setSelectionRange(place.start, place.end); body.scrollTop = place.top; } }
      else $("carnet-search").focus();
    },
    writeOn,
    /** The author goes to another part of Plume. The page keeps its place. */
    async leave() {
      if (!await settle()) return false;
      if (doc && (!doc.note && isEmpty(now()) || saver.status === "empty")) {
        if (doc.note) fill(wordsOf(doc.note)); else close();
      }
      isShown = false;
      if (isFocused) toggleFocus(false);
      forgetTyping(title);
      forgetTyping(body);
      return true;
    },
    /** Another project takes the place of this one: nothing of it stays on the page. */
    reset() {
      turn += 1;
      doc = null;
      project = null;
      isShown = false;
      view = found = panel = versions = knownPages = null;
      query = $("carnet-search").value = "";
      sift = { kind: "", book: "" };
      places = {};
      isPreview = false;
      saver.open(null);
      title.value = body.value = "";
      reading.replaceChildren();
      references.reset();
      assistant.changed(doc?.note ?? null);
      if (isFocused) toggleFocus(false);
      drawPage();
    },
    refresh() { drawPage(); draw(); },
  };

  /** Comes back to what was open in this project, when it is still there. */
  async function arrive() {
    if (store.project !== context().project?.project_id) await store.reload();
    project = store.project;
    let kept = {};
    try { kept = JSON.parse(storage.getItem(keyOf(project))) ?? {}; } catch { /* The place is lost, and no note is. */ }
    places = kept.places ?? {};
    sift = { kind: "", book: "", ...kept.sift };
    if (!context().project.books?.some(({ id }) => id === sift.book)) sift.book = "";
    panel = ["properties", "history"].includes(kept.panel) ? kept.panel : null;
    isPreview = kept.isPreview === true;
    const isThere = name => views.includes(name) || name === "archive" || name?.startsWith("folder:") && store.held.shelves.folders.some(({ id }) => id === name.slice(7))
      || name?.startsWith("tag:");
    view = isThere(kept.view) ? kept.view : null;
    if (kept.note && byId(kept.note)) {
      const note = await store.whole(kept.note).catch(() => null);
      if (note) show(note, { focus: false });
    }
    if (panel === "properties") void pages().then(rows => { knownPages = rows; drawSide(); }).catch(() => {});
  }
}
