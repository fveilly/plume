import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

const css = readFileSync(new URL("../frontend/studio.css", import.meta.url), "utf8").replaceAll("\r\n", "\n");
const appearance = readFileSync(new URL("../frontend/appearance.mjs", import.meta.url), "utf8");
const block = start => {
  const from = css.indexOf(start);
  assert.ok(from >= 0, start);
  return Object.fromEntries([...css.slice(from, css.indexOf("\n}", from)).matchAll(/--([\w-]+): ([^;]+);/g)].map(match => match.slice(1)));
};
const warm = block(":root {\n  color-scheme: light;");
const themes = { warm };
for (const name of ["neutral_light", "dark", "charcoal", "slate"]) themes[name] = { ...warm, ...block(`:root[data-theme="${name}"] {`) };

const rgb = value => [...(value.length === 4 ? value.slice(1).replace(/./g, "$&$&") : value.slice(1)).matchAll(/../g)].map(([pair]) => parseInt(pair, 16));
const mix = (over, under, part) => over.map((value, index) => value * part + under[index] * (1 - part));
const light = color => {
  const [red, green, blue] = color.map(value => (value /= 255) <= .04045 ? value / 12.92 : ((value + .055) / 1.055) ** 2.4);
  return .2126 * red + .7152 * green + .0722 * blue;
};
const contrast = (one, other) => {
  const [low, high] = [light(one), light(other)].sort((a, b) => a - b);
  return (high + .05) / (low + .05);
};
const colorOf = theme => name => {
  const value = theme[name];
  const link = /^var\(--([\w-]+)\)$/.exec(value)?.[1];
  return rgb(link ? theme[link] : value);
};
// Without an accent of the author, the accent is the one of the theme.
const lineOf = name => /:root:is\(([^{]*)\) \{ --accent-line: var\(--accent-strong\); \}/.exec(css)[1].includes(`"${name}"`) ? "base-accent-strong" : "base-accent";

for (const [name, theme] of Object.entries(themes)) {
  const color = colorOf(theme);
  const readable = (what, text, back, least = 4.5) => {
    const measured = contrast(text, back);
    assert.ok(measured >= least, `${name}: ${what} is ${measured.toFixed(2)}, below ${least}`);
  };

  test(`the ${name} theme keeps its text readable on every surface`, () => {
    for (const back of ["paper", "canvas", "panel", "hover", "selected", "accent-soft", "code"]) {
      for (const text of ["ink", "muted", "base-accent-strong", "green"]) readable(`${text} on ${back}`, color(text), color(back));
      readable(`the focus ring on ${back}`, color("focus"), color(back), 3);
    }
    for (const back of ["paper", "panel"]) readable(`the line of the open tab on ${back}`, color(lineOf(name)), color(back), 3);
    readable("a primary button", [255, 255, 255], color("base-accent"));
  });

  test(`the ${name} theme keeps changed and selected words readable`, () => {
    const strength = Number(/\.rewrite-line ins \{[^}]*var\(--diff-ink\) (\d+)%/.exec(css)[1]) / 100;
    for (const kind of ["positive", "negative"]) {
      const ink = color(`${kind}-ink`), back = color(`${kind}-bg`);
      readable(`${kind} text`, ink, back);
      readable(`a ${kind} word`, ink, mix(ink, back, strength));
    }
    const tint = parseFloat(theme["selection-tint"]) / 100;
    const marker = color("selection-marker"), ink = color("ink"), paper = color("paper");
    const kept = mix(marker, paper, tint);
    readable("selected text", ink, theme["text-selection"] ? color("text-selection") : kept);
    // The passage kept for the assistant is tinted over its words.
    readable("the kept passage", mix(marker, ink, tint), kept);
  });

  test(`the ${name} theme stays readable with an accent the author chose`, () => {
    const [, share] = /var\(--accent\) (\d+)%, light-dark\(black, white\)/.exec(appearance);
    const toward = ["warm", "neutral_light"].includes(name) ? [0, 0, 0] : [255, 255, 255];
    for (const accent of ["#1f6feb", "#2e7d32", "#d97706", "#e0b000", "#e91e63", "#7c4dff", "#ffffff"]) {
      for (const back of ["panel", "accent-soft"]) readable(`${accent} on ${back}`, mix(rgb(accent), toward, share / 100), color(back));
    }
  });
}

test("the tools of the editor keep their icon when their name changes", () => {
  const html = readFileSync(new URL("../frontend/index.html", import.meta.url), "utf8");
  const bar = html.slice(html.indexOf('<div class="editor-bar">'), html.indexOf('id="format-toolbar"'));
  const buttons = bar.match(/<button[\s\S]*?<\/button>/g);
  assert.equal(buttons.length, 10);
  for (const button of buttons) {
    assert.match(button, /<svg[^>]*aria-hidden="true"/);
    // Translating a label replaces all that its element holds.
    assert.doesNotMatch(button.slice(0, button.indexOf(">")), /data-l10n="/);
    assert.match(button, /<span data-l10n="|data-l10n-label="/);
  }
});

test("a line of the editor is a whole number of pixels high, like its number", () => {
  assert.match(css, /--writing-leading: round\([^;]+, 1px\);/);
  assert.match(/#manuscript, \.markdown-preview \{[^}]*\}/.exec(css)[0], /font: var\(--writing-size\)\/var\(--writing-leading\)/);
  assert.match(/\.line-numbers span::before \{[^}]*\}/.exec(css)[0], /font-size: var\(--writing-size\); line-height: var\(--writing-leading\)/);
});
