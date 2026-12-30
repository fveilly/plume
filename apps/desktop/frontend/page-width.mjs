/** How wide the text runs, in sizes of the text. The last one has no limit but the edges of the page. */
export const pageWidths = { compact: 32, standard: 38, comfortable: 44, wide: 52, full: 1000 };
const usual = { page: "comfortable", split: "wide" };

/** The width of the text, one for the whole page and one for the page beside its preview. It is kept
    on this computer like the widths of the columns: an earlier Plume would refuse a settings file with
    a name it does not know. `changing` runs the change, to hold the place in the text. */
export function createPageWidth({ root, storage, changing }) {
  const key = kind => `plume.${kind}-text-width`;
  const current = kind => {
    const kept = storage.getItem(key(kind));
    return Object.hasOwn(pageWidths, kept ?? "") ? kept : usual[kind];
  };
  const show = kind => root.style.setProperty(`--${kind}-measure`, String(pageWidths[current(kind)]));
  for (const kind of Object.keys(usual)) show(kind);
  return {
    current,
    choose(kind, width) {
      if (!Object.hasOwn(usual, kind) || !Object.hasOwn(pageWidths, width) || width === current(kind)) return;
      storage.setItem(key(kind), width);
      changing(() => show(kind));
    },
  };
}
