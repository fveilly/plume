// Prepares the website: the pages of docs/, the pictures and the facts of the latest release.
// node tools/site.mjs, then zola build or zola serve in site/. Git ignores what it writes there.
import { copyFileSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { posix } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const REPOSITORY = "https://github.com/fveilly/plume";
/** The documents of the site. A split one becomes a page for each of its parts. */
export const SOURCES = [
  { file: "docs/user-guide.md", group: "guide", split: true },
  { file: "docs/ai-connections.md", group: "reference" },
  { file: "docs/cli.md", group: "reference" },
  { file: "CHANGELOG.md", group: "about", title: "What’s new" },
  { file: "docs/privacy.md", group: "about" },
  { file: "docs/code-signing.md", group: "about" },
];

/** The anchor that GitHub gives to a heading. The links of the documents use it. */
export const anchorOf = heading => heading.trim().toLowerCase().replaceAll(/[^\p{L}\p{N}\s_-]/gu, "").replaceAll(/\s/gu, "-");

/** The lines of a text, each with whether it is code and the heading it is. */
function readLines(text) {
  let fence = null;
  return text.replaceAll("\r\n", "\n").split("\n").map(line => {
    const mark = line.match(/^\s*(`{3,}|~{3,})/u)?.[1];
    const code = Boolean(fence || mark);
    if (mark) fence = fence ? (mark.startsWith(fence) ? null : fence) : mark;
    const [, marks, heading] = (!code && line.match(/^(#{1,6}) (.+)$/u)) || [];
    return { line, code, level: marks?.length ?? 0, heading: heading?.trim() };
  });
}

/** The first sentences of a page, without Markdown, for the list of pages and for search engines. */
export function summaryOf(lines) {
  const first = lines.find(({ line, code, level }) => !code && !level && /^(?:[-*] |\d+\. )?[\p{L}*[]/u.test(line))?.line ?? "";
  const plain = first.replace(/^(?:[-*]|\d+\.) /u, "").replaceAll(/\[([^\]]+)\]\([^)]*\)/gu, "$1").replaceAll(/[*`]/gu, "");
  let summary = "";
  for (const sentence of plain.split(/(?<=[.!?]) (?=\p{Lu})/u)) {
    if (summary.length + sentence.length > 160) break;
    summary = `${summary} ${sentence}`.trim();
  }
  return summary || `${plain.slice(0, 157).replace(/\s+\S*$/u, "")}…`;
}

/** The pages of the site, before their links are changed. */
function pagesOf(sources, read) {
  const pages = [];
  for (const { file, group, split, title } of sources) {
    const lines = readLines(read(file));
    const name = title ?? lines.find(({ level }) => level === 1).heading;
    let body = lines.filter(({ level }) => level !== 1);
    if (!split) {
      // Someone who downloads Plume does not have these changes yet.
      if (file === "CHANGELOG.md") {
        const from = body.findIndex(({ heading }) => heading === "Unreleased");
        const to = body.findIndex(({ level }, index) => index > from && level === 2);
        if (from >= 0) body = [...body.slice(0, from), ...body.slice(to)];
      }
      pages.push({ file, group, title: name, slug: posix.basename(file, ".md").toLowerCase(), lines: body });
      continue;
    }
    // What stands before the first part is the contents of the document, which the menu shows.
    for (const line of body) {
      if (line.level === 2) pages.push({ file, group, title: line.heading, slug: anchorOf(line.heading), lines: [] });
      else if (pages.at(-1)?.file === file) pages.at(-1).lines.push({ ...line, level: line.level && line.level - 1 });
    }
  }
  return pages;
}

/** Turns the documents into pages of Zola. `read` gives the text of a file of the repository. */
export function sitePages(sources, read) {
  const pages = pagesOf(sources, read);
  /** Where a link to a file, or to a heading in it, leads on the site. */
  const places = new Map();
  for (const { file, slug, title, lines } of pages) {
    const page = `@/docs/${slug}.md`;
    if (!places.has(file)) places.set(file, page);
    // The page has the title itself: a link to it needs no anchor.
    places.set(`${file}#${anchorOf(title)}`, page);
    for (const { heading } of lines) if (heading) places.set(`${file}#${anchorOf(heading)}`, `${page}#${anchorOf(heading)}`);
  }
  const files = new Set(sources.map(({ file }) => file));
  const lead = (from, target) => {
    if (/^[a-z]+:/u.test(target)) return target;
    const [path, anchor] = target.split("#");
    const file = path ? posix.join(posix.dirname(from), path) : from;
    const key = anchor ? `${file}#${anchor}` : file;
    if (!files.has(file)) return `${REPOSITORY}/blob/main/${key}`;
    if (!places.has(key)) throw new Error(`${from} links to ${target}, which does not exist`);
    return places.get(key);
  };
  return pages.map(({ file, group, title, slug, lines }, index) => {
    const text = lines.map(({ line, code, level, heading }) => {
      if (code) return line;
      const linked = (heading ?? line).replaceAll(/\]\(([^()\s]+)\)/gu, (_, target) => `](${lead(file, target)})`);
      return heading ? `${"#".repeat(level)} ${linked} {#${anchorOf(heading)}}` : linked;
    }).join("\n").trim();
    const facts = [["title", title], ["description", summaryOf(lines)], ["weight", index + 1], ["slug", slug]];
    const extra = [["group", group], ["source", `${REPOSITORY}/blob/main/${file}`]];
    // A JSON text or number is also one in TOML.
    const table = values => values.map(([name, value]) => `${name} = ${JSON.stringify(value)}`).join("\n");
    return { name: `${slug}.md`, text: `+++\n${table(facts)}\n\n[extra]\n${table(extra)}\n+++\n\n${text}\n` };
  });
}

/** What the download buttons say, from the file that an installed Plume reads. `sizeOf` gives the
    size of a file. Only Windows has one in each release. */
export async function releaseOf({ version, platforms }, sizeOf) {
  const file = async ({ url }) => {
    if (!url.startsWith(`${REPOSITORY}/releases/download/`)) throw new Error("The latest release has another address");
    return { url, megabytes: Math.round(await sizeOf(url) / 1e6) };
  };
  const linux = platforms["linux-x86_64-deb"];
  return { version, ...await file(platforms["windows-x86_64"]), linux: linux ? await file(linux) : false,
    notes: `${REPOSITORY}/releases/tag/v${version}` };
}

async function latestRelease() {
  const answer = async (url, options) => {
    const response = await fetch(url, options);
    if (!response.ok) throw new Error(`${url} answered with status ${response.status}`);
    return response;
  };
  const latest = await (await answer(`${REPOSITORY}/releases/latest/download/latest.json`)).json();
  return releaseOf(latest, async url => Number((await answer(url, { method: "HEAD" })).headers.get("content-length")));
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  const root = fileURLToPath(new URL("../", import.meta.url));
  const release = await latestRelease();
  const folder = path => {
    rmSync(`${root}site/${path}`, { recursive: true, force: true });
    mkdirSync(`${root}site/${path}`, { recursive: true });
    return `${root}site/${path}/`;
  };
  const docs = folder("content/docs");
  writeFileSync(`${docs}_index.md`, '+++\ntitle = "Documentation"\nsort_by = "weight"\ntemplate = "docs.html"\npage_template = "page.html"\n+++\n');
  const pages = sitePages(SOURCES, file => readFileSync(root + file, "utf8"));
  for (const { name, text } of pages) writeFileSync(docs + name, text);
  const images = folder("static/images");
  for (const [from, to] of [["docs/images/", images], ["apps/desktop/frontend/brand/", images]]) {
    for (const name of readdirSync(root + from)) copyFileSync(root + from + name, to + name);
  }
  copyFileSync(`${root}apps/desktop/frontend/favicon.ico`, `${images}favicon.ico`);
  writeFileSync(`${folder("data")}release.json`, `${JSON.stringify(release, null, 2)}\n`);
  console.log(`${pages.length} pages, Plume ${release.version}`);
}
