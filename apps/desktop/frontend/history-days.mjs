import { locale, t } from "./localization.mjs";

const dayKey = date => `${date.getFullYear()}-${date.getMonth() + 1}-${date.getDate()}`;

/**
 * Rows grouped by local calendar day, newest day first, keeping the rows'
 * order inside each day. `stampOf` reads a row's time in Unix milliseconds;
 * rows without one are grouped last.
 */
export function historyDays(rows, stampOf, now = Date.now()) {
  const today = new Date(now);
  const yesterday = new Date(today.getFullYear(), today.getMonth(), today.getDate() - 1);
  const days = new Map();
  for (const row of rows) {
    const stamp = stampOf(row);
    const date = Number.isFinite(stamp) ? new Date(stamp) : null;
    const key = date ? dayKey(date) : "unknown";
    if (!days.has(key)) {
      const kind = !date ? "unknown" : key === dayKey(today) ? "today" : key === dayKey(yesterday) ? "yesterday" : "date";
      days.set(key, { key, kind, stamp: date ? stamp : -Infinity, rows: [] });
    }
    days.get(key).rows.push(row);
  }
  return [...days.values()].sort((left, right) => right.stamp - left.stamp);
}

/** The heading of a day group. */
export function dayLabel(day) {
  if (day.kind === "today") return t("history-today");
  if (day.kind === "yesterday") return t("history-yesterday");
  if (day.kind === "unknown") return t("history-undated");
  return new Intl.DateTimeFormat(locale, { weekday: "long", day: "numeric", month: "long", year: "numeric" }).format(new Date(day.stamp));
}

/** When a reply was given: the time, after the date unless it was today. */
export function replyTime(stamp, now = Date.now()) {
  const date = new Date(stamp);
  return new Intl.DateTimeFormat(locale, dayKey(date) === dayKey(new Date(now))
    ? { timeStyle: "short" } : { dateStyle: "medium", timeStyle: "short" }).format(date);
}

/** The time of day of a history row. */
export const historyTime = stamp =>
  Number.isFinite(stamp) ? new Intl.DateTimeFormat(locale, { timeStyle: "short" }).format(new Date(stamp)) : "";
