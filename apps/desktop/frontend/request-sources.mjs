import { t } from "./localization.mjs";
import { destinations } from "./note-attachments.mjs";

/** Tasks that read the whole book by nature. With a request kept to its scene, they stop before
    sending instead of reading past it. */
const wholeBook = ["council", "compare", "compare_reviews", "summarize", "check"];
export const keepsToScene = intent => !wholeBook.includes(intent);

/** The part of a request that says how far it may read. The whole book says nothing: it is what
    every request did before there was a choice. */
export const contextOf = reading => reading === "here" ? { context: { reading } } : {};

/** The passage of a request kept to its scene: the scene at the cursor rather than the chapter open
    around it, whose next scenes would go with it. */
export const passageWithin = (scope, { context }, cursorScene) =>
  context?.reading === "here" && scope?.kind === "chapter" && cursorScene ? { kind: "scene", scene_id: cursorScene } : scope;

/** What the first request of a run carried of the book, by chapter. `current` tells whether a
    revision is still the text of its chapter. */
export function suppliedChapters(research, nameOf, current) {
  return (research?.supplied ?? []).map(({ chapter, form, ...binding }) => ({
    name: nameOf(binding.document_id) ?? `${t("chapter")} ${chapter}`, form, isCurrent: current(binding),
    source: { document_id: binding.document_id, revision_id: binding.revision_id, revision_sha256: binding.sha256, byte_range: { start: 0, end: 0 } },
  }));
}

/** Where the author sees and chooses what the next requests may read. */
export function createRequestSources({ $, context, notify }) {
  let reading = "whole", project = null, open = false, busy = false;
  const card = $("request-sources"), chip = $("reading-chip");
  const radios = [...card.querySelectorAll("[name=request-reading]")];

  function draw() {
    const active = context();
    // Another project starts from the whole book.
    if (project !== active.project) { project = active.project; reading = "whole"; }
    card.hidden = !open || busy;
    chip.hidden = reading === "whole";
    chip.disabled = busy;
    for (const radio of radios) radio.checked = radio.value === reading;
    $("request-reading-help").hidden = reading === "whole";
    $("request-research-off").hidden = active.research;
    $("request-sources-to").textContent = destinations(active.ai).map(({ task, name }) =>
      task ? `${t(`chatgpt-effort-${task}`)} : ${name}` : name).join(" / ");
  }
  function choose(next) { reading = next; draw(); }
  function close() {
    open = false;
    draw();
    $("rewrite-instruction").focus();
  }

  for (const radio of radios) radio.addEventListener("change", () => choose(radio.value));
  $("rewrite-sources-action").addEventListener("click", () => {
    $("rewrite-actions").open = false;
    open = true;
    draw();
    radios.find(radio => radio.checked)?.focus();
  });
  chip.addEventListener("click", () => { choose("whole"); $("rewrite-instruction").focus(); });
  $("request-sources-close").addEventListener("click", close);
  $("request-sources-note").addEventListener("click", () => { open = false; draw(); $("rewrite-note-action").click(); });
  card.addEventListener("keydown", event => {
    if (event.key !== "Escape" || event.isComposing) return;
    event.preventDefault();
    event.stopPropagation();
    close();
  });

  return {
    localize: draw,
    /** Keeps the next requests to what the book says up to the scene at the cursor. */
    keepToScene() { draw(); choose("here"); },
    context() { draw(); return contextOf(reading); },
    /** Says why a task cannot start with the reading chosen. False when it can. */
    stops(intent) {
      if (reading === "whole") return false;
      // Without a scene, "this scene" would be a guess.
      const why = !keepsToScene(intent) ? "reading-not-for-task" : context().hasScene ? null : "reading-needs-scene";
      if (!why) return false;
      open = true;
      draw();
      notify(t(why));
      return true;
    },
    render(isBusy) { busy = isBusy; draw(); },
  };
}
