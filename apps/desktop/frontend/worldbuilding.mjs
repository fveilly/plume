import { formatNumber, named, t } from "./localization.mjs";
import { predicateName } from "./knowledge.mjs";
import { createPageEditor, sameWords } from "./page-editor.mjs";
import { createPageImages } from "./page-images.mjs";
import { createStoryEditor } from "./sheet-edit.mjs";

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

export function createWorldbuilding({ request, action, confirmAction, element, button, detail, openImpact, exportWiki, separateName, readSheet, drawSheet, drawArticle, correctStory, story: passagesOf, pagesChanged, format, searchBible, passageLink, writer, copy, imageStyle }) {
  const $ = (id) => document.getElementById(id);
  const state = { page: "catalog", query: "", rows: [], candidates: [], decisions: [], retired: [], hits: null, checks: 0, record: null, wiki: null, back: [], collapsed: new Set(), minor: new Set(), whole: new Set(), preview: null };
  /** What the story says about the open page. It arrives after the page. */
  const story = { id: null, data: null, ready: null };
  /** The page last taken away: `{ id, name, joined, shown }`, with the page open right after. */
  let gone = null;
  /** The lines of the story being corrected with the page. */
  let lines = null;
  const pictures = createPageImages({ element, button, request, action, copy, style: imageStyle });
  /** The images being changed with the page. */
  let images = null;

  const read = (page, id, revision) => request(pages[page].read, { id, revision });

  async function showPage(page, id, revision, query = state.query) {
    if (!await canLeave()) return;
    closeEditor();
    story.id = null;
    await readLists(query);
    const view = id ? await read(page, id, revision) : null;
    Object.assign(state, { page, record: view?.entry ?? view, wiki: page === "catalog" ? view : null, query, back: [], preview: null });
    render();
  }

  /** The page is readable before the whole story has been read. */
  async function readStory() {
    const { id } = state.record;
    Object.assign(story, { id, data: null });
    const data = await readSheet(id).catch(() => null);
    if (story.id !== id || state.record?.id !== id || !data) return;
    story.data = data;
    showStory();
  }

  function showStory() {
    const page = $("world-detail");
    const box = page.querySelector(".world-sheet");
    if (!box || !story.data || story.id !== state.record?.id) return;
    const draw = () => {
      if (lines) return box.replaceChildren(...drawSheet(story.data, story.id, lines));
      const { box: facts, body, author } = drawArticle(story.data, story.id, state.record.metadata);
      page.querySelector(".article-facts").replaceChildren(...facts);
      page.querySelector(".article-lists").replaceChildren(...author);
      box.replaceChildren(...body);
      showWriting();
    };
    // The field the author is in stays as it is until they leave it.
    if (lines) lines.whenIdle(() => { if (box.isConnected && lines && story.data) draw(); });
    else draw();
  }

  /** What can be done with the text of the open page, or how far the model is. */
  function showWriting() {
    const page = $("world-detail");
    const line = page.querySelector(".article-writing");
    if (!line || !writer.isAvailable()) return;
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

  /** The pages stay in the side list whatever is open. */
  async function readLists(query = state.query) {
    const [rows, candidates, decisions, retired, hits] = await Promise.all([
      request("list_entities", { query: query.trim() || null }), request("list_candidates"), request("list_decisions"), request("list_retired_pages"),
      // Words too short to look for find no line, and the names still answer.
      query.trim() ? searchBible(query.trim()).catch(() => null) : null]);
    Object.assign(state, { rows, candidates, decisions, retired, hits });
  }

  const openCount = () => {
    const { candidates, decisions } = openProposals(state);
    return state.checks + candidates.length + decisions.length;
  };

  async function selectRecord(id, revision = null, remember = true) {
    if (!await canLeave()) return;
    closeEditor();
    const view = await read(state.page, id, revision);
    if (state.page === "catalog") {
      if (remember && state.record && state.record.id !== id) state.back.push({ id: state.record.id, revision: state.record.revision.id });
      state.wiki = view;
    }
    state.record = view.entry ?? view;
    state.preview = null;
    render();
  }

  const control = (text, work, kind) => button(text, () => action(work), kind);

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
    pick.addEventListener("change", () => action(() => selectRecord(record.id, pick.value)));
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

  const allPages = () => control(t("all-pages"), () => showPage("catalog", null, null, ""), "wiki-link");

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

  /** A way back to the pages from the records behind them. */
  function crumbs(card, page) {
    const trail = element("nav", undefined, "wiki-crumbs");
    trail.setAttribute("aria-label", t("page-trail"));
    trail.append(allPages(), control(t(pages[page].title), () => showPage(page), "wiki-link"));
    card.append(trail);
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

  function categories(rows) {
    const groups = new Map();
    for (const row of rows) {
      if (!groups.has(row.kind)) groups.set(row.kind, []);
      groups.get(row.kind).push(row);
    }
    return [...groups].sort(([left], [right]) => left.localeCompare(right));
  }

  /** The lines of the bible that have the words looked for, each with its page and its passage. */
  function searchHits({ entries, more, every_word }) {
    const section = element("section", undefined, "world-hits");
    section.append(element("h3", t("search-in-bible")));
    if (!every_word) section.append(element("p", t("search-close-words"), "sheet-foot"));
    const list = element("ul");
    for (const { page, name, predicate, text, source, outdated } of entries) {
      const item = element("li");
      if (page) item.append(control(name, () => selectRecord(page), "wiki-link"), predicate ? ` · ${predicateName(predicate)} : ` : " · ");
      item.append(source ? passageLink(text, source) : element("span", text));
      if (outdated) item.append(" ", element("small", t("analysis-outdated"), "muted"));
      list.append(item);
    }
    section.append(list);
    if (more) section.append(element("p", `${formatNumber(more)} ${t("search-more")}`, "sheet-foot"));
    return section;
  }

  /** The pages of a kind, with a button for those the book says little about. A search and an
      unfolded kind show everything. */
  function pagesOf(category, rows, kept = null) {
    const { shown, more } = mainPages(rows, state.minor, kept);
    if (!more || state.query.trim()) return { shown: rows, toggle: null };
    const isWhole = state.whole.has(category);
    const toggle = button(isWhole ? t("minor-pages-less") : `+ ${formatNumber(more)} ${t("minor-pages-more")}`, () => {
      if (isWhole) state.whole.delete(category);
      else state.whole.add(category);
      const place = toggle.closest("#world-list") ? "#world-list" : "#world-detail";
      render();
      document.querySelector(`${place} [data-fold="${CSS.escape(category)}"]`)?.focus();
    }, "text-button wiki-minor");
    toggle.title = t("minor-pages-help");
    toggle.dataset.fold = category;
    toggle.setAttribute("aria-expanded", String(isWhole));
    return { shown: isWhole ? rows : shown, toggle };
  }

  function wikiIndex(card, rows) {
    const hits = state.query.trim() && state.hits?.entries.length ? searchHits(state.hits) : null;
    card.append(...goneNotice(null));
    card.append(element("h2", t(state.query.trim() ? "search-results" : "all-pages")));
    if (!rows.length && hits) { card.append(hits); return; }
    if (!rows.length) {
      card.append(element("p", t(state.query.trim() ? "no-matching-pages" : "wiki-empty"), "world-empty"));
      if (state.retired.length && !state.query.trim()) card.append(retiredPages());
      return;
    }
    const index = element("div", undefined, "wiki-index");
    for (const [category, entries] of categories(rows)) {
      const group = element("section");
      group.append(element("h3", kindName(category)));
      const list = element("ul");
      const { shown, toggle } = pagesOf(category, entries);
      for (const row of shown) {
        const item = element("li");
        item.append(control(row.name, () => selectRecord(row.id), "wiki-link"));
        list.append(item);
      }
      group.append(list);
      if (toggle) group.append(toggle);
      index.append(group);
    }
    card.append(index);
    if (hits) card.append(hits);
    const decisions = state.query.trim() ? [] : state.decisions.filter(({ status }) => status !== "rejected");
    if (decisions.length) card.append(element("h3", t("decisions")), recordLinks("decisions", decisions));
    if (state.retired.length && !state.query.trim()) card.append(retiredPages());
  }

  function wikiPage(card, record) {
    const crumbs = element("nav", undefined, "wiki-crumbs");
    crumbs.setAttribute("aria-label", t("page-trail"));
    crumbs.append(allPages());
    if (state.back.length) crumbs.append(control(t("previous-page"), async () => {
      const previous = state.back.at(-1);
      await selectRecord(previous.id, previous.revision, false);
      state.back.pop();
      render();
    }, "wiki-link"));
    crumbs.append(element("span", kindName(record.metadata.kind)));
    const note = element("article", undefined, "wiki-note");
    // Names lead to their pages, in the text of the author as in what the story says.
    note.addEventListener("click", event => {
      const link = event.target.closest("[data-wiki-page]");
      if (!link) return;
      event.preventDefault();
      void action(() => selectRecord(link.dataset.wikiPage));
    });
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
    }
    note.append(crumbs, ...goneNotice(record.id), head);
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
        const link = control(entry.name, () => selectRecord(entry.id), "wiki-link");
        link.title = kindName(entry.kind);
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

  function render() {
    const { page, rows, record } = state;
    $("world-section").textContent = t(pages[page].title);
    $("world-query").value = state.query;
    const list = $("world-list");
    list.replaceChildren();
    const open = openCount();
    if (open || page === "review") {
      const check = element("button", undefined, "world-row");
      check.type = "button";
      check.dataset.check = "";
      if (page === "review") check.setAttribute("aria-current", "true");
      check.append(element("span", t("world-review"), "world-row-title"), element("span", formatNumber(open), "world-count"));
      check.addEventListener("click", () => action(() => showPage("review")));
      list.append(check);
    }
    for (const [category, entries] of categories(rows)) {
      const isOpen = row => page === "catalog" && row.id === record?.id;
      const group = element("details", undefined, "wiki-nav-group");
      group.open = !state.collapsed.has(category) || entries.some(isOpen);
      group.append(element("summary", kindName(category)));
      group.addEventListener("toggle", () => {
        if (!group.isConnected) return;
        if (group.open) state.collapsed.delete(category);
        else state.collapsed.add(category);
      });
      const { shown, toggle } = pagesOf(category, entries, page === "catalog" ? record?.id : null);
      for (const row of shown) {
        const entry = element("button", undefined, "world-row");
        entry.type = "button";
        if (isOpen(row)) entry.setAttribute("aria-current", "true");
        entry.append(element("span", row.name, "world-row-title"));
        entry.addEventListener("click", () => action(() => page === "catalog" ? selectRecord(row.id) : showPage("catalog", row.id)));
        group.append(entry);
      }
      if (toggle) group.append(toggle);
      list.append(group);
    }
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
    if (page === "review") reviewPage(card);
    else if (page === "catalog") {
      if (record) {
        wikiPage(card, record);
        drawStory();
      } else wikiIndex(card, rows);
    } else {
      crumbs(card, page);
      if (record) (page === "decisions" ? decisionDetail : entityDetail)(card, record);
      else {
        card.append(element("h2", t(pages[page].title)));
        if (state[page].length) card.append(recordLinks(page, state[page]));
        else card.append(element("p", t(pages[page].empty), "world-empty"));
      }
    }
    renderImpact();
  }

  $("world-detail").addEventListener("paste", event => images?.paste(event));

  const menu = $("world-advanced");
  const closeMenu = () => { menu.open = false; };
  menu.addEventListener("click", event => { if (event.target.closest(".world-menu-items button")) closeMenu(); });
  document.addEventListener("pointerdown", event => { if (menu.open && !menu.contains(event.target)) closeMenu(); });
  menu.addEventListener("keydown", event => {
    if (event.key !== "Escape" || !menu.open) return;
    event.preventDefault();
    closeMenu();
    menu.querySelector("summary").focus();
  });

  $("world-search").addEventListener("submit", (event) => {
    event.preventDefault();
    void action(() => showPage("catalog", null, null, $("world-query").value));
  });
  $("world-propose").addEventListener("click", () => void editWikiPage());
  $("world-candidates").addEventListener("click", () => action(() => showPage("candidates")));
  $("world-decisions").addEventListener("click", () => action(() => showPage("decisions")));
  $("world-import").addEventListener("click", () => action(() => proposeEntity()));
  $("world-decide").addEventListener("click", () => action(proposeDecision));
  $("world-changes").addEventListener("click", () => openImpact());
  $("world-export").addEventListener("click", () => action(exportWiki));

  const reload = async () => {
    if (!editor.isOpen()) return showPage(state.page, state.record?.id, revisionOf(state.record)?.id);
    await readLists();
    render();
  };
  $("world-reload").addEventListener("click", () => action(reload));
  return {
    reload, showWriting,
    /** Whether this page is in view, and not being edited. */
    isShown: id => state.page === "catalog" && state.record?.id === id && !editor.isOpen(),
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
      render();
    },
    /** Shows the pages another part of Plume has just changed, and stays on the open one. */
    async refresh() {
      const { page, record } = state;
      const latest = page !== "catalog" || !record || sameRevision(record.revision, record.history.at(-1));
      await readLists();
      if (page === "catalog" && record && latest) {
        const view = await request("wiki_page", { id: record.id, revision: null });
        // The author may have opened another page meanwhile.
        if (state.record?.id === record.id) Object.assign(state, { wiki: view, record: view.entry });
        story.id = null;
      }
      render();
    },
    /** Reads the story of the open page again, and leaves the page where it is. */
    refreshStory: () => { if (state.page === "catalog" && state.record) return readStory(); },
    openPage: id => showPage("catalog", id, null, ""),
    /** Starts a page with a text from elsewhere. Nothing is saved before the author says so. */
    compose: written => editWikiPage(null, written),
    /** Opens one decision, as proposed from a council finding. */
    showDecision: (id, revision) => showPage("decisions", id, revision.id),
    refreshLabels: render,
    reset(projectName) {
      $("world-project").textContent = projectName ?? "";
      closeEditor();
      Object.assign(story, { id: null, data: null });
      gone = null;
      Object.assign(state, { page: "catalog", query: "", rows: [], candidates: [], decisions: [], retired: [], hits: null, checks: 0, record: null, wiki: null, back: [], collapsed: new Set(), minor: new Set(), whole: new Set(), preview: null });
      render();
    },
  };
}
