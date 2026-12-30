// Searches the documentation in the page: nothing the reader types leaves the browser.
const input = document.getElementById("search"), results = document.getElementById("results");
const menu = document.querySelector(".menu");
const plain = text => text.normalize("NFD").replaceAll(/\p{M}/gu, "").toLowerCase();
let pages = null;

// On a phone, the list of pages would push the text off the screen.
if (matchMedia("(max-width: 800px)").matches) menu.open = false;

async function load() {
  pages ??= fetch(input.dataset.index).then(response => response.json())
    .then(list => list.filter(page => page.body && page.title).map(page => {
      const body = page.body.replaceAll(/\s+/gu, " ").trim();
      return { title: page.title, url: page.url, body, words: plain(body), name: plain(page.title) };
    })).catch(error => { pages = null; throw error; });
  return pages;
}

function score(page, words) {
  let total = 0;
  for (const word of words) {
    const inBody = page.words.split(word).length - 1, inName = page.name.includes(word);
    if (!inBody && !inName) return 0;
    total += Math.min(inBody, 10) + (inName ? 20 : 0);
  }
  return total;
}

function passage(page, word) {
  // Without accents, the text can be shorter than the original: then the start of the page will do.
  const at = page.words.length === page.body.length ? Math.max(0, page.words.indexOf(word)) : 0;
  const from = at < 40 ? 0 : page.body.indexOf(" ", at - 40) + 1;
  return `${from ? "…" : ""}${page.body.slice(from, from + 120)}…`;
}

async function search() {
  const words = plain(input.value).split(/\s+/u).filter(word => word.length > 1);
  results.hidden = !words.length;
  menu.hidden = Boolean(words.length);
  if (!words.length) return;
  const asked = input.value;
  const list = await load().catch(() => null);
  if (asked !== input.value) return;
  const found = (list ?? []).map(page => ({ page, points: score(page, words) })).filter(({ points }) => points)
    .sort((a, b) => b.points - a.points).slice(0, 8);
  results.replaceChildren(...found.map(({ page }) => {
    const item = document.createElement("li"), link = document.createElement("a");
    const title = document.createElement("strong"), text = document.createElement("span");
    title.textContent = page.title;
    text.textContent = passage(page, words[0]);
    // The browser opens the page at the word itself, where it can.
    link.href = page.words.includes(words[0]) ? `${page.url}#:~:text=${encodeURIComponent(words[0])}` : page.url;
    link.append(title, text);
    item.append(link);
    return item;
  }));
  if (!found.length) {
    const item = document.createElement("li");
    item.textContent = list ? "Nothing found" : "The search could not be loaded";
    results.append(item);
  }
}

input.hidden = false;
input.addEventListener("focus", () => load().catch(() => {}), { once: true });
input.addEventListener("input", search);
input.addEventListener("keydown", event => {
  if (event.key === "Enter") results.querySelector("a")?.click();
  if (event.key === "Escape") { input.value = ""; search(); }
});
