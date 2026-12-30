import { formatNumber, locale, t } from "./localization.mjs";
import { othersIn } from "./analysis.mjs";
import { knowledgeValueLabel, predicateName } from "./knowledge.mjs";

const label = key => t(`storyline-${key.replaceAll("_", "-")}`);
/** More rows than this hide the line itself. The rest open on request. */
const ROWS = 12;
/** The overview starts with the people in the most events. */
const MAIN_ROWS = 8;
/** A pointer that moves less than this is a click. */
const DRAG_START = 6;
/** A longer line gets an overview of the book above it. */
const LONG = 24;

/** Plans have no place yet, and an event needs its passage to be placed. */
export const canMove = event => event.state !== "planned" && event.evidence.length > 0;

/** One row per person, the ones in the most events first. */
export function rowsOf(events, names) {
  const rows = new Map();
  events.forEach((event, column) => {
    for (const id of event.participants) {
      if (!rows.has(id)) rows.set(id, { id, name: names[id] ?? id.slice(0, 8), columns: [] });
      rows.get(id).columns.push(column);
    }
  });
  return [...rows.values()].sort((a, b) => b.columns.length - a.columns.length || a.columns[0] - b.columns[0]);
}

/** Neighbours told in the same scene share one heading, or in what `keyOf` gives. */
export function bandsOf(events, nameOf, keyOf = event => event.scene_id) {
  const bands = [];
  events.forEach((event, column) => {
    const last = bands.at(-1);
    const key = keyOf(event);
    if (last && last.key === key) last.span += 1;
    else bands.push({ key, name: nameOf(key), column, span: 1 });
  });
  return bands;
}

/** Neighbours told in the same chapter, as one column of the overview. */
export function stretchesOf(events, chapterOf) {
  const stretches = [];
  for (const event of events) {
    const chapter = chapterOf(event);
    if (stretches.at(-1)?.chapter !== chapter) stretches.push({ chapter, events: [] });
    stretches.at(-1).events.push(event);
  }
  // A chapter told after a later one, or a memory of a later chapter, breaks the sequence.
  return stretches.map((stretch, index) => ({ ...stretch,
    aside: stretches.slice(index + 1).some(({ chapter }) => chapter < stretch.chapter) && stretches[index - 1]?.chapter !== stretch.chapter - 1 }));
}

/** The order of telling. `rankOf` gives an event's chapter and scene. */
export const asTold = (events, rankOf) => {
  const key = event => [rankOf(event), event.evidence[0]?.byte_range.start ?? 0];
  return events.toSorted((a, b) => { const [x, y] = [key(a), key(b)]; return x[0] - y[0] || x[1] - y[1]; });
};

/** Each plan under the event told last before it in the same book, by the ID of that event. */
export function plansUnder(line, plans, rankOf, bookOf = () => null) {
  const told = asTold([...line, ...plans], rankOf);
  const planned = new Set(plans);
  const under = new Map();
  const last = new Map();
  for (const event of told) {
    const book = bookOf(event);
    if (!planned.has(event)) { last.set(book, event.id); continue; }
    const id = last.get(book) ?? (book && line.find(other => bookOf(other) === book)?.id) ?? null;
    under.set(id, [...under.get(id) ?? [], event]);
  }
  return under;
}

/** The options of a list of events. Neighbours of one book of a saga share a group. */
export function placeGroups(line, bookOf) {
  return bandsOf(line, name => name, bookOf).map(({ name, column, span }) =>
    ({ book: name, events: line.slice(column, column + span).map((event, index) => ({ title: event.title, value: column + index + 1 })) }));
}

/** A date as the story gives it. */
export function dateText({ year, month, day }) {
  const date = new Date(Date.UTC(2000, month - 1, day));
  if (year) date.setUTCFullYear(year);
  return new Intl.DateTimeFormat(locale, { day: "numeric", month: "short", ...year ? { year: "numeric" } : {}, timeZone: "UTC" }).format(date);
}

/**
 * The neighbours on the whole line for a slot between the events shown.
 * Neither list contains the moved event.
 */
export function placeAt(line, shown, slot) {
  if (slot > 0) {
    const after = shown[slot - 1];
    return { after, before: line[line.indexOf(after) + 1] ?? null };
  }
  const before = shown[0] ?? null;
  return { after: line[(before ? line.indexOf(before) : line.length) - 1] ?? null, before };
}

/** Where a new place leaves the event, in one sentence. */
export function placeText(place, titles) {
  if (!place) return label("no-place");
  const sides = [place.after && `${label("after")} « ${titles.get(place.after)} »`, place.before && `${label("before")} « ${titles.get(place.before)} »`];
  return sides.filter(Boolean).join(", ");
}

export function storylineChange(change, names) {
  const name = id => names[id] ?? id.slice(0, 8);
  const { value } = change;
  const text = value.kind === "entity" ? name(value.entity.entity_id) : knowledgeValueLabel(value);
  return [`${name(change.subject_id)} · ${predicateName(change.predicate)}${change.argument_key && change.argument_key !== value.text ? ` · ${change.argument_key}` : ""} : ${text}`,
    change.believed_by && `(${label("believed-by")} ${name(change.believed_by)})`].filter(Boolean).join(" ");
}

/** The visual timeline. `call` sends a request, and `changed` receives the line it returns. */
export function createStoryline({ element, button, call, notify, jump, changed, sceneName, sceneRank, chapterOf, notesOf, conflictList, books = () => [], moveBook }) {
  const root = element("div", undefined, "storyline");
  let view = { events: [], names: {}, changes: {}, moments: {} };
  /** The order shown: of the story, or of the book. Only the first can be changed. */
  let order = "story";
  let troubled = new Set();
  let selected = null;
  let person = null;
  let allRows = false;
  let proposal = null;
  let removing = false;
  let busy = false;
  let drag = null;
  let epoch = 0;
  let scroller = null;
  /** The control the keyboard goes to once the next change is drawn. */
  let focus = null;

  const placed = () => view.events.filter(event => event.placed);
  const find = id => view.events.find(event => event.id === id);
  const titles = () => new Map(view.events.map(event => [event.id, event.title]));
  const rankOf = event => sceneRank(event.scene_id);
  const chapterRank = event => chapterOf(event.scene_id).rank;
  const bookIdOf = event => chapterOf(event.scene_id).book?.id ?? null;
  const bookName = id => books().find(book => book.id === id)?.title ?? "";
  const inOrder = events => order === "book" ? asTold(events, rankOf) : events;
  const isLong = () => placed().length > LONG;
  const isShown = event => !person || event.participants.includes(person);

  /** The events on screen, with a proposed move already in its place. */
  function line() {
    const events = placed().filter(event => isShown(event) || event.id === proposal?.id);
    if (!proposal) return inOrder(events);
    const others = events.filter(event => event.id !== proposal.id);
    if (proposal.place) others.splice(proposal.slot, 0, find(proposal.id));
    return others;
  }

  function action(text, work, key, kind = "secondary compact") {
    const node = button(text, () => void work(), kind);
    node.dataset.key = key;
    node.disabled = busy;
    return node;
  }

  async function run(work) {
    if (busy) return;
    const stamp = epoch;
    busy = true;
    draw();
    try {
      await work(() => stamp === epoch);
    } catch (error) {
      if (stamp === epoch) {
        proposal = null;
        notify(error);
      }
    } finally {
      if (stamp === epoch) {
        busy = false;
        draw();
      }
    }
  }

  function propose(id, slot) {
    const others = events => events.filter(event => event.id !== id).map(event => event.id);
    const place = slot === null ? null : placeAt(others(placed()), others(placed().filter(isShown)), slot);
    selected = id;
    return run(async isCurrent => {
      const preview = await call("preview_event_move", { event_id: id, place });
      if (!isCurrent()) return;
      proposal = preview.changed ? { id, slot, place, preview } : null;
      focus = !preview.changed ? id : preview.blocked ? "cancel" : "apply";
    });
  }

  const apply = () => run(async isCurrent => {
    const { id, place, preview } = proposal;
    const next = await call("move_event", { event_id: id, place, approval: preview.approval });
    if (isCurrent()) {
      proposal = null;
      focus = id;
      await changed(next);
    }
  });

  const remove = event => run(async isCurrent => {
    const next = await call("remove_event", { event_id: event.id, revision: event.revision });
    if (isCurrent()) {
      selected = null;
      await changed(next);
    }
  });

  /** Leaves everything where it was. False when no move was under way. */
  function giveUp() {
    if (!drag?.active && !proposal) return false;
    endDrag();
    if (!busy && proposal) {
      focus = proposal.id;
      proposal = null;
    }
    draw();
    return true;
  }

  const confirm = event => run(async isCurrent => {
    const next = await call("confirm_event", { event_id: event.id });
    if (isCurrent()) {
      focus = event.id;
      await changed(next);
    }
  });

  function drawProposal() {
    const { id, place, preview } = proposal;
    const bar = element("section", undefined, "storyline-proposal");
    bar.setAttribute("role", "status");
    const text = element("p");
    text.append(element("strong", `« ${find(id).title} »`), ` ${placeText(place, titles())}`);
    bar.append(text);
    const delays = preview.removed.filter(order => order.gap);
    if (delays.length) bar.append(element("p", `${label("delay-removed")} ${delays.map(({ before, after }) => `« ${titles().get(before)} » / « ${titles().get(after)} »`).join(", ")}`, "muted"));
    if (preview.conflicts.length) bar.append(element("p", label(preview.blocked ? "refused" : "doubtful"), "storyline-warning"), conflictList(preview.conflicts, view.events));
    const actions = element("div", undefined, "storyline-actions");
    const confirm = action(label("apply"), apply, "apply", "primary compact");
    confirm.disabled ||= preview.blocked;
    actions.append(confirm, action(t("cancel"), async () => { giveUp(); }, "cancel"));
    bar.append(actions);
    return bar;
  }

  function select(id) {
    selected = selected === id ? null : id;
    removing = false;
    draw();
    root.querySelector(".storyline-detail")?.scrollIntoView({ block: "nearest" });
  }

  /** When it happens, for an event the scene only looks back on or that has a date. */
  function momentText(event) {
    const { recalled, date } = view.moments[event.id] ?? {};
    return [date && dateText(date), recalled && label("recalled")].filter(Boolean).join(" · ");
  }

  function card(event, className) {
    const node = element("button", undefined, className);
    node.type = "button";
    node.dataset.event = node.dataset.key = event.id;
    node.dataset.state = event.state;
    node.title = event.title;
    node.disabled = busy;
    node.setAttribute("aria-pressed", String(selected === event.id));
    if (troubled.has(event.id)) node.dataset.conflict = "true";
    if (proposal?.id === event.id) node.dataset.moving = "true";
    if (canMove(event) && order === "story") node.dataset.movable = "true";
    node.append(element("span", event.title));
    const moment = momentText(event);
    if (moment) node.append(element("small", moment));
    return node;
  }

  /** The whole book at a glance: who is in how many events of each chapter. */
  function drawOverview() {
    const events = inOrder(placed());
    const stretches = stretchesOf(events, chapterRank);
    const rows = rowsOf(events, view.names);
    const shown = allRows ? rows : rows.slice(0, MAIN_ROWS);
    const most = Math.max(...shown.map(row => Math.max(...stretches.map(({ events: items }) => items.filter(event => event.participants.includes(row.id)).length))), 1);
    const grid = element("div", undefined, "storyline-overview");
    grid.style.setProperty("--columns", stretches.length);
    if (books().length) {
      grid.append(element("span", label("books"), "storyline-overview-title"), ...bandsOf(stretches, bookName, ({ events: items }) => bookIdOf(items[0])).map(({ name, span }) => {
        const node = element("span", name, "storyline-overview-book");
        node.title = name;
        node.style.gridColumn = `span ${span}`;
        return node;
      }));
    }
    grid.append(element("span", label("chapters"), "storyline-overview-title"));
    stretches.forEach(({ events: items, aside }, index) => {
      const { number, title } = chapterOf(items[0].scene_id);
      const head = element("button", String(number), "storyline-chapter");
      head.type = "button";
      head.dataset.stretch = index;
      head.dataset.key = `chapter|${index}`;
      const text = `${title} · ${formatNumber(items.length)} ${t(items.length === 1 ? "analysis-event" : "analysis-events")}${aside && order === "story" ? ` · ${label(books().length ? "aside-saga" : "aside")}` : ""}`;
      head.title = text;
      head.setAttribute("aria-label", text);
      if (aside && order === "story") head.dataset.aside = "true";
      grid.append(head);
    });
    for (const row of shown) {
      grid.append(personButton(row));
      stretches.forEach(({ events: items }, index) => {
        const cell = element("span", undefined, "storyline-cell");
        const count = items.filter(event => event.participants.includes(row.id)).length;
        cell.dataset.stretch = index;
        cell.setAttribute("aria-hidden", "true");
        if (count) {
          cell.style.setProperty("--level", `${Math.round(25 + 75 * count / most)}%`);
          cell.title = `${row.name} · ${chapterOf(items[0].scene_id).title} · ${formatNumber(count)}`;
        }
        grid.append(cell);
      });
    }
    const box = element("div", undefined, "storyline-overview-scroll");
    box.append(grid);
    return rows.length > shown.length ? [box, showAll(rows.length)] : [box];
  }

  function personButton(row) {
    const name = action(row.name, async () => { person = person === row.id ? null : row.id; draw(); }, `person|${row.id}`, "storyline-name");
    name.className = "storyline-name";
    name.setAttribute("aria-pressed", String(person === row.id));
    name.title = label(person === row.id ? "show-everyone" : "show-only");
    return name;
  }

  const showAll = count => action(`${label("show-all")} (${formatNumber(count)})`, async () => { allRows = true; draw(); }, "rows", "text-button");

  /** Brings a chapter of the overview into view on the line. */
  function goTo(index) {
    const stretch = stretchesOf(inOrder(placed()), chapterRank)[index];
    const first = stretch?.events.map(event => cardOf(event.id)).find(Boolean);
    if (first) scroller.scrollLeft += first.getBoundingClientRect().left - scroller.getBoundingClientRect().left - 12;
  }

  const cardOf = id => [...root.querySelectorAll(".storyline-grid .storyline-card")].find(node => node.dataset.event === id);

  /** Marks the chapters the line shows now. */
  function markCurrent() {
    const heads = root.querySelectorAll(".storyline-chapter");
    if (!heads.length || !scroller) return;
    const box = scroller.getBoundingClientRect();
    const visible = new Set([...root.querySelectorAll(".storyline-grid .storyline-card")].filter(node => {
      const { left, right } = node.getBoundingClientRect();
      return right > box.left + 20 && left < box.right - 20;
    }).map(node => node.dataset.event));
    stretchesOf(inOrder(placed()), chapterRank).forEach(({ events }, index) => {
      heads[index]?.toggleAttribute("data-current", events.some(event => visible.has(event.id)));
    });
  }

  function drawOrder() {
    const bar = element("div", undefined, "storyline-orders");
    bar.setAttribute("role", "group");
    bar.setAttribute("aria-label", label("order"));
    bar.append(...["story", "book"].map(value => {
      const node = action(label(value === "book" && books().length ? "order-reading" : `order-${value}`), async () => { order = value; if (scroller) scroller.scrollLeft = 0; draw(); }, `order|${value}`);
      node.setAttribute("aria-pressed", String(order === value));
      node.disabled ||= Boolean(proposal);
      return node;
    }));
    return bar;
  }

  /** When the story of each book takes place. It moves the events that nothing else places. */
  function drawBooks() {
    const box = element("section", undefined, "storyline-books");
    const list = element("ol");
    const shown = books();
    list.append(...shown.map(({ id, title }, index) => {
      const item = element("li");
      const move = (text, key, to) => {
        const node = action(text, () => run(async isCurrent => {
          await moveBook(id, to);
          const next = await call("storyline", {});
          if (!isCurrent()) return;
          // At either end, only the way back is left.
          focus = `${to === 1 ? "later" : to === shown.length ? "earlier" : key}|${id}`;
          await changed(next);
        }), `${key}|${id}`);
        node.title = `${label(key)} · ${title}`;
        node.setAttribute("aria-label", node.title);
        node.disabled ||= to < 1 || to > shown.length;
        return node;
      };
      item.append(move("←", "earlier", index), element("span", title), move("→", "later", index + 2));
      return item;
    }));
    box.append(element("h3", label("books-order")), list, element("p", label("books-order-help"), "muted"));
    return box;
  }

  function drawLine(events) {
    const isBare = isLong();
    const grid = element("div", undefined, "storyline-grid");
    grid.toggleAttribute("data-bare", isBare);
    grid.style.setProperty("--columns", events.length);
    const hasBooks = books().length > 0;
    grid.toggleAttribute("data-books", hasBooks);
    // The titles of the books take the first row of a saga.
    const top = hasBooks ? 1 : 0;
    const at = (node, line, column, span = 1) => {
      const row = line + top;
      node.style.gridArea = `${row} / ${column} / auto / span ${span}`;
      grid.append(node);
      return node;
    };
    const rows = rowsOf(events, view.names);
    const shownRows = isBare ? [] : allRows || person ? rows : rows.slice(0, ROWS);
    const plans = plansUnder(events, view.events.filter(event => isPlanShown(event)), rankOf, bookIdOf);
    const people = plans.size ? 4 : 3;
    const chosen = events.findIndex(event => event.id === selected);
    if (chosen >= 0) {
      const column = at(element("div", undefined, "storyline-column"), 2, chosen + 2);
      column.style.gridRowEnd = `span ${shownRows.length + people - 2}`;
    }
    if (hasBooks) {
      for (const band of bandsOf(events, bookName, bookIdOf)) {
        const node = at(element("div", undefined, "storyline-band storyline-book"), 0, band.column + 2, band.span);
        node.append(element("span", band.name));
      }
    }
    for (const band of bandsOf(events, id => sceneName(id, hasBooks))) {
      const node = at(element("div", undefined, "storyline-band"), 1, band.column + 2, band.span);
      node.append(element("span", band.name));
    }
    events.forEach((event, column) => {
      const node = at(card(event, "storyline-card"), 2, column + 2);
      if (isBare) {
        const others = othersIn({ title: event.title, who: event.participants.map(id => view.names[id]).filter(Boolean) });
        if (others.length) node.append(element("small", others.join(", ")));
      }
      if (column && !proposal && !person && order === "story") {
        node.dataset.order = event.follows_previous ? "known" : "unknown";
        if (!event.follows_previous) node.append(element("span", `(${label("order-unknown")})`, "sr-only"));
      }
    });
    if (plans.size) {
      if (!isBare) at(element("span", t("timeline-planned"), "storyline-plans-title"), 3, 1);
      for (const [id, items] of plans) {
        const cell = at(element("div", undefined, "storyline-plans"), 3, Math.max(events.findIndex(event => event.id === id), 0) + 2);
        cell.append(...items.map(event => {
          const node = card(event, "storyline-plan");
          node.append(element("small", t("timeline-planned")));
          return node;
        }));
      }
    }
    shownRows.forEach((row, index) => {
      at(personButton(row), index + people, 1);
      at(element("div", undefined, "storyline-track"), index + people, 2, Math.max(events.length, 1));
      for (const column of row.columns) {
        const dot = at(element("span", undefined, "storyline-dot"), index + people, column + 2);
        dot.dataset.state = events[column].state;
        dot.dataset.event = events[column].id;
      }
    });
    scroller = element("div", undefined, "storyline-scroll");
    scroller.append(grid);
    scroller.addEventListener("scroll", markCurrent, { passive: true });
    return !isBare && rows.length > shownRows.length ? [scroller, showAll(rows.length)] : [scroller];
  }

  /** A plan stands on the line where the book announces it. */
  const isPlanShown = event => event.state === "planned" && isShown(event) && event.evidence.length > 0;

  function drawTray(events) {
    const tray = element("section", undefined, "storyline-tray");
    tray.append(element("h3", label("unplaced")), element("p", label("unplaced-help"), "muted"));
    const list = element("div", undefined, "storyline-cards");
    list.append(...events.map(event => {
      const node = card(event, "storyline-card");
      const tag = event.state === "planned" ? t("timeline-planned") : !event.evidence.length && t("analysis-outdated");
      if (tag) node.append(element("small", tag));
      return node;
    }));
    tray.append(list);
    return tray;
  }

  function drawDetail(event, events) {
    const detail = element("section", undefined, "storyline-detail");
    const head = element("header");
    head.append(element("h3", event.title));
    if (event.state !== "occurred") head.append(element("span", t(`timeline-${event.state}`), "analysis-tag"));
    if (!event.confirmed) head.append(element("span", t("analysis-found"), "analysis-tag"));
    detail.append(head);
    const people = event.participants.map(id => view.names[id]).filter(Boolean).join(", ");
    detail.append(element("p", [sceneName(event.scene_id), momentText(event), people].filter(Boolean).join(" · "), "muted"));
    detail.append(...notesOf(event).map(note => element("p", note, "muted")));
    const changes = view.changes[event.id] ?? [];
    if (changes.length) {
      const list = element("ul");
      list.append(...changes.map(change => element("li", storylineChange(change, view.names))));
      detail.append(list);
    }
    const actions = element("div", undefined, "storyline-actions");
    event.evidence.forEach((source, index) => actions.append(
      action(`${t("timeline-go")}${event.evidence.length > 1 ? ` ${formatNumber(index + 1)}` : ""}`, () => jump(source), `go|${index}`)));
    if (!event.evidence.length) actions.append(element("span", t("analysis-outdated"), "muted"));
    if (!event.confirmed && !proposal) actions.append(action(t("analysis-confirm-event"), () => confirm(event), "confirm"));
    if (canMove(event) && !proposal && order === "story") {
      const slot = events.findIndex(({ id }) => id === event.id);
      if (slot > 0) actions.append(action(`← ${label("earlier")}`, () => propose(event.id, slot - 1), "earlier"));
      if (slot >= 0 && slot < events.length - 1) actions.append(action(`${label("later")} →`, () => propose(event.id, slot + 1), "later"));
      if (slot < 0 && events.length) actions.append(action(label("place-last"), () => propose(event.id, events.length), "place"));
      if (slot >= 0 && events.length > 1) actions.append(action(label("take-off"), () => propose(event.id, null), "off", "text-button"));
    }
    if (!proposal) {
      actions.append(action(label(removing ? "confirm-remove" : "remove"), async () => {
        if (removing) return remove(event);
        removing = true;
        draw();
      }, "remove", "text-button"));
    }
    detail.append(actions);
    return detail;
  }

  function draw() {
    const key = !busy && focus || (root.contains(document.activeElement) ? document.activeElement.dataset.key : null);
    if (!busy) focus = null;
    const offset = scroller?.scrollLeft ?? 0;
    const events = line();
    const waiting = view.events.filter(event => !event.placed && isShown(event) && !(events.length && isPlanShown(event)) && !(proposal?.place && proposal.id === event.id)
      || proposal && !proposal.place && proposal.id === event.id);
    root.replaceChildren();
    if (proposal) root.append(drawProposal());
    const long = isLong();
    if (placed().length > 1) root.append(drawOrder());
    if (books().length > 1 && order === "story" && !proposal && placed().length) root.append(drawBooks());
    if (long) root.append(...drawOverview());
    if (events.length) {
      root.append(...drawLine(events));
      if (!proposal && !person && order === "story" && events.some((event, index) => index && !event.follows_previous)) root.append(element("p", label("legend"), "storyline-legend"));
    }
    const event = selected && find(selected);
    if (event) root.append(drawDetail(event, events));
    else if (events.length > 1) root.append(element("p", label(order === "story" ? "help" : "help-book"), "muted"));
    if (waiting.length || drag) root.append(drawTray(waiting));
    if (!view.events.length) root.append(element("p", label("empty"), "muted"));
    if (scroller?.isConnected) scroller.scrollLeft = offset;
    // Measured once the page is laid out: the first drawing comes before the window opens.
    requestAnimationFrame(markCurrent);
    if (key) [...root.querySelectorAll("[data-key]")].find(node => node.dataset.key === key && !node.disabled)?.focus({ preventScroll: true });
  }

  /** The slot under the pointer, `null` over the area without a place, or nothing elsewhere. */
  function slotAt(x, y) {
    const target = document.elementFromPoint(x, y);
    if (target?.closest(".storyline-tray")) return null;
    const cards = [...root.querySelectorAll(".storyline-grid .storyline-card")].filter(node => node.dataset.event !== drag.id);
    if (!target?.closest(".storyline-scroll") || !cards.length) return undefined;
    const slot = cards.findIndex(node => {
      const box = node.getBoundingClientRect();
      return x < box.left + box.width / 2;
    });
    return { slot: slot < 0 ? cards.length : slot, cards };
  }

  function mark(x, y) {
    root.querySelector(".storyline-marker")?.remove();
    const found = slotAt(x, y);
    root.querySelector(".storyline-tray")?.toggleAttribute("data-over", found === null);
    if (!found) return;
    const { slot, cards } = found;
    const next = cards[slot];
    const marker = element("div", undefined, "storyline-marker");
    const grid = root.querySelector(".storyline-grid");
    const box = (next ?? cards.at(-1)).getBoundingClientRect();
    marker.style.left = `${(next ? box.left : box.right) - grid.getBoundingClientRect().left + (next ? -5 : 1)}px`;
    grid.append(marker);
  }

  /** The line scrolls while the pointer stays near one of its ends. */
  function follow() {
    if (!drag?.active || !scroller) return;
    const box = scroller.getBoundingClientRect();
    const speed = drag.y < box.top || drag.y > box.bottom ? 0 : drag.x > box.right - 50 ? 12 : drag.x < box.left + (isLong() ? 50 : 190) && scroller.scrollLeft ? -12 : 0;
    if (speed) {
      scroller.scrollLeft += speed;
      mark(drag.x, drag.y);
    }
    drag.frame = requestAnimationFrame(follow);
  }

  function endDrag() {
    if (!drag) return;
    cancelAnimationFrame(drag.frame);
    drag.ghost?.remove();
    drag = null;
    root.classList.remove("is-dragging");
    root.querySelector(".storyline-marker")?.remove();
  }

  root.addEventListener("pointerdown", event => {
    const node = event.target.closest(".storyline-card[data-movable]");
    if (!node || event.button !== 0 || busy || proposal) return;
    drag = { id: node.dataset.event, node, pointer: event.pointerId, x: event.clientX, y: event.clientY, from: event.clientX, top: event.clientY, active: false };
  });
  root.addEventListener("pointermove", event => {
    if (!drag || event.pointerId !== drag.pointer) return;
    drag.x = event.clientX;
    drag.y = event.clientY;
    if (!drag.active) {
      if (Math.hypot(drag.x - drag.from, drag.y - drag.top) < DRAG_START) return;
      drag.active = true;
      root.setPointerCapture(drag.pointer);
      if (!root.querySelector(".storyline-tray")) root.append(drawTray([]));
      root.classList.add("is-dragging");
      drag.ghost = element("div", find(drag.id).title, "storyline-ghost");
      root.append(drag.ghost);
      drag.frame = requestAnimationFrame(follow);
    }
    drag.ghost.style.translate = `${drag.x + 12}px ${drag.y + 12}px`;
    // Over a chapter of the overview, the line goes there.
    const over = document.elementFromPoint(drag.x, drag.y)?.closest("[data-stretch]")?.dataset.stretch;
    if (over !== undefined && over !== drag.over) goTo(Number(over));
    drag.over = over;
    mark(drag.x, drag.y);
  });
  root.addEventListener("pointerup", event => {
    if (!drag || event.pointerId !== drag.pointer) return;
    const { id, active } = drag;
    const found = active ? slotAt(event.clientX, event.clientY) : undefined;
    endDrag();
    if (!active) return;
    // The click that follows a drag is not a selection.
    root.addEventListener("click", click => click.stopPropagation(), { capture: true, once: true });
    setTimeout(() => {
      if (found === undefined || found === null && !find(id)?.placed) draw();
      else void propose(id, found?.slot ?? null);
    });
  });
  window.addEventListener("resize", markCurrent);
  root.addEventListener("pointercancel", () => { endDrag(); draw(); });
  root.addEventListener("click", event => {
    const stretch = event.target.closest("[data-stretch]");
    if (stretch) return goTo(Number(stretch.dataset.stretch));
    const node = event.target.closest("[data-event]");
    if (node && !busy) select(node.dataset.event);
  });
  return {
    root,
    giveUp,
    show(next, conflicts) {
      view = next;
      troubled = conflicts;
      if (selected && !find(selected)) selected = null;
      if (person && !view.events.some(event => event.participants.includes(person))) person = null;
      removing = false;
      draw();
    },
    reset(id = null) {
      epoch += 1;
      endDrag();
      busy = removing = allRows = false;
      order = "story";
      selected = id;
      person = proposal = scroller = focus = null;
    },
  };
}

/** Records an event from the passage selected in the manuscript. */
export function createEventDialog({ $, element, request, notify, created, bookOf = () => null }) {
  const dialog = $("event-create");
  const form = dialog.querySelector("form");
  const title = $("event-title");
  const state = $("event-state");
  const place = $("event-place");
  const people = $("event-people");
  const error = $("event-error");
  const submit = form.querySelector(".button.primary");
  let project = null;
  let draft = null;
  let working = false;

  const showState = () => { place.disabled = state.value === "planned" || place.options.length < 2; };
  state.addEventListener("change", showState);
  form.querySelector(".button.secondary").addEventListener("click", () => dialog.close());
  dialog.addEventListener("close", () => { project = draft = null; });

  form.addEventListener("submit", async event => {
    event.preventDefault();
    if (working || !draft) return;
    working = submit.disabled = true;
    error.hidden = true;
    const id = project;
    const index = place.disabled || place.value === "" ? null : Number(place.value);
    try {
      await request("create_event", { anchor: draft.anchor, event: {
        title: title.value, state: state.value,
        participants: [...people.querySelectorAll("input:checked")].map(node => node.value),
        place: index === null ? null : { after: draft.line[index - 1]?.id ?? null, before: draft.line[index]?.id ?? null },
      } }, id);
      if (project !== id) return;
      dialog.close();
      created();
    } catch (failure) {
      if (project === id) {
        error.textContent = failure?.message ?? String(failure);
        error.hidden = false;
      }
    } finally {
      working = submit.disabled = false;
    }
  });

  return async function open(projectId, passage) {
    try {
      const [next, overview] = await Promise.all([request("draft_event", passage, projectId), request("narrative_overview", {}, projectId)]);
      project = projectId;
      draft = next;
      const files = new Map(overview.scenes.map(({ at, chapter }) => [at.scene_id, chapter]));
      const bookIn = id => bookOf(files.get(id))?.title ?? null;
      error.hidden = true;
      $("event-quote").textContent = `“${draft.anchor.quote}”`;
      const words = draft.anchor.quote.replace(/\s+/g, " ").trim().replace(/[.,;:]+$/, "");
      title.value = words.length > 80 ? `${words.slice(0, words.lastIndexOf(" ", 80)).trim() || words.slice(0, 80)}…` : words;
      state.value = "occurred";
      const named = new Set(draft.participants);
      const order = overview.characters.toSorted((a, b) => named.has(b.id) - named.has(a.id));
      people.replaceChildren(...order.map(({ id, name }) => {
        const row = element("label");
        const box = element("input");
        box.type = "checkbox";
        box.value = id;
        box.checked = named.has(id);
        row.append(box, ` ${name}`);
        return row;
      }));
      $("event-people-row").hidden = !order.length;
      place.replaceChildren(new Option(label("order-unknown"), ""),
        ...draft.line.length ? [new Option(label("at-start"), "0")] : [],
        ...placeGroups(draft.line, event => bookIn(event.scene_id)).flatMap(({ book, events }) => {
          const options = events.map(({ title: name, value }) => new Option(`${label("after")} « ${name} »`, String(value)));
          if (!book) return options;
          const group = element("optgroup");
          group.label = book;
          group.append(...options);
          return [group];
        }));
      // Nothing says that a book of a saga starts before the others.
      const startsLine = draft.line.length && bookIn(draft.line[0].scene_id) === bookIn(passage.scene_id);
      place.value = draft.after ? String(draft.line.findIndex(({ id }) => id === draft.after) + 1) : startsLine ? "0" : "";
      showState();
      dialog.showModal();
      title.select();
    } catch (failure) { notify(failure); }
  };
}
