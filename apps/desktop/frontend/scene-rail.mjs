import { byteRangeText, chapterTitle, editorText } from "./buffer.mjs";
import { rowAfter } from "./chapter-order.mjs";
import { excerptOf } from "./passage-preview.mjs";

/** Where the words of each scene begin in the chapter, without the empty lines before them. */
export function sceneStarts(chapter) {
  return chapter.scenes.map(({ byte_range: { start, end } }) => {
    const before = editorText(byteRangeText(chapter.text, { start: 0, end: start }));
    const empty = editorText(byteRangeText(chapter.text, { start, end })).match(/^(?:[ \t]*\n)*/u)[0];
    return before.length + empty.length;
  });
}

/** The scene that a place in the text belongs to: the last one that begins before it. */
export const sceneAt = (starts, offset) => Math.max(0, starts.findLastIndex(start => start <= offset));

/** How far a place in the text is among the scenes: a whole number in the middle of each one, and a
    half between two. */
export function sceneProgress(starts, offset, length) {
  const index = sceneAt(starts, offset);
  const from = starts[index], to = starts[index + 1] ?? length;
  const share = to > from ? Math.min(1, Math.max(0, (offset - from) / (to - from))) : .5;
  return Math.min(starts.length - 1, Math.max(0, index + share - .5));
}

/** The place in the text for a place on the lines: 2.5 is the middle of the third scene. */
export function placeAt(starts, at, length) {
  const index = Math.min(starts.length - 1, Math.max(0, Math.floor(at)));
  const from = starts[index], to = Math.max(from, starts[index + 1] ?? length);
  return { index, offset: Math.round(from + (to - from) * Math.min(1, Math.max(0, at - index))) };
}

/** How much longer a line is than those far from the place read, from 0 to 1. */
export const lineReach = distance => Math.max(0, 1 - Math.abs(distance) / 3) ** 2;

/** The first words of a scene, without the headings that name it. */
export function sceneOpening(text, most = 150) {
  const own = editorText(text).replace(/^\uFEFF/u, "");
  const told = own.slice(chapterTitle(own)?.next ?? 0).replace(/^(?:\s*#{1,6}[ \t][^\n]*(?:\n|$))+/u, "").trim();
  return excerptOf(told.slice(0, most * 4), most);
}

/** The scenes of the open chapter as short lines beside the text. Pointing at one, or going
    to it with the keyboard, shows how the scene begins and what can be done with it. */
export function createSceneRail({ rail, card, element, t, name, details, pick, isolate, remove, drag }) {
  let scenes = [], alone = null, shown = null, drawn, timer;
  const icon = path => `<svg viewBox="0 0 16 16" aria-hidden="true">${path}</svg>`;
  const tool = (path, run) => {
    const button = element("button", undefined, "assistant-icon");
    button.type = "button";
    button.innerHTML = icon(path);
    button.addEventListener("click", event => {
      event.stopPropagation();
      const id = shown;
      close();
      run(id);
    });
    return button;
  };
  const label = (button, words) => { button.title = words; button.setAttribute("aria-label", words); };
  const title = element("strong"), opening = element("p"), count = element("small");
  const look = tool('<path d="M1.75 8S4 3.75 8 3.75 14.25 8 14.25 8 12 12.25 8 12.25 1.75 8 1.75 8Z"/><circle cx="8" cy="8" r="1.9"/>', isolate);
  const erase = tool('<path d="M3 4.5h10M6.5 4.5V3h3v1.5M4.5 4.5l.6 8.5h5.8l.6-8.5"/>', remove);
  const head = element("div", undefined, "scene-card-head");
  head.append(title, look, erase);
  card.append(head, opening, count);
  card.addEventListener("click", () => { const id = shown; close(); pick(id); });

  const tickOf = id => [...rail.children].find(tick => tick.dataset.sceneId === id);

  function close() {
    clearTimeout(timer);
    shown = null;
    card.hidden = true;
  }
  const leave = () => { clearTimeout(timer); timer = setTimeout(close, 180); };

  function show(tick) {
    clearTimeout(timer);
    const id = tick.dataset.sceneId;
    if (shown === id) return;
    const index = scenes.findIndex(scene => scene.id === id);
    shown = card.dataset.sceneId = id;
    title.textContent = title.title = name(scenes[index], index);
    const { text, words, canRemove } = details(id);
    opening.textContent = sceneOpening(text);
    opening.hidden = !opening.textContent;
    count.textContent = "\u00a0";
    void words.then(value => { if (shown === id) count.textContent = value; }, () => {});
    look.setAttribute("aria-pressed", String(alone === id));
    label(look, t(alone === id ? "scene-whole-chapter" : "scene-alone"));
    label(erase, t("delete-scene"));
    erase.disabled = !canRemove;
    card.hidden = false;
    const frame = rail.getBoundingClientRect(), line = tick.getBoundingClientRect();
    const middle = line.top - frame.top + line.height / 2;
    card.style.top = `${Math.max(8, Math.min(middle - card.offsetHeight / 2, frame.height - card.offsetHeight - 8))}px`;
  }

  // Pressing a line and moving goes through the chapter. A press that does not move stays a click.
  let pressed = null, isDragged = false;
  rail.addEventListener("pointerdown", event => {
    const tick = event.target.closest("button");
    isDragged = false;
    if (!tick || event.button !== 0 || alone) return;
    pressed = event.clientY;
    tick.setPointerCapture(event.pointerId);
  });
  rail.addEventListener("pointermove", event => {
    if (pressed === null || (!isDragged && Math.abs(event.clientY - pressed) < 4)) return;
    if (!isDragged) {
      isDragged = true;
      rail.classList.add("is-dragged");
      close();
    }
    const top = rail.firstChild.getBoundingClientRect().top, { bottom } = rail.lastChild.getBoundingClientRect();
    drag(Math.min(1, Math.max(0, (event.clientY - top) / (bottom - top))) * scenes.length);
  });
  rail.addEventListener("lostpointercapture", () => {
    pressed = null;
    rail.classList.remove("is-dragged");
  });

  rail.addEventListener("pointerover", event => {
    const tick = event.target.closest("button");
    if (tick && !rail.classList.contains("is-dragged")) show(tick);
  });
  rail.addEventListener("click", event => {
    const tick = event.target.closest("button");
    // The keyboard clicks too, without a press before it.
    if (!tick || (isDragged && event.detail)) return;
    close();
    pick(tick.dataset.sceneId);
  });
  rail.addEventListener("focusin", event => {
    reach(event.target);
    if (event.target.matches(":focus-visible")) show(event.target);
  });
  rail.addEventListener("keydown", event => {
    if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
    const tick = rowAfter([...rail.children], event.target, event.key);
    if (!tick) return;
    event.preventDefault();
    tick.focus();
  });
  for (const part of [rail, card]) {
    part.addEventListener("pointerleave", leave);
    part.addEventListener("pointerenter", () => { if (shown) clearTimeout(timer); });
    part.addEventListener("focusout", event => {
      if (!rail.contains(event.relatedTarget) && !card.contains(event.relatedTarget) && !card.matches(":hover")) leave();
    });
    part.addEventListener("keydown", event => {
      if (event.key !== "Escape" || card.hidden) return;
      event.preventDefault();
      event.stopPropagation();
      if (card.contains(event.target)) tickOf(shown)?.focus();
      close();
    });
  }

  /** One line takes the Tab key: the one in use, and else that of the scene on the page. */
  const reach = tick => { for (const other of rail.children) other.tabIndex = other === tick ? 0 : -1; };

  /** The lines grow toward the place read, which `progress` gives between two scenes too. */
  function mark(index, progress = index) {
    [...rail.children].forEach((tick, place) => {
      tick.style.setProperty("--reach", lineReach(place - progress).toFixed(3));
      if (place === index) tick.setAttribute("aria-current", "location");
      else tick.removeAttribute("aria-current");
    });
    if (!rail.contains(document.activeElement)) reach(rail.children[index]);
  }

  return {
    mark,
    /** `isolated` is the scene that the page shows without the rest of the chapter. */
    render({ documentId, isVisible, isolated, ...next }) {
      scenes = next.scenes;
      // Each save draws the page again. The same lines stay, with the panel or the drag in progress.
      const lines = JSON.stringify([documentId, isVisible, isolated, scenes.map((scene, index) => [scene.id, name(scene, index)])]);
      if (lines === drawn) return;
      drawn = lines;
      const focused = rail.contains(document.activeElement) ? document.activeElement.dataset.sceneId : null;
      close();
      alone = isolated;
      rail.hidden = !isVisible || scenes.length < 2;
      rail.classList.toggle("is-alone", Boolean(alone));
      rail.dataset.documentId = card.dataset.documentId = documentId ?? "";
      rail.replaceChildren(...rail.hidden ? [] : scenes.map((scene, index) => {
        const tick = element("button");
        tick.type = "button";
        tick.dataset.sceneId = scene.id;
        tick.setAttribute("aria-label", name(scene, index));
        return tick;
      }));
      if (focused) tickOf(focused)?.focus({ preventScroll: true });
    },
  };
}
