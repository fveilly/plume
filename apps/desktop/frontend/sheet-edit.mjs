import { predicateName } from "./knowledge.mjs";
import { t } from "./localization.mjs";
import { chosenFor, createAdditions, likelyPassage, linesFor, traitsFor } from "./sheet-add.mjs";
import { storylineChange } from "./storyline.mjs";
import { createTextDraft, drawTexts } from "./text-edit.mjs";

const TITLE_CHARS = 160;
const tidy = text => text.split(/\s+/u).filter(Boolean).join(" ");
const label = key => t(`sheet-${key}`);
const upper = text => text[0].toLocaleUpperCase() + text.slice(1);
const PASSAGE_CHARS = 90;
const short = text => text.length > PASSAGE_CHARS ? `${text.slice(0, PASSAGE_CHARS).trimEnd()}…` : text;
const LINE_NAMES = { holds: "holds", here: "here", knowledge: "knows", belief: "believes" };
const lineName = line => upper(LINE_NAMES[line] ? label(LINE_NAMES[line]) : predicateName(line));
const plain = value => value.kind === "entity" ? value.entity.entity_id : value.text;
const samePeople = (left, right) => left.length === right.length && left.every(id => right.includes(id));

/** Whether a line can be written again: a value to type or to choose, in a passage that still reads the same. */
export const canCorrect = (row, passages) => ["text", "entity"].includes(row.value.kind) && Boolean(row.written || passages[row.since]?.source);

/** Every line of a sheet by its id. The changes of an event start with it. */
export function sheetRows({ traits = [], standing, events }) {
  // A trait holds whatever happens. Its passage has its own id.
  const always = traits.map(row => ({ ...row, since: row.id, argument_key: null, believed_by: null }));
  return new Map([...always, ...standing, ...events.flatMap(event => event.changes.map(row => ({ ...row, since: event.id })))].map(row => [row.id, row]));
}

/** What the author corrected on a sheet and has not saved yet. */
export function createStoryDraft() {
  const events = new Map();
  const changes = new Map();
  const isChanged = ({ first, title, participants }) => (tidy(title) && tidy(title) !== first.title) || !samePeople(participants, first.participants);
  const changedEvents = () => [...events.values()].filter(isChanged);
  return {
    /** The new value of a line: a text, the id of a page, null once removed, or undefined when it stays. */
    valueOf: id => changes.get(id)?.value,
    setValue(row, typed) {
      const value = row.value.kind === "text" ? tidy(typed) : typed;
      if (!value || value === plain(row.value)) changes.delete(row.id);
      else changes.set(row.id, { row, value });
    },
    remove(row) { changes.set(row.id, { row, value: null }); },
    restore(id) { changes.delete(id); },
    /** The event as the author last wrote it. */
    event({ id, revision, participants }, title) {
      if (!events.has(id)) events.set(id, { id, revision, title, participants: [...participants], first: { title, participants: [...participants] } });
      return events.get(id);
    },
    isChanged: id => events.has(id) && isChanged(events.get(id)),
    dirty: () => changes.size > 0 || changedEvents().length > 0,
    values: () => ({
      events: changedEvents().map(({ id, revision, title, participants, first }) => ({ id, revision, title: tidy(title) || first.title, participants })),
      changes: [...changes.values()].map(({ row, value }) => ({
        id: row.id,
        value: value === null ? null : row.value.kind === "text" ? { kind: "text", text: value } : { kind: "page", id: value },
      })),
    }),
    /** Follows a sheet that was read again, and returns the corrections whose line has gone. */
    follow(data) {
      const rows = sheetRows(data);
      const lost = [...changes.values()].filter(({ row }) => !rows.has(row.id))
        .map(({ row, value }) => ({ row, value, drop: () => changes.delete(row.id) }));
      for (const [id, event] of events) {
        const now = data.events.find(item => item.id === id);
        const same = now && data.passages[id]?.title === event.first.title && samePeople(now.participants, event.first.participants);
        if (same) event.revision = now.revision;
        else if (isChanged(event)) lost.push({ title: tidy(event.title) || event.first.title, drop: () => events.delete(id) });
        else events.delete(id);
      }
      return lost;
    },
    clear() {
      events.clear();
      changes.clear();
    },
  };
}

/**
 * Lets the author correct the lines of a sheet where they stand, and add others. `pages` are those
 * to choose from, and `story` reads the scenes and the paragraphs an event can rest on.
 */
export function createStoryEditor({ element, pages, story }) {
  const draft = createStoryDraft();
  const added = createAdditions();
  const texts = createTextDraft();
  /** The page whose sheet is drawn, with its data. */
  let page = null;
  let sheet = null;
  let scenes = null;
  /** What to draw again when a line changes: it can stand at several places. */
  let spots = new Map();
  let names = {};
  let rows = new Map();
  /** The places the author says are no part of the one on the page. */
  const apart = new Set();
  let open = 0;
  let later = null;

  function button(text, work, className) {
    const node = element("button", text, className);
    node.type = "button";
    node.addEventListener("click", work);
    return node;
  }

  function settle() {
    open -= 1;
    if (open || !later) return;
    const work = later;
    later = null;
    work();
  }

  const redraw = id => { for (const draw of spots.get(id) ?? []) draw(); };
  const place = (id, draw) => {
    if (!spots.has(id)) spots.set(id, []);
    spots.get(id).push(draw);
    draw();
  };

  /** The pages of the first kind come first. */
  function options(kind) {
    return [...pages].sort((left, right) => (right.kind === kind) - (left.kind === kind) || left.name.localeCompare(right.name));
  }

  function editButton(text, isChanged, work) {
    const node = button(text, work, "sheet-link sheet-edit");
    node.title = label("correct");
    node.toggleAttribute("data-changed", isChanged);
    return node;
  }

  /** Enter and leaving the field keep what is typed. Escape puts back what was there. */
  function closing(node, back, close) {
    let done = false;
    const finish = byKey => {
      if (done) return;
      done = true;
      close(byKey);
      settle();
    };
    node.addEventListener("keydown", event => {
      if (event.key !== "Enter" && event.key !== "Escape") return;
      if (event.key === "Enter" && event.target.matches("button, select")) return;
      event.preventDefault();
      event.stopPropagation();
      if (event.key === "Escape") back();
      finish(true);
    });
    open += 1;
    return finish;
  }

  function suggestPlaces(field) {
    const known = element("datalist");
    known.id = "sheet-places";
    known.append(...pages.filter(page => page.kind === "location").map(({ name }) => new Option(name)));
    field.setAttribute("list", known.id);
    return known;
  }

  function valueField(row, spot, tell) {
    const before = draft.valueOf(row.id);
    const now = before ?? plain(row.value);
    let field;
    if (row.value.kind === "entity") {
      field = element("select");
      field.append(...options(pages.find(page => page.id === now)?.kind).map(({ id, name }) => new Option(name, id)));
      if (!pages.some(({ id }) => id === now)) field.prepend(new Option(names[now], now));
      field.value = now;
    } else {
      field = element("input");
      Object.assign(field, { type: "text", value: now });
      if (row.predicate === "place") spot.append(suggestPlaces(field));
    }
    field.className = "sheet-field";
    // The words around the value stay in view, such as what a person holds.
    const caption = tell({ ...corrected(row, now), value: { kind: "text", text: "" } }).trim();
    if (caption) spot.prepend(`${caption} `);
    field.setAttribute("aria-label", [label("correct"), caption].filter(Boolean).join(" "));
    const back = () => { if (before === undefined) draft.restore(row.id); else draft.setValue(row, before); };
    const finish = closing(field, back, byKey => {
      redraw(row.id);
      if (byKey) spot.querySelector("button")?.focus({ preventScroll: true });
    });
    field.addEventListener("input", () => draft.setValue(row, field.value));
    field.addEventListener("blur", () => finish(false));
    spot.append(field);
    field.focus({ preventScroll: true });
    field.select?.();
  }

  /** One value that stands or changes. `tell` words the line once it has another value. */
  function value(id, text, tell, passages) {
    const row = rows.get(id);
    const spot = element("span", undefined, "sheet-item");
    place(id, () => {
      const now = draft.valueOf(id);
      if (now === null) return drawTaken(spot, text, () => { draft.restore(id); redraw(id); });
      const shown = now === undefined ? text : tell(corrected(row, now));
      const mark = button("×", () => { draft.remove(row); redraw(id); spot.querySelector("button")?.focus({ preventScroll: true }); }, "sheet-remove");
      mark.title = label("wrong");
      mark.setAttribute("aria-label", `${label("wrong")} : ${shown}`);
      spot.replaceChildren(canCorrect(row, passages)
        ? editButton(shown, now !== undefined, () => { spot.replaceChildren(); valueField(row, spot, tell); })
        : element("span", shown), mark);
    });
    return spot;
  }

  /** A line taken away, with the way back. */
  function drawTaken(spot, text, restore) {
    const back = button(t("page-restore"), restore, "text-button");
    back.setAttribute("aria-label", `${t("page-restore")} : ${text}`);
    spot.replaceChildren(element("s", text), " ", back);
  }

  /** A place the page counts as a part of its own. The same words can stand at several visits. */
  function part(at) {
    const spot = element("small", undefined, "sheet-item muted");
    const key = `part|${at}`;
    place(key, () => {
      if (apart.has(at)) return drawTaken(spot, at, () => { apart.delete(at); redraw(key); });
      const mark = button("×", () => { apart.add(at); redraw(key); spot.querySelector("button")?.focus({ preventScroll: true }); }, "sheet-remove");
      mark.title = label("elsewhere");
      mark.setAttribute("aria-label", `${label("elsewhere")} : ${at}`);
      spot.replaceChildren(at, mark);
    });
    return spot;
  }

  function titleField(item) {
    const title = element("input");
    Object.assign(title, { type: "text", value: item.title, maxLength: TITLE_CHARS, placeholder: t("storyline-event-title") });
    title.setAttribute("aria-label", t("storyline-event-title"));
    title.addEventListener("input", () => { item.title = title.value; });
    return title;
  }

  function peopleField(item) {
    const people = element("div", undefined, "sheet-people");
    function drawPeople() {
      const add = element("select");
      add.setAttribute("aria-label", label("add-person"));
      add.append(new Option(label("add-person"), ""), ...options("character").filter(({ id }) => !item.participants.includes(id)).map(({ id, name }) => new Option(name, id)));
      add.addEventListener("change", () => {
        item.participants = [...item.participants, add.value];
        drawPeople();
        people.querySelector("select").focus({ preventScroll: true });
      });
      people.replaceChildren(element("span", t("storyline-event-people"), "muted"), ...item.participants.map(id => {
        const chip = element("span", names[id], "sheet-chip");
        const leave = button("×", () => {
          item.participants = item.participants.filter(other => other !== id);
          drawPeople();
          people.querySelector("select").focus({ preventScroll: true });
        }, "sheet-chip-remove");
        leave.setAttribute("aria-label", `${label("leave-person")} ${names[id]}`);
        chip.append(leave);
        return chip;
      }), add);
    }
    drawPeople();
    return people;
  }

  function eventForm(item, spot) {
    const before = { title: item.title, participants: [...item.participants] };
    const form = element("div", undefined, "sheet-event-form");
    const title = titleField(item);
    const finish = closing(form, () => Object.assign(item, before), () => {
      redraw(item.id);
      spot.querySelector("button")?.focus({ preventScroll: true });
    });
    form.append(title, peopleField(item), button(t("close"), () => finish(true), "text-button"));
    spot.replaceChildren(form);
    title.focus({ preventScroll: true });
  }

  /** A field with its name in front. */
  function named(text, field) {
    const box = element("label", undefined, "sheet-form-field");
    box.append(element("span", text, "muted"), field);
    return box;
  }

  function choice(rows, value, work) {
    const field = element("select");
    field.append(...rows.map(([id, text]) => new Option(text, id)));
    field.value = value;
    field.addEventListener("change", () => work(field.value));
    return field;
  }

  /** The events a line can hold from: those added on this page, then its own, the latest first. */
  function eventChoices() {
    const own = sheet.events.filter(({ id }) => sheet.passages[id]?.source);
    return [
      ...added.events().filter(added.isFilled).map(({ key, title }) => [key, tidy(title)]).reverse(),
      ...[...own.filter(event => event.placed).reverse(), ...own.filter(event => !event.placed)].map(({ id }) => [id, sheet.passages[id].title]),
    ];
  }

  function changeForm(item, spot, closed) {
    const before = { ...item };
    const form = element("div", undefined, "sheet-event-form");
    const finish = closing(form, () => Object.assign(item, before), closed);
    const value = element("span", undefined, "sheet-form-value");
    function drawValue() {
      const kind = chosenFor(item.line);
      let field;
      if (kind) {
        field = choice([["", label("choose")], ...options(kind).filter(({ id }) => id !== page).map(({ id, name }) => [id, name])], item.value, now => { item.value = now; });
        value.replaceChildren(field);
      } else {
        field = element("input");
        Object.assign(field, { type: "text", value: item.value });
        field.addEventListener("input", () => { item.value = field.value; });
        value.replaceChildren(field, ...item.line === "place" ? [suggestPlaces(field)] : []);
      }
      field.setAttribute("aria-label", lineName(item.line));
      return field;
    }
    const line = choice(linesFor(pages.find(({ id }) => id === page)?.kind).map(id => [id, lineName(id)]), item.line, now => {
      if (Boolean(chosenFor(now)) || Boolean(chosenFor(item.line))) item.value = "";
      item.line = now;
      drawValue().focus({ preventScroll: true });
    });
    line.setAttribute("aria-label", label("add-line"));
    const top = element("div", undefined, "sheet-form-row");
    top.append(line, value);
    form.append(top, named(label("since"), choice(eventChoices(), item.event, now => { item.event = now; })), button(t("close"), () => finish(true), "text-button"));
    spot.replaceChildren(form);
    drawValue().focus({ preventScroll: true });
  }

  function traitForm(item, spot, closed) {
    const before = { ...item };
    const form = element("div", undefined, "sheet-event-form");
    const finish = closing(form, () => Object.assign(item, before), closed);
    const kind = choice(traitsFor(pages.find(({ id }) => id === page)?.kind).map(id => [id, lineName(id)]), item.kind, now => { item.kind = now; value.focus({ preventScroll: true }); });
    kind.setAttribute("aria-label", label("add-trait"));
    const value = element("input");
    Object.assign(value, { type: "text", value: item.value });
    value.setAttribute("aria-label", label("traits"));
    value.addEventListener("input", () => { item.value = value.value; });
    const box = element("span", undefined, "sheet-form-value");
    box.append(value);
    const top = element("div", undefined, "sheet-form-row");
    top.append(kind, box);
    form.append(top, button(t("close"), () => finish(true), "text-button"));
    spot.replaceChildren(form);
    value.focus({ preventScroll: true });
  }

  /** The scene that tells the last event of the page, where the author is likely to add another. */
  function usualScene(rows) {
    const { source } = sheet.passages[sheet.events.findLast(({ id, placed }) => placed && sheet.passages[id]?.source)?.id] ?? {};
    return (source && rows.find(row => row.document_id === source.document_id && row.byte_range.start <= source.byte_range.start && source.byte_range.start < row.byte_range.end)) ?? rows[0];
  }

  /** Where the book tells an added event, and when it happens. Plume suggests both. */
  function passageFields(item) {
    const box = element("div", undefined, "sheet-form-passage");
    const alert = element("p");
    alert.setAttribute("role", "alert");
    let rows = [];
    let data = null;
    let turn = 0;

    function drawPlace() {
      const { after } = data.passages.find(({ anchor }) => anchor === item.anchor) ?? {};
      const bookOf = scene => rows.find(({ scene_id }) => scene_id === scene)?.book;
      const [first] = data.line;
      // Nothing says that a book of a saga starts before the others.
      if (!item.placed) item.place = after ? { kind: "after", id: after } : first && bookOf(first.scene_id) === bookOf(item.scene) ? { kind: "start" } : { kind: "unknown" };
      const when = choice([["unknown", upper(t("storyline-order-unknown"))], ...first ? [["start", upper(t("storyline-at-start"))]] : [],
        ...data.line.map(({ id, title }) => [id, `${upper(t("storyline-after"))} « ${title} »`])], item.place.id ?? item.place.kind, now => {
        item.placed = true;
        item.place = ["unknown", "start"].includes(now) ? { kind: now } : { kind: "after", id: now };
      });
      when.disabled = item.state === "planned";
      const state = choice(["occurred", "planned", "uncertain"].map(id => [id, t(`timeline-${id}`)]), item.state, now => {
        item.state = now;
        when.disabled = now === "planned";
      });
      return [named(t("storyline-event-place"), when), named(t("storyline-event-state"), state)];
    }

    function draw() {
      const quotes = data.passages.map(({ anchor }) => tidy(anchor.quote));
      const kept = item.picked ? data.passages.findIndex(({ anchor }) => anchor.span_sha256 === item.anchor?.span_sha256) : -1;
      item.anchor = data.passages[kept >= 0 ? kept : likelyPassage(item.title, quotes)]?.anchor ?? null;
      const scene = choice(rows.map(row => [row.scene_id, row.name]), item.scene, now => {
        Object.assign(item, { scene: now, picked: false, placed: false });
        void read();
      });
      const passage = choice(quotes.map((quote, index) => [index, short(quote)]), data.passages.findIndex(({ anchor }) => anchor === item.anchor), now => {
        Object.assign(item, { anchor: data.passages[now].anchor, picked: true });
        draw();
      });
      box.replaceChildren(named(label("told-in"), scene), named(label("passage"), passage), ...drawPlace(), alert);
    }

    async function read() {
      const stamp = ++turn;
      try {
        scenes ??= story.scenes();
        rows = await scenes;
        if (!rows.length) throw new Error(label("no-passage"));
        const row = rows.find(({ scene_id }) => scene_id === item.scene) ?? usualScene(rows);
        const next = await story.passages(row.document_id, row.scene_id);
        if (stamp !== turn) return;
        item.scene = row.scene_id;
        item.sceneName = row.name;
        data = next;
        alert.textContent = data.passages.length ? "" : label("no-passage");
        draw();
      } catch (error) {
        scenes = null;
        alert.textContent = String(error?.message ?? error);
        box.append(alert);
      }
    }
    return { box, read, follow: () => { if (data && !item.picked) draw(); } };
  }

  function addedEventForm(item, spot, closed) {
    const before = { ...item };
    const form = element("div", undefined, "sheet-event-form");
    const finish = closing(form, () => Object.assign(item, before), closed);
    const title = titleField(item);
    const passage = passageFields(item);
    title.addEventListener("input", passage.follow);
    form.append(title, peopleField(item), passage.box, button(t("close"), () => finish(true), "text-button"));
    spot.replaceChildren(form);
    title.focus({ preventScroll: true });
    void passage.read();
  }

  const valueName = ({ line, value }) => chosenFor(line) ? names[value] : tidy(value);
  const describe = item => "kind" in item ? `${lineName(item.kind)} : ${tidy(item.value)}` : "title" in item
    ? [tidy(item.title), item.sceneName].filter(Boolean).join(" · ")
    : `${lineName(item.line)} : ${valueName(item)} · ${label("since").toLocaleLowerCase()} « ${eventChoices().find(([id]) => id === item.event)?.[1] ?? "—"} »`;

  /** The lines the author adds, and the button for another one. */
  function adder(what) {
    const isEvent = what === "events";
    const isTrait = what === "traits";
    const kind = pages.find(({ id }) => id === page)?.kind;
    const box = element("div", undefined, "sheet-added");
    const more = button(label(isTrait ? "add-trait" : isEvent ? "add-event" : "add-line"), () => {
      show(isTrait ? added.addTrait({ kind: traitsFor(kind)[0], value: "" }) : isEvent
        ? added.addEvent({ key: crypto.randomUUID(), title: "", participants: [page], state: "occurred", place: { kind: "unknown" }, anchor: null })
        : added.addChange({ line: linesFor(kind)[0], value: "", event: eventChoices()[0][0] }), true);
    }, "text-button sheet-add");
    const needed = element("p", label("add-needs-event"), "sheet-foot");
    place(`added|${what}`, () => {
      more.hidden = !isEvent && !isTrait && !eventChoices().length;
      needed.hidden = !more.hidden;
    });

    function show(item, isNew) {
      const spot = element("div", undefined, "sheet-item");
      const drop = () => {
        added.drop(item);
        spot.remove();
        // What was said to hold from a dropped event has gone with it.
        redraw("added|lines");
        redraw("added|changes");
      };
      const form = isTrait ? traitForm : isEvent ? addedEventForm : changeForm;
      const closed = byKey => {
        if (!added.isFilled(item)) {
          drop();
          if (byKey) more.focus({ preventScroll: true });
          return;
        }
        draw();
        if (isEvent) { redraw("added|lines"); redraw("added|changes"); }
        if (byKey) spot.querySelector("button")?.focus({ preventScroll: true });
      };
      const draw = () => {
        const text = describe(item);
        const mark = button("×", () => { drop(); more.focus({ preventScroll: true }); }, "sheet-remove");
        mark.title = label("drop");
        mark.setAttribute("aria-label", `${label("drop")} : ${text}`);
        const line = editButton(text, true, () => form(item, spot, closed));
        if (item.anchor) line.title = `“${tidy(item.anchor.quote)}”`;
        spot.replaceChildren(line, mark);
      };
      if (!isEvent && !isTrait) {
        const again = () => {
          if (!added.changes().includes(item)) spot.remove();
          else if (!spot.querySelector(".sheet-event-form")) draw();
        };
        if (!spots.has("added|lines")) spots.set("added|lines", []);
        spots.get("added|lines").push(again);
      }
      box.insertBefore(spot, more);
      if (isNew) form(item, spot, closed);
      else draw();
    }
    box.append(more, needed);
    for (const item of isTrait ? added.traits() : isEvent ? added.events() : added.changes()) show(item, false);
    return box;
  }

  /** The title and the people of an event. */
  function event(source, title, passages) {
    const spot = element("span", undefined, "sheet-event");
    place(source.id, () => {
      const item = draft.event(source, title);
      if (!passages[source.id]?.source) { spot.replaceChildren(element("span", title)); return; }
      const shown = tidy(item.title) || title;
      const parts = [editButton(shown, draft.isChanged(source.id), () => eventForm(item, spot))];
      if (!samePeople(item.participants, source.participants)) {
        parts.push(element("p", `${t("storyline-event-people")} : ${item.participants.map(id => names[id]).join(", ") || "—"}`));
      }
      spot.replaceChildren(...parts);
    });
    return spot;
  }

  const corrected = (row, now) => ({ ...row,
    // What a piece of knowledge or a link is about is worded again with it.
    argument_key: ["knowledge", "relationship"].includes(row.predicate) ? null : row.argument_key,
    value: row.value.kind === "text" ? { ...row.value, text: now } : { ...row.value, entity: { ...row.value.entity, entity_id: now } } });

  /** Starts a new drawing of the sheet, with what no longer has a line on it. */
  function begin(data, id) {
    spots = new Map();
    open = 0;
    sheet = data;
    page = id;
    names = { ...data.names, ...Object.fromEntries(pages.map(({ id, name }) => [id, name])) };
    rows = sheetRows(data);
    const parts = new Set(data.stays?.map(({ at }) => at));
    for (const at of apart) if (!parts.has(at)) apart.delete(at);
    const lost = draft.follow(data).map(({ title, row, value: now, drop }) => {
      const line = element("p", `${label("lost")} ${title ?? storylineChange(now === null ? row : corrected(row, now), names)} `, "sheet-undo");
      line.append(button(t("page-discard-confirm"), () => { drop(); line.remove(); }, "text-button"));
      return line;
    });
    for (const { title, drop } of texts.follow(data.article?.parts ?? [])) {
      const line = element("p", `${label("lost")} ${title} `, "sheet-undo");
      line.append(button(t("page-discard-confirm"), () => { drop(); line.remove(); }, "text-button"));
      lost.push(line);
    }
    for (const item of added.lost(data.events.map(event => event.id))) {
      const line = element("p", `${label("lost")} ${lineName(item.line)} : ${valueName(item)} `, "sheet-undo");
      line.append(button(t("page-discard-confirm"), () => { added.drop(item); line.remove(); redraw("added|lines"); }, "text-button"));
      lost.push(line);
    }
    return data.traits?.length || data.standing.length || data.events.length ? [...lost, element("p", label("correct-help"), "sheet-foot")] : lost;
  }

  /** Keeps the page as it is while the author is in a field. */
  function hold(field) {
    field.addEventListener("focus", () => { open += 1; });
    field.addEventListener("blur", settle);
  }

  return {
    begin, value, part, event, adder,
    /** What stays true of the page, as the author has corrected it so far. */
    traits: traits => [...traits.flatMap(row => {
      const now = draft.valueOf(row.id);
      return now === null ? [] : [{ predicate: row.predicate, text: now ?? row.value.text }];
    }), ...added.traits().filter(({ value }) => tidy(value)).map(({ kind, value }) => ({ predicate: kind, text: tidy(value) }))],
    /** The text of the page, one field for each part. */
    texts: parts => drawTexts({ element, draft: texts, parts, names, hold }),
    /** The names of the sheet and of every page that can be chosen. */
    names: () => names,
    dirty: () => draft.dirty() || added.dirty() || texts.dirty() || apart.size > 0,
    values: () => ({ ...draft.values(), ...added.values(page, names, label("no-passage")), texts: texts.values(page), elsewhere: [...apart].map(at => ({ place: at, page })) }),
    /** Forgets every correction, and the fields left open. */
    clear() {
      draft.clear();
      added.clear();
      texts.clear();
      apart.clear();
      open = 0;
      later = null;
    },
    /** Runs `work` now, or once the author has left the field they are in. */
    whenIdle(work) {
      if (open) later = work;
      else work();
    },
  };
}
