import { measureEditor } from "./find.mjs";

export function utf16Offsets(text, byteOffsets) {
  const result = new Map();
  let bytes = 0;
  let index = 0;
  for (const offset of byteOffsets) {
    while (bytes < offset && index < text.length) {
      const codePoint = text.codePointAt(index);
      bytes += codePoint < 0x80 ? 1 : codePoint < 0x800 ? 2 : codePoint < 0x10000 ? 3 : 4;
      index += codePoint < 0x10000 ? 1 : 2;
    }
    if (bytes === offset) result.set(offset, index);
  }
  return result;
}

export function scrollPoints(anchors, length, limit) {
  const points = [{ offset: 0, top: 0 }];
  for (const point of anchors) {
    const last = points.at(-1);
    if (point.offset > last.offset && point.offset < length && point.top > last.top && point.top < limit) {
      points.push(point);
    }
  }
  points.push({ offset: length, top: limit });
  return points;
}

export function interpolate(points, value, from, to) {
  if (value <= 0) return 0;
  let low = 0;
  let high = points.length - 1;
  if (value >= points[high][from]) return points[high][to];
  while (high - low > 1) {
    const middle = Math.floor((low + high) / 2);
    if (points[middle][from] <= value) low = middle;
    else high = middle;
  }
  const start = points[low];
  const end = points[high];
  return start[to] + (end[to] - start[to]) * (value - start[from]) / (end[from] - start[from]);
}

export function pairedScrollPoints(source, preview, sourceTail, previewTail) {
  const end = { source: source.at(-1).top, preview: preview.at(-1).top };
  const previewTops = new Map(preview.map(point => [point.offset, point.top]));
  const pairs = [{ source: 0, preview: 0 }];
  for (const point of source.slice(1, -1)) {
    const top = previewTops.get(point.offset);
    if (top === undefined || point.top >= end.source - sourceTail || top >= end.preview - previewTail) continue;
    pairs.push({ source: point.top, preview: top });
  }
  // Both directions use the same last shared block and approach the end over a visible distance.
  pairs.push(end);
  return pairs;
}

/** The height at which the page is read: a quarter of a screen from the top at the start of the text,
    and its very end at the end. `scrollFor` gives the scroll that reads a height. */
export function readingHeight(top, screen, limit) {
  const lead = Math.min(screen / 4, limit / 2);
  return top + lead * (1 - top / limit);
}
export function scrollFor(height, screen, limit) {
  const lead = Math.min(screen / 4, limit / 2);
  return Math.max(0, (height - lead) / (1 - lead / limit));
}

function previewBlocks(preview, text) {
  const blocks = new Map();
  const comments = document.createTreeWalker(preview, NodeFilter.SHOW_COMMENT);
  while (comments.nextNode()) {
    const comment = comments.currentNode;
    const match = comment.parentElement?.closest(".preview-footnotes") ? null : /^plume-preview:(\d+)$/.exec(comment.data);
    if (!match) continue;
    // Comment nodes do not have nextElementSibling.
    let node = comment.nextSibling;
    while (node && node.nodeType !== Node.ELEMENT_NODE) node = node.nextSibling;
    if (node) blocks.set(Number(match[1]), node);
  }
  const offsets = utf16Offsets(text, [...blocks.keys()].sort((a, b) => a - b));
  return [...offsets].map(([byte, offset]) => ({ offset, node: blocks.get(byte) }));
}

export function createPreviewScroll(source, preview, enabled) {
  let renderedText;
  let blocks = [];
  let leader = source;
  let pending;
  const cache = new Map();
  const expected = new Map();
  const visible = pane => pane.clientHeight > 0;
  const other = pane => pane === source ? preview : source;
  const limit = pane => Math.max(0, pane.scrollHeight - pane.clientHeight);
  const tail = pane => Math.min(pane.clientHeight / 3, 240);
  let paired;

  function invalidate(pane) {
    if (pane) cache.delete(pane);
    else cache.clear();
    paired = undefined;
  }

  function points(pane) {
    if (cache.has(pane)) return cache.get(pane);
    const text = pane === source ? source.value : renderedText ?? "";
    const padding = parseFloat(getComputedStyle(pane).paddingTop);
    let anchors = [];
    if (limit(pane) > 0) {
      if (pane === source) {
        const offsets = text === renderedText ? blocks.map(block => block.offset) :
          Array.from(text.matchAll(/\n(?=\S)/g), match => match.index + 1);
        anchors = measureEditor(source, lineAt => offsets.flatMap(offset => {
          const line = lineAt(offset);
          return line ? [{ offset, top: line.top - padding }] : [];
        }));
      } else {
        const origin = preview.getBoundingClientRect().top - preview.scrollTop + padding;
        anchors = blocks.map(({ offset, node }) => ({ offset, top: node.getBoundingClientRect().top - origin }));
      }
    }
    const measured = scrollPoints(anchors, text.length, limit(pane));
    cache.set(pane, measured);
    return measured;
  }

  function setTop(pane, top) {
    if (Math.abs(pane.scrollTop - top) <= 1) return;
    pane.scrollTop = top;
    expected.set(pane, pane.scrollTop);
  }

  function move(pane, offset) {
    if (visible(pane)) setTop(pane, interpolate(points(pane), offset, "offset", "top"));
  }

  function follow(pane) {
    if (!visible(source) || !visible(preview) || renderedText !== source.value) return;
    paired ??= pairedScrollPoints(points(source), points(preview), tail(source), tail(preview));
    const [from, to] = pane === source ? ["source", "preview"] : ["preview", "source"];
    setTop(other(pane), interpolate(paired, pane.scrollTop, from, to));
  }

  function position(pane) {
    return interpolate(points(pane), pane.scrollTop, "top", "offset");
  }

  function bookmark() {
    if (!enabled()) return undefined;
    const pane = visible(leader) ? leader : other(leader);
    if (visible(pane)) return pending ?? position(pane);
  }

  function restore(offset) {
    invalidate();
    if (offset === undefined || !enabled()) {
      pending = undefined;
      return;
    }
    move(source, offset);
    if (renderedText === source.value) move(preview, offset);
    else if (visible(preview)) pending = offset;
  }

  for (const pane of [source, preview]) {
    pane.addEventListener("scroll", () => {
      const anticipated = expected.get(pane);
      expected.delete(pane);
      if (Math.abs(pane.scrollTop - anticipated) <= 1 || !visible(pane)) return;
      leader = pane;
      pending = undefined;
      if (enabled()) follow(pane);
    });
  }
  preview.addEventListener("load", () => {
    invalidate(preview);
    if (enabled()) follow(leader);
  }, true);
  const observer = new ResizeObserver(() => invalidate());
  observer.observe(source);
  observer.observe(preview);

  return {
    bookmark,
    /** The place in the text that the author reads. Undefined when the page shows all of it. */
    reading() {
      const pane = visible(leader) ? leader : other(leader);
      if (!visible(pane) || !limit(pane)) return undefined;
      return interpolate(points(pane), readingHeight(pane.scrollTop, pane.clientHeight, limit(pane)), "top", "offset");
    },
    /** Scrolls until `reading` gives this place. */
    read(offset) {
      for (const pane of [source, preview]) {
        if (!visible(pane) || !limit(pane)) continue;
        setTop(pane, scrollFor(interpolate(points(pane), offset, "offset", "top"), pane.clientHeight, limit(pane)));
      }
    },
    show(offset) {
      for (const pane of [source, preview]) move(pane, offset);
    },
    restore,
    invalidate,
    sourceChanged() {
      invalidate(source);
      leader = source;
      pending = undefined;
    },
    rendered(text, previousOffset) {
      renderedText = text;
      blocks = previewBlocks(preview, text);
      const offset = pending ?? previousOffset;
      pending = undefined;
      restore(offset);
    },
    reset() {
      invalidate();
      expected.clear();
      blocks = [];
      renderedText = pending = undefined;
      leader = source;
      source.scrollTop = preview.scrollTop = 0;
    },
  };
}
