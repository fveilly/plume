import { editorText } from "./buffer.mjs";
import { formatNumber, t } from "./localization.mjs";
import { alignDiffLines, renderDiffRow } from "./rewrite.mjs";

export function movedOffsets(before, after) {
  const shared = Math.min(before.length, after.length);
  let start = 0;
  while (start < shared && before[start] === after[start]) start += 1;
  let end = 0;
  while (end < shared - start && before.at(-1 - end) === after.at(-1 - end)) end += 1;
  return offset => {
    if (offset >= before.length - end) return Math.max(start, offset + after.length - before.length);
    if (offset <= start) return offset;
    return Math.min(offset, after.length - end);
  };
}

export function drawTextDiff(container, element, before, after, side) {
  const lines = raw => raw ? editorText(raw).split("\n") : [];
  const rows = alignDiffLines(lines(before), lines(after));
  const nodes = document.createDocumentFragment();
  function append(target, group) {
    for (const row of group) target.append(renderDiffRow(element, row, side));
  }
  for (let start = 0; start < rows.length;) {
    let end = start;
    while (rows[end]?.same) end += 1;
    if (end - start > 6) {
      append(nodes, rows.slice(start, start + 2));
      const fold = element("details", undefined, "rewrite-context-fold");
      fold.append(element("summary", `${formatNumber(end - start - 4)} ${t("rewrite-context-lines")}`));
      const firstHidden = start + 2;
      const lastHidden = end - 2;
      fold.addEventListener("toggle", () => {
        if (fold.open && fold.childElementCount === 1) append(fold, rows.slice(firstHidden, lastHidden));
      });
      nodes.append(fold);
      append(nodes, rows.slice(end - 2, end));
    } else if (end > start) {
      append(nodes, rows.slice(start, end));
    } else {
      nodes.append(renderDiffRow(element, rows[start], side));
      end += 1;
    }
    start = end;
  }
  container.replaceChildren(nodes);
}
