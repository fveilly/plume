import { editorRange, editingText } from "./buffer.mjs";

export function evidenceMatches(chapter, source) {
  const binding = chapter?.binding;
  return Boolean(binding && binding.document_id === source.document_id
    && binding.revision_id === source.revision_id
    && binding.revision_sha256 === (source.revision_sha256 ?? source.sha256));
}

/** Where the words of a passage are now, once the chapter has a later revision: the nearest place
 * that still reads the same, or null. */
export function movedPassage(chapter, source, quote) {
  if (evidenceMatches(chapter, source)) return source;
  const { text, binding } = chapter;
  if (!text || !quote) return null;
  const bytes = part => new TextEncoder().encode(part).length;
  let best = null;
  for (let index = text.indexOf(quote); index >= 0; index = text.indexOf(quote, index + quote.length)) {
    const start = bytes(text.slice(0, index));
    const distance = Math.abs(start - source.byte_range.start);
    if (!best || distance < best.distance) best = { start, distance };
  }
  return best && { ...source, revision_id: binding.revision_id, revision_sha256: binding.revision_sha256,
    byte_range: { start: best.start, end: best.start + bytes(quote) } };
}

/** The paragraphs a range touches. A finding often cites a word or two: a
 * model asked to correct only those tends to return the whole sentence,
 * which would then stand twice in the text. */
export function wholeParagraphs(text, { start, end }) {
  const breaks = [...text.matchAll(/\n[ \t]*\n\s*/gu)].map(({ index, 0: gap }) => ({ from: index, to: index + gap.length }));
  const first = breaks.findLast(gap => gap.to <= start)?.to ?? 0;
  const last = breaks.find(gap => gap.from >= end)?.from ?? text.length;
  return { start: first, end: Math.max(end, first + text.slice(first, last).trimEnd().length) };
}

export function passageRange(chapter, sceneId, source) {
  if (!evidenceMatches(chapter, source)) return null;
  const scene = sceneId && chapter.scenes.find(({ id }) => id === sceneId);
  const { start, end } = source.byte_range;
  if (sceneId && (!scene || start < scene.byte_range.start || end > scene.byte_range.end)) return null;
  const offset = scene?.byte_range.start ?? 0;
  return editorRange(editingText(chapter, sceneId), { start: start - offset, end: end - offset });
}
