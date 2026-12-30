import { applyTextEdit } from "./editing.mjs";
import { measureEditor } from "./find.mjs";

const wordPattern = String.raw`[\p{L}\p{M}]+(?:[’'-][\p{L}\p{M}]+)*`;
const wholeWord = new RegExp(`^${wordPattern}$`, "u");
const completedWord = new RegExp(`(${wordPattern})[\\s.,;:!?…]+$`, "u");
const key = word => word.normalize("NFC").toLowerCase();
const folded = word => key(word).normalize("NFD").replace(/\p{M}/gu, "");

export function spellingVocabulary({ words, names, aliases = [] }) {
  const explicit = new Set(words.map(key));
  const accepted = new Set(explicit);
  const aliasKeys = new Set(aliases.map(key));
  const canonical = new Map();
  for (const name of [...names, ...aliases]) {
    for (const [part] of name.matchAll(new RegExp(wordPattern, "gu"))) accepted.add(key(part));
  }
  for (const fullName of names) {
    for (const name of fullName.split(/\s+/u)) {
      if (!wholeWord.test(name) || !/^\p{Lu}/u.test(name) || [...name].length < 3) continue;
      const form = folded(name);
      if (!canonical.has(form)) canonical.set(form, name);
      else if (canonical.get(form) !== name) canonical.set(form, null);
    }
  }
  return {
    accepted: word => accepted.has(key(word)),
    correction(word) {
      if (!/^\p{Lu}/u.test(word) || explicit.has(key(word)) || aliasKeys.has(key(word))) return null;
      const name = canonical.get(folded(word));
      return name && name.normalize("NFC") !== word.normalize("NFC") ? name : null;
    },
  };
}

export function spellingTargets(source, checked, dictionary) {
  const findings = [...(checked?.findings ?? [])].sort((a, b) => a.start - b.start);
  const words = [];
  let nextFinding = 0;
  for (const { start, end } of checked?.prose ?? []) {
    for (const match of source.slice(start, end).matchAll(new RegExp(wordPattern, "gu"))) {
      const word = match[0];
      const from = start + match.index;
      const to = from + word.length;
      while (findings[nextFinding]?.start < from) nextFinding += 1;
      const finding = findings[nextFinding];
      const issue = finding && finding.start < to && finding.end <= to && finding.end > finding.start
        ? { ...finding, word: source.slice(finding.start, finding.end) } : null;
      const correction = dictionary.correction(word);
      if (correction || (!dictionary.accepted(word) && (issue || !checked.findings))) {
        words.push({ start: from, end: to, word, correction, issue });
      }
    }
  }
  return words;
}

export function createSpelling({ editor, marks, context, invoke, request, t, hint }) {
  let scan;
  let timer;
  let vocabulary;
  let nativeLocale;
  let layoutFrame;
  let geometry;
  let pending;
  const language = () => editor.lang;

  function draw() {
    if (layoutFrame) return;
    layoutFrame = requestAnimationFrame(() => {
      layoutFrame = null;
      const findings = current(scan) ? scan.rows : null;
      if (!findings?.length || !editor.clientWidth) {
        marks.hidden = true;
        return;
      }
      const font = getComputedStyle(editor);
      const layout = `${editor.clientWidth}/${font.font}/${font.padding}/${font.letterSpacing}`;
      if (geometry?.findings !== findings || geometry.layout !== layout) {
        geometry = { findings, layout, rects: measureEditor(editor, (_, __, rectangles) =>
          findings.flatMap(row => rectangles(row.start, row.end))) };
      }
      const box = editor.getBoundingClientRect();
      const parent = marks.parentElement.getBoundingClientRect();
      Object.assign(marks.style, { left: `${box.left - parent.left}px`, top: `${box.top - parent.top}px`,
        width: `${editor.clientWidth}px`, height: `${editor.clientHeight}px` });
      const top = editor.scrollTop;
      const left = editor.scrollLeft;
      marks.replaceChildren(...geometry.rects
        .filter(rect => rect.top + rect.height >= top && rect.top < top + editor.clientHeight)
        .map(rect => {
          const mark = document.createElement("span");
          Object.assign(mark.style, { left: `${rect.left - left}px`, width: `${rect.width}px`,
            top: `${rect.top + rect.height - top}px` });
          return mark;
        }));
      marks.hidden = false;
    });
  }

  function current(job) {
    return job && job.key === context().key && job.language === language() && job.source === editor.value;
  }

  function run(job) {
    if (!job.result) {
      const { project } = context();
      if (vocabulary?.project !== project) {
        vocabulary = { project, data: request("spelling_vocabulary", {}, project).then(spellingVocabulary)
          .catch(() => {
            if (vocabulary?.project === project) vocabulary = null;
            return spellingVocabulary({ words: [], names: [] });
          }) };
      }
      job.result = Promise.all([vocabulary.data,
        invoke("check_spelling", { text: job.source, language: job.language }).catch(() => null),
      ]).then(([dictionary, checked]) => {
        if (scan !== job || !current(job)) return;
        nativeLocale = checked?.findings ? job.language : null;
        editor.spellcheck = !nativeLocale;
        job.targets = spellingTargets(job.source, checked, dictionary);
        job.rows = job.targets.filter(row => row.correction || row.issue);
        const completed = pending;
        pending = null;
        if (completed?.job === job && editor.selectionStart === completed.caret
          && editor.selectionEnd === completed.caret && context().editable && document.activeElement === editor) {
          const row = job.rows.find(word => word.start === completed.start && word.end === completed.end && word.correction);
          if (row) replace(job, row, row.correction, completed.caret);
        }
        draw();
      });
    }
    return job.result;
  }

  function sync() {
    const { key: documentKey } = context();
    editor.spellcheck = Boolean(documentKey) && nativeLocale !== language();
    if (current(scan)) { draw(); return; }
    clearTimeout(timer);
    pending = null;
    marks.hidden = true;
    scan = documentKey ? { key: documentKey, language: language(), source: editor.value } : null;
    if (scan) {
      const job = scan;
      timer = setTimeout(() => { if (current(job)) void run(job); }, 200);
    } else {
      vocabulary = null;
    }
  }

  function input(event) {
    sync();
    if (!scan || !["insertText", "insertLineBreak"].includes(event?.inputType)
      || (event.inputType === "insertText" && !/^[\s.,;:!?…]$/u.test(event.data ?? ""))
      || editor.selectionStart !== editor.selectionEnd) return;
    const caret = editor.selectionEnd;
    const before = editor.value.slice(Math.max(0, caret - 128), caret);
    const match = completedWord.exec(before);
    if (!match || match.index === 0 && before.length < caret) return;
    const start = caret - before.length + match.index;
    pending = { job: scan, caret, start, end: start + match[1].length };
  }

  function replace(job, row, value, caret = row.end) {
    if (scan !== job || !current(job) || !context().editable) return;
    const end = caret + value.length - row.word.length;
    applyTextEdit(editor, { from: row.start, to: row.end, value, start: end, end });
  }

  async function commands(target, point) {
    if (target !== editor || !context().editable) return [];
    sync();
    if (!scan) return [];
    const job = scan;
    await run(job);
    if (scan !== job || !current(job) || !job.targets) return [];
    const bounds = editor.getBoundingClientRect();
    const x = point && point.x - bounds.left + editor.scrollLeft;
    const y = point && point.y - bounds.top + editor.scrollTop;
    const row = point
      ? measureEditor(editor, (lineAt, _, rectangles) => {
        let low = 0;
        let high = job.targets.length;
        while (low < high) {
          const middle = Math.floor((low + high) / 2);
          const { end } = job.targets[middle];
          if (lineAt(end - 1)?.bottom <= y) low = middle + 1;
          else high = middle;
        }
        for (let index = low; index < job.targets.length; index += 1) {
          const word = job.targets[index];
          if (lineAt(word.start)?.top > y) break;
          if (rectangles(word.start, word.end).some(rect => x >= rect.left && x < rect.left + rect.width
            && y >= rect.top && y < rect.top + rect.height)) return word;
        }
      })
      : job.targets.find(word => word.start <= editor.selectionStart && word.end >= editor.selectionEnd);
    if (!row) return [];
    const suggestions = row.issue
      ? await invoke("spelling_suggestions", { word: row.issue.word, language: job.language }).catch(() => []) : [];
    if (scan !== job || !current(job)) return [];
    const proposed = new Map();
    if (row.correction) proposed.set(row.correction, row);
    for (const value of suggestions) {
      if (value && value !== row.issue.word && !proposed.has(value)) proposed.set(value, row.issue);
    }
    const items = [...proposed].slice(0, 6)
      .map(([value, target]) => ({ label: value, run: () => replace(job, target, value) }));
    items.push({ label: t("spelling-add-word"), async run() {
      if (scan !== job || !current(job) || !context().editable) return;
      const { project } = context();
      await request("add_spelling_word", { word: row.word }, project);
      if (context().project !== project) return;
      vocabulary = scan = null;
      sync();
      hint(t("spelling-word-added"));
    } });
    return items;
  }

  editor.addEventListener("scroll", draw, { passive: true });
  new ResizeObserver(draw).observe(editor);
  return { sync, input, commands, draw, reloadVocabulary() {
    vocabulary = scan = null;
    sync();
  } };
}
