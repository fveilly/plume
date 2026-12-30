const inlineMarkers = { bold: "**", italic: "*", code: "`", strike: "~~" };
const blockMarkers = { heading: "## ", bullets: "- ", numbered: "1. ", "task-list": "- [ ] ", quote: "> " };

export function formattingEdit(text, start, end, format, sceneSeparator = "***", column = "Column") {
  if (Object.hasOwn(inlineMarkers, format)) {
    const marker = inlineMarkers[format];
    const selected = text.slice(start, end);
    const boldBoundary = format === "italic" && ((text.slice(0, start).match(/\*+$/)?.[0].length ?? 0) % 2 === 0
      || (text.slice(end).match(/^\*+/)?.[0].length ?? 0) % 2 === 0);
    if (start >= marker.length && text.slice(start - marker.length, start) === marker && text.startsWith(marker, end)
      && !boldBoundary) {
      return { from: start - marker.length, to: end + marker.length, value: selected, start: start - marker.length, end: end - marker.length };
    }
    const trimmed = selected.trim();
    if (selected && !trimmed) return null;
    const from = start + (selected.length - selected.trimStart().length);
    const to = from + trimmed.length;
    const value = `${marker}${trimmed}${marker}`;
    return { from, to, value, start: from + marker.length, end: from + marker.length + trimmed.length };
  }
  const { from, to } = lineRange(text, start, end);
  if (format === "rule" || format === "table") {
    const position = to;
    const divider = sceneSeparator === "---" ? "___" : "---";
    const markdown = format === "rule" ? divider : `| ${column} 1 | ${column} 2 |\n| --- | --- |\n|  |  |`;
    const value = `${position > 0 ? "\n\n" : ""}${markdown}\n\n`;
    return { from: position, to: position, value, start: position + value.length, end: position + value.length };
  }
  if (format === "code-block") {
    const content = text.slice(from, to);
    let fence = 3;
    for (const match of content.matchAll(/`+/g)) fence = Math.max(fence, match[0].length + 1);
    const marker = "`".repeat(fence);
    const value = `${marker}\n${content}\n${marker}`;
    return { from, to, value, start: from + marker.length + 1, end: from + marker.length + 1 + content.length };
  }
  const heading = /^h([1-6])$/.exec(format);
  const marker = heading ? `${"#".repeat(Number(heading[1]))} ` : blockMarkers[format];
  if (typeof marker !== "string") return null;
  const lines = text.slice(from, to).split("\n");
  const remove = lines.every(line => line.startsWith(marker));
  const changed = lines.map(line => remove ? line.slice(marker.length)
    : marker + (heading || format === "heading" ? line.replace(/^#{1,6}[ \t]+/, "") : line));
  const value = changed.join("\n");
  const caret = Math.max(from, start + changed[0].length - lines[0].length);
  return { from, to, value, start: start === end ? caret : from, end: start === end ? caret : from + value.length };
}

export function linkEdit(start, end, label, destination, image) {
  const caption = label.replace(/[\\[\]]/g, "\\$&");
  const url = destination.trim().replace(/[<>\\\r\n]/g, encodeURIComponent);
  const value = `${image ? "!" : ""}[${caption}](<${url}>)`;
  return { from: start, to: end, value, start: start + value.length, end: start + value.length };
}

function lineRange(text, start, end) {
  const from = start === 0 ? 0 : text.lastIndexOf("\n", start - 1) + 1;
  const last = text.indexOf("\n", end > start && text[end - 1] === "\n" ? end - 1 : end);
  return { from, to: last === -1 ? text.length : last };
}

export function indentationEdit(text, start, end, width, reverse) {
  if (!reverse && start === end) {
    return { from: start, to: end, value: " ".repeat(width), start: start + width, end: start + width };
  }
  const { from, to } = lineRange(text, start, end);
  const lines = text.slice(from, to).split("\n");
  const indent = " ".repeat(width);
  const stripped = line => line.startsWith("\t") ? line.slice(1) : line.replace(/^ +/, spaces => spaces.slice(width));
  const changed = lines.map(line => reverse ? stripped(line) : indent + line);
  const value = changed.join("\n");
  const caret = Math.max(from, start + changed[0].length - lines[0].length);
  return { from, to, value, start: start === end ? caret : from, end: start === end ? caret : from + value.length };
}

export function applyTextEdit(editor, edit) {
  if (!edit || editor.disabled || editor.readOnly) return;
  editor.focus();
  editor.setSelectionRange(edit.from, edit.to);
  if (editor.value.slice(edit.from, edit.to) !== edit.value) {
    // insertText preserves the WebView's undo history and sends the usual input event.
    if (!document.execCommand(edit.value ? "insertText" : "delete", false, edit.value)) {
      editor.setRangeText(edit.value, edit.from, edit.to, "end");
      editor.dispatchEvent(new Event("input", { bubbles: true }));
    }
  }
  editor.setSelectionRange(edit.start, edit.end);
}

export function editContextMenu({ menu, describe, enrich, reportError }) {
  let restore = null;
  let pressedSelection;
  let menuSelection;
  let opening = 0;

  function restoreSelection(saved) {
    if (saved && saved.control.isConnected && saved.control.value === saved.value) {
      saved.control.setSelectionRange(saved.start, saved.end, saved.direction);
    }
  }

  function close(focus = false) {
    opening += 1;
    if (menu.hidden) return;
    menu.hidden = true;
    if (restore?.getAttribute("aria-controls") === menu.id
      && restore.hasAttribute("aria-expanded")) restore.setAttribute("aria-expanded", "false");
    if (focus && restore?.isConnected) {
      restore.focus({ preventScroll: true });
      restoreSelection(menuSelection);
    }
    menuSelection = undefined;
  }
  function open(target, x, y, selection, trigger, point) {
    close();
    menuSelection = selection;
    restore = trigger ?? selection?.control ?? document.activeElement;
    restoreSelection(selection);
    (target.closest("dialog[open]") ?? document.body).append(menu);
    const commands = describe(target);
    /** A command without a label separates two groups. One that says whether it is checked is a choice. */
    function menuItem({ label, run, disabled, shortcut, checked }) {
      if (!label) {
        const separator = document.createElement("hr");
        separator.setAttribute("role", "separator");
        return separator;
      }
      const item = document.createElement("button");
      item.type = "button";
      item.setAttribute("role", checked === undefined ? "menuitem" : "menuitemradio");
      if (checked !== undefined) item.setAttribute("aria-checked", String(checked));
      item.textContent = label;
      if (shortcut) {
        item.setAttribute("aria-keyshortcuts", shortcut.aria);
        const keys = document.createElement("kbd");
        keys.setAttribute("aria-hidden", "true");
        keys.textContent = shortcut.label;
        item.append(keys);
      }
      item.disabled = Boolean(disabled);
      item.addEventListener("click", () => {
        close(true);
        Promise.resolve().then(run).catch(reportError);
      });
      return item;
    }
    menu.replaceChildren(...commands.map(menuItem));
    if (!commands.length) return;
    menu.hidden = false;
    if (trigger) trigger.setAttribute("aria-expanded", "true");
    function position() {
      const left = trigger ? x - menu.offsetWidth : x;
      menu.style.left = `${Math.max(4, Math.min(left, innerWidth - menu.offsetWidth - 4))}px`;
      menu.style.top = `${Math.max(4, Math.min(y, innerHeight - menu.offsetHeight - 4))}px`;
    }
    position();
    if (selection) restore.focus({ preventScroll: true });
    else (menu.querySelector("[aria-checked=true]") ?? menu.querySelector("button:not(:disabled)") ?? menu).focus({ preventScroll: true });
    const current = opening;
    const extra = enrich?.(target, point);
    if (extra) Promise.resolve(extra).then(items => {
      if (current !== opening || !items.length) return;
      menu.prepend(...items.map(menuItem), menuItem({}));
      position();
    }).catch(reportError);
  }
  document.addEventListener("pointerdown", event => {
    if (menu.contains(event.target)) {
      if (menuSelection && event.button === 0) event.preventDefault();
      return;
    }
    close();
    pressedSelection = undefined;
    if (event.button !== 2) return;
    const control = event.target.closest("textarea, input");
    if (!control || !(control.selectionStart < control.selectionEnd)) return;
    pressedSelection = {
      control, value: control.value, start: control.selectionStart, end: control.selectionEnd,
      direction: control.selectionDirection,
    };
  }, true);
  document.addEventListener("mousedown", event => {
    if (event.button === 2 && pressedSelection?.control === event.target) event.preventDefault();
  }, true);
  document.addEventListener("contextmenu", event => {
    event.preventDefault();
    const selection = pressedSelection?.control === event.target ? pressedSelection : undefined;
    pressedSelection = undefined;
    open(event.target, event.clientX, event.clientY, selection, undefined,
      { x: event.clientX, y: event.clientY });
  });
  document.addEventListener("keydown", event => {
    if (event.key === "ContextMenu" || (event.shiftKey && event.key === "F10")) {
      event.preventDefault();
      const target = document.activeElement;
      const bounds = target.getBoundingClientRect();
      open(target, bounds.left + 12, bounds.top + 16);
      return;
    }
    if (menu.hidden) return;
    if (event.key === "Escape" || event.key === "Tab") {
      event.preventDefault();
      event.stopPropagation();
      close(true);
    } else if (["ArrowDown", "ArrowUp", "Home", "End"].includes(event.key)) {
      event.preventDefault();
      const items = [...menu.querySelectorAll("button:not(:disabled)")];
      const step = event.key === "ArrowUp" ? -1 : 1;
      const index = event.key === "Home" ? 0 : event.key === "End" ? items.length - 1
        : !menu.contains(document.activeElement) ? (step > 0 ? 0 : items.length - 1)
          : (items.indexOf(document.activeElement) + step + items.length) % items.length;
      items[index]?.focus();
    } else if (!menu.contains(event.target)) {
      close();
    }
  });
  document.addEventListener("scroll", () => close(true), true);
  window.addEventListener("resize", () => close(true));
  return {
    close,
    openFrom(trigger) {
      const bounds = trigger.getBoundingClientRect();
      open(trigger, bounds.right, bounds.bottom, undefined, trigger);
    },
  };
}
