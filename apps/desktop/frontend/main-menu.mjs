const key = "plume.menu-bar";
/** A click that closes the open menu arrives just after it. It must not open the menu again. */
const sameClick = 250;

/** The menu of the window, behind an icon unless the author wants the bar. It stays the menu of the
    system, with its shortcuts. macOS shows it at the top of the screen, and needs no icon. The choice is
    kept on this computer: an earlier Plume would refuse a settings file with a name it does not know. */
export function createMainMenu({ button, storage, invoke, mac, reportError, now = () => performance.now() }) {
  const barShown = () => mac || storage.getItem(key) === "shown";
  let open = false;
  let closed = -sameClick;

  function apply() {
    button.hidden = barShown();
    return mac ? undefined : invoke("show_menu_bar", { shown: barShown() });
  }

  async function show() {
    if (open || barShown() || now() - closed < sameClick) return;
    open = true;
    button.setAttribute("aria-expanded", "true");
    // Focus hides the icon. The menu then opens in the corner.
    const { left, bottom } = button.getBoundingClientRect();
    try { await invoke("open_menu", { x: left, y: bottom + 4 }); }
    catch (error) { reportError(error); }
    finally {
      open = false;
      closed = now();
      button.setAttribute("aria-expanded", "false");
    }
  }

  // The menu acts on the selection, as the bar does: the text keeps the focus.
  button.addEventListener("mousedown", event => event.preventDefault());
  button.addEventListener("click", show);
  return {
    apply, barShown, show,
    choose(shown) {
      if (mac || shown === barShown()) return;
      if (shown) storage.setItem(key, "shown");
      else storage.removeItem(key);
      return apply();
    },
  };
}
