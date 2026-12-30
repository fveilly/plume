import { readFileSync } from "node:fs";
import { localize } from "../frontend/localization.mjs";

const catalog = readFileSync(new URL("../frontend/locales/en.ftl", import.meta.url), "utf8");

/** Shows the English texts of the app in a test. */
export function english() {
  const messages = Object.fromEntries([...catalog.matchAll(/^([\w-]+) = (.*)$/gmu)].map(([, id, text]) => [id, text.trimEnd()]));
  localize({ locale: "en", messages }, { documentElement: {}, querySelectorAll: () => [] });
}
