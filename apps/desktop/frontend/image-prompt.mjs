/** The description of a page to paste into an image tool. Plume sends it nowhere. */
import { t } from "./localization.mjs";

/** What can be seen of a page, or helps to picture it, in the order it is told. */
const SEEN = ["nature", "looks", "age", "origin", "trade"];
export const STYLES = ["pencil", "engraving", "watercolour", "oil", "comic", "photo"];
const SUBJECTS = ["character", "location", "institution", "object"];

const styleLine = style => style.trim() ? `${t("image-prompt-style")} ${style.trim()}.` : "";

/** `traits` are `{ predicate, text }`. */
export function describe({ name, kind, traits }, style) {
  const lines = [`${t(`image-prompt-${SUBJECTS.includes(kind) ? kind : "subject"}`)} ${name}.`];
  for (const seen of SEEN) {
    const said = [...new Set(traits.filter(({ predicate }) => predicate === seen).map(({ text }) => text.trim().replace(/\.$/u, "")))];
    if (said.length) lines.push(`${t(`image-prompt-${seen}`)} ${said.join("; ")}.`);
  }
  return [...lines, styleLine(style), t("image-prompt-no-text")].filter(Boolean).join("\n");
}

/** The description in another style, with everything the author changed in it. */
export function restyle(text, before, after) {
  const [old, now] = [styleLine(before), styleLine(after)];
  const lines = text.split("\n");
  const at = old ? lines.indexOf(old) : -1;
  if (at >= 0) lines.splice(at, 1, ...now ? [now] : []);
  else if (now) lines.push(now);
  return lines.join("\n");
}

/** The button and the description it opens. `facts` reads the page as the author sees it now, and
    `style` keeps one style for the whole book: `{ read(), keep(text) }`. */
export function createImagePrompt({ element, button, facts, style, copy }) {
  const node = element("div", undefined, "image-prompt");
  const panel = element("div");
  panel.hidden = true;
  let last = "";
  let used = "";

  const styles = STYLES.map(id => t(`image-style-${id}`));
  const pick = element("select");
  pick.setAttribute("aria-label", t("image-style"));
  pick.append(new Option(t("image-style-none"), "none"), ...styles.map(name => new Option(name, name)), new Option(t("image-style-other"), "other"));
  const other = element("input");
  Object.assign(other, { type: "text", maxLength: 200, placeholder: t("image-style") });
  other.setAttribute("aria-label", t("image-style"));
  const text = element("textarea");
  Object.assign(text, { rows: 8, spellcheck: true });
  text.setAttribute("aria-label", t("image-prompt"));
  const note = element("p");
  const status = element("span");
  status.setAttribute("role", "status");

  const chosen = () => pick.value === "none" ? "" : pick.value === "other" ? other.value : pick.value;
  function change() {
    const now = chosen();
    // A text the author has not touched stays one that Plume can write again.
    const isOurs = text.value === last;
    text.value = restyle(text.value, used, now);
    if (isOurs) last = text.value;
    used = now;
    style.keep(now.trim());
    status.textContent = "";
  }
  pick.addEventListener("change", () => {
    other.hidden = pick.value !== "other";
    change();
    if (!other.hidden) other.focus();
  });
  other.addEventListener("input", change);
  text.addEventListener("input", () => { status.textContent = ""; });

  async function show() {
    const page = await facts();
    note.hidden = page.traits.some(({ predicate }) => predicate === "looks");
    if (text.value === last) text.value = last = describe(page, used);
  }
  const toggle = button(t("image-prompt-open"), async () => {
    panel.hidden = !panel.hidden;
    toggle.setAttribute("aria-expanded", String(!panel.hidden));
    if (panel.hidden) return;
    used = style.read();
    pick.value = !used ? "none" : styles.includes(used) ? used : "other";
    other.hidden = pick.value !== "other";
    other.value = other.hidden ? "" : used;
    status.textContent = "";
    await show();
  }, "text-button");
  toggle.setAttribute("aria-expanded", "false");
  const send = button(t("image-prompt-copy"), async () => {
    try {
      await copy(text.value);
      status.textContent = t("image-prompt-copied");
    } catch {
      text.select();
      status.textContent = t("image-prompt-by-hand");
    }
  }, "secondary compact");

  const top = element("div", undefined, "image-prompt-style");
  top.append(element("span", t("image-style")), pick, other);
  note.textContent = t("image-prompt-little");
  const foot = element("div", undefined, "image-prompt-copy");
  foot.append(send, status);
  panel.append(top, text, note, foot);
  node.append(toggle, panel);
  return node;
}
