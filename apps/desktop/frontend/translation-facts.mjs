import { knowledgeValueLabel } from "./knowledge.mjs";
import { named, t } from "./localization.mjs";

const encoder = new TextEncoder();

export const trackLabel = ({ target, edition }) => edition ? `${target} · ${edition}` : target;

/** One row for each affected group of an impact report, with where to open it. */
export function affectedGroups(report, keep = () => true) {
  return report.tracks.flatMap(({ track, chapters }) => chapters.flatMap(chapter => {
    const row = (reasons, group) => {
      const kept = reasons.filter(keep);
      return kept.length ? [{
        reasons: kept, chapter: chapter.file_name, state: chapter.state, track, approved: chapter.approvals.length > 0,
        target: group?.target.map(({ text }) => text.trim()).join(" ") ?? null,
        place: { track, document_id: chapter.document_id, alignment: chapter.alignment, group_id: group?.group_id ?? null },
      }] : [];
    };
    return [...chapter.groups.flatMap(group => row(group.reasons, group)), ...row(chapter.unplaced)];
  }));
}

/** The byte range, in the target revision, of what the author selected in a group's text field. */
export function selectedBytes(original, group, { start, end }) {
  const bytes = visible => {
    let raw = original.startsWith("\uFEFF") ? 1 : 0;
    for (let at = 0; at < visible; at += 1) raw += original[raw] === "\r" && original[raw + 1] === "\n" ? 2 : 1;
    return group.target.start + encoder.encode(original.slice(0, raw)).length;
  };
  return { start: bytes(start), end: bytes(end) };
}

export function reasonText(reason) {
  const before = reason.before && knowledgeValueLabel(reason.before);
  const after = reason.after && knowledgeValueLabel(reason.after);
  const value = before && after ? `${before} → ${after}` : after ?? before;
  const basis = named("fact-through", reason.basis);
  return [reason.title, value, basis, !reason.reviewed && t("fact-not-reviewed")].filter(Boolean).join(" · ");
}
