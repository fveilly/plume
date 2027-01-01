import { formatNumber, t } from "./localization.mjs";

/** Where the reading of the book stops for the Story Bible: nowhere, or at a point the author picks.
    A point that is gone stays chosen, so that nothing that comes later shows until they pick again. */
export function createScope({ $, element, notify, storage, project, chapters, scenesOf, chapterTitle, here, canLeave, changed, transfer }) {
  const box = $("world-scope"), card = $("world-scope-card"), summary = box.querySelector("summary");
  const KEY = "plume.bible-scope";
  let until = null, isGone = false, drawn = 0;

  const saved = () => { try { return JSON.parse(storage.getItem(KEY)) ?? {}; } catch { return {}; } };
  /** What is remembered is checked first: with something unreadable, the reading stops at the start. */
  function load() {
    const id = project();
    const kept = id ? saved()[id] ?? null : null;
    isGone = false;
    until = kept && { document_id: String(kept.document_id), ...kept.scene_id ? { scene_id: String(kept.scene_id) } : {}, edge: kept.edge === "end" ? "end" : "start" };
    label();
  }
  function keep() {
    const all = saved();
    if (until) all[project()] = until;
    else delete all[project()];
    try { storage.setItem(KEY, JSON.stringify(all)); } catch { /* The choice then lasts until Plume closes. */ }
  }

  const indexOf = id => chapters().findIndex(({ document_id }) => document_id === id);
  /** A later chapter has its place, and not the name that would tell what happens there. */
  const nameOf = id => until && indexOf(id) > indexOf(until.document_id) ? `${t("chapter")} ${formatNumber(indexOf(id) + 1)}` : chapterTitle(id);
  const words = () => !until ? t("bible-scope-whole") : isGone || indexOf(until.document_id) < 0 ? t("bible-scope-gone")
    : t(until.scene_id ? `bible-scope-scene-${until.edge}` : `bible-scope-chapter-${until.edge}`).replace("%chapter%", () => chapterTitle(until.document_id));

  function label() {
    summary.textContent = words();
    summary.title = words();
    box.dataset.bounded = String(Boolean(until));
  }

  async function choose(next) {
    if (!await canLeave()) { if (box.open) void draw(); return; }
    until = next;
    isGone = false;
    keep();
    label();
    await changed();
    if (box.open) void draw();
  }

  async function draw() {
    const asked = ++drawn;
    const whole = option(t("bible-scope-whole"), !until, () => choose(null));
    const spot = here();
    const list = element("select");
    list.setAttribute("aria-label", t("chapter"));
    list.append(new Option(t("bible-scope-pick"), ""), ...chapters().map(({ document_id }) => new Option(nameOf(document_id), document_id, false, document_id === until?.document_id)));
    list.addEventListener("change", () => { if (list.value) void choose({ document_id: list.value, edge: "end" }).catch(notify); });
    const point = option(t("bible-scope-until"), Boolean(until), () => choose(spot ? { document_id: spot.document_id, edge: "end" } : { document_id: chapters()[0].document_id, edge: "end" }));
    const nodes = [whole, point, list];
    if (until && !isGone) {
      const scenes = await scenesOf(until.document_id).catch(() => []);
      if (asked !== drawn) return;
      const edge = element("select");
      edge.setAttribute("aria-label", t("bible-scope-point"));
      const add = (key, value) => edge.append(new Option(t(key).replace("%number%", formatNumber(value.number ?? 0)), JSON.stringify(value), false,
        (value.scene_id ?? null) === (until.scene_id ?? null) && value.edge === until.edge));
      add("bible-scope-at-end", { edge: "end" });
      if (scenes.length > 1) scenes.forEach((scene_id, index) => {
        add("bible-scope-before-scene", { scene_id, edge: "start", number: index + 1 });
        add("bible-scope-after-scene", { scene_id, edge: "end", number: index + 1 });
      });
      add("bible-scope-at-start", { edge: "start" });
      edge.addEventListener("change", () => {
        const { scene_id, edge: side } = JSON.parse(edge.value);
        void choose({ document_id: until.document_id, ...scene_id ? { scene_id } : {}, edge: side }).catch(notify);
      });
      nodes.push(edge);
    }
    if (spot && !(until?.document_id === spot.document_id && (until.scene_id ?? null) === (spot.scene_id ?? null))) {
      const near = element("button", t(spot.scene_id ? "bible-scope-here-scene" : "bible-scope-here"), "text-button");
      near.type = "button";
      near.addEventListener("click", () => void choose({ document_id: spot.document_id, ...spot.scene_id ? { scene_id: spot.scene_id } : {}, edge: "end" }).catch(notify));
      nodes.push(near);
    }
    nodes.push(element("p", t(until ? "bible-scope-help" : "bible-scope-whole-help"), "sheet-foot"));
    if (until && !isGone && transfer.isAvailable()) {
      // A request can stop at the end of a scene, and nowhere else.
      const ask = element("button", t("bible-scope-assistant"), "button secondary compact");
      ask.type = "button";
      ask.disabled = until.edge !== "end";
      ask.addEventListener("click", () => { box.open = false; void transfer.run({ ...until }).catch(notify); });
      nodes.push(ask);
      if (ask.disabled) nodes.push(element("p", t("bible-scope-assistant-no"), "sheet-foot"));
    }
    card.replaceChildren(...nodes);
  }

  function option(text, isChosen, run) {
    const row = element("label", undefined, "bible-scope-option");
    const radio = element("input");
    radio.type = "radio";
    radio.name = "bible-scope";
    radio.checked = isChosen;
    radio.addEventListener("change", () => void Promise.resolve(run()).catch(notify));
    row.append(radio, element("span", text));
    return row;
  }

  box.addEventListener("toggle", () => { if (box.open) void draw(); });

  return {
    load, label,
    get until() { return until; },
    /** The point is not in the book any more: nothing shows before the author picks another. */
    lose() { isGone = true; label(); },
    get isGone() { return isGone; },
    words, choose,
    open() { box.open = true; },
  };
}
