import { formatNumber, t } from "./localization.mjs";
import { betweenStates } from "./bible-model.mjs";
import { standingLines, traitLines } from "./sheet.mjs";

/** What the story holds of a page at one point, line by line. */
export function stateLines(sheet, id) {
  if (sheet.outcome !== "found") return [];
  const { lines, knows, believes } = standingLines(sheet.standing, id, sheet.names);
  const rows = (key, name, items, since = item => item.since) => items.map(item => ({ key, name, text: item.text, since: since(item) }));
  return [...traitLines(sheet.traits).flatMap(({ name, items }) => rows(`trait|${name}`, name, items, item => item.id)),
    ...lines.flatMap(({ name, items }) => rows(`line|${name}`, name, items)),
    ...rows("knows", t("sheet-knows"), knows), ...rows("believes", t("sheet-believes"), believes)];
}

/** A page at two points of the book, side by side. Both are worked out from what the text has said
    by there, and neither goes past the point the author reads up to. */
export function createCompare({ $, element, notify, readSheet, chapters, until, scopeName, chapterTitle, passageLink }) {
  const dialog = $("bible-compare"), body = $("bible-compare-body");
  let page = null, turn = 0;
  const chosen = { before: 0, after: 0 };

  /** The points to choose from. The last one is where the reading stops. */
  function points() {
    const ids = chapters(), limit = until();
    const list = ids.map(id => ({ name: t("bible-scope-chapter-end").replace("%chapter%", () => chapterTitle(id)), at: { document_id: id, edge: "end" } }));
    if (ids.length) list.unshift({ name: t("bible-compare-start"), at: { document_id: ids[0], edge: "start" } });
    if (limit) list.splice(-1, 1, { name: scopeName(), at: limit });
    return list;
  }

  function field(side, all) {
    const box = element("label", undefined, "bible-compare-point");
    const pick = element("select");
    pick.append(...all.map(({ name }, index) => new Option(name, index, false, index === chosen[side])));
    pick.addEventListener("change", () => { chosen[side] = Number(pick.value); void draw(); });
    box.append(element("span", t(`bible-compare-${side}`)), pick);
    return box;
  }

  async function draw() {
    const asked = ++turn, all = points(), { id } = page;
    const head = element("div", undefined, "bible-compare-points");
    head.append(field("before", all), field("after", all));
    const result = element("div");
    const kept = body.querySelector("table") ? [...body.children].slice(1) : [element("p", t("bible-loading"), "muted")];
    result.append(...kept);
    const held = body.contains(document.activeElement) ? [...body.querySelectorAll("select")].indexOf(document.activeElement) : -1;
    body.replaceChildren(head, result);
    if (held >= 0) body.querySelectorAll("select")[held].focus();
    let sheets;
    try { sheets = await Promise.all(["before", "after"].map(side => readSheet(id, all[chosen[side]].at))); }
    catch (error) { if (asked === turn) notify(error); return; }
    if (asked !== turn || !dialog.open) return;
    const [before, after] = sheets;
    const rows = betweenStates(stateLines(before, id), stateLines(after, id));
    const changed = rows.filter(row => !row.isSame), same = rows.filter(row => row.isSame);
    const cell = (items, sheet) => {
      const node = element("td");
      for (const { text, since } of items) {
        const line = element("div"), source = sheet.passages?.[since]?.source;
        line.append(source ? passageLink(text, source) : text);
        node.append(line);
      }
      if (!items.length) node.append(element("span", t("bible-compare-nothing"), "muted"));
      return node;
    };
    const table = shown => {
      const node = element("table"), top = element("tr");
      top.append(element("th"), element("th", t("bible-compare-before")), element("th", t("bible-compare-after")));
      const title = element("thead"), list = element("tbody");
      title.append(top);
      list.append(...shown.map(row => {
        const line = element("tr"), name = element("th", row.name);
        name.scope = "row";
        line.append(name, cell(row.before, before), cell(row.after, after));
        return line;
      }));
      node.append(title, list);
      return node;
    };
    const nodes = [];
    for (const [side, sheet] of [["before", before], ["after", after]]) {
      if (sheet.outcome !== "found") nodes.push(element("p", `${all[chosen[side]].name} : ${t("bible-compare-unknown")}`, "sheet-foot"));
    }
    nodes.push(changed.length ? table(changed) : element("p", t("bible-compare-same"), "world-empty"));
    if (same.length) {
      const fold = element("details", undefined, "sheet-fold");
      fold.append(element("summary", `${t("bible-compare-unchanged")} (${formatNumber(same.length)})`), table(same));
      nodes.push(fold);
    }
    nodes.push(element("p", t("bible-compare-help"), "sheet-foot"));
    result.replaceChildren(...nodes);
  }

  // A passage leads to the text, which the window would hide.
  body.addEventListener("click", event => { if (event.target.closest(".sheet-link")) dialog.close(); });
  $("bible-compare-close").addEventListener("click", () => dialog.close());

  return {
    open(row) {
      const { length } = points();
      if (!length) return;
      page = row;
      chosen.before = 0;
      chosen.after = length - 1;
      $("bible-compare-title").textContent = `${t("bible-compare-title")} · ${row.name}`;
      body.replaceChildren();
      dialog.showModal();
      void draw();
    },
    close() { turn += 1; if (dialog.open) dialog.close(); },
  };
}
