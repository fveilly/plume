// Writes the licence notices of the components inside the app for this system, Windows or Linux:
//   node tools/third-party-notices.mjs <output folder>
// Stops when a component has no licence text or comes under terms nobody has looked at.
import { execFileSync } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { basename, dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const manifest = join(root, "apps/desktop/src-tauri/Cargo.toml");
const target = (process.env.PLUME_NOTICES_FOR ?? process.platform) === "linux" ? "x86_64-unknown-linux-gnu" : "x86_64-pc-windows-msvc";

/** Terms that allow Plume to be distributed as long as this page comes with it. */
const accepted = new Set(["0BSD", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause", "BSL-1.0", "CC0-1.0",
  "CDLA-Permissive-2.0", "ISC", "MIT", "MIT-0", "MPL-2.0", "Unicode-3.0", "Unlicense", "Zlib"]);
/** Offers that include terms Plume does not take, and the terms it takes. */
const chosen = { "Apache-2.0 OR GPL-2.0-only": "Apache-2.0", "Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT": "Apache-2.0 OR MIT" };

const mit = copyright => `MIT License

${copyright}

Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation files (the "Software"), to deal in the Software without restriction, including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
`;
const unic = mit(`Copyright 2011-2015 The Rust Project developers.
Copyright 2013-2016 The rust-url developers.
Copyright 2015-2017 The Servo Project developers.
Copyright 2017 The UNIC Project developers.`);
const webview2 = mit("Copyright (c) 2021 Bill Avery");

/** Components published without their licence text. The text comes from their repository, or from
 * another component with the same one. A new version stops the script, to be looked at again. */
const supplied = {
  "alloc-stdlib 0.2.4": { from: "alloc-no-stdlib" },
  "clipboard-win 5.4.3": { from: "error-code" },
  "dlopen2 0.8.2": { text: mit(`Copyright (c) 2017 Szymon Wieloch
Copyright (C) 2019 Ahmed Masud
Copyright (C) 2022 OpenByte`) },
  "fluent-langneg 0.13.1": { text: mit("Copyright Mozilla Foundation") },
  "intl_pluralrules 7.0.2": { from: "serde", file: "LICENSE-APACHE" },
  "krilla 0.6.0": { text: `${mit("Copyright (c) 2024 Laurenz Stampfl")}
Krilla includes code from resvg (MPL-2.0, https://github.com/linebender/resvg) and from typst, svg2pdf and vello (Apache-2.0, https://github.com/typst/typst, https://github.com/typst/svg2pdf, https://github.com/linebender/vello).
` },
  "unic-char-property 0.9.0": { text: unic },
  "unic-char-range 0.9.0": { text: unic },
  "unic-common 0.9.0": { text: unic },
  "unic-ucd-ident 0.9.0": { text: unic },
  "unic-ucd-version 0.9.0": { text: unic },
  "webview2-com 0.38.2": { text: webview2 },
  "webview2-com-sys 0.38.2": { text: webview2 },
};

/** Code that comes inside another component, under its own terms. */
const carried = {
  "webview2-com-sys 0.38.2": { name: "Microsoft WebView2 loader", version: "1.0.3650.58", license: "BSD-3-Clause",
    link: "https://www.nuget.org/packages/Microsoft.Web.WebView2/1.0.3650.58", texts: [`Copyright (C) Microsoft Corporation. All rights reserved.

Redistribution and use in source and binary forms, with or without modification, are permitted provided that the following conditions are met:

   * Redistributions of source code must retain the above copyright notice, this list of conditions and the following disclaimer.
   * Redistributions in binary form must reproduce the above copyright notice, this list of conditions and the following disclaimer in the documentation and/or other materials provided with the distribution.
   * The name of Microsoft Corporation, or the names of its contributors may not be used to endorse or promote products derived from this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT OWNER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
`] },
};

/** The terms Plume takes a component under, or null when nobody has looked at them. */
export function terms(expression) {
  if (!expression) return null;
  const taken = chosen[expression] ?? expression;
  return taken.split(/\s+(?:OR|AND)\s+|\s*\/\s*|[()]/).filter(Boolean).every(id => accepted.has(id)) ? taken : null;
}

const notice = /^(licen[cs]es?|copying|copyright|notice|unlicense|authors)([-_.].*)?$/i;
const skipped = /^(tests?|examples|benches|fuzz|target|\..*)$/i;

/** The notices a component comes with, in its folder and below. */
function notices(folder) {
  return readdirSync(folder, { withFileTypes: true }).sort((a, b) => a.name < b.name ? -1 : 1).flatMap(entry => {
    const path = join(folder, entry.name);
    if (entry.isDirectory()) return skipped.test(entry.name) ? [] : notices(path);
    const kept = (notice.test(entry.name) || /^licen[cs]es?$/i.test(basename(folder))) && !/\.(rs|toml|spdx|html|json|py)$/i.test(entry.name);
    return kept ? [path] : [];
  });
}

/** Node does not always find the Rust tools by their name alone on Windows. */
function rustTool(name) {
  const path = join(process.env.CARGO_HOME ?? join(homedir(), ".cargo"), "bin", process.platform === "win32" ? `${name}.exe` : name);
  return existsSync(path) ? path : name;
}

const cargo = (...parts) => execFileSync(rustTool("cargo"), [...parts, "--manifest-path", manifest, "--locked", "--offline"],
  { encoding: "utf8", maxBuffer: 1 << 28 });

/** The components compiled into the app, without those that only help to build it. */
function components() {
  const tree = cargo("tree", "-e", "normal,no-proc-macro", "--target", target, "--prefix", "none", "-f", "{p}");
  const inside = new Set(tree.split(/\r?\n/).filter(Boolean).map(line => line.split(" ").slice(0, 2).join(" ")));
  const packages = JSON.parse(cargo("metadata", "--format-version", "1", "--filter-platform", target)).packages
    .map(item => ({ ...item, folder: dirname(item.manifest_path) }));
  const ours = item => !item.source && !relative(root, item.folder).split(/[\\/]/).includes("vendor");
  const used = packages.filter(item => inside.has(`${item.name} v${item.version}`));
  if (used.length !== inside.size) throw new Error(`Cargo names ${inside.size} components and describes ${used.length}`);
  const read = file => readFileSync(file, "utf8");
  return used.filter(item => !ours(item)).flatMap(item => {
    const id = `${item.name} ${item.version}`, extra = supplied[id];
    let files = notices(item.folder);
    if (item.license in chosen) files = files.filter(file => !/GNU GENERAL PUBLIC LICENSE/i.test(read(file).slice(0, 400)));
    const texts = files.map(read);
    if (extra?.text) texts.push(extra.text);
    if (extra?.from) {
      const donor = used.find(other => other.name === extra.from);
      const file = donor && notices(donor.folder).find(path => !extra.file || basename(path) === extra.file);
      if (file) texts.push(read(file));
    }
    const link = item.source ? `https://crates.io/crates/${item.name}/${item.version}` : item.repository;
    return [{ name: item.name, version: item.version, license: item.license, link, texts, changed: !item.source },
      ...carried[id] ? [carried[id]] : []];
  }).sort((a, b) => a.name.toLowerCase() < b.name.toLowerCase() ? -1 : 1);
}

/** What stands in the way of distributing these components. */
export function problems(list) {
  return list.flatMap(item => [
    ...terms(item.license) ? [] : [`${item.name} ${item.version}: terms to look at: ${item.license}`],
    ...item.texts.some(text => text.trim()) ? [] : [`${item.name} ${item.version}: no licence text`],
  ]);
}

const escape = text => text.replace(/[&<>"]/g, sign => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[sign]);

/** The page the author reads. A text shared by several components appears once. */
export function page(list) {
  const groups = new Map();
  for (const item of list) for (const text of item.texts) {
    const key = text.replace(/\s+/g, " ").trim();
    if (!key) continue;
    if (!groups.has(key)) groups.set(key, { text: text.replace(/\r\n?/g, "\n").trim(), items: new Set() });
    groups.get(key).items.add(item);
  }
  const texts = [...groups.values()];
  const link = item => `<a href="${escape(item.link)}">${escape(item.name)} ${escape(item.version)}</a>`;
  const rows = list.map(item => {
    const numbers = texts.flatMap((group, index) => group.items.has(item) ? [`<a href="#text-${index + 1}">${index + 1}</a>`] : []);
    return `<tr><td>${link(item)}${item.changed ? " (changed for Plume)" : ""}</td><td>${escape(terms(item.license) ?? item.license)}</td><td>${numbers.join(", ")}</td></tr>`;
  });
  const mpl = list.filter(item => /MPL-2\.0/.test(item.license));
  return `<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Open-source licences in Plume</title>
<style>
  :root { color-scheme: light dark; }
  body { max-width: 860px; margin: 40px auto; padding: 0 20px; font: 15px/1.5 system-ui, sans-serif; }
  table { width: 100%; border-collapse: collapse; }
  th, td { padding: 4px 12px 4px 0; border-bottom: 1px solid #8884; text-align: start; vertical-align: top; }
  pre { padding: 14px; background: #8881; white-space: pre-wrap; overflow-wrap: anywhere; font-size: 12px; }
</style>
</head>
<body>
<h1>Open-source licences in Plume</h1>
<p>Plume is distributed under the Apache License 2.0. It contains the ${list.length} components below, each under its own licence. The last column leads to the full texts.</p>
<p>It also contains the Rust standard library: <a href="rust-library-notices.html">its notices</a>. The database engine is SQLite, which is in the public domain.</p>
${mpl.length ? `<h2>Source code under the Mozilla Public License</h2>
<p>These components are used unchanged. Their source code is available, under the Mozilla Public License 2.0, at these addresses:</p>
<ul>
${mpl.map(item => `<li>${link(item)}</li>`).join("\n")}
</ul>
` : ""}<h2>Components</h2>
<table>
<tr><th>Component</th><th>Licence</th><th>Texts</th></tr>
${rows.join("\n")}
</table>
<h2>Texts</h2>
${texts.map((group, index) => `<h3 id="text-${index + 1}">${index + 1}</h3>
<p>${[...group.items].map(item => escape(`${item.name} ${item.version}`)).join(", ")}</p>
<pre>${escape(group.text)}</pre>`).join("\n")}
</body>
</html>
`;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const output = process.argv[2];
  if (!output) throw new Error("Name the folder to write to.");
  const list = components(), found = problems(list);
  if (found.length) {
    console.error(found.join("\n"));
    process.exit(1);
  }
  mkdirSync(output, { recursive: true });
  writeFileSync(join(output, "third-party-notices.html"), page(list));
  const rust = execFileSync(rustTool("rustc"), ["--print", "sysroot"], { encoding: "utf8", cwd: root }).trim();
  copyFileSync(join(rust, "share/doc/rust/COPYRIGHT-library.html"), join(output, "rust-library-notices.html"));
  console.log(`Notices of ${list.length} components written to ${output}`);
}
