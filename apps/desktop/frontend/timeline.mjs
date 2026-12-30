import { formatNumber, t } from "./localization.mjs";
import { knowledgeValueLabel, predicateName } from "./knowledge.mjs";
import { createStoryline } from "./storyline.mjs";

const LIMIT = 100;
const label = key => t(`timeline-${key.replaceAll("_", "-")}`);
const sameRevision = (left, right) => left.document_id === right.document_id
  && left.revision_id === right.revision_id && left.sha256 === right.revision_sha256;

function timeLabel(time) {
  switch (time.kind) {
    case "exact": return formatNumber(time.tick);
    case "interval": return `${formatNumber(time.start)}–${formatNumber(time.end)}`;
    case "approximate": return `≈ ${formatNumber(time.earliest)}–${formatNumber(time.latest)}`;
    default: return label("unknown-time");
  }
}

const range = (from, to) => from == null ? `≤ ${formatNumber(to)}` : to == null ? `≥ ${formatNumber(from)}`
  : from === to ? formatNumber(from) : `${formatNumber(from)}–${formatNumber(to)}`;

/** What an approved record says, in one line. */
export function statementText(statement, titles) {
  const name = id => titles.get(id) ?? id;
  if (statement.kind === "time") return `${name(statement.event_id)} · ${timeLabel(statement.time)}`;
  return `${name(statement.before)} · ${label("before")} ${name(statement.after)}${gapText(statement.gap)}`;
}

function gapText(gap) {
  return gap ? ` · ${label("gap")} ${range(gap.at_least, gap.at_most)}` : "";
}

/** What the check found about one event of the list. */
export function eventNotes(chronology, id, titles) {
  if (!chronology) return [];
  const window = chronology.windows.find(({ event_id }) => event_id === id);
  return [
    window && `${label("window")} ${range(window.earliest, window.latest)}${window.estimated ? ` · ${label("estimate")}` : ""}`,
    ...chronology.unchecked.filter(({ event_id, reason }) => event_id === id && reason !== "planned").map(({ linked_event_id, reason }) =>
      [linked_event_id && `${label("before")} ${titles.get(linked_event_id) ?? linked_event_id}`, label(reason)].filter(Boolean).join(" · ")),
  ].filter(Boolean);
}

const nameValue = (value, names) => value.kind === "entity" && names[value.entity.entity_id] || knowledgeValueLabel(value);

/** What the records say about one property, one line for each thing worth knowing. */
export function outcomeLines(outcome, names = {}) {
  const possible = outcome.possible?.map(value => value ? nameValue(value, names) : label("unknown-value"));
  return [
    [outcome.value ? nameValue(outcome.value, names) : label(outcome.resolution), outcome.resolution === "approximate" && label("approximate"),
      outcome.carried && !outcome.since && label("carried"), outcome.estimated && label("depends-on-estimate")].filter(Boolean).join(" · "),
    possible?.length && `${label("possible-values")} ${possible.join(" / ")}`,
    outcome.since && `${label("since")} ${outcome.since.title}`,
    outcome.until && `${label("until")} ${outcome.until.title}`,
  ].filter(Boolean);
}

/**
 * Where each scene stands: its place in the reading order, and its chapter with
 * its number in its book and its rank once the books follow the story.
 */
export function scenePlaces(scenes, bookOf = () => null) {
  const chapters = new Map();
  const counts = new Map();
  for (const { chapter } of scenes) {
    if (chapters.has(chapter)) continue;
    const book = bookOf(chapter);
    counts.set(book?.id, (counts.get(book?.id) ?? 0) + 1);
    chapters.set(chapter, { file: chapter, number: counts.get(book?.id), book });
  }
  [...chapters.values()].toSorted((a, b) => (a.book?.story_place ?? 0) - (b.book?.story_place ?? 0))
    .forEach((chapter, index) => { chapter.rank = index + 1; });
  return new Map(scenes.map((row, index) => [row.at.scene_id, { row, index, chapter: chapters.get(row.chapter) }]));
}

/** `books` lists the books of a saga in the order of the story, and `moveBook` changes that order. */
export function createTimeline({ $, element, request, jump, notify, chapterTitle, shortTitle = chapterTitle, bookOf, books, moveBook }) {
  const dialog = $("timeline-dialog");
  const controls = $("timeline-controls");
  const character = $("timeline-character");
  const scene = $("timeline-scene");
  const boundary = $("timeline-boundary");
  const history = $("timeline-history");
  const later = $("timeline-later");
  const view = $("timeline-view");
  const panel = $("timeline-results");
  const status = $("timeline-status");
  const none = { events: [], names: {}, changes: {}, moments: {} };
  let projectId, scenes = [], places = new Map(), events = none, chronology = null;
  let mode = "events";
  let generation = 0;
  let pending = false;
  const call = (operation, query) => request(operation, query ? { query } : {}, projectId);

  function button(text, click) {
    const node = element("button", text, "button secondary compact");
    node.type = "button";
    node.addEventListener("click", click);
    return node;
  }

  function evidenceButton(source) {
    return button(label("go"), () => {
      dialog.close();
      void jump(source).catch(notify);
    });
  }

  function sources(sources, makeButton) {
    const group = element("div", undefined, "timeline-evidence");
    sources.forEach((source, index) => {
      const link = makeButton(source);
      if (sources.length > 1 && link.tagName === "BUTTON") link.textContent += ` ${index + 1}`;
      group.append(link);
    });
    return group;
  }

  const storyline = createStoryline({
    element, call: (operation, values) => request(operation, values, projectId), changed: eventsChanged,
    notify: error => { status.textContent = error?.message ?? String(error); },
    button: (text, click, kind) => {
      const node = button(text, () => { status.textContent = ""; click(); });
      node.className = kind === "text-button" ? kind : `button ${kind}`;
      return node;
    },
    jump: async source => {
      dialog.close();
      await jump(source).catch(notify);
    },
    books, moveBook,
    sceneName: (id, inBook = false) => {
      const row = places.get(id)?.row;
      return row ? `${(inBook ? shortTitle : chapterTitle)(row.chapter)} · ${row.title || `${t("scene")} ${formatNumber(row.number)}`}` : "";
    },
    sceneRank: id => places.get(id)?.index ?? -1,
    chapterOf: id => {
      const chapter = places.get(id)?.chapter;
      return chapter ? { ...chapter, title: chapterTitle(chapter.file) } : { number: 0, rank: 0, book: null, title: "" };
    },
    notesOf: event => [
      event.time.kind !== "unknown" && `${label("story-time")} · ${timeLabel(event.time)}`, event.authority === "draft" && label("draft"),
      ...eventNotes(chronology, event.id, new Map(events.events.map(({ id, title }) => [id, title]))),
    ].filter(Boolean),
    conflictList: (conflicts, known) => {
      const titles = new Map(known.map(({ id, title }) => [id, title]));
      const list = element("ul");
      list.append(...conflicts.flatMap(({ statements }) => statements).map(statement => element("li", statementText(statement, titles))));
      return list;
    },
  });

  function selectedScene() { return scenes.find(row => row.at.scene_id === scene.value); }

  function updateBoundaries() {
    const row = selectedScene();
    const previous = boundary.value || "end";
    const candidates = row ? events.events.filter(event => event.state === "occurred" && event.authority !== "draft" && event.evidence.some(source =>
      sameRevision(row.at.source, source) && row.byte_range.start <= source.byte_range.start
        && row.byte_range.end >= source.byte_range.end)) : [];
    boundary.replaceChildren(new Option(label("start"), "start"), new Option(label("end"), "end"),
      ...candidates.map(event => new Option(event.title, event.id)));
    boundary.value = [...boundary.options].some(option => option.value === previous) ? previous : "end";
  }

  function renderModes() {
    $("timeline-show-events").setAttribute("aria-pressed", String(mode === "events"));
    $("timeline-show-state").setAttribute("aria-pressed", String(mode === "state"));
    for (const control of [$("timeline-scene-row"), $("timeline-boundary-row"), $("timeline-history-row"), $("timeline-later-row")]) {
      control.hidden = mode !== "state";
    }
    $("timeline-view-row").hidden = mode !== "state" || view.options.length < 2;
    $("timeline-character-row").hidden = mode !== "state";
    dialog.dataset.mode = mode;
    character.options[0].text = label("choose-character");
  }

  /** Contradictions between the recorded dates and delays, each with its passages. */
  function renderConflicts() {
    if (!chronology) return;
    const known = new Map(chronology.events.map(event => [event.id, event]));
    const titles = new Map(chronology.events.map(event => [event.id, event.title]));
    for (const conflict of chronology.conflicts) {
      const card = element("section", undefined, "timeline-conflict");
      card.dataset.certainty = conflict.certainty;
      card.append(element("h3", label(`${conflict.certainty}-conflict`)));
      const lines = element("ul", undefined, "timeline-list");
      for (const statement of conflict.statements) {
        const line = element("li", statementText(statement, titles));
        line.append(sources(statement.kind === "time" ? known.get(statement.event_id)?.evidence ?? [] : [statement.evidence], evidenceButton));
        lines.append(line);
      }
      card.append(lines, element("p", label("conflict-help"), "muted"));
      panel.append(card);
    }
    if (!chronology.complete) panel.append(element("p", label("incomplete"), "muted"));
  }

  function renderEvents() {
    panel.replaceChildren();
    renderConflicts();
    storyline.show(events, new Set(chronology?.conflicts.flatMap(({ statements }) => statements.flatMap(statement =>
      statement.kind === "time" ? [statement.event_id] : [statement.before, statement.after])) ?? []));
    panel.append(storyline.root);
  }

  /** A move or a removal changes what the check says as well. */
  async function eventsChanged(next) {
    const stamp = generation;
    const checked = await call("check_chronology").catch(() => null);
    if (stamp !== generation) return;
    events = next;
    chronology = checked;
    places = scenePlaces(scenes, bookOf);
    renderEvents();
  }

  /** Drafts and alternatives are offered only where the character has some. */
  function renderViews({ pending = [], alternatives = [] } = {}) {
    const previous = view.value;
    view.replaceChildren(new Option(label("view-approved"), "approved"),
      ...pending.length ? [new Option(label("view-proposed"), "proposed")] : [],
      ...alternatives.map(id => new Option(`${label("view-alternative")} ${id.slice(0, 8)}`, id)));
    view.value = [...view.options].some(option => option.value === previous) ? previous : "approved";
    renderModes();
  }

  function stateRow(property, result) {
    const row = element("li");
    const subject = property.subject_id !== result.character_id && (result.names?.[property.subject_id] ?? property.subject_id.slice(0, 8));
    row.append(element("strong", [subject, predicateName(property.predicate), property.value?.text !== property.argument_key && property.argument_key].filter(Boolean).join(" · ")));
    const [value, ...details] = outcomeLines(property, result.names);
    const summary = element("p", value, "timeline-value");
    summary.dataset.resolution = property.resolution;
    row.append(summary, ...details.map(line => element("p", line, "muted")));
    if (property.before) row.append(element("p", `${label("without-draft")} ${outcomeLines(property.before, result.names).slice(0, 2).join(" · ")}`, "muted"));
    return row;
  }

  function renderState(result) {
    renderViews(result.drafts);
    panel.replaceChildren(element("p", `${label("story-time")} · ${timeLabel(result.time)}`, "muted"));
    if (result.order !== "checked") panel.append(element("p", label(`order-${result.order}`)));
    if (result.later_omitted) panel.append(element("p", label("later-omitted"), "muted"));
    if (!result.properties.length) panel.append(element("p", label("no-observations")));
    const table = element("ul", undefined, "timeline-list");
    const observations = Map.groupBy(result.observations, row => row.property_id);
    for (const property of result.properties) {
      const row = stateRow(property, result);
      for (const observation of observations.get(property.id) ?? []) {
        const item = element("div", undefined, "timeline-observation");
        item.append(element("p", nameValue(observation.value, result.names ?? {})),
          element("small", [
            label(observation.epistemic_status), observation.story_scope.kind === "since" && label("change"), label(observation.temporal_fit),
            observation.modality !== "as_stated" && label(observation.modality),
            observation.polarity === "negative" && label("negative"),
            label(observation.historical ? "historical" : observation.review_status),
          ].filter(Boolean).join(" · ")));
        if (observation.evidence.length) {
          item.append(sources(observation.evidence, proof => proof.freshness === "current"
            ? evidenceButton(proof.source) : element("span", label("historical-source"), "muted")));
        }
        row.append(item);
      }
      table.append(row);
    }
    panel.append(table);
    if (result.beliefs.length) {
      const beliefs = element("ul", undefined, "timeline-list");
      beliefs.append(...result.beliefs.map(property => {
        const row = stateRow(property, result);
        const basis = new Set(property.basis.map(({ revision }) => revision.id));
        const current = result.observations.filter(({ assertion }) => basis.has(assertion.revision.id))
          .flatMap(({ evidence }) => evidence).filter(({ freshness }) => freshness === "current");
        if (current.length) row.append(sources(current, proof => evidenceButton(proof.source)));
        return row;
      }));
      panel.append(element("h3", label("beliefs")), beliefs);
    }
    if (result.truncated) panel.append(element("p", label("limited")));
  }

  async function render() {
    const stamp = ++generation;
    status.textContent = "";
    updateBoundaries();
    renderModes();
    const row = selectedScene();
    if (mode === "state" && (!character.value || !row)) {
      panel.replaceChildren(element("p", label("choose-scope")));
      return;
    }
    try {
      if (mode === "events") {
        renderEvents();
      } else {
        const choice = boundary.value;
        const result = await call("character_state", {
          at: row.at, character_id: character.value, limit: LIMIT, history: history.checked, later_passages: later.checked,
          view: ({ approved: { kind: "approved" }, proposed: { kind: "proposed" } })[view.value || "approved"] ?? { kind: "alternative", id: view.value },
          boundary: ["start", "end"].includes(choice) ? { kind: choice } : { kind: "event", event_id: choice },
        });
        if (stamp === generation) renderState(result);
      }
    } catch (error) {
      if (stamp === generation) {
        panel.replaceChildren();
        status.textContent = error?.message ?? String(error);
      }
    }
  }

  async function open(id, sceneId) {
    if (pending) return;
    pending = true;
    projectId = id;
    const stamp = ++generation;
    status.textContent = "";
    panel.replaceChildren();
    storyline.reset();
    controls.disabled = true;
    dialog.showModal();
    try {
      let checkError;
      const [overview, line, checked] = await Promise.all([
        call("narrative_overview"),
        call("storyline"),
        // The timeline stays readable without the check.
        call("check_chronology").catch(error => { checkError = error; return null; }),
      ]);
      if (stamp !== generation) return;
      scenes = overview.scenes;
      places = scenePlaces(scenes, bookOf);
      events = line;
      chronology = checked;
      mode = sceneId ? "state" : "events";
      character.replaceChildren(new Option("", ""), ...overview.characters.map(item => new Option(item.name, item.id)));
      scene.replaceChildren(...scenes.map(row => new Option(
        `${chapterTitle(row.chapter)} · ${row.title || `${t("scene")} ${row.number}`}`, row.at.scene_id)));
      if (sceneId && scenes.some(row => row.at.scene_id === sceneId)) scene.value = sceneId;
      boundary.value = "end";
      history.checked = false;
      later.checked = false;
      renderViews();
      await render();
      if (checkError) status.textContent = checkError?.message ?? String(checkError);
    } catch (error) {
      if (stamp === generation) status.textContent = error?.message ?? String(error);
    } finally {
      pending = false;
      controls.disabled = false;
    }
  }

  for (const name of ["events", "state"]) {
    $(`timeline-show-${name}`).addEventListener("click", () => { mode = name; void render(); });
  }
  character.addEventListener("change", () => { view.value = "approved"; });
  for (const field of [scene, character, boundary, history, later, view]) field.addEventListener("change", () => void render());
  $("timeline-close").addEventListener("click", () => dialog.close());
  // Escape gives up a move first and closes the timeline after that.
  dialog.ownerDocument.addEventListener("keydown", event => {
    if (event.key === "Escape" && dialog.open && storyline.giveUp()) event.preventDefault();
  });
  dialog.addEventListener("close", () => { generation += 1; storyline.reset(); });
  return { open };
}
