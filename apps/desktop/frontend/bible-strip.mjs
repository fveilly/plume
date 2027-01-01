import { formatNumber, t } from "./localization.mjs";
import { markAfter, marksOf, measureOf, shadeOf } from "./bible-model.mjs";
import { excerptOf } from "./passage-preview.mjs";

/** "3 chapters" in the words of the interface. */
export const counted = (number, key) => t(number === 1 ? `bible-one-${key}` : `bible-many-${key}`).replace("%count%", formatNumber(number));

/**
 * Where the book names a page, chapter by chapter, and the passages behind each mark. Reading them
 * calls no model. A mark never opens the page of its card.
 */
export function createStrips({ element, notify, read, jump, chapterTitle, shortTitle, bookOf, here = () => null, isAnalyzed = () => true, annotate = null }) {
  let tip, card, open = null, turn = 0;

  const chaptersOf = (mark, chapters) => mark.chapters.length === 1 ? chapterTitle(chapters[mark.chapters[0]].id)
    : `${shortTitle(chapters[mark.chapters[0]].id)} – ${shortTitle(chapters[mark.chapters.at(-1)].id)} (${counted(mark.chapters.length, "chapter")})`;

  /** A chapter that could not be read has no count, which is not the same as none. */
  function countText(mark) {
    if (mark.isUnread) return t("bible-chapter-unread");
    const parts = [];
    parts.push(mark.mentions ? counted(mark.mentions, "mention") : t("bible-not-named"));
    if (mark.events) parts.push(counted(mark.events, "event"));
    return parts.join(" · ");
  }

  function showTip(node, text) {
    if (!tip) {
      tip = element("div", undefined, "bible-tip");
      tip.setAttribute("role", "tooltip");
      tip.popover = "manual";
      document.body.append(tip);
      document.addEventListener("scroll", () => tip.hidePopover?.(), true);
    }
    tip.textContent = text;
    tip.showPopover?.();
    const { left, top, bottom, width } = node.getBoundingClientRect();
    tip.style.left = `${Math.max(8, Math.min(left + width / 2 - tip.offsetWidth / 2, innerWidth - tip.offsetWidth - 8))}px`;
    tip.style.top = `${top > tip.offsetHeight + 12 ? top - tip.offsetHeight - 6 : bottom + 6}px`;
  }
  const hideTip = () => tip?.matches(":popover-open") && tip.hidePopover();

  /** What the strip counts, in words: "Mentions · 12 of 37 chapters". */
  function caption(strip, chapters) {
    const measure = measureOf(strip);
    if (!measure) return t("bible-not-in-book");
    const column = measure === "mentions" ? 1 : 2;
    const count = strip.filter(cell => cell[column]).length;
    return t(`bible-strip-${measure}${count === 1 ? "-one" : ""}`).replace("%count%", formatNumber(count)).replace("%total%", formatNumber(chapters.length));
  }

  /** `page` is `{ id, name }`. `most` keeps the marks of a small card wide enough to point at. */
  function draw(page, strip, chapters, { most, isQuiet = false } = {}) {
    const measure = measureOf(strip) ?? "mentions";
    const marks = marksOf(strip, chapters, bookOf, most);
    const box = element("div", undefined, "bible-strip");
    box.setAttribute("role", "group");
    box.setAttribute("aria-label", `${page.name} · ${caption(strip, chapters)}`);
    const current = chapters.findIndex(({ id }) => id === here());
    let held = Math.max(0, marks.findIndex(mark => mark[measure]));
    const nodes = marks.map((mark, index) => {
      const node = element("button");
      node.type = "button";
      node.tabIndex = index === held ? 0 : -1;
      node.style.setProperty("--shade", `${shadeOf(mark, measure)}%`);
      // A saga keeps its volumes apart.
      if (mark.book && mark.isFirst && index) node.dataset.volume = "";
      if (mark.chapters.includes(current)) node.dataset.here = "";
      if (mark.isUnread) node.dataset.unread = "";
      const text = () => `${chaptersOf(mark, chapters)} · ${countText(mark)}`;
      // Two hundred names are a lot to work out for a strip nobody points at.
      const say = () => { const words = text(); node.setAttribute("aria-label", words); showTip(node, words); };
      node.setAttribute("aria-label", text());
      node.setAttribute("aria-haspopup", "dialog");
      node.addEventListener("pointerenter", event => { if (event.pointerType !== "touch") say(); });
      node.addEventListener("pointerleave", hideTip);
      node.addEventListener("focus", () => { if (node.matches(":focus-visible")) say(); });
      node.addEventListener("blur", hideTip);
      node.addEventListener("click", event => {
        event.stopPropagation();
        hold(index);
        for (const other of nodes) other.removeAttribute("aria-current");
        node.setAttribute("aria-current", "true");
        hideTip();
        void show(node, page, mark, chapters);
      });
      return node;
    });
    function hold(index) {
      nodes[held].tabIndex = -1;
      nodes[held = index].tabIndex = 0;
    }
    box.addEventListener("keydown", event => {
      const to = markAfter(event.key, held, nodes.length);
      if (to === null || event.altKey || event.ctrlKey || event.metaKey) return;
      event.preventDefault();
      event.stopPropagation();
      hold(to);
      nodes[to].focus({ preventScroll: true });
    });
    box.append(...nodes);
    if (isQuiet) return box;
    const whole = element("div", undefined, "bible-strip-box");
    const words = element("small", caption(strip, chapters), "muted");
    words.title = t("bible-strip-help");
    whole.append(box, words);
    return whole;
  }

  function close(isBack = false) {
    turn += 1;
    if (!open) return;
    const { node } = open;
    open = null;
    card.hidePopover?.();
    if (isBack && node.isConnected) node.focus({ preventScroll: true });
  }

  function build() {
    card = element("div", undefined, "passage-card bible-evidence");
    card.popover = "manual";
    card.setAttribute("role", "dialog");
    document.body.append(card);
    const isInside = node => open && (open.node.contains(node) || card.contains(node));
    document.addEventListener("pointerdown", event => { if (!isInside(event.target)) close(); });
    document.addEventListener("focusin", event => { if (!isInside(event.target)) close(); });
    document.addEventListener("scroll", event => { if (open && !card.contains(event.target)) close(); }, true);
    addEventListener("resize", () => close());
    document.addEventListener("keydown", event => {
      if (event.key !== "Escape" || !open) return;
      event.preventDefault();
      event.stopPropagation();
      close(true);
    }, true);
  }

  function place(node) {
    const { left, top, bottom } = node.getBoundingClientRect();
    const isBelow = bottom + card.offsetHeight + 8 < innerHeight || top < card.offsetHeight + 8;
    card.style.left = `${Math.max(8, Math.min(left - 20, innerWidth - card.offsetWidth - 8))}px`;
    card.style.top = `${isBelow ? bottom + 6 : top - card.offsetHeight - 6}px`;
  }

  const go = source => { close(); void jump(source).catch(notify); };

  function passageRow({ source, before, words, after }, name) {
    const row = element("button", undefined, "passage-row");
    row.type = "button";
    row.title = t("timeline-go");
    if (name) row.append(element("small", name));
    const line = element("span");
    line.append(excerptOf(before, 90, true), element("mark", words), excerptOf(after, 120));
    row.append(line);
    row.addEventListener("click", () => go(source));
    return row;
  }

  function eventRow({ title, source, state, recalled, takes_part }, page) {
    const line = element("div", undefined, "bible-event");
    const row = element("button", undefined, "passage-row");
    row.type = "button";
    row.title = t("timeline-go");
    row.append(element("span", title));
    const notes = [state !== "occurred" && t(`timeline-${state}`), recalled && t("storyline-recalled"), takes_part ? t("bible-takes-part") : null].filter(Boolean);
    if (notes.length) row.append(element("small", notes.join(" · ")));
    row.addEventListener("click", () => go(source));
    line.append(row);
    if (annotate) line.append(annotate({ title, source }, page, () => close()));
    return line;
  }

  /** The passages of a mark. A mark for several chapters first lets the author pick one of them. */
  async function show(node, page, mark, chapters, chosen = mark.chapters.length === 1 ? mark.chapters[0] : null) {
    if (!card) build();
    close();
    const asked = ++turn;
    open = { node };
    card.setAttribute("aria-label", `${page.name} · ${chaptersOf(mark, chapters)}`);
    const head = element("header", undefined, "bible-evidence-head");
    head.append(element("strong", chosen === null ? chaptersOf(mark, chapters) : chapterTitle(chapters[chosen].id)));
    const body = element("div", t("bible-loading"), "muted");
    card.replaceChildren(head, body);
    card.showPopover?.();
    place(node);
    let found;
    try {
      const wanted = chosen === null ? mark.chapters : [chosen];
      found = await read(page.id, wanted.map(index => chapters[index].id));
    } catch (error) {
      if (asked === turn) { close(true); notify(error); }
      return;
    }
    if (asked !== turn || !node.isConnected) return;
    if (found.outcome !== "found") { close(true); return; }
    const isUnread = chosen !== null && chapters[chosen].state !== "read";
    head.append(element("small", isUnread ? t("bible-chapter-unread") : [found.mentions ? counted(found.mentions, "mention") : t("bible-not-named"),
      found.events.length && counted(found.events.length, "event")].filter(Boolean).join(" · "), "muted"));
    body.className = "bible-evidence-body";
    body.replaceChildren();
    if (chosen === null) {
      const list = element("div", undefined, "bible-evidence-chapters");
      for (const index of mark.chapters) {
        const pick = element("button", shortTitle(chapters[index].id), "text-button");
        pick.type = "button";
        pick.addEventListener("click", () => void show(node, page, mark, chapters, index));
        list.append(pick);
      }
      body.append(list);
    }
    if (found.events.length) body.append(element("h4", t("timeline-events")), ...found.events.map(event => eventRow(event, page)));
    if (found.passages.length) {
      if (found.events.length) body.append(element("h4", t("bible-mentions")));
      let last;
      for (const passage of found.passages) {
        const { document_id } = passage.source;
        body.append(passageRow(passage, chosen === null && document_id !== last ? chapterTitle(document_id) : ""));
        last = document_id;
      }
    }
    if (found.mentions > found.passages.length) body.append(element("p", t("bible-more-mentions").replace("%count%", formatNumber(found.mentions - found.passages.length)), "sheet-foot"));
    // No event on record says nothing of a chapter that was never analyzed.
    if (!found.events.length && !isUnread && !mark.chapters.every(index => isAnalyzed(chapters[index].id))) body.append(element("p", t("bible-events-unknown"), "sheet-foot"));
    if (!found.events.length && !found.passages.length) body.append(element("p", t(isUnread ? "bible-chapter-unread-help" : "bible-nothing-here"), "sheet-foot"));
    const first = found.passages[0]?.source ?? found.events[0]?.source;
    if (first) {
      const open = element("button", t("bible-see-in-text"), "text-button");
      open.type = "button";
      open.addEventListener("click", () => go(first));
      const foot = element("footer");
      foot.append(open);
      body.append(foot);
    }
    place(node);
    card.querySelector("button")?.focus({ preventScroll: true });
  }

  return { draw, caption, close: () => { close(); hideTip(); } };
}
