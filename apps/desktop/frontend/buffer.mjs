import { t } from "./localization.mjs";

const newline = /\r\n|\r|\n/g;
const decoder = new TextDecoder("utf-8", { ignoreBOM: true });
const encoder = new TextEncoder();

export function editorText(source) {
  return source.replace(/^\uFEFF/, "").replace(/\r\n?/g, "\n");
}

function rawOffset(source, visibleOffset) {
  let raw = source.startsWith("\uFEFF") ? 1 : 0;
  for (let offset = 0; offset < visibleOffset; offset += 1) {
    raw += source[raw] === "\r" && source[raw + 1] === "\n" ? 2 : 1;
  }
  return raw;
}

function append(left, right) {
  // A standalone CR followed by a standalone LF would otherwise become a single CRLF.
  return left.endsWith("\r") && right.startsWith("\n") ? `${left}\r${right}` : left + right;
}

/** `end` is where the page ends, when text that it does not show follows. */
export function insertFootnoteSource(source, offset, reference, definition, end = editorText(source).length) {
  const [at, last] = [rawOffset(source, offset), rawOffset(source, end)];
  const ending = source.match(newline)?.at(-1) ?? "\n";
  const referenced = source.slice(0, at) + reference + source.slice(at, last);
  return append(append(referenced, definition.replaceAll("\n", ending)), source.slice(last));
}

/** Where the title of a chapter stands: a first-level heading on its first line that holds text. */
export function chapterTitle(source) {
  const [, before, mark, title, after] = source.match(/^(\uFEFF?(?:[ \t]*(?:\r\n?|\n))*)( {0,3}#[ \t]+)([^\r\n]*)((?:(?:\r\n?|\n)[ \t]*(?=[\r\n]|$))*(?:\r\n?|\n)?)/u) ?? [];
  const text = title?.replace(/(?:^|[ \t]+)#+[ \t]*$/u, "").trim();
  return text ? { text, start: before.length, mark: mark.length, end: before.length + mark.length + title.length,
    next: before.length + mark.length + title.length + after.length } : null;
}

/** The text of a chapter under another title, or without one. */
export function withTitle(source, title) {
  const { start, mark, end, next } = chapterTitle(source);
  return title ? source.slice(0, start + mark) + title + source.slice(end) : source.slice(0, start) + source.slice(next);
}

/** What the page leaves out around a text: the title of the chapter, which the list of chapters
    shows, and the empty lines around a scene. The file keeps them. The gaps are the lines that a
    text needs once there is one. */
export function pageFrame(source, { opens, isScene = false, isLast = true }) {
  const text = editorText(source);
  const title = opens ? chapterTitle(text) : null;
  const start = title?.next ?? 0;
  const empty = !text.slice(start).trim();
  const lead = text.slice(0, start) + (isScene && !empty ? text.slice(start).match(/^(?:[ \t]*\n)*/u)[0] : "");
  const rest = text.slice(lead.length);
  const tail = isScene ? empty ? rest : rest.match(/(?:\n[ \t]*)*$/u)[0] : "";
  return {
    lead, shown: rest.slice(0, rest.length - tail.length), tail,
    leadGap: title && empty ? lead.endsWith("\n\n") ? "" : lead.endsWith("\n") ? "\n" : "\n\n" : "",
    tailGap: isScene && empty && !isLast && !tail.startsWith("\n\n") ? "\n\n" : "",
  };
}

export const framed = ({ lead, leadGap, tail, tailGap }, shown) => lead + (shown && leadGap + shown + tailGap) + tail;

export function updateSource(source, edited) {
  const previous = editorText(source);
  if (previous === edited) return source;
  let start = 0;
  while (start < previous.length && start < edited.length && previous[start] === edited[start]) {
    start += 1;
  }
  let oldEnd = previous.length;
  let newEnd = edited.length;
  while (oldEnd > start && newEnd > start && previous[oldEnd - 1] === edited[newEnd - 1]) {
    oldEnd -= 1;
    newEnd -= 1;
  }
  const rawStart = rawOffset(source, start);
  const rawEnd = rawOffset(source, oldEnd);
  const prefix = source.slice(0, rawStart);
  const suffix = source.slice(rawEnd);
  const replacedEndings = source.slice(rawStart, rawEnd).match(newline) ?? [];
  const preferredEnding = (prefix.match(newline) ?? []).at(-1) ?? suffix.match(newline)?.[0] ?? replacedEndings[0] ?? "\n";
  const lines = edited.slice(start, newEnd).split("\n");
  let result = prefix + lines[0];
  for (let index = 1; index < lines.length; index += 1) {
    result = append(result, replacedEndings[index - 1] ?? preferredEnding) + lines[index];
  }
  return append(result, suffix);
}

export function byteRangeText(source, range) {
  return decoder.decode(encoder.encode(source).subarray(range.start, range.end));
}

export function editorRange(source, { start, end }) {
  const offset = (end) => editorText(byteRangeText(source, { start: 0, end })).length;
  return { start: offset(start), end: offset(end) };
}

export function editingText(chapter, sceneId) {
  if (!sceneId) return chapter.text;
  const selected = chapter.scenes.find((entry) => entry.id === sceneId);
  if (!selected) throw new Error(t("scene-changed"));
  return byteRangeText(chapter.text, selected.byte_range);
}

export function draftChapterText(chapter, sceneId, draft) {
  if (!sceneId) return draft;
  const scene = chapter.scenes.find(entry => entry.id === sceneId);
  const { start, end } = editorRange(chapter.text, scene.byte_range);
  const text = editorText(chapter.text);
  return text.slice(0, start) + editorText(draft) + text.slice(end);
}
