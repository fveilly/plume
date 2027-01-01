// The browser keeps one history of typing for the whole page. Without care, Ctrl+Z in a note takes
// back words of the chapter that is open behind it, or puts the words of a note in the next one.

/** Forgets how the text of a field was typed. The text, the cursor and the focus stay. */
export function forgetTyping(field) {
  const { selectionStart, selectionEnd, scrollTop, parentNode, nextSibling } = field;
  const isFocused = field.ownerDocument.activeElement === field;
  field.remove();
  parentNode.insertBefore(field, nextSibling);
  field.setSelectionRange(selectionStart, selectionEnd);
  field.scrollTop = scrollTop;
  if (isFocused) field.focus({ preventScroll: true });
}

/** Undoes or redoes in these fields only. A step that belongs to another one is put back. */
export function stepTyping(command, fields, document = globalThis.document) {
  const focused = document.activeElement;
  let isOurs = false;
  const watch = event => {
    if (fields.includes(event.target)) isOurs = true;
    else event.stopImmediatePropagation();
  };
  document.addEventListener("input", watch, true);
  try {
    if (document.execCommand(command) && !isOurs) document.execCommand(command === "undo" ? "redo" : "undo");
  } finally { document.removeEventListener("input", watch, true); }
  if (document.activeElement !== focused) focused?.focus({ preventScroll: true });
}
