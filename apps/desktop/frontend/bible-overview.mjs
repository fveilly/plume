import { formatNumber, t } from "./localization.mjs";
import { counted } from "./bible-strip.mjs";
import { filterRows, filters, peopleHere, sortRows, sorts } from "./bible-model.mjs";

/** How many pages a group shows before the link to all of them. */
const PREVIEW = { character: 8, location: 8 };
const FEW = 6;
const MOST_HERE = 12;

/** The first screen of the Story Bible and the full list of each group. It only draws what it is
    given: no reading, no model. */
export function createOverview({ element, button, groupName, strips, nameLink, noteMark, chapterTitle, openGroup, remember }) {
  const count = (number, key) => counted(number, key);

  /** What a page is, in a few words. Nothing stands for what the book does not say. */
  function entry(row, region) {
    const item = element("li", undefined, "bible-entry");
    item.append(nameLink(row, region));
    if (row.line) item.append(element("span", row.line));
    const mark = noteMark(row);
    if (mark) item.append(mark);
    return item;
  }

  function card(row, about, chapters) {
    const box = element("article", undefined, "bible-card");
    box.dataset.page = row.id;
    const head = element("header");
    const title = element("h4");
    title.append(nameLink(row, "card", "bible-card-name"));
    head.append(title);
    if (about.pinned) {
      const pin = element("span", undefined, "bible-pinned");
      pin.title = t("bible-pinned");
      pin.setAttribute("role", "img");
      pin.setAttribute("aria-label", t("bible-pinned"));
      head.append(pin);
    }
    const mark = noteMark(row);
    if (mark) head.append(mark);
    box.append(head);
    const words = element("div", undefined, "bible-card-words");
    if (about.about) words.append(element("p", about.about));
    if (about.place) {
      const place = element("small", `${t("bible-last-place")} ${about.place.name}`, "muted");
      place.title = chapterTitle(about.place.document_id);
      words.append(place);
    }
    box.append(words, strips.draw(row, about.strip, chapters, { most: 40 }));
    return box;
  }

  function heading(text, more = null) {
    const head = element("div", undefined, "bible-heading");
    head.append(element("h3", text));
    if (more) head.append(more);
    return head;
  }

  /** The people of the chapter the author writes, those who take part before those only named. */
  function current({ here, rows, minor }) {
    const { part, named, told } = peopleHere(rows);
    if (!here || !part.length && !named.length && !told.length) return [];
    const box = element("details", undefined, "bible-here");
    remember(box, "here", true);
    box.append(element("summary", `${t("bible-in-chapter")} « ${chapterTitle(here)} »`));
    const line = (key, all) => {
      if (!all.length) return;
      const row = element("p");
      row.append(element("span", t(key), "muted"));
      const main = all.length > MOST_HERE ? all.filter(({ id }) => !minor.has(id)) : all;
      for (const page of (main.length ? main : all).slice(0, MOST_HERE)) row.append(" ", nameLink(page, "here"));
      const left = all.length - Math.min(MOST_HERE, main.length || all.length);
      if (left > 0) row.append(" ", button(t("bible-and-more").replace("%count%", formatNumber(left)), () => openGroup(null, { filter: "here" }), "text-button"));
      box.append(row);
    };
    line("bible-part-here", part);
    line("bible-named-here", named);
    line("bible-told-here", told);
    return [box];
  }

  function home({ title, outline, groups, rows, minor, here, isBounded }) {
    const nodes = [element("h2", title)];
    const written = rows.filter(row => row.written).length;
    const facts = [count(rows.length, "page"), !isBounded && written && count(written, "written"), count(outline.chapters.length, "chapter")];
    nodes.push(element("p", facts.filter(Boolean).join(" · "), "bible-facts muted"));
    const byId = new Map(rows.map(row => [row.id, row]));
    const featured = outline.featured.filter(({ id }) => byId.has(id));
    const shown = new Set(featured.map(({ id }) => id));
    if (featured.length) {
      const isMixed = featured.some(({ id }) => byId.get(id).kind !== "character");
      const head = heading(t(isMixed ? "bible-featured" : "bible-main-characters"));
      head.dataset.featured = "";
      const cards = element("div", undefined, "bible-cards");
      cards.append(...featured.map(about => card(byId.get(about.id), about, outline.chapters)));
      nodes.push(head, cards);
    }
    nodes.push(...current({ here, rows, minor }));
    for (const group of groups) {
      if (!group.rows.length) continue;
      const left = group.rows.filter(({ id }) => !shown.has(id));
      const isCut = left.length < group.rows.length;
      const main = left.filter(({ id }) => !minor.has(id));
      const preview = sortRows(main.length ? main : left).slice(0, PREVIEW[group.kind] ?? FEW);
      if (!preview.length) continue;
      const all = group.rows.length > preview.length ? button(t("bible-see-all").replace("%count%", formatNumber(group.rows.length)), () => openGroup(group.id), "text-button") : null;
      if (all) all.setAttribute("aria-label", `${all.textContent} · ${groupName(group)}`);
      const head = heading(isCut && group.kind === "character" ? t("bible-other-characters") : groupName(group), all);
      if (!group.kind) head.dataset.category = group.id;
      const list = element("ul", undefined, "bible-directory");
      list.append(...preview.map(row => entry(row, group.id)));
      nodes.push(head, list);
    }
    return nodes;
  }

  /** Every page of a group, in the order the author picks. */
  function directory({ title, category, rows, sort, filter, hasHere, isBounded, change }) {
    const head = element("div", undefined, "bible-heading bible-directory-head");
    head.append(element("h2", title));
    if (category) head.dataset.category = category;
    const shown = sortRows(filterRows(rows, filter), sort);
    const tools = element("div", undefined, "bible-tools");
    const select = (key, values, value, set) => {
      const field = element("select");
      field.setAttribute("aria-label", t(key));
      field.dataset.key = key;
      field.append(...values.map(name => new Option(t(`${key}-${name}`), name, false, name === value)));
      field.addEventListener("change", () => set(field.value));
      return field;
    };
    const usable = filters.filter(name => name !== "here" ? !isBounded || name === "all" : hasHere);
    tools.append(element("span", filter === "all" ? count(rows.length, "page") : `${formatNumber(shown.length)} / ${count(rows.length, "page")}`, "muted"),
      select("bible-sort", sorts, sort, value => change({ sort: value })), select("bible-filter", usable, filter, value => change({ filter: value })));
    const nodes = [head, tools];
    if (shown.length) {
      const list = element("ul", undefined, "bible-directory");
      list.append(...shown.map(row => entry(row, "list")));
      nodes.push(list);
    } else {
      const empty = element("p", `${t("bible-filter-empty")} `, "world-empty");
      empty.append(button(t("bible-filter-clear"), () => change({ filter: "all" }), "text-button"));
      nodes.push(empty);
    }
    return nodes;
  }

  return { home, directory, entry, heading };
}
