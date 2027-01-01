import { formatNumber, named, t } from "./localization.mjs";
import { predicateName } from "./knowledge.mjs";
import { createPageEditor, sameWords } from "./page-editor.mjs";
import { createPageImages } from "./page-images.mjs";
import { createStoryEditor } from "./sheet-edit.mjs";
import { createBibleNotes } from "./bible-notes.mjs";
import { createCompare } from "./bible-compare.mjs";
import { createOverview } from "./bible-overview.mjs";
import { createScope } from "./bible-scope.mjs";
import { counted, createStrips } from "./bible-strip.mjs";
import { createTrail, findPages, groupsOf, recentPages, sortRows } from "./bible-model.mjs";

const pages = {
  catalog: { title: "pages", read: "wiki_page" },
  candidates: { title: "candidates", read: "candidate", empty: "world-no-candidates" },
  decisions: { title: "decisions", read: "decision", empty: "world-no-decisions" },
  review: { title: "world-review" },
};

/** Proposals nobody has answered yet. One the author put off does not come back here. */
export const openProposals = ({ candidates, decisions }) => ({
  candidates: candidates.filter(({ status }) => status === "pending"),
  decisions: decisions.filter(({ status }) => ["proposed", "reopened"].includes(status)),
});

/** The decisions that depend on a page or write one of its names. */
export function decisionsAbout(decisions, { id, names }) {
  const written = names.filter(Boolean).map(name => new RegExp(`(?<![\\p{L}\\p{N}])${name.replace(/[.*+?^${}()|[\]\\]/gu, "\\$&")}(?![\\p{L}\\p{N}])`, "u"));
  return decisions.filter(({ entities, decision, status }) => status !== "rejected"
    && (entities.includes(id) || written.some(name => name.test(decision))));
}

const wordsOf = name => name.toLocaleLowerCase().split(/[^\p{L}\p{N}]+/u).filter(word => word.length > 2);

/** The pages another one may join: those that share a word with it, then those of its kind. */
export function joinChoices(rows, { id, kind, names }) {
  const words = new Set(names.flatMap(wordsOf));
  const rank = row => (wordsOf(row.name).some(word => words.has(word)) ? 0 : 2) + (row.kind === kind ? 0 : 1);
  return rows.filter(row => row.id !== id).sort((left, right) => rank(left) - rank(right) || left.name.localeCompare(right.name));
}

/** The pages of one kind to show first, and how many the book says little about. The one in
    `kept` is never put away, and a kind with nothing else shows them all. */
export function mainPages(rows, minor, kept = null) {
  const main = rows.filter(({ id }) => id === kept || !minor.has(id));
  const more = rows.length - main.length;
  return more > 1 && main.length ? { shown: main, more } : { shown: rows, more: 0 };
}

/** The kinds Plume creates have a name in each language. Any other is the author's own word. */
const kindName = kind => t(`wiki-kind-${kind}`, kind);

const sameRevision = (left, right) => Boolean(left && right && left.id === right.id && left.sha256 === right.sha256);

export function reviewTarget(record, page) {
  if (!record) return null;
  if (page === "candidates" && ["pending", "deferred"].includes(record.status)
    && sameRevision(record.revision, record.current_revision)) {
    return { id: record.id, expected: record.revision };
  }
  if (page === "decisions" && ["proposed", "provisional", "reopened"].includes(record.status)
    && sameRevision(record.version.revision, record.candidate_revision)) {
    return { id: record.id, expected: record.version.revision };
  }
  return null;
}

/** How many pages of a group the side list shows. Its name leads to all of them. */
const NEAR = { character: 8 };
const NEAR_OTHERS = 5;
/** How long the pointer rests on the name of a page before Plume says what it is. */
const ABOUT_DELAY = 350;

const revisionOf = (record) => record?.version?.revision ?? record?.revision;
const short = (id) => id.slice(0, 8);
const label = (name) => {
  const text = named("value", name);
  return text[0].toUpperCase() + text.slice(1);
};
const firstLine = (text) => text.trim().split(/\r?\n/, 1)[0];

function markdownBody(markdown) {
  const lines = markdown.replace(/^\uFEFF/, "").split(/\r?\n/);
  return lines.slice(lines.indexOf("+++", 1) + 1).join("\n").trim();
}

export function createWorldbuilding({ request, action, confirmAction, element, button, detail, openImpact, exportWiki, separateName, knowledge, drawSheet, drawArticle, correctStory, story: passagesOf, pagesChanged, format, searchBible, passageLink, writer, copy, imageStyle,
  book, jump, notes: notebook, menu: openMenu, offer, hint, transfer, storage, isAnalyzed }) {
  const $ = (id) => document.getElementById(id);
  const fresh = () => ({ page: "catalog", query: "", group: null, filter: "all", outline: null, rows: [], candidates: [], decisions: [], retired: [], hits: null,
    checks: 0, record: null, wiki: null, withheld: false, minor: new Set(), preview: null });
  const state = fresh();
  /** What the story says about the open page. It arrives after the page. */
  const story = { id: null, data: null, ready: null };
  /** The page last taken away: `{ id, name, joined, shown }`, with the page open right after. */
  let gone = null;
  /** The lines of the story being corrected with the page. */
  let lines = null;
  const pictures = createPageImages({ element, button, request, action, copy, style: imageStyle });
  /** The images being changed with the page. */
  let images = null;
  const view = $("worldbuilding-view"), scroll = $("world-scroll");
  const trail = createTrail();
  /** Each reading of the lists and of a page. An answer that comes after the next one is dropped. */
  let turn = 0;
  /** Where the page on screen was scrolled, which a hidden page forgets, and what had the focus. */
  let top = 0, focused = null;
  /** The place to come back to once the page is drawn: `{ top, focus, isSettled }`. */
  let landing = null;
  let drawnPlace = "";

  /** What this computer remembers of each project: folded lists, the last pages, the order. */
  const PREFS = "plume.bible";
  const everyPref = () => { try { return JSON.parse(storage.getItem(PREFS)) ?? {}; } catch { return {}; } };
  let prefs = {};
  function keepPrefs(change) {
    prefs = { ...prefs, ...change };
    try { storage.setItem(PREFS, JSON.stringify({ ...everyPref(), [book.project()]: prefs })); } catch { /* It lasts until Plume closes. */ }
  }
  function remember(box, key, isOpen) {
    box.open = prefs.open?.[key] ?? isOpen;
    box.addEventListener("toggle", () => { if (box.isConnected && (prefs.open?.[key] ?? isOpen) !== box.open) keepPrefs({ open: { ...prefs.open, [key]: box.open } }); });
  }

  const scope = createScope({ $, element, notify: hint, storage, project: book.project, chapters: book.chapters, scenesOf: book.scenesOf, chapterTitle: book.chapterTitle,
    here: book.here, canLeave, transfer, changed: rescope });
  const chapterIds = () => (state.outline?.chapters ?? []);
  const strips = createStrips({ element, notify: hint, jump, chapterTitle: book.chapterTitle, shortTitle: book.shortTitle, bookOf: book.bookOf, isAnalyzed,
    here: () => book.here()?.document_id, read: (id, chapters) => knowledge("page_mentions", { id, chapters, ...within() }),
    annotate: ({ title, source }, page, before) => {
      if (scope.until) return element("span");
      return notebook.parts.tool("note", `${t("bible-note-event")} « ${title} »`, () => { before(); void notebook.addAt(source, page); });
    } });
  const notes = createBibleNotes({ $, element, store: notebook.store, tool: notebook.parts.tool, icon: notebook.parts.icon, edit: notebook.edit,
    add: page => notebook.addAbout(page), openWorkspace: notebook.openWorkspace, offer, notify: hint, changed: () => { if (!view.hidden && !editor.isOpen()) render(); } });
  const overview = createOverview({ element, button, groupName: group => group.name ?? groupTitle(group.kind), strips, nameLink, remember,
    noteMark: row => notes.mark(row, () => navigate(async () => { await selectRecord(row.id); notes.show(true); })), chapterTitle: book.chapterTitle,
    openGroup: (group, more = {}) => navigate(() => visit({ page: "catalog", group: group ?? "all", ...more })) });
  const compare = createCompare({ $, element, notify: hint, chapterTitle: book.chapterTitle, passageLink, readSheet: (id, until) => knowledge("page_sheet", { id, until }),
    chapters: () => chapterIds().map(({ id }) => id), until: () => scope.until, scopeName: scope.words });

  /** What every reading is told of the point where it stops. */
  const within = () => scope.until ? { until: scope.until } : {};
  const read = (page, id, revision) => request(pages[page].read, { id, revision });
  const groupTitle = kind => {
    const title = t(`bible-group-${kind}`, kindName(kind));
    return title[0].toUpperCase() + title.slice(1);
  };

  /** Runs what leads to another page, then puts the reader where they expect to be. */
  const navigate = work => Promise.resolve(action(work)).then(land);

  const placeOf = ({ page, record, query, group, filter }) => [page, record?.id ?? "", page === "catalog" && !record ? [query, group ?? "", filter].join("|") : ""].join("|");
  const placeNow = () => ({ page: state.page, id: state.record?.id, revision: state.record && state.page === "catalog" ? null : revisionOf(state.record)?.id ?? null,
    isOld: Boolean(state.wiki && !sameRevision(state.record.revision, state.record.history.at(-1))), old: state.record?.revision?.id,
    query: state.query, group: state.group, filter: state.filter, top, focus: focused, key: placeOf(state) });

  /** Goes somewhere else in the bible, and keeps the way back. */
  async function visit(to) {
    if (!await canLeave()) return;
    const from = placeNow();
    if (!await open({ query: "", group: null, filter: "all", ...to })) return;
    if (from.key !== placeOf(state)) trail.leave(from);
    landing = { top: 0, focus: focused, isSettled: false };
    render();
  }
  async function retrace(way) {
    if (!await canLeave()) return;
    const from = placeNow(), to = trail[way](from);
    if (!to) return;
    try { await open({ ...to, revision: to.isOld ? to.old : to.revision }); }
    catch (error) { trail[way === "back" ? "forward" : "back"](to); throw error; }
    landing = { top: to.top, focus: to.focus, isBack: true, isSettled: false };
    render();
  }

  /** Reads what a place shows. The lists are read again only for other words to look for, or when
      something may have changed them. Nothing of the page on screen changes before all is there. */
  async function open({ page, id = null, revision = null, query = state.query, group = null, filter = "all" }, isFresh = false) {
    const asked = ++turn;
    strips.close();
    const lists = isFresh || !state.outline && !state.rows.length || query !== state.query ? await listsFor(query) : {};
    if (asked !== turn) return false;
    const until = scope.until;
    let record = null, wiki = null, sheet = null, withheld = Boolean(until) && page !== "catalog";
    if (id && !withheld && until) {
      sheet = await knowledge("page_sheet", { id, until });
      if (sheet.outcome === "no_boundary") scope.lose();
      if (sheet.outcome !== "found") withheld = true;
      else record = { id, metadata: sheet.bounded, isBounded: true };
    } else if (id && !withheld) {
      const view = await read(page, id, revision);
      record = view?.entry ?? view;
      wiki = page === "catalog" ? view : null;
    }
    if (asked !== turn) return false;
    closeEditor();
    compare.close();
    Object.assign(story, { id: sheet && record ? id : null, data: sheet && record ? sheet : null });
    Object.assign(state, lists, { page, record, wiki, query, group, filter, withheld, preview: null });
    if (record && page === "catalog") keepPrefs({ recent: recentPages(prefs.recent ?? [], id) });
    return true;
  }

  /** Another point of the book: nothing read before it stays, on screen or on the way back. */
  async function rescope() {
    turn += 1;
    strips.close();
    about.hide();
    compare.close();
    trail.clear();
    const { page, record, group, filter } = state;
    const place = editor.isOpen() ? { page: "catalog" } : { page, id: page === "catalog" ? record?.id : null, group, filter };
    Object.assign(state, fresh(), { checks: state.checks, minor: state.minor });
    Object.assign(story, { id: null, data: null });
    gone = null;
    top = 0;
    render();
    // Another task of Plume may hold the window for a moment.
    for (let isRead = false; !isRead;) {
      await action(async () => {
        isRead = true;
        if (!await open(place, true)) return;
        landing = null;
        render();
      });
      if (!isRead) await new Promise(done => setTimeout(done, 100));
    }
  }

  /** Puts the page where it was left, and the focus on what led there. */
  function land() {
    if (view.hidden || !landing || editor.isOpen()) return;
    const { top: wanted, focus, isBack } = landing;
    scroll.scrollTop = top = wanted;
    const current = document.activeElement;
    if (!landing.isSettled && (!current || current === document.body || !view.contains(current) || !current.isConnected)) {
      const same = focus && view.querySelector(`[data-focus="${CSS.escape(focus)}"]`);
      // A list keeps the focus while the author goes through it. A link leads to the page it opens.
      const node = same && (isBack || focus.startsWith("side:")) ? same : isBack ? null : $("world-detail").querySelector("h2");
      if (node && !node.matches("button, a")) node.tabIndex = -1;
      node?.focus({ preventScroll: true });
    }
    landing.isSettled = true;
  }
  // From here on the page is where the author puts it.
  for (const name of ["wheel", "pointerdown", "keydown"]) scroll.addEventListener(name, () => { if (landing?.isSettled) landing = null; }, { passive: true, capture: true });
  scroll.addEventListener("scroll", () => { if (!view.hidden && scroll.offsetParent) top = scroll.scrollTop; }, { passive: true });
  view.addEventListener("focusin", event => { focused = event.target.closest("[data-focus]")?.dataset.focus ?? focused; });

  /** Shows a place after something changed: the lists are read again. */
  async function showPage(page, id, revision, query = state.query, more = {}) {
    if (!await canLeave()) return;
    const from = placeNow();
    if (!await open({ page, id, revision, query, ...more }, true)) return;
    if (from.key !== placeOf(state)) {
      trail.leave(from);
      landing = { top: 0, focus: focused, isSettled: false };
    }
    render();
  }

  /** The page is readable before the whole story has been read. */
  async function readStory() {
    const { id } = state.record, asked = turn;
    Object.assign(story, { id, data: null });
    const data = await knowledge("page_sheet", { id, ...within() }).catch(() => null);
    if (story.id !== id || state.record?.id !== id || asked !== turn || !data || data.outcome && data.outcome !== "found") return;
    story.data = data;
    showStory();
  }

  function showStory() {
    const page = $("world-detail");
    const box = page.querySelector(".world-sheet");
    if (!box || !story.data || story.id !== state.record?.id) return;
    const draw = () => {
      if (lines) return box.replaceChildren(...drawSheet(story.data, story.id, lines));
      const { metadata } = state.record;
      const { box: facts, body, author } = drawArticle(scope.until ? { ...story.data, reach: chapterIds().length } : story.data, story.id, metadata);
      if (story.data.strip && state.outline) facts.push(element("h3", t("bible-chapters")), strips.draw({ id: story.id, name: metadata.name }, story.data.strip, chapterIds(), { most: 40 }));
      page.querySelector(".article-facts").replaceChildren(...facts);
      page.querySelector(".article-lists").replaceChildren(...author);
      box.replaceChildren(...body);
      if (scope.until && !body.length && !story.data.standing.length) box.append(element("p", t("bible-nothing-known"), "world-empty"));
      showWriting();
      if (landing?.isSettled) land();
    };
    // The field the author is in stays as it is until they leave it.
    if (lines) lines.whenIdle(() => { if (box.isConnected && lines && story.data) draw(); });
    else draw();
  }

  /** What can be done with the text of the open page, or how far the model is. */
  function showWriting() {
    const page = $("world-detail");
    const line = page.querySelector(".article-writing");
    if (!line || scope.until || !writer.isAvailable()) return;
    const { id, metadata } = state.record;
    const active = writer.stateOf(id);
    const article = story.id === id && story.data ? story.data.article ?? {} : null;
    const write = (key, again) => {
      const node = button(t(key), () => void writer.write(id, metadata.name, again), again ? "text-button" : undefined);
      return node;
    };
    page.querySelector("[data-edit]").disabled = Boolean(active && !active.isEditable);
    line.replaceChildren();
    if (active) {
      const text = element("span", active.text);
      if (!active.isWaiting) text.dataset.working = "true";
      line.append(text);
      if (!active.stopping) line.append(button(t(active.isWaiting ? "background-remove" : "analysis-stop"), () => writer.halt(id), "text-button"));
    } else if (article?.model && article.outdated) line.append(element("span", t("page-write-outdated")), write("page-write-update"));
    line.hidden = !line.childElementCount;
    page.querySelector(".article-start").replaceChildren(...!active && article && !article.model ? [write("page-write")] : []);
    page.querySelector(".article-again").replaceChildren(...!active && article?.model ? [write("page-write-again", true)] : []);
  }

  function drawStory() {
    if (story.id === state.record.id) showStory();
    else story.ready = readStory();
  }

  /** The pages, in one reading, with what identifies each of them. Without it the names still show. */
  async function readOutline() {
    try {
      const outline = await knowledge("bible_outline", { here: book.here()?.document_id ?? null, ...within() });
      if (outline.outcome !== "no_boundary") return { outline, rows: outline.pages };
      scope.lose();
    } catch (error) {
      hint(error);
      if (!scope.until) return { outline: null, rows: (await request("list_entities", { query: null })).map(row => ({ ...row, mentions: 0, chapters: 0 })) };
    }
    return { outline: null, rows: [] };
  }

  /** The pages stay in the side list whatever is open. Up to a point of the book, nothing else is
      read: the proposals, the decisions and the lines found know what comes after it. */
  async function listsFor(query) {
    const words = query.trim();
    if (scope.until) return { ...await readOutline(), candidates: [], decisions: [], retired: [], hits: null };
    const [pagesRead, candidates, decisions, retired, hits] = await Promise.all([
      readOutline(), request("list_candidates"), request("list_decisions"), request("list_retired_pages"),
      // Words too short to look for find no line, and the names still answer.
      words ? searchBible(words).catch(() => null) : null]);
    return { ...pagesRead, candidates, decisions, retired, hits };
  }
  async function readLists() {
    const asked = ++turn;
    const lists = await listsFor(state.query);
    if (asked === turn) Object.assign(state, lists);
    return asked === turn;
  }

  const openCount = () => {
    const { candidates, decisions } = openProposals(state);
    return state.checks + candidates.length + decisions.length;
  };

  const selectRecord = (id, revision = null) => visit({ page: state.page, id, revision });

  const control = (text, work, kind) => button(text, () => navigate(work), kind);

  function badge(status) {
    const node = element("span", t(`world-status-${status}`, label(status)), "record-state");
    node.dataset.status = status;
    return node;
  }

  function info(entries) {
    const list = element("dl", undefined, "world-details");
    for (const [name, value] of entries) {
      const entry = element("dd");
      entry.append(value);
      list.append(element("dt", name), entry);
    }
    return list;
  }

  function heading(card, title, status) {
    const head = element("div", undefined, "world-detail-head");
    head.append(element("h2", title), badge(status));
    card.append(head);
  }

  function history(record) {
    if (record.history.length < 2) return null;
    const field = element("div", undefined, "form-row world-history");
    const caption = element("label", t("record-revisions"));
    caption.htmlFor = "world-revisions";
    const pick = element("select");
    pick.id = "world-revisions";
    for (const [index, version] of record.history.entries()) {
      const revision = version.revision ?? version;
      const status = version.events?.at(-1)?.status;
      const option = element("option", `${t("record-revision", { number: index + 1 })} · ${short(revision.id)}${status ? ` · ${label(status)}` : ""}`);
      option.value = revision.id;
      pick.append(option);
    }
    pick.value = revisionOf(record).id;
    pick.addEventListener("change", () => navigate(async () => {
      // Another state of the same page is not another place.
      if (await canLeave() && await open({ page: state.page, id: record.id, revision: pick.value })) render();
    }));
    field.append(caption, pick);
    return field;
  }

  async function proposeEntity(base = null) {
    const candidate = await request("propose_entity", { base });
    if (candidate) await showPage("candidates", candidate.id);
  }

  const editor = createPageEditor({ element, button, kindName, format,
    save: () => action(savePage),
    cancel: () => action(async () => { if (await canLeave()) { closeEditor(); render(); } }) });

  const dirty = () => editor.dirty() || Boolean(lines?.dirty()) || Boolean(images?.dirty());

  function closeEditor() {
    editor.close();
    lines = images = null;
  }

  /** Whether the author agrees to lose what they are writing. */
  async function canLeave() {
    if (!dirty()) return true;
    const name = editor.values().name || t("new-wiki-page");
    return confirmAction(t("page-discard-title"), `« ${name} » ${t("page-discard-help")}`, t("page-discard-confirm"));
  }

  /** Turns the open page into a form, or opens an empty one. */
  async function editWikiPage(page = null, written = null) {
    // Writing a page needs the names and the lines of the whole book.
    if (scope.until) { hint(t("bible-scope-write")); scope.open(); return; }
    await action(async () => {
      if (!await canLeave()) return;
      const rows = await request("list_entities", { query: null });
      const shown = await pictures.editor(page?.entry.id, async () => {
        const { name, kind } = editor.values();
        if (page) await story.ready;
        return { name: name || "…", kind, traits: lines?.traits(story.data?.traits ?? []) ?? [] };
      });
      editor.start(page, rows, written);
      images = shown;
      lines = page && createStoryEditor({ element, pages: rows, story: passagesOf });
      render();
    });
    editor.focus();
  }

  async function savePage() {
    const { page } = editor;
    if (page && !dirty()) { closeEditor(); render(); return; }
    const draft = editor.draft();
    const corrected = Boolean(lines?.dirty());
    const changed = images.dirty() ? images.values() : null;
    editor.fail("");
    lock(true);
    let shown = page?.entry.id;
    try {
      if (corrected) {
        await correctStory(lines.values());
        // Saved for good, even when the text below is refused.
        lines.clear();
      }
      if (!page || editor.dirty()) shown = await saveText(page, draft);
    } catch (reason) {
      editor.fail(String(reason?.message ?? reason));
      if (corrected && !lines.dirty()) {
        await readStory();
        await pagesChanged();
      }
      return;
    } finally { lock(false); }
    closeEditor();
    try {
      // A new page has no place for images before it is saved.
      if (changed) await request("set_page_images", { id: shown, ...changed });
    } finally {
      await showPage("catalog", shown, null, "");
      if (corrected) await pagesChanged();
    }
  }

  function lock(locked) {
    editor.lock(locked);
    for (const box of $("world-detail").querySelectorAll(".world-sheet, .image-editor")) box.inert = locked;
  }

  async function saveText(page, draft) {
    // The analysis may have added a name to the page meanwhile. The words of the author still apply to it.
    const latest = page && await request("wiki_page", { id: page.entry.id, revision: null });
    const { entry } = latest && sameWords(latest, page) ? latest : page ?? {};
    const proposed = await request("propose_wiki_page", { ...draft, base: entry ? { id: entry.id, revision: entry.revision } : null });
    // The author wrote it: saving approves this exact text. The earlier one stays in its history.
    const saved = await request("review_candidate", { id: proposed.id, expected: proposed.revision, disposition: "approve" });
    return saved.entity_id;
  }

  /** Takes the open page away. Everything recorded about it goes to the page it joins, if any. */
  async function retire({ id, revision, metadata }, into = null) {
    await request("retire_page", { id, expected: revision, into });
    gone = { id, name: metadata.name, joined: Boolean(into), shown: into };
    await showPage("catalog", into, null, "");
    await pagesChanged();
  }

  async function restorePage(id) {
    await request("restore_page", { id });
    gone = null;
    await showPage("catalog", id, null, "");
    await pagesChanged();
  }

  async function joinPage(record) {
    const { name, kind, aliases } = record.metadata;
    const rows = await request("list_entities", { query: null });
    const content = element("div", undefined, "world-join");
    const caption = element("label", t("page-join-keep"));
    caption.htmlFor = "world-join-page";
    const pick = element("select");
    pick.id = "world-join-page";
    pick.append(...joinChoices(rows, { id: record.id, kind, names: [name, ...aliases] }).map(row => {
      const option = element("option", `${row.name} (${kindName(row.kind)})`);
      option.value = row.id;
      return option;
    }));
    content.append(element("p", `« ${name} » ${t("page-join-help")}`), caption, pick);
    if (await confirmAction(t("page-join-title"), content, t("page-join-confirm")) && pick.value) await retire(record, pick.value);
  }

  /** Says which page has just gone, with the way back. */
  function goneNotice(shown) {
    if (!gone || gone.shown !== shown) return [];
    const line = element("p", `${t(gone.joined ? "page-joined" : "page-removed")} ${gone.name} `, "sheet-undo");
    line.setAttribute("role", "status");
    line.append(control(t("cancel"), () => restorePage(gone.id), "text-button"));
    return [line];
  }

  function retiredPages() {
    const box = element("details", undefined, "world-retired");
    box.append(element("summary", `${t("removed-pages")} (${formatNumber(state.retired.length)})`));
    const list = element("ul", undefined, "world-references");
    for (const { id, name, joined } of state.retired) {
      const row = element("li", undefined, "world-reference");
      const restore = control(t("page-restore"), () => restorePage(id), "text-button");
      restore.setAttribute("aria-label", `${t("page-restore")} « ${name} »`);
      row.append(element("span", joined ? `${name} · ${t("page-now-in")} ${joined}` : name), restore);
      list.append(row);
    }
    box.append(list);
    return box;
  }

  async function proposeDecision() {
    const record = await request("propose_decision");
    if (record) await showPage("decisions", record.id, record.version.revision.id);
  }

  function candidateActions(record, actions) {
    const target = reviewTarget(record, "candidates");
    if (target) {
      if (record.base) actions.append(button(t("record-review-impact"), () => openImpact({ kind: "entity", candidate_id: target.id, revision: target.expected })));
      const review = async (disposition) => {
        const messages = {
          approve: [t("record-approve-title"), t("record-approve-help"), t("record-approve")],
          reject: [t("record-reject-title"), t("record-reject-help"), t("record-reject")],
        };
        if (messages[disposition] && !await confirmAction(...messages[disposition])) return;
        const reviewed = await request("review_candidate", { ...target, disposition });
        await showPage("candidates", reviewed.id);
      };
      actions.append(control(t("record-approve"), () => review("approve"), "primary"));
      if (record.status === "pending") actions.append(control(t("defer"), () => review("defer")));
      actions.append(control(t("reject"), () => review("reject")));
      actions.append(control(t("record-revise-markdown"), async () => {
        const revised = await request("revise_candidate", target);
        if (revised) await showPage("candidates", revised.id);
      }));
    }
    if (record.approved_revision) {
      actions.append(control(t("record-open-approved"), () => showPage("catalog", record.entity_id, record.approved_revision.id, "")));
    }
  }

  /** Links to proposals or decisions, with what is still open about each. */
  function recordLinks(page, rows) {
    const list = element("ul", undefined, "world-references");
    for (const row of rows) {
      const item = element("li", undefined, "world-reference");
      item.append(control(row.name ?? firstLine(row.decision), () => showPage(page, row.id), "wiki-link"));
      // Approved is what a record is expected to be.
      if (row.status !== "approved") item.append(badge(row.status));
      list.append(item);
    }
    return list;
  }

  /** What waits for an answer: the analysis draws its part above this one. */
  function reviewPage(card) {
    const { candidates, decisions } = openProposals(state);
    for (const [page, rows] of [["candidates", candidates], ["decisions", decisions]]) {
      if (rows.length) card.append(element("h3", t(pages[page].title)), recordLinks(page, rows));
    }
    if (!openCount()) card.append(element("p", t("world-review-empty"), "world-empty"));
  }

  function entityDetail(card, record) {
    const selected = sameRevision(record.revision, record.current_revision);
    const { metadata } = record;
    card.append(element("p", kindName(metadata.kind), "eyebrow"));
    heading(card, metadata.name, selected ? record.status ?? "approved" : "historical");
    const fields = [[t("record-entity-id"), record.entity_id], [t("record-version"), record.revision.id]];
    if (metadata.aliases.length) fields.push([t("record-aliases"), metadata.aliases.join(", ")]);
    for (const [locale, forms] of Object.entries(metadata.locale_forms)) fields.push([locale, forms.join(", ")]);
    for (const [property, value] of Object.entries(metadata.properties)) fields.push([property, value]);
    if (record.base) fields.push([t("record-base"), record.base.id]);
    if (metadata.evidence.length) fields.push([t("record-references"), String(metadata.evidence.length)]);
    card.append(info(fields));
    const description = markdownBody(record.markdown);
    if (description) {
      card.append(element("h3", t("record-notes")), element("p", description, "world-prose"));
    }
    card.append(detail(t("record-markdown"), record.markdown));
    const revisions = history(record);
    if (revisions) card.append(revisions);
    const actions = element("div", undefined, "world-actions");
    candidateActions(record, actions);
    if (actions.childElementCount) card.append(actions);
  }

  /** The lines of the bible that have the words looked for, each with its page and its passage. */
  function searchHits({ entries, more, every_word }) {
    const section = element("section", undefined, "world-hits");
    section.append(element("h3", t("search-in-bible")));
    if (!every_word) section.append(element("p", t("search-close-words"), "sheet-foot"));
    const list = element("ul");
    for (const { page, name, predicate, text, source, outdated } of entries) {
      const item = element("li");
      if (page) item.append(nameLink({ id: page, name }, "line"), predicate ? ` · ${predicateName(predicate)} : ` : " · ");
      item.append(source ? passageLink(text, source) : element("span", text));
      if (outdated) item.append(" ", element("small", t("analysis-outdated"), "muted"));
      list.append(item);
    }
    section.append(list);
    if (more) section.append(element("p", `${formatNumber(more)} ${t("search-more")}`, "sheet-foot"));
    return section;
  }

  /** The name of a page that opens it. `region` tells apart the places that name it twice. */
  function nameLink(row, region, className = "wiki-link") {
    const link = button(row.name, () => navigate(() => visit({ page: "catalog", id: row.id })), className);
    link.dataset.page = row.id;
    link.dataset.focus = `${region}:${row.id}`;
    return link;
  }
  const groups = () => groupsOf(state.rows, state.outline?.view);

  /** What the words looked for lead to: the pages by name, then the lines of the bible. */
  function results(card) {
    const { rows, same, by } = findPages(state.rows, state.query);
    const { hits } = state, lines = hits?.entries.length ? searchHits(hits) : null;
    card.append(element("h2", t("search-results")));
    if (same.length > 1) card.append(element("p", t("bible-same-name").replace("%name%", () => state.query.trim()), "sheet-foot"));
    if (rows.length) {
      const list = element("ul", undefined, "bible-directory");
      for (const row of sortFound(rows, same)) {
        const item = overview.entry(row, "found");
        item.append(element("small", [kindName(row.kind), by.has(row.id) && `${t("bible-also")} ${by.get(row.id)}`].filter(Boolean).join(" · "), "muted"));
        list.append(item);
      }
      card.append(list);
    }
    if (lines) card.append(lines);
    if (!rows.length && !lines) {
      const empty = element("p", `${t("no-matching-pages")} `, "world-empty");
      empty.append(control(t("bible-search-clear"), () => visit({ page: "catalog" }), "text-button"));
      if (!scope.until) empty.append(" ", button(t("bible-create-named").replace("%name%", () => state.query.trim()), () => void editWikiPage(null, { name: state.query.trim(), body: "" }), "text-button"));
      card.append(empty);
    }
    if (scope.until) card.append(element("p", t("bible-scope-search"), "sheet-foot"));
  }
  const sortFound = (rows, same) => [...same, ...sortRows(rows.filter(row => !same.includes(row)))];

  function wikiIndex(card) {
    const { rows, group: id, filter } = state;
    card.append(...goneNotice(null));
    if (scope.isGone) { card.append(element("h2", book.title()), lostScope()); return; }
    if (state.query.trim()) return results(card);
    const all = groups(), group = all.find(other => other.id === id);
    const here = book.here()?.document_id;
    const hasHere = Boolean(here && chapterIds().some(chapter => chapter.id === here));
    if (id) {
      card.append(...overview.directory({ title: group ? group.name ?? groupTitle(group.kind) : t("all-pages"), category: group && !group.kind ? group.id : null,
        rows: group ? group.rows : id === "all" ? rows : [], sort: prefs.sort, filter, hasHere, isBounded: Boolean(scope.until),
        change: ({ sort, filter: next = filter }) => { if (sort) keepPrefs({ sort }); void navigate(() => visit({ page: "catalog", group: id, filter: next })).then(() => { if (sort) render(); }); } }));
      return;
    }
    if (!rows.length || !state.outline) {
      card.append(element("h2", book.title()), element("p", t(scope.until ? "bible-nobody-yet" : writer.isAvailable() ? "wiki-empty" : "bible-empty-manual"), "world-empty"));
      if (!scope.until && !rows.length) card.append(button(t("bible-create"), () => void editWikiPage(), "button secondary"));
      for (const group of state.outline ? [] : all) {
        const list = element("ul", undefined, "bible-directory");
        list.append(...group.rows.map(row => overview.entry(row, group.id)));
        card.append(overview.heading(group.name ?? groupTitle(group.kind)), list);
      }
    } else card.append(...overview.home({ title: book.title(), outline: state.outline, groups: all, rows, minor: state.minor, here: hasHere ? here : null, isBounded: Boolean(scope.until) }));
    const decisions = state.decisions.filter(({ status }) => status !== "rejected");
    if (decisions.length) card.append(overview.heading(t("decisions")), recordLinks("decisions", decisions));
    if (state.retired.length) card.append(retiredPages());
  }

  /** The point the author had chosen is not in the book any more. */
  function lostScope() {
    const line = element("p", `${t("bible-scope-lost")} `, "world-empty");
    line.append(button(t("bible-scope-choose"), () => scope.open(), "text-button"));
    return line;
  }
  /** What the chosen point of the book does not show. */
  function withheldPage(card) {
    card.append(element("h2", t("bible-withheld")));
    if (scope.isGone) { card.append(lostScope()); return; }
    const line = element("p", `${t("bible-withheld-help")} `, "world-empty");
    line.append(button(t("bible-scope-choose"), () => scope.open(), "text-button"));
    card.append(line);
  }

  const withMenu = (head, id) => {
    const more = notebook.parts.more(t("bible-page-actions"), openMenu);
    more.dataset.page = id;
    more.dataset.head = "";
    head.append(more);
  };

  /** A page as the story has it at the chosen point. What was written for it knows the whole book. */
  function boundedPage(card, { id, metadata }) {
    const note = element("article", undefined, "wiki-note");
    followNames(note);
    const head = element("div", undefined, "article-head");
    head.append(element("h2", metadata.name));
    withMenu(head, id);
    const box = element("aside", undefined, "article-box");
    box.setAttribute("aria-label", t("page-facts"));
    if (metadata.aliases?.length) box.append(info([[t("aliases"), metadata.aliases.join(", ")]]));
    box.append(element("div", undefined, "article-facts"));
    const author = element("section", undefined, "article-author");
    author.append(element("h3", t("sheet-for-author")), element("div", undefined, "article-lists"));
    note.append(head, element("p", t("bible-scope-page"), "sheet-foot"), box, element("section", undefined, "world-sheet"), author);
    card.append(note);
  }
  /** Names lead to their pages, in the text of the author as in what the story says. */
  function followNames(note) {
    note.addEventListener("click", event => {
      const link = event.target.closest("[data-wiki-page]");
      if (!link) return;
      event.preventDefault();
      void navigate(() => selectRecord(link.dataset.wikiPage));
    });
  }

  function wikiPage(card, record) {
    const note = element("article", undefined, "wiki-note");
    followNames(note);
    const current = sameRevision(record.revision, record.history.at(-1));
    // One that joined another page or was removed can still be read through an old link.
    const isRetired = current && state.retired.some(page => page.id === record.id);
    const head = element("div", undefined, "article-head");
    head.append(element("h2", record.metadata.name));
    if (isRetired) head.append(control(t("page-restore"), () => restorePage(record.id)));
    else if (current) {
      const edit = button(t("edit-page"), () => void editWikiPage(state.wiki));
      edit.dataset.edit = "";
      head.append(element("span", undefined, "article-start"), edit);
      withMenu(head, record.id);
    }
    note.append(...goneNotice(record.id), head);
    if (current && !isRetired) {
      const line = element("p", undefined, "article-writing");
      line.setAttribute("role", "status");
      line.hidden = true;
      note.append(line);
    }
    if (!current) note.append(badge("historical"));

    const body = element("div", undefined, "wiki-prose");
    // The Rust renderer escapes raw HTML and builds links only to recognized catalog IDs.
    body.innerHTML = state.wiki.html;
    const box = element("aside", undefined, "article-box");
    box.setAttribute("aria-label", t("page-facts"));
    if (current) box.append(pictures.figure(record.id, record.metadata.name));
    const fields = Object.entries(record.metadata.properties);
    if (record.metadata.aliases.length) fields.unshift([t("aliases"), aliases(record.metadata.aliases, current)]);
    for (const [locale, forms] of Object.entries(record.metadata.locale_forms)) fields.push([locale, forms.join(", ")]);
    if (fields.length) box.append(info(fields));
    // An earlier version of the page says nothing about the story as it is now.
    if (current) box.append(element("div", undefined, "article-facts"));
    const headings = [...body.querySelectorAll("h1, h2, h3, h4, h5, h6")];
    if (headings.length > 1) {
      const outline = element("ol", undefined, "wiki-outline");
      const shallowest = headings.reduce((minimum, node) => Math.min(minimum, Number(node.tagName[1])), 6);
      for (const header of headings) {
        const row = element("li");
        row.style.setProperty("--heading-depth", String(Number(header.tagName[1]) - shallowest));
        row.append(button(header.textContent, () => header.scrollIntoView({ block: "start" }), "wiki-link"));
        outline.append(row);
      }
      box.append(element("h3", t("outline")), outline);
    }
    note.append(box);
    if (body.childElementCount) note.append(body);
    if (current) note.append(element("section", undefined, "world-sheet"));

    const author = element("section", undefined, "article-author");
    author.append(element("h3", t("sheet-for-author")));
    if (current) author.append(element("div", undefined, "article-lists"));
    const decisions = decisionsAbout(state.decisions, { id: record.id, names: [record.metadata.name, ...record.metadata.aliases] });
    if (decisions.length) author.append(folded(t("decisions"), decisions.length, recordLinks("decisions", decisions), true));
    for (const [key, links] of [["backlinks", state.wiki.backlinks], ["outgoing", state.wiki.outgoing]]) {
      if (!links.length) continue;
      const list = element("ul");
      for (const entry of links) {
        const item = element("li");
        const link = nameLink(entry, key);
        item.append(link);
        list.append(item);
      }
      author.append(folded(t(key), links.length, list));
    }
    const metadata = detail(t("revision-history"), record.markdown);
    metadata.className = "sheet-fold";
    const revisions = history(record);
    if (revisions) metadata.append(revisions);
    if (current) metadata.append(control(t("record-import-revision"), () => proposeEntity({ id: record.id, revision: record.revision })));
    author.append(metadata);
    if (current && !isRetired) {
      const actions = element("div", undefined, "world-actions");
      actions.append(element("span", undefined, "article-again"), control(t("page-same-as"), () => joinPage(record), "text-button"),
        control(t("page-remove"), () => retire(record), "text-button"));
      author.append(actions);
    }
    note.append(author);
    card.append(note);
  }

  /** A list the author opens when they need it. */
  function folded(title, count, list, open = false) {
    const node = element("details", undefined, "sheet-fold");
    node.open = open;
    node.append(element("summary", `${title} (${formatNumber(count)})`), list);
    return node;
  }

  /** The other names of a page. One that belongs to someone else can leave it. */
  function aliases(names, current) {
    const list = element("span", undefined, "world-aliases");
    names.forEach((name, index) => {
      if (index) list.append(", ");
      list.append(name);
      if (!current || !separateName) return;
      const leave = control(t("analysis-separate"), () => separateName(name), "text-button");
      leave.setAttribute("aria-label", `${t("analysis-separate")} « ${name} »`);
      list.append(" ", leave);
    });
    return list;
  }

  function decisionActions(record, actions) {
    const revision = record.version.revision;
    const target = reviewTarget(record, "decisions");
    if (record.active_revision && !sameRevision(revision, record.active_revision)) {
      actions.append(control(t("decision-view-active"), () => selectRecord(record.id, record.active_revision.id)));
    }
    if (record.candidate_revision && !sameRevision(revision, record.candidate_revision)) {
      actions.append(control(t("decision-review"), () => selectRecord(record.id, record.candidate_revision.id), "primary"));
    }
    if (!record.candidate_revision && sameRevision(revision, record.active_revision)) {
      actions.append(control(t("decision-reopen"), async () => {
        const reopened = await request("reopen_decision", { id: record.id, expected: revision });
        await showPage("decisions", reopened.id, reopened.version.revision.id);
      }));
    }
    if (!target) return;
    if (record.version.base) actions.append(button(t("record-review-impact"), () => openImpact({ kind: "decision", decision_id: target.id, revision: target.expected })));
    actions.append(control(t("decision-references"), async () => {
      state.preview = await request("impact", target);
      renderImpact();
      $("world-impact").scrollIntoView({ block: "nearest" });
    }));
    const review = async (disposition) => {
      const messages = {
        approve: [t("decision-approve-title"), t("decision-approve-help"), t("decision-approve")],
        reject: [t("decision-reject-title"), t("decision-reject-help"), t("decision-reject")],
      };
      if (messages[disposition] && !await confirmAction(...messages[disposition])) return;
      const reviewed = await request("review_decision", { ...target, disposition });
      await showPage("decisions", reviewed.id, reviewed.version.revision.id);
    };
    actions.append(control(t("decision-approve"), () => review("approve"), "primary"));
    if (record.status !== "provisional") actions.append(control(t("decision-provisional"), () => review("provisional")));
    actions.append(control(t("reject"), () => review("reject")));
    actions.append(control(t("decision-revise"), async () => {
      const revised = await request("revise_decision", target);
      if (revised) await showPage("decisions", revised.id, revised.version.revision.id);
    }));
  }

  function decisionDetail(card, record) {
    const definition = record.definition;
    const title = firstLine(definition.decision);
    card.append(element("p", t("decision-name"), "eyebrow"));
    heading(card, title.length > 100 ? `${title.slice(0, 99)}…` : title, record.status);
    if (definition.decision.trim() !== title || title.length > 100) card.append(element("p", definition.decision, "world-prose"));
    const scope = definition.scope;
    const scopeText = [label(scope.kind), scope.name ?? scope.locale].filter(Boolean).join(" · ");
    const fields = [[t("decision-scope"), scopeText], [t("decision-visibility"), label(definition.visibility)], [t("record-version"), record.version.revision.id]];
    if (record.active_revision) fields.push([t("decision-active-revision"), record.active_revision.id]);
    if (record.candidate_revision) fields.push([t("decision-open-candidate"), record.candidate_revision.id]);
    if (definition.evidence.length) fields.push([t("record-references"), String(definition.evidence.length)]);
    card.append(info(fields), element("h3", t("decision-rationale")), element("p", definition.rationale, "world-prose"));
    for (const [key, caption] of [["constraints", t("decision-constraints")], ["alternatives", t("decision-alternatives")]]) {
      if (!definition[key].length) continue;
      const items = element("ul");
      for (const text of definition[key]) items.append(element("li", text));
      card.append(element("h3", caption), items);
    }
    card.append(detail(t("decision-json"), record.json));
    const revisions = history(record);
    if (revisions) card.append(revisions);
    const actions = element("div", undefined, "world-actions");
    decisionActions(record, actions);
    if (actions.childElementCount) card.append(actions);
  }

  function impactReferences(area, heading, entries, describe) {
    area.append(element("h3", heading));
    if (!entries.length) {
      area.append(element("p", t("decision-none"), "world-empty"));
      return;
    }
    const list = element("ul", undefined, "world-references");
    for (const entry of entries) {
      const row = element("li", undefined, "world-reference");
      const text = element("span", describe(entry));
      text.title = JSON.stringify(entry.reference ?? entry.pinned_target);
      row.append(text, badge(entry.state));
      list.append(row);
    }
    area.append(list);
  }

  function renderImpact() {
    const area = $("world-impact");
    area.replaceChildren();
    const impact = state.preview;
    area.hidden = !impact;
    if (!impact) return;
    area.append(element("p", t("decision-direct"), "eyebrow"), element("h2", t("impact-preview")));
    const comparison = element("div", undefined, "world-compare");
    for (const [heading, text] of [[t("decision-active"), impact.before?.decision ?? t("decision-no-prior")], [t("decision-candidate"), impact.after.decision]]) {
      const tile = element("div");
      tile.append(element("h3", heading), element("p", text, "world-prose"));
      comparison.append(tile);
    }
    area.append(comparison);
    impactReferences(area, t("decision-evidence"), impact.evidence, ({ side, reference }) =>
      [label(side), t("decision-document", { id: short(reference.document_id) }), t("decision-block", { id: short(reference.block_id) }),
        t("byte-range", reference.byte_range)].join(" · "));
    impactReferences(area, t("decision-dependencies"), impact.dependencies, ({ side, reference }) =>
      `${label(side)} · ${label(reference.kind)} ${short(reference.entity_id ?? reference.decision_id)} · ${t("decision-revision-id", { id: short(reference.revision.id) })}`);
    impactReferences(area, t("decision-dependents"), impact.dependents, (entry) =>
      `${t("decision-name")} ${short(entry.decision_id)} · ${t("decision-revision-id", { id: short(entry.revision.id) })} · ${label(entry.classification)}`);
    area.append(info([
      [t("decision-checked"), String(impact.coverage.active_decisions_checked)],
      [t("decision-references-checked"), String(impact.coverage.manuscript_references_checked)],
      [t("decision-dependencies-checked"), String(impact.coverage.dependency_references_checked)],
    ]));
  }

  /** The way back to what holds the open page. */
  function drawCrumbs() {
    const { page, record, group, query, withheld } = state;
    const nodes = [];
    const step = (text, place) => place ? control(text, () => visit(place)) : element("span", text);
    const all = groups();
    const isHome = page === "catalog" && !record && !group && !query.trim() && !editor.isOpen() && !withheld;
    nodes.push(step(t("bible-overview"), isHome ? null : { page: "catalog" }));
    if (editor.isOpen() && !editor.page) nodes.push(step(t("new-wiki-page")));
    else if (page !== "catalog") {
      const title = t(pages[page].title);
      nodes.push(step(title, record ? { page } : null));
      if (record) nodes.push(step(record.metadata?.name ?? firstLine(record.definition.decision)));
    } else if (record) {
      const own = all.find(other => other.rows.some(({ id }) => id === record.id));
      if (own) nodes.push(step(own.name ?? groupTitle(own.kind), { page: "catalog", group: own.id }));
      nodes.push(step(record.metadata.name));
    } else if (query.trim()) nodes.push(step(t("search-results")));
    else if (group) {
      const own = all.find(({ id }) => id === group);
      nodes.push(step(own ? own.name ?? groupTitle(own.kind) : t("all-pages")));
    }
    nodes.at(-1).setAttribute("aria-current", "page");
    nodes.forEach((node, index) => { if (node.matches("button")) { node.className = ""; node.dataset.focus = `crumb:${index}`; } });
    $("world-crumbs").replaceChildren(...nodes);
    for (const [id, can] of [["world-back", trail.canBack], ["world-forward", trail.canForward]]) {
      $(id).disabled = !can;
      // The window gives every button back once a task ends, but for these.
      $(id).dataset.unavailable = String(!can);
    }
    return isHome;
  }

  function sideRow(row, region) {
    const entry = button(row.name, () => navigate(() => visit({ page: "catalog", id: row.id })), "");
    entry.className = "world-row";
    entry.dataset.page = row.id;
    entry.dataset.focus = `side:${region}:${row.id}`;
    if (state.page === "catalog" && state.record?.id === row.id) entry.setAttribute("aria-current", "page");
    return entry;
  }
  /** A list whose name and arrow do two different things: one shows it all, the other folds it. */
  function sideGroup(key, title, rows, { total = null, run = null } = {}) {
    const box = element("section", undefined, "wiki-nav-group");
    const isFolded = Boolean(prefs.folded?.includes(key));
    const head = element("header");
    const fold = element("button", undefined, "bible-fold");
    fold.type = "button";
    fold.dataset.focus = `side:fold:${key}`;
    fold.setAttribute("aria-expanded", String(!isFolded));
    fold.setAttribute("aria-label", `${t(isFolded ? "bible-unfold" : "bible-fold")} · ${title}`);
    fold.addEventListener("click", () => {
      keepPrefs({ folded: isFolded ? prefs.folded.filter(other => other !== key) : [...prefs.folded ?? [], key] });
      drawSide();
      $("world-list").querySelector(`[data-focus="${CSS.escape(fold.dataset.focus)}"]`)?.focus({ preventScroll: true });
    });
    const name = run ? button(title, run, "") : element("span", title);
    name.className = "bible-group-name";
    if (run) name.dataset.focus = `side:group:${key}`;
    if (run && state.group === key && !state.record) name.setAttribute("aria-current", "page");
    head.append(name);
    if (total !== null) head.append(element("span", formatNumber(total), "world-count"));
    head.append(fold);
    box.append(head);
    const isOpen = row => state.page === "catalog" && row.id === state.record?.id;
    // The open page stays in sight in a folded list.
    for (const row of isFolded ? rows.filter(isOpen) : rows) box.append(sideRow(row, key));
    return box;
  }

  function drawSide() {
    const { page, rows, record, group, query } = state;
    const isBounded = Boolean(scope.until), open = openCount();
    view.toggleAttribute("data-bounded", isBounded);
    $("world-query").value = query;
    $("world-sum").textContent = counted(rows.length, "page");
    const mark = (id, isHere) => isHere ? $(id).setAttribute("aria-current", "page") : $(id).removeAttribute("aria-current");
    mark("world-home", page === "catalog" && !record && !group && !query.trim() && !editor.isOpen());
    mark("world-check", page === "review");
    $("world-check-count").textContent = open ? formatNumber(open) : "";
    $("world-notes-all-count").textContent = notes.count ? formatNumber(notes.count) : "";
    const list = $("world-list"), { scrollTop } = list;
    list.replaceChildren();
    const byId = new Map(rows.map(row => [row.id, row]));
    const known = ids => (ids ?? []).map(id => byId.get(id)).filter(Boolean);
    const favorites = known(state.outline?.view?.favorites);
    if (favorites.length) list.append(sideGroup("favorites", t("bible-favorites"), favorites));
    const recents = known(prefs.recent).filter(row => !favorites.includes(row) && row.id !== record?.id).slice(0, 4);
    if (recents.length) list.append(sideGroup("recent", t("bible-recent"), recents));
    for (const { id, kind, name, rows: entries } of groups()) {
      if (!entries.length && kind) continue;
      const kept = page === "catalog" ? record?.id : null;
      const near = sortRows(mainPages(entries, state.minor, kept).shown).slice(0, NEAR[kind] ?? NEAR_OTHERS);
      const current = entries.find(row => row.id === kept);
      if (current && !near.includes(current)) near.push(current);
      const box = sideGroup(id, name ?? groupTitle(kind), near, { total: entries.length, run: () => navigate(() => visit({ page: "catalog", group: id })) });
      if (!kind) box.querySelector("header").dataset.category = id;
      list.append(box);
    }
    list.scrollTop = scrollTop;
  }

  function render() {
    const { page, record } = state;
    const open = openCount();
    const place = placeOf(state), isSame = place === drawnPlace;
    const held = document.activeElement?.closest?.("#worldbuilding-view [data-focus]")?.dataset.focus;
    drawnPlace = place;
    about.hide();
    strips.close();
    scope.label();
    drawCrumbs();
    drawSide();
    notes.follow(page === "catalog" && record && !record.isBounded && !editor.isOpen() ? { id: record.id, name: record.metadata.name } : null, !scope.until, state.outline?.joined);
    const card = $("world-detail");
    if (editor.isOpen()) {
      $("world-review").hidden = $("world-impact").hidden = true;
      card.hidden = false;
      // What is being written stays as it is when the rest is drawn again.
      if (card.firstChild !== editor.node) {
        card.replaceChildren(editor.node, images.node);
        // The story of the page is not part of its text: it stays in view below.
        if (editor.page) card.append(element("section", undefined, "world-sheet"));
      }
      if (editor.page) drawStory();
      return;
    }
    $("world-review").hidden = page !== "review" || !state.checks;
    card.replaceChildren();
    card.hidden = page === "review" && state.checks > 0 && open === state.checks;
    card.dataset.kind = page === "catalog" && !record ? "index" : "record";
    if (state.withheld) {
      card.hidden = false;
      $("world-review").hidden = true;
      withheldPage(card);
    } else if (page === "review") reviewPage(card);
    else if (page === "catalog") {
      if (record) {
        (record.isBounded ? boundedPage : wikiPage)(card, record);
        drawStory();
      } else wikiIndex(card);
    } else {
      if (record) (page === "decisions" ? decisionDetail : entityDetail)(card, record);
      else {
        card.append(element("h2", t(pages[page].title)));
        if (state[page].length) card.append(recordLinks(page, state[page]));
        else card.append(element("p", t(pages[page].empty), "world-empty"));
      }
    }
    renderImpact();
    if (view.hidden) return;
    // The same page drawn again stays where it was, with the focus where it was.
    if (isSame && !landing) scroll.scrollTop = top;
    if (held && isSame && !document.activeElement?.closest?.("#worldbuilding-view")) view.querySelector(`[data-focus="${CSS.escape(held)}"]`)?.focus({ preventScroll: true });
  }

  /** Says what a page is while the pointer, or the focus, rests on its name. It holds nothing to
      click, so that no card opens another. */
  const about = (() => {
    let card, timer, shown = null;
    const nameOf = node => node?.closest?.("#world-detail [data-wiki-page], #world-detail .wiki-link[data-page]:not(.bible-entry > *)");
    function hide() {
      clearTimeout(timer);
      shown?.removeAttribute("aria-describedby");
      shown = null;
      if (card?.matches(":popover-open")) card.hidePopover();
    }
    function show(link) {
      const row = state.rows.find(({ id }) => id === (link.dataset.wikiPage ?? link.dataset.page));
      if (!row || !link.isConnected) return;
      if (!card) {
        card = element("div", undefined, "bible-tip bible-about");
        card.id = "bible-about";
        card.setAttribute("role", "tooltip");
        card.popover = "manual";
        document.body.append(card);
      }
      const counts = row.mentions ? t(row.chapters === 1 ? "bible-strip-mentions-one" : "bible-strip-mentions").replace("%count%", formatNumber(row.chapters)).replace("%total%", formatNumber(chapterIds().length)) : "";
      card.replaceChildren(element("strong", row.name), element("small", [kindName(row.kind), counts].filter(Boolean).join(" · "), "muted"), ...row.line ? [element("p", row.line)] : []);
      card.showPopover();
      const box = link.getBoundingClientRect();
      card.style.left = `${Math.max(8, Math.min(box.left, innerWidth - card.offsetWidth - 8))}px`;
      card.style.top = `${box.bottom + card.offsetHeight + 12 < innerHeight ? box.bottom + 6 : box.top - card.offsetHeight - 6}px`;
      link.setAttribute("aria-describedby", card.id);
      shown = link;
    }
    const point = event => {
      const link = nameOf(event.target);
      if (link === shown) return;
      hide();
      if (link) timer = setTimeout(() => show(link), ABOUT_DELAY);
    };
    view.addEventListener("pointerover", event => { if (event.pointerType !== "touch") point(event); });
    view.addEventListener("pointerleave", hide);
    view.addEventListener("focusin", event => { if (event.target.matches(":focus-visible")) point(event); else hide(); });
    view.addEventListener("pointerdown", hide);
    document.addEventListener("scroll", hide, true);
    document.addEventListener("keydown", event => {
      if (event.key !== "Escape" || !shown) return;
      event.preventDefault();
      event.stopPropagation();
      hide();
    }, true);
    return { hide };
  })();

  /** Arranges the pages. Their text and what the story says of them stay as they are. */
  async function arrange(changes, undo = null, said = "") {
    await request("arrange_bible", { changes });
    Object.assign(state, await readOutline());
    render();
    if (undo) offer(said, t("cancel"), () => void navigate(() => arrange(undo)));
  }

  /** Asks under which category a page shows, with a new one if need be. */
  async function classify(row) {
    const { categories = [], members = {} } = state.outline.view;
    const content = element("div", undefined, "world-join");
    const pick = element("select"), name = element("input");
    pick.id = "bible-category";
    const caption = element("label", t("bible-category"));
    caption.htmlFor = pick.id;
    pick.append(new Option(groupTitle(row.kind), ""), ...categories.map(({ id, name }) => new Option(name, id, false, members[row.id] === id)), new Option(t("bible-category-new"), "new"));
    if (!categories.length) pick.value = "new";
    name.maxLength = 60;
    name.setAttribute("aria-label", t("bible-category-name"));
    name.placeholder = t("bible-category-name");
    const show = () => { name.hidden = pick.value !== "new"; };
    pick.addEventListener("change", () => { show(); if (!name.hidden) name.focus(); });
    show();
    content.append(element("p", t("bible-category-help")), caption, pick, name);
    if (!await confirmAction(`${t("bible-classify-title")} « ${row.name} »`, content, t("bible-classify-confirm"))) return;
    const before = members[row.id] ?? null;
    let category = pick.value || null;
    const changes = [];
    if (category === "new") {
      if (!name.value.trim()) return;
      category = crypto.randomUUID();
      changes.push({ change: "add_category", id: category, name: name.value.trim() });
    }
    if (category === before) return;
    await arrange([...changes, { change: "classify", page: row.id, category }],
      [{ change: "classify", page: row.id, category: before }, ...changes.length ? [{ change: "remove_category", id: category }] : []], t("bible-classified"));
  }
  async function renameCategory({ id, name }) {
    const field = element("input");
    field.value = name;
    field.maxLength = 60;
    field.setAttribute("aria-label", t("bible-category-name"));
    if (!await confirmAction(t("bible-category-rename"), field, t("bible-category-rename-confirm")) || field.value.trim() === name) return;
    await arrange([{ change: "rename_category", id, name: field.value }], [{ change: "rename_category", id, name }], t("bible-category-renamed"));
  }
  /** Its pages first get another place. Nothing of them is deleted. */
  async function removeCategory({ id, name }) {
    const { categories, members = {} } = state.outline.view;
    const pagesIn = Object.keys(members).filter(page => members[page] === id);
    const content = element("div", undefined, "world-join");
    const pick = element("select");
    pick.id = "bible-category";
    pick.append(new Option(t("bible-category-apart"), ""), ...categories.filter(other => other.id !== id).map(other => new Option(other.name, other.id)));
    if (pagesIn.length) {
      const caption = element("label", t("bible-category-move"));
      caption.htmlFor = pick.id;
      content.append(element("p", t("bible-category-has").replace("%count%", formatNumber(pagesIn.length))), caption, pick);
    } else content.append(element("p", t("bible-category-none")));
    if (!await confirmAction(`${t("bible-category-delete")} « ${name} »`, content, t("bible-category-delete-confirm"))) return;
    const change = { change: "remove_category", id, ...pick.value ? { into: pick.value } : { apart: true } };
    const undo = [{ change: "add_category", id, name }, ...pagesIn.map(page => ({ change: "classify", page, category: id }))];
    if (state.group === id) await visit({ page: "catalog" });
    await arrange([change], undo, t("bible-category-deleted"));
  }

  /** What can be done with what was right-clicked, or with the page whose menu is open. */
  function commands(target) {
    const command = (key, run, disabled = false) => ({ label: t(key), run: () => navigate(run), disabled });
    const { outline } = state, arrangement = outline?.view, isBounded = Boolean(scope.until);
    const id = target.closest("[data-page]")?.dataset.page;
    const row = state.rows.find(other => other.id === id);
    if (row) {
      const isOpen = state.page === "catalog" && state.record?.id === id;
      const items = isOpen ? [] : [command("bible-open", () => visit({ page: "catalog", id }))];
      if (isOpen && ["character", "location", "object", "institution"].includes(row.kind)) items.push({ label: t("bible-compare"), run: () => compare.open(row) });
      if (isBounded) return items;
      items.push({ label: t("bible-note-add"), run: () => notebook.addAbout(row) });
      if (!arrangement) return items;
      const { pins = [], favorites = [] } = arrangement, at = pins.indexOf(id);
      const isFavorite = favorites.includes(id), isFirst = outline.featured.some(card => card.id === id);
      const pin = at => ({ change: "pin", page: id, ...at === undefined ? {} : { at } });
      items.push({},
        at < 0 ? command("bible-pin", () => arrange([pin()], [{ change: "unpin", page: id }], t("bible-pinned-done")))
          : command("bible-unpin", () => arrange([{ change: "unpin", page: id }], [pin(at)], t("bible-unpinned"))),
        ...at < 0 ? [] : [command("bible-pin-earlier", () => arrange([pin(at - 1)]), at === 0), command("bible-pin-later", () => arrange([pin(at + 1)]), at === pins.length - 1)],
        ...isFirst && at < 0 ? [command("bible-hide", () => arrange([{ change: "hide", page: id }], [pin(), { change: "unpin", page: id }], t("bible-hidden")))] : [],
        command(isFavorite ? "bible-favorite-remove" : "bible-favorite-add", () => arrange([{ change: "favorite", page: id, favorite: !isFavorite }])),
        { label: t("bible-classify"), run: () => navigate(() => classify(row)) });
      return items;
    }
    if (isBounded || !arrangement) return [];
    const category = arrangement.categories?.find(other => other.id === target.closest("[data-category]")?.dataset.category);
    if (category) return [command("bible-category-rename", () => renameCategory(category)), command("bible-category-delete", () => removeCategory(category))];
    if (target.closest("[data-featured]") && (arrangement.pins?.length || arrangement.hidden?.length)) {
      const { pins = [], hidden = [] } = arrangement;
      return [command("bible-reset", () => arrange([{ change: "reset_featured" }], [...hidden.map(page => ({ change: "hide", page })), ...pins.map(page => ({ change: "pin", page }))], t("bible-reset-done")))];
    }
    return [];
  }

  $("world-detail").addEventListener("paste", event => images?.paste(event));

  for (const menu of view.querySelectorAll(".world-menu")) {
    const closeMenu = () => { menu.open = false; };
    menu.addEventListener("click", event => { if (event.target.closest(".world-menu-items button")) closeMenu(); });
    document.addEventListener("pointerdown", event => { if (menu.open && !menu.contains(event.target)) closeMenu(); });
    menu.addEventListener("focusout", event => { if (event.relatedTarget && !menu.contains(event.relatedTarget)) closeMenu(); });
    menu.addEventListener("keydown", event => {
      if (event.key !== "Escape" || !menu.open) return;
      event.preventDefault();
      event.stopPropagation();
      closeMenu();
      menu.querySelector("summary").focus();
    });
  }

  const search = $("world-query");
  $("world-search").addEventListener("submit", (event) => {
    event.preventDefault();
    void navigate(() => visit({ page: "catalog", query: search.value }));
  });
  // The cross of the field gives the overview back.
  search.addEventListener("search", () => { if (!search.value && state.query) void navigate(() => visit({ page: "catalog" })); });
  $("world-home").addEventListener("click", () => navigate(() => visit({ page: "catalog" })));
  $("world-check").addEventListener("click", () => navigate(() => visit({ page: "review" })));
  $("world-notes-all").addEventListener("click", () => notes.showAll());
  $("world-back").addEventListener("click", () => navigate(() => retrace("back")));
  $("world-forward").addEventListener("click", () => navigate(() => retrace("forward")));
  const drawer = open => {
    view.toggleAttribute("data-drawer", open);
    $("world-drawer").setAttribute("aria-expanded", String(open));
  };
  $("world-drawer").addEventListener("click", () => { drawer(!view.hasAttribute("data-drawer")); if (view.hasAttribute("data-drawer")) search.focus(); });
  view.addEventListener("click", event => { if (view.hasAttribute("data-drawer") && !event.target.closest("#world-drawer, #world-search, .bible-fold")) drawer(false); });
  view.addEventListener("keydown", event => {
    if (event.isComposing || event.defaultPrevented) return;
    if (event.key === "Escape" && view.hasAttribute("data-drawer")) { drawer(false); $("world-drawer").focus(); return; }
    const way = event.altKey && !event.ctrlKey && !event.shiftKey && { ArrowLeft: "back", ArrowRight: "forward" }[event.key];
    if (!way || editor.isOpen() || event.target.matches("input:not([type=radio]), textarea, select")) return;
    event.preventDefault();
    void navigate(() => retrace(way));
  });
  $("world-propose").addEventListener("click", () => void editWikiPage());
  $("world-candidates").addEventListener("click", () => navigate(() => visit({ page: "candidates" })));
  $("world-decisions").addEventListener("click", () => navigate(() => visit({ page: "decisions" })));
  $("world-import").addEventListener("click", () => action(() => proposeEntity()));
  $("world-decide").addEventListener("click", () => action(proposeDecision));
  $("world-changes").addEventListener("click", () => openImpact());
  $("world-export").addEventListener("click", () => action(exportWiki));

  /** Reads everything again, and stays on the open page. */
  const reload = async () => {
    if (editor.isOpen()) {
      await readLists();
      render();
      return;
    }
    const { isOld, old, ...place } = placeNow();
    if (!await open({ ...place, revision: isOld ? old : place.revision }, true)) return;
    landing = { top: place.top, focus: place.focus, isBack: true, isSettled: false };
    render();
  };
  $("world-reload").addEventListener("click", () => navigate(reload));
  return {
    reload, showWriting, commands,
    /** The bible is on screen again: it is as the author left it. */
    arrive: land,
    /** What the analysis says of itself in a few words, which open the rest. */
    setStatus(status) {
      const box = $("world-status"), summary = box.querySelector("summary");
      box.toggleAttribute("data-silent", !status);
      if (!status) { box.open = false; return; }
      box.dataset.state = status.id;
      const key = `bible-status-${status.id}${status.id === "stale" && status.count === 1 ? "-one" : ""}`;
      summary.textContent = t(key).replace("%count%", formatNumber(status.count ?? 0)).replace("%total%", formatNumber(status.total ?? 0));
    },
    /** Whether this page is in view, and not being edited. */
    isShown: id => state.page === "catalog" && state.record?.id === id && !state.record.isBounded && !editor.isOpen(),
    exportWiki,
    canLeave,
    isEditing: editor.isOpen,
    isEditingPage: id => editor.isOpen() && editor.page?.entry.id === id,
    save: editor.submit,
    showReview: () => showPage("review"),
    /** How many answers the analysis is waiting for, and the pages the book says little about. */
    setChecks(count, minor = []) {
      if (count === state.checks && minor.length === state.minor.size && minor.every(id => state.minor.has(id))) return;
      state.checks = count;
      state.minor = new Set(minor);
      if (!view.hidden || state.outline) render();
    },
    /** Shows the pages another part of Plume has just changed, and stays on the open one. */
    async refresh() {
      const { page, record } = state;
      if (!await readLists()) return;
      if (record?.isBounded) { await reload(); return; }
      if (page === "catalog" && record && sameRevision(record.revision, record.history.at(-1))) {
        const asked = turn;
        const wiki = await request("wiki_page", { id: record.id, revision: null });
        // The author may have opened another page meanwhile.
        if (asked !== turn) return;
        Object.assign(state, { wiki, record: wiki.entry });
        story.id = null;
      }
      render();
    },
    /** Reads the story of the open page again, and leaves the page where it is. */
    refreshStory: () => { if (state.page === "catalog" && state.record) return readStory(); },
    openPage: id => visit({ page: "catalog", id }),
    /** Starts a page with a text from elsewhere. Nothing is saved before the author says so. */
    compose: written => editWikiPage(null, written),
    /** Opens one decision, as proposed from a council finding. */
    showDecision: (id, revision) => showPage("decisions", id, revision.id),
    refreshLabels: render,
    reset() {
      turn += 1;
      closeEditor();
      strips.close();
      about.hide();
      compare.close();
      trail.clear();
      Object.assign(story, { id: null, data: null });
      gone = landing = focused = null;
      top = 0;
      drawnPlace = "";
      prefs = everyPref()[book.project()] ?? {};
      Object.assign(state, fresh());
      scope.load();
      render();
    },
  };
}
