import { t } from "./localization.mjs";
import { utf16Offsets } from "./preview-scroll.mjs";

export function footnoteInsertion(text, end, chapter, placeholder) {
  const taken = new Set([...text.matchAll(/\[\^(note-\d+)\]/gi), ...chapter.matchAll(/\[\^(note-\d+)\]/gi)]
    .map(match => match[1].toLowerCase()));
  let number = 1;
  while (taken.has(`note-${number}`)) number += 1;
  const label = `note-${number}`;
  const marker = `[^${label}]`;
  const tail = text.slice(end);
  const trailingLines = /\n*$/.exec(tail)[0].length;
  const separator = "\n".repeat(Math.max(0, 2 - trailingLines));
  const definition = `${separator}${marker}: ${placeholder}\n\n`;
  const start = end + marker.length + tail.length + separator.length + marker.length + 2;
  return {
    label,
    reference: marker,
    definition,
    edit: { from: end, to: text.length, value: marker + tail + definition, start, end: start + placeholder.length },
  };
}

export function noteRanges(text, notes) {
  const points = [...new Set(notes.flatMap(note => [note.body.start, note.body.end]))].sort((a, b) => a - b);
  const offsets = utf16Offsets(text, points);
  return notes.flatMap(({ label, body }) => {
    const start = offsets.get(body.start);
    const end = offsets.get(body.end);
    return start === undefined || end === undefined ? [] : [{ label, start, end }];
  });
}

export function groupPreviewFootnotes(preview, open) {
  const notes = [...preview.querySelectorAll(".footnote-definition")];
  if (!notes.length) return;
  const details = document.createElement("details");
  details.className = "preview-footnotes";
  details.open = open;
  const summary = document.createElement("summary");
  summary.textContent = t("footnotes");
  details.append(summary);

  const references = new Map();
  for (const [index, anchor] of [...preview.querySelectorAll(".footnote-reference a")].entries()) {
    const id = anchor.getAttribute("href")?.slice(1);
    if (!id || references.has(id)) continue;
    anchor.id = `plume-footnote-reference-${index}`;
    references.set(id, anchor.id);
  }
  for (const note of notes) {
    let node = note.previousSibling;
    while (node?.nodeType === Node.TEXT_NODE && !node.textContent.trim()) node = node.previousSibling;
    if (node?.nodeType === Node.COMMENT_NODE && node.data.startsWith("plume-preview:")) details.append(node);
    const ref = references.get(note.id);
    if (ref) {
      const backlink = document.createElement("a");
      backlink.className = "footnote-backlink";
      backlink.href = `#${ref}`;
      backlink.textContent = "↩";
      backlink.setAttribute("aria-label", t("footnote-return"));
      note.append(backlink);
    }
    details.append(note);
  }
  preview.append(details);
}
