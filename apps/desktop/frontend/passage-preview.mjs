import { plainTitle } from "./article.mjs";
import { t } from "./localization.mjs";

const OPEN_DELAY = 180;
const CLOSE_DELAY = 220;
const MOST_KNOWN = 500;
const keyOf = ({ revision_id, block_id, byte_range }) => `${revision_id}|${block_id}|${byte_range.start}|${byte_range.end}`;

/** The end of a text, or its start, cut between two words. */
export function excerptOf(text, most, fromEnd = false) {
  const words = plainTitle(text).replace(/\s+/gu, " ");
  if (words.length <= most) return words;
  const cut = fromEnd ? words.slice(-most).replace(/^\S*\s/u, "") : words.slice(0, most).replace(/\s\S*$/u, "");
  // The mark stays on the line of the word it follows.
  return fromEnd ? `…\u00a0${cut}` : `${cut}\u00a0…`;
}

/** Marks that show the passages behind a line when pointed at, each one with the way to it. */
export function createPassagePreview({ element, read, jump, notify, chapterTitle }) {
  const texts = new Map();
  let card, open = null, timer, turn = 0;

  function close(isBack = false) {
    clearTimeout(timer);
    turn += 1;
    if (!open) return;
    const { mark } = open;
    open = null;
    mark.setAttribute("aria-expanded", "false");
    card.hidePopover?.();
    card.hidden = true;
    if (isBack) mark.focus({ preventScroll: true });
  }

  const isInside = node => Boolean(node && open && (open.mark.contains(node) || card.contains(node)));

  /** Reads the words that are not known yet. */
  async function learn(sources) {
    const missing = sources.filter(source => !texts.has(keyOf(source)));
    if (!missing.length) return;
    if (texts.size > MOST_KNOWN) texts.clear();
    const found = await read(missing);
    missing.forEach((source, index) => texts.set(keyOf(source), found[index]));
  }

  function draw({ sources }) {
    // Several passages are shown shorter, so that more of them are in view.
    const [before, after] = sources.length > 2 ? [60, 90] : [140, 180];
    card.replaceChildren(...sources.map(source => {
      const row = element("button", undefined, "passage-row");
      row.type = "button";
      row.append(element("small", chapterTitle(source.document_id)));
      const known = texts.get(keyOf(source));
      const words = element("span");
      if (known) words.append(excerptOf(known.before, before, true), element("mark", known.words), excerptOf(known.after, after));
      else words.append(known === null ? t("sheet-passage-gone") : "…");
      row.append(words);
      row.addEventListener("click", () => { close(); void jump(source).catch(notify); });
      return row;
    }));
  }

  function place(mark) {
    const { left, top, bottom } = mark.getBoundingClientRect();
    const isBelow = bottom + card.offsetHeight + 8 < innerHeight || top < card.offsetHeight + 8;
    card.style.left = `${Math.max(8, Math.min(left - 12, innerWidth - card.offsetWidth - 8))}px`;
    card.style.top = `${isBelow ? bottom + 4 : top - card.offsetHeight - 4}px`;
  }

  function build() {
    card = element("div", undefined, "passage-card");
    // The top layer, so that it is above dialogs too.
    card.popover = "manual";
    card.hidden = true;
    card.setAttribute("role", "dialog");
    card.setAttribute("aria-label", t("sheet-passages"));
    document.body.append(card);
    // Watched on the document, because a page drawn again takes its marks away in silence.
    document.addEventListener("pointermove", event => {
      if (!open || event.pointerType === "touch") return;
      if (isInside(event.target)) { clearTimeout(timer); timer = undefined; }
      else if (!timer && !card.contains(document.activeElement)) timer = setTimeout(close, CLOSE_DELAY);
    });
    document.addEventListener("pointerdown", event => { if (!isInside(event.target)) close(); });
    document.addEventListener("focusin", event => { if (!isInside(event.target)) close(); });
    document.addEventListener("scroll", event => { if (!card.contains(event.target)) close(); }, true);
    document.addEventListener("keydown", event => {
      if (event.key !== "Escape" || !open) return;
      event.preventDefault();
      event.stopPropagation();
      close(true);
    }, true);
  }

  async function show(mark, sources, isEntered = false) {
    clearTimeout(timer);
    timer = undefined;
    if (!mark.isConnected) return;
    if (!card) build();
    if (open?.mark !== mark) {
      close();
      open = { mark, sources };
      mark.setAttribute("aria-expanded", "true");
      card.hidden = false;
      card.showPopover?.();
      draw(open);
      place(mark);
    }
    if (isEntered) card.querySelector("button")?.focus({ preventScroll: true });
    const asked = turn;
    if (sources.every(source => texts.has(keyOf(source)))) return;
    try {
      await learn(sources);
    } catch (error) {
      if (asked === turn) { close(); notify(error); }
      return;
    }
    if (asked !== turn) return;
    const hadFocus = card.contains(document.activeElement);
    draw(open);
    place(mark);
    if (hadFocus) card.querySelector("button")?.focus({ preventScroll: true });
  }

  /** One mark for all the passages of a line. A single passage opens at once, several are listed. */
  function mark(text, sources, className, name) {
    const node = element("button", text, className);
    node.type = "button";
    node.setAttribute("aria-label", name);
    node.setAttribute("aria-haspopup", "dialog");
    node.setAttribute("aria-expanded", "false");
    node.addEventListener("pointerenter", event => {
      if (event.pointerType === "touch") return;
      clearTimeout(timer);
      timer = setTimeout(() => void show(node, sources), OPEN_DELAY);
    });
    node.addEventListener("pointerleave", () => { if (open?.mark !== node) { clearTimeout(timer); timer = undefined; } });
    node.addEventListener("click", () => {
      if (sources.length > 1) return void show(node, sources, true);
      close();
      void jump(sources[0]).catch(notify);
    });
    return node;
  }

  return { mark, close };
}
