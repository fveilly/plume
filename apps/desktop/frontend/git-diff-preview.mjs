import { editorText } from "./buffer.mjs";
import { t } from "./localization.mjs";
import { alignDiffLines, renderDiffRow } from "./rewrite.mjs";

export function compactDiff(before, after) {
  const lines = raw => raw ? editorText(raw).split("\n") : [];
  const rows = alignDiffLines(lines(before), lines(after));
  const visible = [];
  let end = 0;
  for (const [index, row] of rows.entries()) {
    if (row.same) continue;
    for (let cursor = Math.max(end, index - 1); cursor <= Math.min(rows.length - 1, index + 1); cursor++) {
      if (visible.length === 24) return { visible, truncated: true };
      visible.push({ row: rows[cursor], gap: cursor > end && visible.length > 0 });
      end = cursor + 1;
    }
  }
  return { visible, truncated: false };
}

export function createGitDiffPreview({ element, request }) {
  let current;
  let openTimer;
  let closeTimer;
  let returnFocus = false;

  function close() {
    clearTimeout(openTimer);
    clearTimeout(closeTimer);
    if (!current) return;
    const { anchor, popup, events } = current;
    current = null;
    events.abort();
    popup.remove();
    anchor.setAttribute("aria-expanded", "false");
  }

  function bind(anchor, file, projectId, commit) {
    let cached;
    anchor.setAttribute("aria-expanded", "false");
    anchor.setAttribute("aria-controls", "git-hover-preview");

    async function open(focusPopup = false) {
      if (current?.anchor === anchor) {
        clearTimeout(closeTimer);
        if (focusPopup) current.popup.focus({ preventScroll: true });
        return;
      }
      close();
      if (!anchor.getClientRects().length) return;

      const popup = element("section", undefined, "git-hover-preview");
      popup.id = "git-hover-preview";
      popup.tabIndex = 0;
      popup.setAttribute("aria-label", `${t("git-diff-preview")} · ${file.file_name}`);
      const content = element("div", undefined, "rewrite-unified-view");
      const status = label => element("p", t(label), "git-hover-note");
      content.append(status("git-loading-diff"));
      popup.append(element("header", file.file_name), content);
      document.body.append(popup);

      const rect = anchor.getBoundingClientRect();
      const spaceBelow = window.innerHeight - rect.bottom - 12;
      const spaceAbove = rect.top - 12;
      const above = spaceBelow < 260 && spaceAbove > spaceBelow;
      popup.style.maxHeight = `${Math.min(340, above ? spaceAbove : spaceBelow)}px`;
      popup.style.left = `${Math.max(8, Math.min(rect.left, window.innerWidth - popup.offsetWidth - 8))}px`;
      if (above) popup.style.bottom = `${window.innerHeight - rect.top + 4}px`;
      else popup.style.top = `${rect.bottom + 4}px`;
      anchor.setAttribute("aria-expanded", "true");

      const events = new AbortController();
      const state = { anchor, popup, events };
      current = state;
      const options = { capture: true, signal: events.signal };
      popup.addEventListener("pointerenter", () => clearTimeout(closeTimer));
      popup.addEventListener("pointerleave", leave);
      popup.addEventListener("focusout", leave);
      document.addEventListener("pointerdown", event => {
        if (!popup.contains(event.target) && !anchor.contains(event.target)) close();
      }, options);
      document.addEventListener("scroll", event => {
        if (!popup.contains(event.target)) close();
      }, options);
      window.addEventListener("resize", close, options);
      document.addEventListener("keydown", event => {
        if (event.key !== "Escape") return;
        event.preventDefault();
        event.stopPropagation();
        const restore = popup.contains(document.activeElement);
        close();
        if (restore) {
          returnFocus = true;
          anchor.focus({ preventScroll: true });
          returnFocus = false;
        }
      }, options);
      if (focusPopup) popup.focus({ preventScroll: true });

      try {
        if (!cached) {
          const diff = await request("git_commit_preview", {
            file: { file_name: file.file_name, fingerprint: file.fingerprint }, commit,
          }, projectId);
          if (current !== state) return;
          const rows = compactDiff(diff.before, diff.after);
          if (commit) cached = rows;
          render(rows);
        } else render(cached);
      } catch {
        if (current === state) content.replaceChildren(status("git-diff-error"));
      }

      function render({ visible, truncated }) {
        content.replaceChildren();
        if (!visible.length) content.append(status("git-no-text-changes"));
        for (const { row, gap } of visible) {
          if (gap) {
            const divider = element("div", "⋯", "git-hover-gap");
            divider.setAttribute("aria-hidden", "true");
            content.append(divider);
          }
          content.append(renderDiffRow(element, row));
        }
        if (truncated) content.append(status("git-diff-preview-more"));
      }
    }

    function leave() {
      clearTimeout(openTimer);
      if (current?.anchor !== anchor) return;
      clearTimeout(closeTimer);
      closeTimer = setTimeout(() => {
        if (current?.anchor === anchor && !current.popup.contains(document.activeElement)
            && !current.popup.matches(":hover") && !anchor.matches(":hover")) close();
      }, 180);
    }

    anchor.addEventListener("pointerenter", event => {
      if (event.pointerType === "touch") return;
      clearTimeout(openTimer);
      clearTimeout(closeTimer);
      openTimer = setTimeout(() => void open(), 200);
    });
    anchor.addEventListener("pointerleave", leave);
    anchor.addEventListener("focus", () => {
      if (!returnFocus && anchor.matches(":focus-visible")) void open();
    });
    anchor.addEventListener("blur", leave);
    anchor.addEventListener("click", () => void open(true));
  }
  return { bind, close };
}
