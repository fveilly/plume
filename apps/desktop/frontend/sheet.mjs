import { formatNumber, t } from "./localization.mjs";
import { knowledgeValueLabel, predicateName } from "./knowledge.mjs";
import { storylineChange } from "./storyline.mjs";
import { createPassagePreview } from "./passage-preview.mjs";
import { historyParts, linkNames, plainTitle, presence, relationsOf } from "./article.mjs";

const label = key => t(`sheet-${key}`);
const upper = text => text[0].toUpperCase() + text.slice(1);
/** What an author looks for first. Everything else follows. */
const ORDER = ["place", "holder", "condition", "role", "relationship"];
/** A page with more events than this shows its chapters folded. */
const OPEN_EVENTS = 20;
/** What tells the look and the character. The article gives it a section of its own. */
const PORTRAIT = ["looks", "temper"];
/** The sentences of a part, paragraph by paragraph as the author wrote them. */
export function paragraphsOf({ text, sentences }) {
  const paragraphs = [[]];
  let at = 0;
  for (const sentence of sentences) {
    const start = Math.max(at, text.indexOf(sentence.text, at));
    if (/\n\s*\n/u.test(text.slice(at, start)) && paragraphs.at(-1).length) paragraphs.push([]);
    at = start + sentence.text.length;
    // Words with no passage of their own may hold several paragraphs.
    sentence.text.split(/\n\s*\n/u).forEach((text, index) => {
      if (index) paragraphs.push([]);
      paragraphs.at(-1).push({ ...sentence, text });
    });
  }
  return paragraphs;
}

/** The caret can cross several scenes on its way. */
const FOLLOW_MS = 250;

/** What someone or something is, one line for each kind of trait. */
export function traitLines(traits = []) {
  const lines = new Map();
  for (const row of traits) {
    if (!lines.has(row.predicate)) lines.set(row.predicate, { name: upper(predicateName(row.predicate)), items: [] });
    lines.get(row.predicate).items.push({ text: row.value.text, id: row.id, also: row.also ?? [] });
  }
  return [...lines.values()];
}

const isPage = (value, id) => value.kind === "entity" && value.entity.entity_id === id;

const withoutName = (text, id, names) => text.startsWith(`${names[id]} · `) ? text.slice(names[id].length + 3) : text;

/** What stands, one line for each kind of thing. What the person knows and believes is apart. */
export function standingLines(standing, id, names) {
  const nameOf = page => names[page] ?? page.slice(0, 8);
  const textOf = value => value.kind === "entity" ? nameOf(value.entity.entity_id) : knowledgeValueLabel(value);
  const lines = new Map();
  const knows = [];
  const believes = [];
  for (const row of standing) {
    const { id: change, subject_id, predicate, argument_key, value, believed_by, since } = row;
    if (believed_by) {
      // What someone takes for true about themselves needs no name.
      believes.push({ text: subject_id === id && predicate === "knowledge" ? textOf(value) : storylineChange({ ...row, believed_by: null }, names), since, change });
    } else if (predicate === "knowledge" && subject_id === id) {
      knows.push({ text: textOf(value), since, change });
    } else {
      const own = subject_id === id;
      const key = `${own ? "own" : "of"}|${predicate}|${own && argument_key !== value.text ? argument_key ?? "" : ""}`;
      if (!lines.has(key)) lines.set(key, { predicate, own, argument: own && argument_key !== value.text ? argument_key : null, items: [] });
      lines.get(key).items.push({ text: own ? textOf(value) : nameOf(subject_id), since, change });
    }
  }
  const rank = ({ predicate, own }) => (ORDER.includes(predicate) ? ORDER.indexOf(predicate) : ORDER.length) + (own ? 0 : 0.5);
  const reverse = { place: "here", holder: "holds", relationship: "linked" };
  return {
    lines: [...lines.values()].sort((a, b) => rank(a) - rank(b)).map(({ predicate, own, argument, items }) => ({
      predicate, name: upper(!own && reverse[predicate] ? label(reverse[predicate]) : [predicateName(predicate), argument].filter(Boolean).join(" · ")), items })),
    knows, believes,
  };
}

/** The stays at a place, the people who came first at the top. */
export function visitors(stays = []) {
  const people = new Map();
  for (const stay of stays) {
    if (!people.has(stay.who)) people.set(stay.who, []);
    people.get(stay.who).push(stay);
  }
  return [...people];
}

/** The events of a page, one group for each stretch of the story told in one chapter. */
export function eventGroups(sheet) {
  const groups = [];
  for (const event of sheet.events) {
    const { placed } = event;
    const chapter = placed ? sheet.passages[event.id]?.source?.document_id ?? null : null;
    const last = groups.at(-1);
    if (last && last.placed === placed && last.chapter === chapter) last.events.push(event);
    else groups.push({ placed, chapter, events: [event] });
  }
  return groups;
}

/**
 * Draws sheets on a page of the Story Bible and beside the manuscript. Reading one changes
 * nothing: the author corrects and removes lines while they write the page.
 */
export function createSheet({ element, jump, notify, chapterTitle, call, chapters = () => [], shortTitle = chapterTitle, bookOf = () => null }) {
  /** The chapters and lists of a page left open. */
  const folds = new Map();

  function remember(node, key, open) {
    node.open = folds.get(key) ?? open;
    node.addEventListener("toggle", () => { if (node.isConnected) folds.set(key, node.open); });
  }

  function passageLink(text, id, passages, className = "sheet-link") {
    const { title, source } = passages[id] ?? {};
    if (!source) {
      const plain = element("span", text);
      if (title && title !== text) plain.title = title;
      return plain;
    }
    const link = element("button", text, className);
    link.type = "button";
    link.title = title === text ? t("timeline-go") : `${title} · ${t("timeline-go")}`;
    link.addEventListener("click", () => void jump(source).catch(notify));
    return link;
  }

  const preview = createPassagePreview({ element, notify, chapterTitle, jump: source => jump(source), read: sources => call("passage_texts", { sources }) });

  /** A line that leads to its passage, or that the author corrects while they write the page. */
  function line(text, since, change, tell, { passages, edit }) {
    return edit ? edit.value(change, text, tell, passages) : passageLink(text, since, passages);
  }

  function fold(name, items, tell, data, title = label(name)) {
    const box = element("details", undefined, "sheet-fold");
    box.dataset.fold = name;
    box.append(element("summary", `${title} (${formatNumber(items.length)})`));
    const list = element("ul");
    for (const { text, since, change } of items) {
      const item = element("li");
      item.append(line(text, since, change, tell, data));
      list.append(item);
    }
    box.append(list);
    return box;
  }

  function drawTraits(traits, data) {
    const list = element("dl", undefined, "sheet-lines sheet-traits");
    for (const { name, items } of traitLines(traits)) {
      const entry = element("dd");
      for (const { text, id, also } of items) {
        const item = element("div", undefined, "sheet-item");
        item.append(line(text, id, id, row => row.value.text, data));
        // The words lead to the first passage, the mark shows it with the others that say the same.
        const others = also.map(passage => passage.source).filter(Boolean);
        const first = data.passages[id]?.source;
        // What only the author says has no passage at all.
        if (data.passages[id] && !first && !others.length) item.append(" ", element("small", t("analysis-outdated"), "muted"));
        if (!data.edit && others.length) item.append(preview.mark(`+${formatNumber(others.length)}`, first ? [first, ...others] : others, "sheet-link sheet-other", `${label("passages")} : ${text}`));
        entry.append(item);
      }
      list.append(element("dt", name), entry);
    }
    return list;
  }

  function drawStanding(standing, id, data) {
    const { names, passages } = data;
    // A line worded with its new value, without the name of the page it stands on.
    const tellAll = row => withoutName(storylineChange({ ...row, believed_by: null }, names), id, names);
    const tellValue = row => row.value.kind === "entity" ? names[row.value.entity.entity_id] : knowledgeValueLabel(row.value);
    const ownRows = new Set(standing.filter(row => row.subject_id === id).map(row => row.id));
    const { lines, knows, believes } = standingLines(standing, id, names);
    const parts = [];
    if (lines.length) {
      const list = element("dl", undefined, "sheet-lines");
      for (const { predicate, name, items } of lines) {
        const entry = element("dd");
        items.forEach(({ text, since, change }, index) => {
          if (index) entry.append(", ");
          const item = element("span", undefined, "sheet-item");
          item.append(line(text, since, change, ownRows.has(change) ? tellValue : tellAll, data));
          // Nothing says when a wound heals, so the author sees how old it is.
          const { source } = passages[since] ?? {};
          const told = predicate === "condition" && source && chapterTitle(source.document_id);
          if (told) item.append(" ", element("small", told, "muted"));
          entry.append(item);
        });
        list.append(element("dt", name), entry);
      }
      parts.push(list);
    }
    if (knows.length) parts.push(fold("knows", knows, tellValue, data));
    if (believes.length) parts.push(fold("believes", believes, tellAll, data));
    return parts;
  }

  /** Each person with the chapters that bring them here, and where they are next. */
  function drawStays(stays, { names, passages, edit }) {
    const list = element("dl", undefined, "sheet-lines");
    for (const [who, visits] of visitors(stays)) {
      const entry = element("dd");
      for (const { since, at, next } of visits) {
        const line = element("div", undefined, "sheet-visit");
        const { title, source } = passages[since];
        line.append(passageLink(source ? chapterTitle(source.document_id) || title : title, since, passages));
        if (at) line.append(edit ? edit.part(at) : element("small", at, "muted"));
        if (next) {
          const { value } = next;
          const known = value.kind !== "unknown";
          const where = value.kind === "entity" ? names[value.entity.entity_id] : knowledgeValueLabel(value);
          const after = element("small", known ? `${label("then")} ` : "", "muted");
          after.append(passageLink(known ? where : label("left"), next.since, passages));
          line.append(after);
        }
        entry.append(line);
      }
      list.append(element("dt", names[who]), entry);
    }
    return list;
  }

  function drawEvents(events, id, data) {
    const { names, passages, edit } = data;
    const tell = change => withoutName(storylineChange(change, names), id, names);
    const list = element("ol", undefined, "sheet-events");
    for (const event of events) {
      const item = element("li");
      const { title } = passages[event.id];
      item.append(edit ? edit.event(event, title, passages) : passageLink(title, event.id, passages));
      const notes = [event.state !== "occurred" && t(`timeline-${event.state}`), event.recalled && t("storyline-recalled")].filter(Boolean);
      if (notes.length) item.append(" ", element("small", notes.join(" · ")));
      for (const change of event.changes) {
        const text = tell(change);
        const row = element("p", edit ? undefined : text);
        if (edit) row.append(edit.value(change.id, text, tell, passages));
        item.append(row);
      }
      list.append(item);
    }
    return list;
  }

  /** Every event of a page, folded by chapter when there are many. */
  function drawChapters(sheet, id) {
    return eventGroups(sheet).map(({ placed, chapter, events }, index) => {
      const group = element("details", undefined, "sheet-chapter");
      remember(group, `${id}|${index}`, sheet.events.length <= OPEN_EVENTS);
      const title = !placed ? label("unplaced") : chapter ? chapterTitle(chapter) : label("rewritten");
      group.append(element("summary", `${title} (${formatNumber(events.length)})`), drawEvents(events, id, sheet));
      return group;
    });
  }

  function drawVisits(sheet, id) {
    const visits = element("details", undefined, "sheet-chapter");
    remember(visits, `${id}|visits`, sheet.stays.length <= OPEN_EVENTS);
    visits.append(element("summary", `${label("visits")} (${formatNumber(sheet.stays.length)})`), drawStays(sheet.stays, sheet));
    return visits;
  }

  /** Every line the story says about a page, below the text the author writes. `edit` corrects them. */
  function drawPage(data, id, edit) {
    const sheet = { ...data, edit };
    const parts = edit.begin(data, id);
    sheet.names = { ...data.names, ...edit.names() };
    const { traits = [], article } = sheet;
    if (article?.parts.length) parts.push(element("h3", label("text")), element("p", label("text-help"), "sheet-foot"), ...edit.texts(article.parts));
    parts.push(element("h3", label("traits")));
    if (traits.length) parts.push(drawTraits(traits, sheet));
    parts.push(edit.adder("traits"));
    const standing = drawStanding(sheet.standing, id, sheet);
    for (const node of standing) if (node.dataset.fold) remember(node, `${id}|${node.dataset.fold}`, false);
    parts.push(element("h3", label("standing")), ...standing, edit.adder("changes"));
    if (sheet.stays?.length) parts.push(drawVisits(sheet, id));
    parts.push(element("h3", `${t("timeline-events")} (${formatNumber(sheet.events.length)})`), edit.adder("events"), ...drawChapters(sheet, id));
    return parts;
  }

  /** A page someone can open. Whoever holds the article follows `data-wiki-page`. */
  function pageLink(text, id) {
    const link = element("button", text, "wiki-link");
    link.type = "button";
    link.dataset.wikiPage = id;
    return link;
  }

  /** Draws the text of a page. Each sentence has the numbers of its passages, which go on
      through the whole text. */
  function textOf({ parts, quotes }, sheet, id) {
    const numbers = new Map();
    const seen = new Set();
    /** One number for each sentence, or for the sentences that rest on the same passages. */
    function mark(sources) {
      if (!sources.length) return [];
      const key = sources.map(source => `${source.block_id}|${source.byte_range.start}`).join(" ");
      if (!numbers.has(key)) numbers.set(key, numbers.size + 1);
      const titles = [...new Set(sources.map(source => chapterTitle(source.document_id)))].join(", ");
      return [preview.mark(formatNumber(numbers.get(key)), sources, "article-note", `${label("passages")} ${numbers.get(key)} · ${titles}`)];
    }
    const linked = (text, known = seen) => linkNames(plainTitle(text), sheet.names, id, known).map(part => part.id ? pageLink(part.text, part.id) : part);
    function sentences(rows, known) {
      return rows.flatMap(({ text, sources }) => [...linked(text, known), ...mark(sources), " "]);
    }
    const shown = kind => parts.filter(part => part.kind === kind && part.text);
    const paragraphs = part => paragraphsOf(part).map(rows => {
      const node = element("p", undefined, "article-text");
      node.append(...sentences(rows));
      return node;
    });
    const lead = shown("lead").flatMap(paragraphs);
    const said = quotes.map(({ text, sources }) => {
      const quote = element("blockquote", undefined, "article-quote");
      quote.append(plainTitle(text), ...mark(sources));
      return quote;
    });
    const history = shown("history").flatMap(part => [...part.title ? [element("h4", part.title)] : [], ...paragraphs(part)]);
    let relations = null;
    if (shown("relation").length) {
      relations = element("dl", undefined, "article-relations");
      for (const part of shown("relation")) {
        const name = element("dt");
        name.append(pageLink(sheet.names[part.about] ?? "", part.about));
        const entry = element("dd");
        entry.append(...sentences(part.sentences, new Set([part.about])));
        relations.append(name, entry);
      }
    }
    return { lead: [...lead, ...said], history, relations };
  }

  function drawHistory(sheet, id, name) {
    return historyParts(sheet, name, bookOf).flatMap(({ chapters: told, before, events }) => {
      const list = element("ul", undefined, "article-events");
      const seen = new Set();
      for (const event of events) {
        const { title, source } = sheet.passages[event.id];
        const item = element("li");
        item.append(...linkNames(plainTitle(title), sheet.names, id, seen).map(part => part.id ? pageLink(part.text, part.id) : part));
        if (source) item.append(" ", passageLink(shortTitle(source.document_id), event.id, sheet.passages, "article-mark"));
        list.append(item);
      }
      if (!before && !told.length) return [list];
      const order = chapters();
      const range = told.toSorted((a, b) => order.indexOf(a) - order.indexOf(b));
      const ends = [...new Set([range[0], range.at(-1)])].map(shortTitle).join(" – ");
      return [element("h4", before ? label("before-story") : [bookOf(range[0]), ends].filter(Boolean).join(" · ")), list];
    });
  }

  function drawRelations(rows, sheet) {
    const list = element("dl", undefined, "article-relations");
    for (const { id, says, together, since } of rows) {
      const name = element("dt");
      name.append(pageLink(sheet.names[id], id));
      const entry = element("dd", says.join(", "));
      if (together) {
        const known = element("div", `${label("together")} ${formatNumber(together)}`, "muted");
        const source = since && sheet.passages[since]?.source;
        if (source) known.append(` · ${label("since-chapter")} `, passageLink(shortTitle(source.document_id), since, sheet.passages, "article-mark"));
        entry.append(known);
      }
      list.append(name, entry);
    }
    return list;
  }

  /** How much of the book the page takes part in. */
  function drawPresence(sheet) {
    // Up to a point of the book, the rest of it does not count.
    const { first, present, of } = presence(sheet, chapters().slice(0, sheet.reach));
    if (!first) return [];
    const list = element("dl", undefined, "sheet-lines");
    const start = element("dd");
    start.append(passageLink(chapterTitle(sheet.passages[first].source.document_id), first, sheet.passages));
    list.append(element("dt", label("first-seen")), start, element("dt", label("present")),
      element("dd", label("chapters-of").replace("%count%", formatNumber(present)).replace("%total%", formatNumber(of))));
    return [element("h3", label("in-book")), list];
  }

  /** What someone knows, takes for true and was there for, each from the passage that says so. What
      no passage says stays unknown: being named somewhere proves nothing. */
  function drawMind({ knows, believes, events }, id, name, data) {
    const seen = events.filter(event => event.state === "occurred" && !event.recalled && event.participants?.includes(id));
    if (!knows.length && !believes.length && !seen.length) return null;
    const box = element("details", undefined, "sheet-fold");
    box.dataset.fold = "mind";
    box.append(element("summary", t("bible-mind").replace("%name%", () => name)));
    const list = (title, items) => {
      if (!items.length) return;
      const rows = element("ul");
      for (const { text, since } of items) {
        const item = element("li");
        item.append(passageLink(text, since, data.passages));
        rows.append(item);
      }
      box.append(element("h4", title), rows);
    };
    list(label("knows"), knows);
    list(label("believes"), believes);
    list(t("bible-mind-seen"), seen.map(event => ({ text: data.passages[event.id].title, since: event.id })));
    box.append(element("p", t("bible-mind-help"), "sheet-foot"));
    return box;
  }

  /** The page as a reader sees it: a box of facts, the article, and the full lists the author
      works with. What the story says of it comes from the same lines as in `drawPage`. */
  function drawArticle(data, id, { name, kind }) {
    const sheet = data;
    const { traits = [], standing, stays = [], events } = sheet;
    const section = (title, nodes) => nodes.length ? [element("h3", title), ...nodes] : [];
    const lasting = traits.filter(({ predicate }) => !PORTRAIT.includes(predicate));
    const portrait = traits.filter(({ predicate }) => PORTRAIT.includes(predicate));
    const hasTrade = traits.some(({ predicate }) => predicate === "trade");
    // The box has what a reader looks up. A trade lasts, and a part played for a while does not say it.
    const isShort = ({ predicate, subject_id, believed_by }) => !believed_by && (predicate === "place"
      || subject_id === id && ["holder", "condition"].includes(predicate) || predicate === "role" && !hasTrade);
    const box = [
      ...section(label("traits"), lasting.length ? [drawTraits(lasting, sheet)] : []),
      ...section(label("standing"), drawStanding(standing.filter(isShort), id, sheet)),
      ...drawPresence(sheet),
    ];
    const text = textOf(sheet.article ?? { parts: [], quotes: [] }, sheet, id);
    const relations = kind === "location" ? [] : relationsOf(sheet, id);
    const body = [
      ...text.lead,
      // Without a text, the events tell the history.
      ...section(label("history"), text.history.length ? text.history : drawHistory(sheet, id, name)),
      ...section(label(kind === "character" ? "portrait" : "description"), portrait.length ? [drawTraits(portrait, sheet)] : []),
      ...section(label("relations"), text.relations ? [text.relations] : relations.length ? [drawRelations(relations, sheet)] : []),
      ...stays.length > OPEN_EVENTS ? [drawVisits(sheet, id)] : section(label("visits"), stays.length ? [drawStays(stays, sheet)] : []),
    ];
    if (sheet.article?.model) body.push(element("p", `${label("written-by")} ${sheet.article.model}`, "sheet-foot"));
    const { lines, knows, believes } = standingLines(standing.filter(row => !isShort(row)), id, sheet.names);
    const author = lines.map(({ name: title, items }) => fold(title, items, null, sheet, title));
    const mind = kind === "character" && drawMind({ knows, believes, events }, id, name, sheet);
    if (mind) author.push(mind);
    if (!mind && knows.length) author.push(fold("knows", knows, null, sheet));
    if (!mind && believes.length) author.push(fold("believes", believes, null, sheet));
    for (const node of author) remember(node, `${id}|${node.dataset.fold}`, false);
    if (events.length) {
      const all = element("details", undefined, "sheet-fold");
      remember(all, `${id}|events`, false);
      all.append(element("summary", `${label("all-events")} (${formatNumber(events.length)})`), ...drawChapters(sheet, id));
      author.push(all);
    }
    return { box, body, author };
  }

  return {
    drawStanding, drawTraits, drawEvents, drawPage, drawArticle, passageLink,
    reset() { folds.clear(); },
  };
}

/** The people of the scene the author is in, beside the text. */
export function createScenePeople({ $, element, sheet, request, context, sceneTitle, openPage, notify }) {
  const body = $("people-list");
  let shown = null;
  let timer;
  let turn = 0;
  /** The people and lists left open or folded, so that the next scene looks the same. */
  const folds = new Map();

  const keyOf = ({ projectId, chapter, sceneId }) => [projectId, chapter?.binding.revision_id, sceneId].join("|");

  function remember(node, key, open) {
    node.open = folds.get(key) ?? open;
    node.addEventListener("toggle", () => { if (node.isConnected) folds.set(key, node.open); });
  }

  function drawPerson(person, data, first) {
    const card = element("details", undefined, "sheet-person");
    const name = data.names[person.id];
    const { lines } = standingLines(person.standing.filter(row => row.predicate === "place" && row.subject_id === person.id && !row.believed_by), person.id, data.names);
    const head = element("summary");
    head.append(element("strong", name));
    if (lines.length) head.append(" ", element("span", `· ${lines[0].items[0].text}`, "muted"));
    remember(card, person.id, first);
    card.append(head);
    if (person.traits?.length) {
      const known = element("details", undefined, "sheet-fold");
      known.append(element("summary", t("sheet-traits")), sheet.drawTraits(person.traits, data));
      remember(known, "traits", false);
      card.append(known);
    }
    const standing = sheet.drawStanding(person.standing, person.id, data);
    for (const node of standing) if (node.dataset.fold) remember(node, node.dataset.fold, false);
    if (standing.length) card.append(element("h4", t("sheet-before")), ...standing);
    if (person.here.length) card.append(element("h4", t("sheet-in-scene")), sheet.drawEvents(person.here, person.id, data));
    const foot = element("p", undefined, "sheet-foot");
    if (person.last) {
      foot.append(`${t("sheet-last")} `, sheet.passageLink(data.passages[person.last].title, person.last, data.passages));
    }
    else foot.append(t("sheet-first"));
    const page = element("button", t("sheet-open"), "text-button");
    page.type = "button";
    page.addEventListener("click", () => void openPage(person.id));
    foot.append(" ", page);
    card.append(foot);
    return card;
  }

  function draw(data) {
    body.replaceChildren(...data.people.map((person, index) => drawPerson(person, data, index === 0)));
    if (!data.people.length) body.append(element("p", t("sheet-nobody"), "muted"));
  }

  async function load() {
    const now = context();
    if (!now.open) return;
    const key = keyOf(now);
    if (key === shown) return;
    const stamp = ++turn;
    $("people-scene").textContent = now.sceneId ? sceneTitle(now.chapter, now.sceneId) : "";
    if (!now.sceneId) {
      body.replaceChildren(element("p", t("sheet-nobody"), "muted"));
      shown = key;
      return;
    }
    try {
      const data = await request("scene_sheet", { document_id: now.chapter.binding.document_id, scene_id: now.sceneId }, now.projectId);
      const next = context();
      if (stamp !== turn || !next.open || keyOf(next) !== key) return;
      const top = body.parentElement.scrollTop;
      draw(data);
      body.parentElement.scrollTop = top;
      shown = key;
    } catch (error) {
      if (stamp === turn) notify(error);
    }
  }

  return {
    /** Shows the scene the author is in now. Cheap to call often. */
    follow() {
      clearTimeout(timer);
      if (context().open) timer = setTimeout(() => void load(), FOLLOW_MS);
    },
    /** The Story Bible changed: the same scene can read differently. */
    refresh() {
      shown = null;
      this.follow();
    },
    reset() {
      clearTimeout(timer);
      turn += 1;
      shown = null;
      folds.clear();
      body.replaceChildren();
      $("people-scene").textContent = "";
    },
  };
}
