import { formatNumber, locale, t } from "./localization.mjs";
import { watchResearch } from "./research-activity.mjs";
import { analysisState } from "./bible-model.mjs";

const label = id => t(`analysis-${id}`);
const KINDS = ["character", "location", "institution", "object"];

const duration = ({ amount, unit }) => new Intl.NumberFormat(locale, { style: "unit", unit, unitDisplay: "long" }).format(amount);

/** How a scene stands to the one told before it, such as "2 days later". */
export function timeText({ relation, delay }) {
  return delay && relation !== "same" ? `${duration(delay)} ${label(`${relation}-by`)}` : label(relation);
}

/** Names are kept as the text writes them. Here each one starts a label. */
const capital = text => text && text[0].toLocaleUpperCase(locale) + text.slice(1);

/** What an event changes, as one line: whose, what, and its new value. */
export function changeText({ subject, kind, value, believed_by }) {
  const text = `${capital(subject)} · ${label(`change-${kind}`)} : ${kind === "holder" && value ? capital(value) : value ?? label("no-longer")}`;
  return believed_by ? `${text} (${label("believed-by")} ${believed_by})` : text;
}

/** The events that come first in the story though the scene tells them later. */
export const toldLater = (events, index) => events[index].after.filter(earlier => earlier > index).map(earlier => events[earlier]?.title).filter(Boolean);

/** The participants the title does not already name. */
export const othersIn = ({ title, who }) => who.filter(name => !title.toLocaleLowerCase(locale).includes(name.toLocaleLowerCase(locale)));

/** An event the author still has to answer. */
export const isWaiting = ({ status }) => ["open", "partial", "outdated"].includes(status);

/** Why an event cannot be accepted with the others: a doubtful or shared name, two changes that
    disagree, or a confirmed event it may only repeat. */
export const needsLook = event => isWaiting(event) && (event.unclear.length > 0 || event.doubtful.length > 0 || Boolean(event.resembles) || event.change_states.includes("clashing"));

/** What only the author can settle: names that may be someone else's, and the events that
    wait for another reason. An event held back by a name follows the answer about it. */
export const toCheck = found => ({
  twins: found.twins ?? [],
  names: doubtfulNames(found),
  places: found.places ?? [],
  scenes: found.scenes.filter(({ simulated }) => !simulated).map(scene => ({ scene, indexes: scene.events.flatMap((event, index) =>
    isWaiting(event) && !event.ready && !event.doubtful.length ? [index] : []) })).filter(({ indexes }) => indexes.length),
});

/** Whether the analysis has events to add to a scene, or earlier ones of its own to replace. */
export const canRecord = ({ events, others }) => events.some(event => event.ready) || others.some(event => !event.confirmed);

/** Recorded by the analysis alone. The author has not confirmed it. */
export const isFound = event => Boolean(event.event_id) && !event.confirmed;

/** Names that hold events back until the author says whom they mean. */
export function doubtfulNames({ names, scenes }) {
  const held = new Set(scenes.flatMap(scene => scene.events).flatMap(event => event.doubtful));
  return names.filter(item => held.has(item.name) && item.alike.length);
}

/** People, places and groups the story comes back to, which deserve a page of their own. */
export const lastingNames = names => names.filter(item => item.kind !== "object" && comesBack(item)).map(({ name }) => name);

/** Without a page yet, and met more than once under this name. */
const comesBack = ({ pages, ignored, alike, scenes, returns, same_place }) =>
  !pages.length && !ignored && !alike.length && !same_place && (scenes > 1 || returns);

const billed = ({ billing_mode }) => ["metered_api", "subscription_allowance"].includes(billing_mode);

/** What the model has still to read: the scenes without an analysis or without their traits, names
    to compare, and pages whose traits repeat each other. */
export const unreadTexts = ({ scenes, uncompared, ungrouped }) => [
  ...scenes.filter(({ analyzed, lacks_traits }) => !analyzed || lacks_traits)
    .map(({ analyzed, scene_sha256 }) => analyzed ? `traits ${scene_sha256}` : scene_sha256), ...uncompared ? [`names ${uncompared}`] : [],
  ...ungrouped ? [`pages ${ungrouped}`] : []];

/** How long the text has to rest before Plume looks at what a change left behind. */
const REST_MS = 10_000;

/** An event the analysis recorded whose words moved a little, such as by a comma. The reading of
    the scene still holds, so it can be recorded again without a model. */
export const isLoose = ({ ready, status }) => ready && status === "outdated";

/** The names of a kind to show at first, and how many more were seen only once. */
export function commonNames(names) {
  const common = names.filter(item => item.scenes > 1 || item.returns);
  return names.length - common.length < 4 ? { shown: names, rare: 0 } : { shown: common, rare: names.length - common.length };
}

export function createAnalysis({ $, element, button, request, notify, save, approve, stop, progressOf, chapterTitle, jump, openCandidates, background, open, isOpen, isBusy, onCheck, onPages, onStatus = () => {} }) {
  /** Every scene in detail, and what the author has to settle. */
  const panel = $("analysis-results");
  const review = $("world-review");
  const start = $("analysis-start");
  const status = $("analysis-status");
  const bar = $("analysis-progress");
  let project = null;
  let found = null;
  let running = null;
  let outcome = "";
  /** How the last analysis ended when it did not go to its end: `stopped` or `failed`. */
  let ended = null;
  let answering = false;
  /** The new name whose choices are shown. */
  let chosen = null;
  /** Pages picked for shared names, by scene and name. */
  const picked = new Map();
  /** Scenes with nothing left to answer when the view opened. They start folded. */
  let folded = new Set();
  /** Kinds whose names seen only once are shown too. */
  const expanded = new Set();
  let removing = false;
  let timer;
  /** The scenes to read, whole or only for their traits. */
  const pending = () => found.pending + (found.traits_pending ?? 0);

  /** How many answers the author could give. None of them holds anything else back. */
  const checks = () => {
    if (!found) return 0;
    const { twins, names, places, scenes } = toCheck(found);
    return twins.length + names.length + places.length + scenes.reduce((sum, { indexes }) => sum + indexes.length, 0);
  };
  const readyCount = () => found.scenes.flatMap(scene => scene.events).filter(event => event.ready).length;

  const count = (number, key) => `${formatNumber(number)} ${label(number === 1 ? key : `${key}s`)}`;
  const place = file => chapterTitle(file);

  function render() {
    start.hidden = Boolean(running);
    $("analysis-stop").hidden = !running;
    bar.hidden = !running;
    if (running) {
      bar.max = running.total || 1;
      bar.value = running.read;
      $("analysis-stop").disabled = running.stopping;
      const current = Math.min(running.read + 1, running.total);
      status.textContent = running.stopping ? label("stopping")
        : running.phase === "comparing" ? label("comparing")
        : running.phase === "grouping" ? [label("grouping"), running.scene].filter(Boolean).join(" · ")
        : `${label(running.phase)} ${formatNumber(current)}/${formatNumber(running.total)}${running.scene ? ` · ${running.scene}` : ""}`;
      if (running.total) background.job("analysis", {
        title: label("title"), text: status.textContent, value: running.read, current, max: running.total,
        // Shown on every screen: leaving this one does not draw the job again.
        open: () => open(false), stop: running.stopping ? null : halt,
      });
    } else if (found) {
      const isNew = found.pending === found.scenes.length;
      start.textContent = label(isNew ? "start" : "update");
      start.title = isNew || !pending() ? "" : label("update-help");
      start.hidden = !unreadTexts(found).length && !readyCount() && !found.traits_ready;
      const events = found.scenes.flatMap(scene => scene.events);
      const waiting = checks();
      status.textContent = [outcome, !found.scenes.length ? label("no-scenes") : !isNew
        ? `${pending() ? `${count(pending(), "scene")} ${label("to-update")}` : label("up-to-date")} · ${count(found.names.length, "name")} · ${count(events.length, "event")}${events.length ? ` · ${waiting ? `${formatNumber(waiting)} ${label("to-review")}` : label("all-reviewed")}` : ""}`
        : label("intro")].filter(Boolean).join(" ");
    } else {
      start.hidden = true;
      status.textContent = "";
    }
    drawReview();
    drawFindings();
    onCheck(checks(), found?.minor ?? []);
    onStatus(analysisState({ running, ended, scenes: found?.scenes.length ?? 0, unread: found?.pending ?? 0, pending: found ? pending() : 0 }));
  }

  function passage(text, source, className) {
    const node = button(text, () => void jump(source).catch(notify), className);
    node.title = label("go-to-passage");
    node.disabled = false;
    return node;
  }

  const act = (text, work, key, className = "text-button") => {
    const node = button(text, () => void work(), className);
    node.dataset.key = key;
    node.disabled = locked();
    return node;
  };

  /** Answers wait while the analysis writes to the bible. */
  const locked = () => answering || Boolean(running) && running.phase !== "reading";

  /** Sends one answer of the author and shows what it changed. */
  async function answer(command) {
    const id = project;
    if (!id || locked()) return false;
    const key = document.activeElement?.dataset?.key;
    answering = true;
    outcome = "";
    removing = false;
    render();
    try {
      if (!await save()) return false;
      const done = await request("answer_story_analysis", { answer: command }, id);
      if (project !== id) return false;
      found = done.analysis;
      onPages();
      if (done.conflicts.length) {
        outcome = `${label("order-conflict")} ${done.conflicts.map(title => `« ${title} »`).join(", ")}.`;
        // The line that shows it belongs to the Story Bible.
        if (!isOpen()) notify(outcome);
      }
      return true;
    } catch (error) {
      notify(error);
      if (project === id) await load(id).catch(() => {});
      return false;
    } finally {
      answering = false;
      if (project === id) {
        render();
        // The button pressed may be gone. The keyboard then stays with its scene or name.
        const nodes = [review, panel].filter(root => root.checkVisibility()).flatMap(root => [...root.querySelectorAll("[data-key]")]);
        const find = wanted => wanted && nodes.find(node => node.dataset.key === wanted && !node.disabled);
        const scope = key?.split("|")[0];
        const next = find(key) ?? nodes.find(node => node.dataset.key.startsWith(`${scope}|`) && !node.disabled);
        next?.focus({ preventScroll: true });
      }
    }
  }

  function drawNames() {
    const section = element("section", undefined, "analysis-names");
    const shown = found.names.filter(item => !item.ignored || item.pages.length);
    for (const kind of KINDS) {
      const names = shown.filter(item => item.kind === kind);
      if (!names.length) continue;
      const row = element("div", undefined, "analysis-kind");
      const list = element("div", undefined, "analysis-chips");
      names.sort((a, b) => b.scenes - a.scenes);
      const { shown: common, rare } = expanded.has(kind) ? { shown: names, rare: 0 } : commonNames(names);
      list.append(...common.map(item => {
        if (item.pages.length && !item.also.length) return item.source ? passage(capital(item.name), item.source, "analysis-chip") : element("span", capital(item.name), "analysis-chip");
        const chip = act(capital(item.name), () => { chosen = chosen === item.name ? null : item.name; render(); }, `name|${item.name}`, "analysis-chip");
        chip.setAttribute("aria-expanded", String(chosen === item.name));
        if (!item.pages.length) {
          chip.dataset.new = "true";
          chip.append(element("span", ` (${label("new")})`, "sr-only"));
        }
        if (item.also.length) chip.append(element("small", ` + ${formatNumber(item.also.length)}`, "muted"));
        return chip;
      }));
      if (rare) list.append(act(`+ ${formatNumber(rare)} ${label("seen-once")}`, () => { expanded.add(kind); render(); }, `name|${kind}`));
      row.append(element("h3", label(`${kind}s`)), list);
      section.append(row);
      const item = names.find(({ name, pages, also }) => name === chosen && (!pages.length || also.length));
      if (item) section.append(drawNameChoices(item, shown));
    }
    const missing = shown.filter(comesBack).map(item => item.name);
    if (missing.length) {
      const legend = element("p", label("new-names"), "analysis-legend");
      if (missing.length > 1) legend.append(act(`${label("create-pages")} (${formatNumber(missing.length)})`, () => answer({ operation: "create_pages", names: missing }), "name|all"));
      section.append(legend);
    }
    const ignored = found.names.filter(item => item.ignored && !item.pages.length);
    if (ignored.length) {
      const line = element("p", `${label("ignored")} `, "analysis-ignored");
      line.append(...ignored.map(item => {
        const restore = act(capital(item.name), () => answer({ operation: "restore_name", name: item.name }), `name|${item.name}`);
        restore.title = label("restore");
        return restore;
      }));
      section.append(line);
    }
    return section;
  }

  /** What the author can do with a name that has no page, or that stands for several. */
  function drawNameChoices(item, names) {
    const bar = element("div", undefined, "analysis-name-choices");
    bar.setAttribute("role", "group");
    bar.setAttribute("aria-label", capital(item.name));
    const settle = command => { chosen = null; return answer(command); };
    if (item.also.length) {
      bar.append(element("span", `${label("also")} ${item.also.map(name => `« ${capital(name)} »`).join(", ")}`));
      bar.append(...item.also.map(name => act(`${label("separate")} « ${capital(name)} »`, () => separate(name), `name|separate|${name}`)));
    }
    if (item.pages.length) {
      if (item.source) bar.append(passage(label("go-to-passage"), item.source, "text-button"));
      return bar;
    }
    bar.append(act(label("create-page"), () => settle({ operation: "create_pages", names: [item.name] }), "name|create", "secondary compact"));
    const others = names.filter(other => other.name !== item.name).sort((a, b) => a.name.localeCompare(b.name, locale));
    if (others.length) {
      const same = element("select");
      same.setAttribute("aria-label", label("same-as"));
      same.disabled = locked();
      same.append(new Option(label("same-as"), ""), ...others.map(other => new Option(capital(other.name), other.pages.length === 1 ? other.pages[0] : other.name)));
      same.addEventListener("change", () => { if (same.value) void settle({ operation: "same_as", name: item.name, other: same.value }); });
      bar.append(same);
    }
    bar.append(act(label("ignore"), () => settle({ operation: "ignore_name", name: item.name }), "name|ignore"));
    if (item.source) bar.append(passage(label("go-to-passage"), item.source, "text-button"));
    return bar;
  }

  /** Gives a name back to someone else, and records again what it had been used for. */
  async function separate(name) {
    const recorded = () => new Map(found.scenes.map(scene => [scene.scene_id, scene.events.filter(isFound).length]));
    const before = recorded();
    chosen = null;
    if (!await answer({ operation: "separate", name })) return;
    const after = recorded();
    await record(scene => after.get(scene.scene_id) < before.get(scene.scene_id));
  }

  const target = scene => ({ scene_id: scene.scene_id, run_id: scene.run_id });

  /** The pages picked for the shared names of these events, or nothing while one is missing. */
  function pagesFor(scene, events) {
    const pages = {};
    for (const { name } of events.flatMap(event => event.unclear)) {
      const page = picked.get(`${scene.scene_id}|${name}`);
      if (!page) return null;
      pages[name] = page;
    }
    return pages;
  }

  function accept(scene, indexes) {
    const pages = pagesFor(scene, indexes.map(index => scene.events[index]));
    if (pages) return answer({ operation: "accept", ...target(scene), events: indexes, pages });
  }

  /** Without the wrong change, nothing keeps the other one out of the bible. */
  async function removeChange(scene, event, index, place) {
    if (await answer({ operation: "refuse", ...target(scene), event: index, change: place }) && event.event_id) {
      await record(({ scene_id }) => scene_id === scene.scene_id);
    }
  }

  function drawChange(scene, event, index, change, place) {
    const state = event.change_states[place];
    const line = element("li", undefined, "analysis-change");
    line.dataset.state = state;
    line.append(element("span", changeText(change)));
    const key = `${scene.scene_id}|${index}.${place}`;
    if (scene.simulated || !isWaiting(event) && event.status !== "recorded") return line;
    if (["open", "clashing"].includes(state)) {
      const remove = act("×", () => removeChange(scene, event, index, place), key, "analysis-remove");
      remove.title = label("remove-change");
      remove.setAttribute("aria-label", `${label("remove-change")} : ${changeText(change)}`);
      line.append(remove);
    } else if (state === "refused") {
      line.append(act(label("restore"), () => answer({ operation: "restore", ...target(scene), event: index, change: place }), key));
    }
    return line;
  }

  function drawUnclear(scene, { name, pages }) {
    const row = element("label", undefined, "analysis-unclear");
    const select = element("select");
    const key = `${scene.scene_id}|${name}`;
    select.disabled = locked();
    select.append(new Option(label("choose-page"), ""), ...pages.map((page, index) => new Option(`${page.name} · ${t(`wiki-kind-${page.kind}`, page.kind)} ${formatNumber(index + 1)}`, page.id)));
    select.value = picked.get(key) ?? "";
    select.addEventListener("change", () => {
      if (select.value) picked.set(key, select.value);
      else picked.delete(key);
      render();
    });
    row.append(element("span", `${label("which")} « ${capital(name)} » ?`), select);
    return row;
  }

  const withdraw = (event, key) => act(label("undo"), () => answer({ operation: "withdraw", event_id: event.event_id, revision: event.revision }), key);

  function drawActions(scene, event, index) {
    const actions = element("span", undefined, "analysis-actions");
    const key = name => `${scene.scene_id}|${index}.${name}`;
    if (event.status === "recorded") {
      if (event.confirmed) actions.append(element("span", `✓ ${label("in-bible")}`, "analysis-done"));
      else actions.append(element("span", label("found"), "analysis-tag"));
      actions.append(withdraw(event, key("undo")));
    } else if (event.status === "refused") {
      actions.append(act(label("restore"), () => answer({ operation: "restore", ...target(scene), event: index }), key("restore")));
    } else if (!scene.simulated) {
      const yes = act(label(event.status === "outdated" ? "confirm" : event.status === "partial" ? "complete" : "accept"), () => accept(scene, [index]), key("accept"), "secondary compact");
      yes.disabled ||= event.change_states.includes("clashing") || !pagesFor(scene, [event]);
      actions.append(yes, event.event_id ? withdraw(event, key("undo"))
        : act(label("refuse"), () => answer({ operation: "refuse", ...target(scene), event: index }), key("refuse")));
    }
    return actions;
  }

  function drawEvent(scene, event, index) {
    const item = element("li", undefined, "analysis-event");
    item.dataset.status = event.status;
    const head = element("p", undefined, "analysis-event-title");
    head.append(element("span", event.title));
    if (event.state !== "occurred") head.append(element("span", t(`timeline-${event.state}`), "analysis-tag"));
    if (["outdated", "partial"].includes(event.status)) head.append(element("span", label(event.status), "analysis-tag"));
    const others = othersIn(event);
    if (others.length) head.append(element("span", others.map(capital).join(", "), "muted"));
    head.append(drawActions(scene, event, index));
    item.append(head);
    if (event.status === "refused") return item;
    const earlier = toldLater(scene.events, index);
    if (earlier.length) item.append(element("p", `${label("happens-after")} ${earlier.map(title => `« ${title} »`).join(", ")}`, "muted"));
    if (event.changes.length) {
      const changes = element("ul", undefined, "analysis-changes");
      changes.append(...event.changes.map((change, place) => drawChange(scene, event, index, change, place)));
      item.append(changes);
    }
    if (isWaiting(event) && event.doubtful.length) item.append(element("p", `${label("who-is")} ${event.doubtful.map(name => `« ${capital(name)} »`).join(", ")}`, "analysis-warning"));
    if (event.change_states.includes("clashing")) item.append(element("p", label("clashing"), "analysis-warning"));
    if (isWaiting(event) && event.resembles) item.append(element("p", `${label("resembles")} « ${event.resembles} »${label("resembles-end")}`, "analysis-warning"));
    item.append(...event.unclear.map(name => drawUnclear(scene, name)));
    item.append(passage(`“${event.quote}”`, event.source, "analysis-quote"));
    return item;
  }

  /** When the scene happens. The order of telling is offered first, as an assumption. */
  function drawPlace(scene) {
    const { relation, assumed, resumes, settled } = scene.place;
    const select = element("select", undefined, "analysis-place");
    const interrupted = found.scenes.find(({ scene_id }) => scene_id === resumes);
    const name = interrupted && (interrupted.title ?? `${place(interrupted.file_name)} · ${t("scene")} ${formatNumber(interrupted.number)}`);
    select.append(...["after", "before", "same", ...interrupted ? ["resume"] : [], "unknown"].map(value =>
      new Option(`${label(`place-${value}`)}${value === "resume" ? ` « ${name} »` : ""}${assumed && value === relation ? ` (${label("assumed")})` : ""}`, value)));
    select.value = relation;
    select.dataset.key = `${scene.scene_id}|place`;
    select.dataset.relation = relation;
    select.setAttribute("aria-label", label("place"));
    select.disabled = locked() || settled || scene.simulated;
    select.title = label(settled ? "place-settled" : "place-help");
    select.addEventListener("change", () => void answer({ operation: "place", scene_id: scene.scene_id, place: select.value }));
    return select;
  }

  function drawScene(scene) {
    const ready = scene.events.flatMap((event, index) => isWaiting(event) && !needsLook(event) ? [index] : []);
    const section = element(folded.has(scene.scene_id) ? "details" : "section", undefined, "analysis-scene");
    const head = element(folded.has(scene.scene_id) ? "summary" : "header");
    head.append(element("h3", scene.title ?? `${t("scene")} ${formatNumber(scene.number)}`));
    if (folded.has(scene.scene_id)) head.append(element("span", `✓ ${count(scene.events.length, "event")}`, "analysis-done"));
    if (!scene.events.length) head.append(element("span", label("no-events"), "muted"));
    if (scene.time) head.append(passage(timeText(scene.time), scene.time.source, "analysis-time"));
    if (scene.place && scene.events.length) head.append(drawPlace(scene));
    const tools = element("span", undefined, "analysis-actions");
    const again = button(label("again"), () => void run(scene.scene_id), "text-button");
    again.disabled = Boolean(running) || answering;
    tools.append(again);
    if (ready.length > 1 && !scene.simulated) tools.append(act(`${label("accept-all")} (${formatNumber(ready.length)})`, () => accept(scene, ready), `${scene.scene_id}|all`, "primary compact"));
    head.append(tools);
    section.append(head);
    const unconfirmed = scene.events.filter(event => event.status === "recorded" && isFound(event));
    // What waits for the author stands alone. What the analysis settled is one click away.
    const isAside = event => unconfirmed.includes(event) && !folded.has(scene.scene_id) && scene.events.some(isWaiting);
    const rows = wanted => scene.events.flatMap((event, index) => isAside(event) === wanted ? [drawEvent(scene, event, index)] : []);
    for (const aside of [false, true]) {
      const items = rows(aside);
      if (!items.length) continue;
      const list = element("ol", undefined, "analysis-events");
      list.append(...items);
      if (aside) {
        const more = element("details", undefined, "analysis-aside");
        more.dataset.scene = `${scene.scene_id}|aside`;
        more.append(element("summary", `✓ ${count(items.length, "event")} · ${label("found")}`), list);
        section.append(more);
      } else section.append(list);
    }
    if (scene.others.length) {
      section.append(element("p", label("others"), "analysis-others muted"));
      const list = element("ul", undefined, "analysis-events");
      list.append(...scene.others.map(event => {
        const item = element("li", undefined, "analysis-event");
        item.dataset.status = "recorded";
        const line = element("p", undefined, "analysis-event-title");
        line.append(element("span", event.title));
        if (!event.source) line.append(element("span", label("outdated"), "analysis-tag"));
        const actions = element("span", undefined, "analysis-actions");
        if (event.source) actions.append(passage(label("go-to-passage"), event.source, "text-button"));
        actions.append(withdraw(event, `${scene.scene_id}|${event.event_id}`));
        line.append(actions);
        item.append(line);
        return item;
      }));
      section.append(list);
    }
    return section;
  }

  /** The short list of what the author can settle, whenever they like. */
  function drawReview() {
    review.replaceChildren();
    if (!found) return;
    const { twins, names, places, scenes } = toCheck(found);
    if (twins.length) review.append(drawTwins(twins));
    if (names.length) review.append(drawDoubts(names));
    if (places.length) review.append(drawPlaces(places));
    for (const { scene, indexes } of scenes) {
      const section = element("section", undefined, "world-check-scene");
      section.append(element("h3", `${place(scene.file_name)} · ${scene.title ?? `${t("scene")} ${formatNumber(scene.number)}`}`));
      const list = element("ol", undefined, "analysis-events");
      list.append(...indexes.map(index => drawEvent(scene, scene.events[index], index)));
      section.append(list);
      review.append(section);
    }
  }

  function drawFindings() {
    // A folded scene the author opened stays open.
    const opened = new Set([...panel.querySelectorAll("details[open]")].map(node => node.dataset.scene));
    panel.replaceChildren();
    if (!found || !panel.checkVisibility()) return;
    if (found.scenes.some(scene => scene.simulated)) panel.append(element("p", label("simulated"), "analysis-notice"));
    const bulk = drawBulk();
    if (bulk) panel.append(bulk);
    if (found.names.length) panel.append(drawNames());
    let chapter;
    for (const scene of found.scenes) {
      if (!scene.analyzed) continue;
      if (chapter !== scene.document_id) {
        chapter = scene.document_id;
        panel.append(element("h2", place(scene.file_name)));
      }
      const section = drawScene(scene);
      section.dataset.scene = scene.scene_id;
      if (opened.has(scene.scene_id)) section.open = true;
      panel.append(section);
    }
    for (const node of panel.querySelectorAll(".analysis-aside")) node.open = opened.has(node.dataset.scene);
  }

  /** One question for each page that may be about someone who has another one, with what the
      book says of both. */
  function drawTwins(twins) {
    const section = element("section", undefined, "analysis-doubts");
    section.append(element("h2", label("twins")), element("p", label("twins-help"), "muted"));
    section.append(...twins.map(({ page, others }) => {
      const row = element("div", undefined, "analysis-doubt");
      const several = others.length > 1;
      const question = element("p", `${label("same-person")} « ${page.name} » ${label("and")} ${others.map(({ name }) => `« ${name} »`).join(several ? ` ${label("or")} ` : "")}${label("question-end")}`);
      if (others.some(({ same }) => same)) question.append(" ", element("small", label("twins-likely"), "muted"));
      const actions = element("span", undefined, "analysis-actions");
      actions.append(...others.map(({ id, name }) => act(several ? name : label("yes"), () => answer({ operation: "join_pages", page: page.id, into: id }), `twin|${page.id}|${id}`, "secondary compact")),
        act(label(several ? "neither" : "no"), () => answer({ operation: "distinct_pages", page: page.id, others: others.map(({ id }) => id) }), `twin|${page.id}|no`, "secondary compact"));
      row.append(question, actions);
      const quotes = [page, ...others].filter(({ source, text }) => source && text).map(({ name, source, text }) => {
        const quote = element("blockquote");
        quote.append(element("b", name), " ", element("span", text), " ", passage(label("go-to-passage"), source, "text-button"));
        return quote;
      });
      if (quotes.length) {
        const box = element("div", undefined, "analysis-twin-passages");
        box.append(...quotes);
        row.append(box);
      }
      return row;
    }));
    return section;
  }

  /** One question for each name that may be someone else's. The events that wait follow the answer. */
  function drawDoubts(names) {
    const section = element("section", undefined, "analysis-doubts");
    section.append(element("h2", label("doubts")));
    section.append(...names.map(item => {
      const row = element("div", undefined, "analysis-doubt");
      const held = found.scenes.filter(scene => scene.events.some(event => event.doubtful.includes(item.name)));
      const events = held.flatMap(scene => scene.events).filter(event => event.doubtful.includes(item.name)).length;
      const settle = async command => {
        const scenes = held.map(({ scene_id }) => scene_id);
        if (await answer(command)) await record(scene => scenes.includes(scene.scene_id));
      };
      const several = item.alike.length > 1;
      const question = element("p", `${label("same-person")} « ${capital(item.name)} » ${label("and")} ${item.alike.map(name => `« ${capital(name)} »`).join(several ? ` ${label("or")} ` : "")}${label("question-end")}`);
      question.append(" ", element("small", count(events, "event"), "muted"));
      const actions = element("span", undefined, "analysis-actions");
      actions.append(...item.alike.map(name => act(several ? capital(name) : label("yes"), () => settle({ operation: "same_as", name: item.name, other: name }), `doubt|${item.name}|${name}`, "secondary compact")),
        act(label(several ? "neither" : "no"), () => settle({ operation: "distinct", name: item.name, others: item.alike }), `doubt|${item.name}|no`, "secondary compact"));
      if (item.source) actions.append(passage(label("go-to-passage"), item.source, "text-button"));
      row.append(question, actions);
      return row;
    }));
    return section;
  }

  /** One question for each place the model could not tell from the one its name contains. */
  function drawPlaces(places) {
    const section = element("section", undefined, "analysis-doubts");
    section.append(element("h2", label("places")));
    section.append(...places.map(({ name, other, source }) => {
      const row = element("div", undefined, "analysis-doubt");
      const quoted = text => `« ${capital(text)} »`;
      const actions = element("span", undefined, "analysis-actions");
      actions.append(...["part", "same", "other"].map(relation => act(label(`spot-${relation}`),
        () => answer({ operation: "link_place", name, other, relation }), `place|${name}|${other}|${relation}`, "secondary compact")));
      if (source) actions.append(passage(label("go-to-passage"), source, "text-button"));
      row.append(element("p", `${quoted(name)} ${label("spot-within")} ${quoted(other)}${label("question-end")}`), actions);
      return row;
    }));
    return section;
  }

  /** Takes back everything the analysis settled on its own. */
  function drawBulk() {
    const mine = found.scenes.flatMap(scene => scene.events).filter(isFound).length;
    if (!mine) return null;
    const line = element("p", undefined, "analysis-bulk");
    line.append(element("span", `${formatNumber(mine)} ${label("found-help")}`, "muted"),
      act(removing ? `${label("confirm-remove-found")} (${formatNumber(mine)})` : label("remove-found"), () => {
        if (removing) return takeBack();
        removing = true;
        render();
      }, "bulk|remove"));
    return line;
  }

  /** Works through scenes a few at a time, so that the author can keep writing and can stop. */
  async function eachScene(phase, scenes, commandFor) {
    const id = project;
    if (!id || locked() || running) return;
    const traits = phase === "removing" ? "withdraw_traits" : found.traits_ready ? "settle_traits" : null;
    if (scenes.length || traits) await inScenes(running = { id: null, project: id, phase, total: scenes.length, read: 0, scene: "", stopping: false }, scenes, commandFor, [], traits);
  }

  /** `commandFor` gets the scenes that are left. The answer says how many it took. `traits` names
      what to do with the traits once the pages are there. */
  async function inScenes(active, scenes, commandFor, names = [], traits = null) {
    const id = active.project;
    try {
      for (let left = scenes; left.length && running === active && !active.stopping;) {
        active.scene = place(left[0].file_name);
        render();
        const done = await request("answer_story_analysis", { answer: commandFor(left) }, id);
        if (running !== active) return;
        found = done.analysis;
        const taken = done.done ?? 1;
        active.read += taken;
        left = left.slice(taken);
      }
      if (names.length && running === active && !active.stopping) {
        const done = await request("answer_story_analysis", { answer: { operation: "create_pages", names } }, id);
        if (running === active) found = done.analysis;
      }
      let left = Infinity;
      while (traits && running === active && !active.stopping) {
        const done = await request("answer_story_analysis", { answer: { operation: traits } }, id);
        if (running !== active) return;
        found = done.analysis;
        // Each call records some of them. One that changes nothing would only repeat itself.
        if (traits !== "settle_traits" || !found.traits_ready || found.traits_ready >= left) break;
        left = found.traits_ready;
      }
    } catch (error) {
      if (running === active) notify(error);
    } finally {
      if (running === active) {
        running = null;
        refold();
        render();
        onPages();
        background.job("analysis", null);
      }
    }
  }

  const readyIn = wanted => found.scenes.filter(scene => wanted(scene) && canRecord(scene));
  const addReady = scenes => ({ operation: "accept_ready", scenes: scenes.map(target) });
  const record = wanted => eachScene("adding", readyIn(wanted), addReady);
  const foundIn = scene => scene.events.filter(isFound).map(event => event.event_id);
  // The last events go first, so that few of those left need new links.
  const takeBack = () => {
    removing = false;
    return eachScene("removing", found.scenes.filter(scene => scene.events.some(isFound)).reverse(),
      scenes => ({ operation: "withdraw_found", scenes: scenes.map(foundIn) }));
  };

  const refold = () => { folded = new Set(found?.scenes.filter(isDone).map(({ scene_id }) => scene_id)); };

  function halt() {
    if (!running || running.stopping) return;
    running.stopping = true;
    render();
    if (running.id) void stop(running.id, running.project).catch(notify);
  }

  const isDone = scene => scene.events.length > 0 && !scene.events.some(isWaiting) && scene.others.every(({ source }) => source);

  async function load(id = project) {
    const view = await request("story_analysis", {}, id);
    if (project === id) found = view;
  }

  /** Reads the scenes that need it, or one scene again, while the author keeps working. A long
      book takes several runs in a row. Only the author starts it. */
  async function run(again = null) {
    const id = project;
    if (!id || running) return;
    const active = running = { id: null, project: id, phase: "reading", total: 0, read: 0, scene: "", stopping: false };
    outcome = "";
    let unwatch;
    let finished = false;
    const runs = new Set();
    let failed = 0;
    ended = null;
    try {
      if (!await save()) return;
      let agreed = -1;
      let agreedPages = 0;
      let namesLeft = Infinity;
      for (;;) {
        const plan = await request("preview_story_analysis", { again }, id);
        if (running !== active) return;
        outcome = plan.too_long ? `${label("too-long")} ${formatNumber(plan.too_long)}.` : "";
        if (!plan.scenes && !plan.names && !plan.portraits) break;
        if (billed(plan.route) && (plan.scenes > agreed || plan.portraits > agreedPages)) {
          // One agreement covers the scenes it names, over as many runs as they take.
          if (!await approve(plan)) {
            if (runs.size) break;
            return;
          }
          agreed = plan.scenes + plan.remaining;
          agreedPages = plan.portraits;
        }
        if (running !== active || active.stopping) return;
        const before = active.read;
        Object.assign(active, { id: plan.run_id, total: before + plan.scenes + plan.remaining, phase: plan.scenes ? "reading" : plan.names ? "comparing" : "grouping", scene: "" });
        render();
        unwatch = watchResearch(() => progressOf(plan.run_id, id), tools => {
          if (running !== active) return;
          const { tool, detail } = tools.at(-1);
          const [, file, number] = /^(.*) · (\d+)$/u.exec(detail) ?? [];
          if (tool === "compare_names") active.phase = "comparing";
          active.read = Math.min(before + tools.length - 1, active.total);
          if (tool === "group_traits") active.phase = "grouping";
          active.scene = tool === "group_traits" ? detail : file ? `${place(file)} · ${t("scene")} ${number}` : "";
          void load(id).then(() => { if (running === active) render(); }).catch(() => {});
        });
        const done = await request("run_story_analysis", { again, run_id: plan.run_id, approval: plan.approval }, id);
        unwatch();
        runs.add(plan.run_id);
        agreed -= plan.scenes;
        failed += done.failed;
        if (running !== active) return;
        active.read = before + plan.scenes;
        // Nothing came back: another run would only ask the same again. Names left over a billed
        // connection wait for the next analysis the author agrees to.
        const goesOn = plan.remaining ? done.analyzed : done.names_left && done.names_left < namesLeft && !billed(plan.route);
        namesLeft = done.names_left || namesLeft;
        if (!goesOn || active.stopping) break;
      }
      if (failed) outcome = `${outcome} ${label("failed")} ${formatNumber(failed)}.`.trim();
      // An analysis the author starts also adds what an interrupted one had read.
      if (!runs.size && again) return;
      // What the scenes leave no doubt about goes into the bible at once.
      await load(id);
      if (running !== active) return;
      const scenes = readyIn(scene => !again || runs.has(scene.run_id));
      const names = again ? [] : lastingNames(found.names);
      await inScenes(Object.assign(active, { id: null, phase: "adding", total: scenes.length, read: 0, scene: "" }), scenes, addReady, names, "settle_traits");
      finished = project === id;
      if (failed && project === id) ended = "failed";
    } catch (error) {
      if (project === id) ended = "failed";
      if (!active.stopping) notify(error);
    } finally {
      if (active.stopping && project === id) ended = "stopped";
      unwatch?.();
      if (running === active) running = null;
      if (project === id) {
        await load(id).catch(notify);
        refold();
        render();
        const waiting = checks();
        // Away from this screen, the end of the run stays in view until the author has seen it.
        background.job("analysis", finished && !isOpen() ? {
          title: label("title"), text: `${label("finished")}${waiting ? ` · ${formatNumber(waiting)} ${label("to-review")}` : ""}`,
          open: () => open(waiting > 0), close: () => background.job("analysis", null),
        } : null);
      }
    }
  }

  /** Called after every change to the text. No model is asked: the author sees what there is to
      update, and what only moved is recorded again. */
  function changed(id) {
    clearTimeout(timer);
    timer = setTimeout(() => void settle(id).catch(() => {}), REST_MS);
  }

  async function settle(id) {
    if (project && project !== id) return;
    if (running || answering || isBusy()) return changed(id);
    project = id;
    await load(id);
    if (project !== id || running || answering) return;
    render();
    const scenes = readyIn(scene => scene.events.some(isLoose));
    if (scenes.length || hasNewTraits()) await eachScene("adding", scenes, addReady);
  }

  /** After the author took everything back, only an analysis they start adds it again. */
  const hasNewTraits = () => Boolean(found.traits_ready) && found.scenes.some(scene => scene.events.some(isFound));

  start.addEventListener("click", () => void run());
  $("analysis-stop").addEventListener("click", halt);
  $("analysis-candidates").addEventListener("click", () => openCandidates());

  const api = {
    /** Whether every scene of a chapter has been analyzed as it is now. Before anything is known, yes. */
    hasRead: id => !found || found.scenes.every(scene => scene.document_id !== id || scene.analyzed),
    changed,
    separate,
    /** The author changed the story elsewhere. */
    async refresh() {
      if (!project || !found || answering) return;
      await load();
      render();
      // A page the author has just made or renamed gets what the scenes say about it.
      if (hasNewTraits() && !running) await eachScene("adding", [], addReady);
    },
    /** Analyzes the book, or brings the analysis up to date. */
    async start(projectId) {
      if (project !== projectId || !found) await api.enter(projectId);
      await run();
    },
    async enter(projectId) {
      if (project !== projectId) ended = null;
      project = projectId;
      await load();
      chosen = null;
      removing = false;
      refold();
      if (!running) background.job("analysis", null);
      const candidates = await request("extraction", { command: { operation: "list" } }, projectId);
      $("analysis-candidates").hidden = !candidates.length;
      render();
    },
    reset() {
      if (running?.id) void stop(running.id, running.project).catch(() => {});
      clearTimeout(timer);
      project = found = running = chosen = ended = null;
      outcome = "";
      picked.clear();
      expanded.clear();
      removing = false;
      background.job("analysis", null);
      folded = new Set();
      render();
    },
  };
  return api;
}
