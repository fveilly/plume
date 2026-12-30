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

export function insertFootnoteSource(source, offset, reference, definition) {
  const at = rawOffset(source, offset);
  const ending = source.match(newline)?.at(-1) ?? "\n";
  const referenced = source.slice(0, at) + reference + source.slice(at);
  return append(referenced, definition.replaceAll("\n", ending));
}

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
