/** Leaves a dialog as Escape does. A dialog that is saving stays open. */
export function dismiss(dialog) {
  // A dialog may answer Escape by going back one step first.
  for (let step = 0; step < 3 && dialog.open; step++) {
    if (dialog.dispatchEvent(new Event("cancel", { cancelable: true }))) dialog.close();
  }
  return !dialog.open;
}

/** Closes the window when the author asks, whatever Plume is showing or doing. */
export function createClosing({ dialogs, busy, canLeave, confirmStop, close, pause = 50, patience = 1500 }) {
  let asked = false;
  const waiting = () => busy() || dialogs().length > 0;
  return async () => {
    // The question already on screen is waiting for its answer.
    if (asked) return;
    asked = true;
    try {
      for (const dialog of dialogs().reverse()) dismiss(dialog);
      for (let waited = 0; waiting() && waited < patience; waited += pause) {
        await new Promise(resolve => setTimeout(resolve, pause));
      }
      if (waiting() && !await confirmStop()) return;
      if (await canLeave()) await close();
    } finally { asked = false; }
  };
}
