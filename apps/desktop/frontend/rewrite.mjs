import { createPromptShape } from "./prompt-shape.mjs";
import { formatNumber, locale, t } from "./localization.mjs";
import { editorRange, editorText } from "./buffer.mjs";
import { assistantCommand, assistantCommandHints, assistantCommandProgress } from "./assistant.mjs";
import { noNotes } from "./note-attachments.mjs";
import { researchProgress, watchRun } from "./research-activity.mjs";

const newlines = text => text.replace(/\r\n?/g, "\n");

/** The instruction sent for a correction of an editorial finding, with the
 * author's own words first when there are some. */
export function remarkInstruction(text, remark) {
  return text
    ? `${text}\n\nEditorial finding to address: ${remark}`
    : `Revise this passage to address this editorial finding: ${remark}`;
}

/** Whether a message says what to change in the open proposal. A slash
 * command or a passage attached since goes to the chat instead. */
export function refinesProposal(text, { proposal, accepted, passage, version }) {
  // What follows an opinion goes on with the opinion, not with one of its versions.
  return Boolean(text && !text.startsWith("/") && !passage && !accepted && !version && proposal?.changes.length);
}

/** The instruction for a new version written from the original text: the
 * first request, the author's comment if any, and the version not kept when
 * it is short enough to be worth repeating. */
export function regenerateInstruction(first, comment, earlier) {
  return [
    first,
    "Write a new version from the original text. An earlier version was not kept.",
    comment && `The author's comment on the earlier version: ${comment}`,
    earlier && earlier.length <= 1500 && `Earlier version, to do differently:\n${earlier}`,
  ].filter(Boolean).join("\n\n");
}

export function insertionExcerpt(text, offset) {
  const start = offset === 0 ? 0 : text.lastIndexOf("\n", offset - 1) + 1;
  const end = text.indexOf("\n", offset);
  const before = text.slice(start, offset);
  const after = text.slice(offset, end < 0 ? text.length : end);
  return {
    before: before.length > 32 ? `…${before.slice(-32)}` : before,
    after: after.length > 32 ? `${after.slice(0, 32)}…` : after,
  };
}

function editBounds(before, after, hint) {
  const delta = after.length - before.length;
  if (hint) {
    let { start, end } = hint;
    if (start === end && delta < 0) {
      if (hint.type.endsWith("Backward")) start += delta;
      if (hint.type.endsWith("Forward")) end -= delta;
    }
    if (start >= 0 && end <= before.length && end + delta >= start
      && before.slice(0, start) === after.slice(0, start)
      && before.slice(end) === after.slice(end + delta)) return { first: start, lastEnd: end };
  }
  const limit = Math.min(before.length, after.length);
  let prefix = 0;
  while (prefix < limit && before[prefix] === after[prefix]) prefix += 1;
  let suffix = 0;
  while (suffix < limit && before.at(-suffix - 1) === after.at(-suffix - 1)) suffix += 1;
  // Repeated text can make several equally small edits fit the same before/after buffers.
  const unchanged = Math.min(limit, prefix + suffix);
  return { first: unchanged - suffix, lastEnd: prefix + before.length - unchanged };
}

export function rebaseRewritePassage(passage, source, hint) {
  if (!passage || passage.source === source) return passage;
  const before = editorText(passage.source);
  const after = editorText(source);
  const { start, end } = passage.range;
  if (before === after) return { ...passage, source };
  const { first, lastEnd } = editBounds(before, after, hint);
  const shift = first >= end ? 0 : lastEnd <= start ? after.length - before.length : null;
  if (shift === null) return null;
  const range = { start: start + shift, end: end + shift };
  if (range.start < 0 || range.end > after.length || (!passage.insert && after.slice(range.start, range.end) !== passage.text)) return null;
  return { ...passage, source, range, ...(passage.insert && { excerpt: insertionExcerpt(after, range.start) }) };
}

export function rewritePassageForView(passage, previous, current) {
  if (!passage || passage.insert || !previous?.binding || !current.binding
    || !sameBinding(previous.binding, current.binding) || passage.source !== previous.source) return null;
  const offset = view => view.sceneRange ? editorRange(view.chapterText, view.sceneRange).start : 0;
  const shift = offset(previous) - offset(current);
  const range = { start: passage.range.start + shift, end: passage.range.end + shift };
  if (range.start < 0 || editorText(current.source).slice(range.start, range.end) !== passage.text) return null;
  return { ...passage, source: current.source, range };
}

export function rewriteShortcutAttaches(open, attachment, selection) {
  return Boolean(selection && (!open || !samePassage(attachment, selection)));
}

function samePassage(left, right) {
  return Boolean(left && left.source === right.source && left.range.start === right.range.start && left.range.end === right.range.end);
}

export function wordDiff(before, after) {
  const segmenter = new Intl.Segmenter(locale, { granularity: "word" });
  const words = text => Array.from(segmenter.segment(newlines(text)), item => item.segment);
  const parts = [];
  for (const { kind, values } of diffSequence(words(before), words(after))) {
    const text = values.join("");
    if (text) parts.push({ kind, text });
  }
  return parts;
}

// On large ranges, count edits instead of allocating a matrix for all line pairs.
function sparseDiff(left, right) {
  const limit = 512;
  const origin = limit + 1;
  const frontier = new Int32Array(2 * origin + 1);
  const trace = [];
  for (let distance = 0; distance <= limit; distance += 1) {
    trace.push(frontier.slice());
    for (let diagonal = -distance; diagonal <= distance; diagonal += 2) {
      const index = origin + diagonal;
      const insert = diagonal === -distance
        || (diagonal !== distance && frontier[index - 1] < frontier[index + 1]);
      let x = insert ? frontier[index + 1] : frontier[index - 1] + 1;
      let y = x - diagonal;
      while (x < left.length && y < right.length && left[x] === right[y]) { x += 1; y += 1; }
      frontier[index] = x;
      if (x !== left.length || y !== right.length) continue;

      const steps = [];
      for (let depth = distance; depth >= 0; depth -= 1) {
        const previous = trace[depth];
        const k = x - y;
        const i = origin + k;
        const fromInsert = k === -depth || (k !== depth && previous[i - 1] < previous[i + 1]);
        const previousK = k + (fromInsert ? 1 : -1);
        const previousX = previous[origin + previousK];
        const previousY = previousX - previousK;
        while (x > previousX && y > previousY) {
          steps.push(["same", left[--x]]);
          y -= 1;
        }
        if (depth > 0) steps.push(fromInsert ? ["ins", right[--y]] : ["del", left[--x]]);
      }
      return steps.reverse();
    }
  }
  return null;
}

function diffSequence(old, next) {
  let start = 0;
  while (start < old.length && old[start] === next[start]) start += 1;
  let end = 0;
  while (end < Math.min(old.length, next.length) - start && old.at(-1 - end) === next.at(-1 - end)) end += 1;
  const left = old.slice(start, old.length - end);
  const right = next.slice(start, next.length - end);
  const parts = [];
  function push(kind, values) {
    if (!values.length) return;
    const tail = parts.at(-1);
    if (tail?.kind === kind) for (const value of values) tail.values.push(value);
    else parts.push({ kind, values });
  }
  push("same", old.slice(0, start));
  if (!left.length || !right.length) {
    push("del", left);
    push("ins", right);
  } else if (left.length * right.length > 60_000) {
    const steps = sparseDiff(left, right);
    if (steps) {
      for (const [kind, value] of steps) push(kind, [value]);
    } else {
      push("del", left);
      push("ins", right);
    }
  } else {
    const lengths = Array.from({ length: left.length + 1 }, () => new Uint16Array(right.length + 1));
    for (let i = left.length - 1; i >= 0; i -= 1) {
      for (let j = right.length - 1; j >= 0; j -= 1) {
        lengths[i][j] = left[i] === right[j] ? 1 + lengths[i + 1][j + 1] : Math.max(lengths[i + 1][j], lengths[i][j + 1]);
      }
    }
    let i = 0;
    let j = 0;
    while (i < left.length || j < right.length) {
      if (i < left.length && j < right.length && left[i] === right[j]) {
        push("same", [left[i++]]);
        j += 1;
      } else if (j === right.length || (i < left.length && lengths[i + 1][j] >= lengths[i][j + 1])) {
        push("del", [left[i++]]);
      } else push("ins", [right[j++]]);
    }
  }
  push("same", old.slice(old.length - end));
  return parts;
}

const words = text => new Set(text.toLowerCase().match(/[\p{L}\p{N}]+/gu));

/** How much of its words a line shares with its new wording, from 0 to 1. */
function likeness(left, right) {
  if (!left.size || !right.size) return 0;
  let shared = 0;
  for (const word of left) if (right.has(word)) shared += 1;
  return 2 * shared / (left.size + right.size);
}

/** Puts each reworded line beside its new wording. The blank lines between
 * paragraphs are all alike and must not decide what stands beside what.
 * Nothing for a passage too long to compare line by line. */
function pairedLines(old, next) {
  if (old.length * next.length > 10_000) return null;
  const left = old.map(words);
  const right = next.map(words);
  const score = (i, j) => {
    if (old[i] === next[j]) return left[i].size ? 1.5 : 0.05;
    const alike = likeness(left[i], right[j]);
    return alike >= 0.4 ? alike : 0;
  };
  const best = Array.from({ length: old.length + 1 }, () => new Float64Array(next.length + 1));
  for (let i = old.length - 1; i >= 0; i -= 1) {
    for (let j = next.length - 1; j >= 0; j -= 1) {
      const pair = score(i, j);
      best[i][j] = Math.max(best[i + 1][j], best[i][j + 1], pair && pair + best[i + 1][j + 1]);
    }
  }
  const steps = [];
  let i = 0;
  let j = 0;
  while (i < old.length || j < next.length) {
    const pair = i < old.length && j < next.length ? score(i, j) : 0;
    if (pair && best[i][j] === pair + best[i + 1][j + 1]) {
      steps.push(old[i] === next[j] ? { kind: "same", values: [old[i]] } : { kind: "pair", values: [old[i], next[j]] });
      i += 1;
      j += 1;
    } else if (j === next.length || (i < old.length && best[i + 1][j] >= best[i][j + 1])) steps.push({ kind: "del", values: [old[i++]] });
    else steps.push({ kind: "ins", values: [next[j++]] });
  }
  return steps;
}

export function alignDiffLines(before, after, oldNumber = 1, newNumber = 1) {
  const rows = [];
  let removed = [];
  let added = [];
  function flush() {
    for (let index = 0; index < Math.max(removed.length, added.length); index += 1) {
      rows.push({
        before: index < removed.length ? { number: oldNumber++, text: removed[index] } : null,
        after: index < added.length ? { number: newNumber++, text: added[index] } : null,
        same: false,
      });
    }
    removed = [];
    added = [];
  }
  for (const { kind, values } of pairedLines(before, after) ?? diffSequence(before, after)) {
    if (kind === "same") {
      flush();
      for (const text of values) rows.push({ before: { number: oldNumber++, text }, after: { number: newNumber++, text }, same: true });
    } else if (kind === "del") removed.push(...values);
    else if (kind === "ins") added.push(...values);
    else {
      flush();
      removed.push(values[0]);
      added.push(values[1]);
      flush();
    }
  }
  flush();
  return rows;
}

export function renderDiffRow(element, { before, after, same }, onlySide) {
  const row = element("div", undefined, "rewrite-diff-row");
  row.dataset.kind = same ? "context" : "change";
  const parts = !same && before && after ? wordDiff(before.text, after.text) : null;
  for (const [side, line] of [["old", before], ["new", after]]) {
    if (onlySide && side !== onlySide) continue;
    const cell = element("div", undefined, "rewrite-diff-cell");
    cell.dataset.side = side;
    cell.dataset.tone = !line ? "empty" : same ? "context" : side === "old" ? "removed" : "added";
    const old = side === "old" ? line?.number : null;
    const next = side === "new" ? line?.number : same ? after?.number : null;
    const marker = element("span", line && !same ? (side === "old" ? "−" : "+") : "", "rewrite-sign");
    marker.setAttribute("aria-hidden", "true");
    const text = element("div", undefined, "rewrite-line");
    const oldLabel = element("span", old == null ? "" : formatNumber(old), "rewrite-old-number");
    const newLabel = element("span", next == null ? "" : formatNumber(next), "rewrite-new-number");
    oldLabel.setAttribute("aria-hidden", "true");
    newLabel.setAttribute("aria-hidden", "true");
    if (line && !same) text.append(element("span", t(side === "old" ? "rewrite-removed" : "rewrite-added"), "sr-only"));
    if (parts) {
      for (const { kind, text: fragment } of parts) {
        if (kind !== (side === "old" ? "ins" : "del")) text.append(kind === "same" ? fragment : element(kind, fragment));
      }
    } else text.append(line?.text || "\u00A0");
    cell.append(oldLabel, newLabel, marker, text);
    row.append(cell);
  }
  return row;
}

export function rewriteSpans(source, sourceStart, groups) {
  const bytes = new TextEncoder().encode(source);
  const decoder = new TextDecoder("utf-8", { ignoreBOM: true, fatal: true });
  const hunks = groups.flatMap((group, index) => group.map(hunk => ({ ...hunk, index })))
    .sort((left, right) => left.byte_range.start - right.byte_range.start);
  const spans = [];
  let cursor = 0;
  for (const hunk of hunks) {
    const start = hunk.byte_range.start - sourceStart;
    const end = hunk.byte_range.end - sourceStart;
    if (start < cursor || end < start || end > bytes.length || (start === end && !hunk.after) ||
      decoder.decode(bytes.subarray(start, end)) !== hunk.before) {
      throw new Error(t("rewrite-stale"));
    }
    spans.push(newlines(decoder.decode(bytes.subarray(cursor, start))), hunk);
    cursor = end;
  }
  spans.push(newlines(decoder.decode(bytes.subarray(cursor))));
  if (sourceStart === 0) spans[0] = spans[0].replace(/^\uFEFF/, "");
  return spans;
}

// Expand exact edit ranges to logical lines for display. Adjacent ranges in
// the same line share a row, with each original review group still selectable.
export function rewriteDiff(source, sourceStart, groups) {
  const spans = rewriteSpans(source, sourceStart, groups);
  let original = "";
  const edits = [];
  for (const span of spans) {
    if (typeof span === "string") {
      original += span;
    } else {
      const start = original.length;
      original += newlines(span.before);
      edits.push({ start, end: original.length, index: span.index, after: newlines(span.after) });
    }
  }
  const windows = [];
  for (const edit of edits) {
    const start = edit.start ? original.lastIndexOf("\n", edit.start - 1) + 1 : 0;
    const breakAt = original.indexOf("\n", edit.end);
    const end = breakAt === -1 ? original.length : breakAt;
    const previous = windows.at(-1);
    if (previous && start <= previous.end) {
      previous.end = end;
      previous.edits.push(edit);
    } else windows.push({ start, end, edits: [edit] });
  }

  const blocks = [];
  let oldNumber = 1;
  let newNumber = 1;
  let cursor = 0;
  const same = text => ({ before: { number: oldNumber++, text }, after: { number: newNumber++, text }, same: true });

  for (const window of windows) {
    if (window.start > cursor) {
      blocks.push({ groups: [], rows: original.slice(cursor, window.start - 1).split("\n").map(same) });
    }
    let offset = window.start;
    let text = "";
    for (const edit of window.edits) {
      text += original.slice(offset, edit.start) + edit.after;
      offset = edit.end;
    }
    text += original.slice(offset, window.end);
    const closingNewline = window.end < original.length;
    const before = closingNewline || window.start !== window.end ? original.slice(window.start, window.end).split("\n") : [];
    // Removing text from a full line leaves the original separator in place.
    // Its empty line is counted, but shown as an empty counterpart to the edit.
    const after = closingNewline || text ? text.split("\n") : [];
    const rows = alignDiffLines(before, after, oldNumber, newNumber);
    oldNumber += before.length;
    newNumber += after.length;
    blocks.push({ groups: [...new Set(window.edits.map(edit => edit.index))], rows });
    cursor = window.end + Number(closingNewline);
  }
  if (cursor < original.length) {
    const tail = original.endsWith("\n") ? original.slice(cursor, -1) : original.slice(cursor);
    blocks.push({ groups: [], rows: tail.split("\n").map(same) });
  }
  return blocks;
}

const sameBinding = (left, right) => left?.document_id === right?.document_id &&
  left?.revision_id === right?.revision_id && left?.revision_sha256 === right?.revision_sha256;

const proposalReference = active => active.passageSession
  ? { kind: "passage", session_id: active.passageSession, sha256: active.proposal.proposal, scene_id: active.target.scene_id }
  : { kind: "rewrite", ...active.proposal.proposal };

function commandPicker(prompt, list, element, available, gitAvailable, complete) {
  let dismissed;
  let query;
  let hints = [];
  let selected = -1;

  function close() {
    list.hidden = true;
    prompt.removeAttribute("aria-activedescendant");
  }

  function sync(force = false) {
    if (!available() || document.activeElement !== prompt || dismissed === prompt.value) {
      close();
      return;
    }
    if (force || list.hidden || query !== prompt.value) {
      query = prompt.value;
      hints = assistantCommandHints(query, gitAvailable());
      if (!hints.length) {
        close();
        return;
      }
      list.replaceChildren(...hints.map((command, index) => {
        const option = element("li");
        option.id = `${list.id}-${index}`;
        option.setAttribute("role", "option");
        option.dataset.index = index;
        option.append(element("strong", `/${command}`), element("span", t(`assistant-command-${command.replace(" ", "-")}`)));
        return option;
      }));
      list.hidden = false;
      list.scrollTop = 0;
      select(0);
    }
  }

  function select(index) {
    selected = index;
    for (const [position, option] of Array.from(list.children).entries()) {
      option.setAttribute("aria-selected", String(position === index));
    }
    const option = list.children[index];
    prompt.setAttribute("aria-activedescendant", option.id);
    const top = option.offsetTop;
    const bottom = top + option.offsetHeight;
    if (top < list.scrollTop) list.scrollTop = top;
    else if (bottom > list.scrollTop + list.clientHeight) list.scrollTop = bottom - list.clientHeight;
  }

  function choose(index) {
    const text = `/${hints[index]} `;
    dismissed = text;
    close();
    complete(text);
  }

  // Keep the text field focused while choosing with a pointer.
  list.addEventListener("mousedown", event => event.preventDefault());
  list.addEventListener("click", event => {
    const option = event.target.closest("[data-index]");
    if (!list.hidden && option) choose(Number(option.dataset.index));
  });
  prompt.addEventListener("focus", () => sync());
  prompt.addEventListener("blur", close);
  prompt.addEventListener("input", () => { dismissed = undefined; });

  return {
    sync,
    handleKey(event) {
      if (list.hidden || event.isComposing || event.shiftKey || event.altKey || event.ctrlKey || event.metaKey) return false;
      switch (event.key) {
        case "ArrowDown": select((selected + 1) % hints.length); break;
        case "ArrowUp": select((selected - 1 + hints.length) % hints.length); break;
        case "Enter":
          if (hints[selected] === "commit" && prompt.value.trim().toLowerCase() === "/commit") return false;
          choose(selected);
          break;
        case "Tab": choose(selected); break;
        case "Escape": dismissed = prompt.value; close(); break;
        default: return false;
      }
      event.preventDefault();
      return true;
    },
  };
}

export function createRewrite({ $, element, request, context, showAssistant, snapshot, approveMetered, write,
  revisePassage, canRevisePassage, insertHere, canInsertHere, previewPassage, revealPassage, leave, selectedPassage, shortcut, reportError, assistant, notes = noNotes }) {
  const toggle = $("toggle-rewrite");
  const panel = $("rewrite-panel");
  const prompt = $("rewrite-instruction");
  const form = $("rewrite-form");
  const sendButton = $("rewrite-send");
  const stopButton = $("rewrite-stop");
  const panes = $("editor-panes");
  const page = $("rewrite-document");
  const inline = $("rewrite-inline");
  const actions = $("rewrite-actions");
  const actionsTrigger = actions.querySelector("summary");
  const attachment = $("rewrite-attachment");
  const passageChip = $("rewrite-clear-passage");
  const insertionTip = $("rewrite-insertion-tip");
  const historyDialog = $("rewrite-change-history");
  const historyList = $("rewrite-history-list");
  let historyRows = [];
  let historyRequest = 0;
  let preferredLayout;
  const sessions = new Map();
  let open = false;
  let projectKey;
  let activeKey;
  let activeView;
  let viewVersion = 0;
  let session = newSession();
  let renderedProposal;
  const shapePrompt = createPromptShape({ form, prompt });
  const commandHints = commandPicker(prompt, $("rewrite-command-hints"), element,
    () => !panel.hidden && !prompt.hidden && !prompt.disabled, assistant.gitAvailable, text => {
      session.prompt = prompt.value = text;
      prompt.setSelectionRange(text.length, text.length);
      render();
    });

  /** The session a request is under way in, open or left behind. */
  const inProgress = () => session.pending ? session : [...sessions.values()].find(item => item.pending);
  /** Whether a session still belongs to the project, open or left behind. */
  const kept = active => session === active || [...sessions.values()].includes(active);

  /** Whether the session holds changes that another edit would replace. A
   * version of an opinion only shown stays in the conversation. */
  const undecided = () => Boolean(session.proposal && (!session.version || session.accepted));

  function newSession() {
    return { prompt: "", target: null, proposal: null, accepted: null, selected: new Set(), showDiff: false, pending: false, error: "" };
  }

  function newDraft(text, passage = null) {
    return { ...newSession(), prompt: text, passage };
  }

  function setSession(next) {
    hidePassagePreview();
    session = next;
    sessions.set(activeKey, session);
    prompt.value = session.prompt;
    redraw(true);
    if (!prompt.disabled) prompt.focus();
  }

  function setStatus(id, text, working = false) {
    const node = $(id);
    node.textContent = text;
    node.hidden = !text;
    node.dataset.working = String(Boolean(text && working));
  }

  function isStale(current, active = session) {
    const bound = active.accepted?.binding ?? active.target?.binding;
    return Boolean(bound && (!sameBinding(bound, current.binding) || current.dirty || shownIn(active, active.target) !== current.scene_id));
  }

  // One scene can be rewritten while the editor shows its whole chapter.
  function shownIn(active, target) {
    return active.scene ? null : target?.scene_id;
  }

  function reconcileDraft(current, edit) {
    if (session.pending || !current.available) return;
    const passage = rebaseRewritePassage(session.passage, current.source, edit);
    if (isStale(current)) {
      session = newDraft(session.prompt, passage);
      sessions.set(activeKey, session);
    } else session.passage = passage;
  }

  /** Whether a message goes on with the open proposal. A review the author joined to it comes first. */
  const refines = text => !assistant.hasReview() && refinesProposal(text, session);

  /** The passage a message would be about: the pinned one, else the text selected in the manuscript.
   * The same object comes back while the selection stays, so its marks are not measured again. */
  let selected = null;
  let drawnTarget = null;
  function target() {
    if (session.passage) return session.passage;
    const live = context().workspace && !session.pending && !refines(session.prompt.trim() || " ")
      ? assistant.liveSelection(session.prompt) : null;
    if (!live || !selected || selected.source !== live.source || !samePassage(selected, live)) selected = live;
    return selected;
  }

  /** Outside Assisted the prompt takes its room from the page, more of it for a longer message. */
  let promptHeight = 0;
  function keepPassageInSight() {
    const height = context().workspace ? 0 : form.offsetHeight;
    if (height > promptHeight && session.passage?.source === context().source) revealPassage(session.passage);
    promptHeight = height;
  }

  function hidePassagePreview() {
    insertionTip.hidden = true;
    previewPassage();
  }

  function canPreviewPassage(passage) {
    return passage && !session.pending && !panel.hidden && !panes.hidden
      && panes.dataset.mode !== "preview" && passage.source === context().source;
  }

  function syncPassagePreview(focused = document.activeElement) {
    const chipActive = passageChip.matches(":hover")
      || (focused === passageChip && passageChip.matches(":focus-visible"));
    const passage = target();
    if (canPreviewPassage(passage) && (chipActive || form.contains(focused))) {
      insertionTip.hidden = !passage.insert || !chipActive;
      previewPassage(passage);
    } else hidePassagePreview();
  }

  function syncSelection() {
    for (const control of inline.querySelectorAll("input")) {
      control.checked = session.selected.has(Number(control.dataset.group));
      control.disabled = session.pending;
    }
    for (const hunk of inline.querySelectorAll(".rewrite-hunk")) {
      hunk.dataset.excluded = String(!hunk.dataset.groups.split(",").some(group => session.selected.has(Number(group))));
    }
  }

  function render() {
    const current = context();
    const accessible = current.available;
    const workspace = current.workspace;
    const background = assistant.status();
    toggle.hidden = !accessible || workspace;
    // A panel that takes the place of the assistant takes its prompt too, except to stop a running request.
    panel.hidden = !accessible || !(workspace ? !current.away || inProgress() || background.pending : open);
    toggle.setAttribute("aria-expanded", String(!panel.hidden));
    toggle.disabled = current.busy;
    const stale = isStale(current);
    const running = inProgress();
    const blocked = stale || running || current.busy;
    const reviewable = accessible && !stale && !session.accepted && Boolean(session.proposal?.changes.length);
    const reviewing = reviewable && session.showDiff;
    // The review has a tab once it has been opened for this proposal.
    $("rewrite-show").hidden = !reviewable || !session.reviewOpened;
    $("rewrite-show").setAttribute("aria-pressed", String(reviewing));
    $("editor-frame").toggleAttribute("data-review", reviewing);
    panes.hidden = reviewing;
    page.hidden = !reviewing;
    for (const mode of $("editor-modes").querySelectorAll("[data-mode]")) {
      mode.setAttribute("aria-pressed", String((!reviewing || workspace) && mode.dataset.mode === panes.dataset.mode));
    }
    if (reviewing) {
      $("rewrite-document-title").textContent = current.title;
      $("rewrite-document-kind").textContent = [t("rewrite-manuscript-changes"), session.version].filter(Boolean).join(" · ");
    }
    prompt.disabled = Boolean(running || current.busy || background.pending || (!workspace && (stale || session.accepted)));
    const passage = target();
    const generation = running?.generation;
    const instruction = passage && (passage.insert ? "rewrite-insert-instruction" : "rewrite-passage-instruction");
    let hint = workspace ? null : "rewrite-instruction";
    if (prompt.disabled && stale) hint = "rewrite-stale";
    else if (running) hint = "rewrite-working";
    else if (prompt.disabled && session.accepted) hint = "rewrite-new";
    else if (session.passage && session.editorialRemark) hint = "rewrite-remark-instruction";
    else if (instruction) hint = instruction;
    else if (session.proposal && !session.version && !stale && !session.accepted && !assistant.hasReview()) hint = "rewrite-follow-up";
    prompt.placeholder = hint ? t(hint) : "";
    if (hint === "rewrite-remark-instruction") prompt.placeholder += ` « ${session.editorialRemark.length > 120 ? `${session.editorialRemark.slice(0, 120)}…` : session.editorialRemark} »`;
    $("rewrite-instruction-label").textContent = t(instruction || (workspace ? "assistant-input" : "rewrite-instruction"));
    drawnTarget = passage;
    attachment.hidden = !passage;
    passageChip.disabled = session.pending;
    if (passage) {
      const clear = t(passage.insert ? "rewrite-clear-insertion" : "rewrite-clear-passage");
      passageChip.firstElementChild.textContent = t(passage.insert ? "rewrite-insert-target" : "rewrite-passage-target");
      passageChip.setAttribute("aria-label", clear);
      if (passage.insert) {
        insertionTip.querySelector("strong").textContent = t("rewrite-insertion-point");
        insertionTip.querySelector("p").replaceChildren(passage.excerpt.before, element("span", "│"), passage.excerpt.after);
        passageChip.setAttribute("aria-describedby", insertionTip.id);
        passageChip.removeAttribute("title");
      } else {
        const summary = passage.text.trim().replace(/\s+/gu, " ");
        passageChip.title = `${clear} · ${summary.length > 72 ? `${summary.slice(0, 72)}…` : summary}`;
        passageChip.removeAttribute("aria-describedby");
      }
    }
    const activeGeneration = generation ?? background.active;
    // In the assistant, the conversation shows the task under way.
    const generating = activeGeneration && !workspace
      ? activeGeneration.stopping ? t("rewrite-stopping")
        : activeGeneration.tools ? researchProgress(activeGeneration.tools) : assistantCommandProgress(activeGeneration.text)
      : "";
    prompt.hidden = sendButton.hidden = Boolean(activeGeneration);
    sendButton.disabled = prompt.disabled || !(session.prompt.trim() || (session.passage && session.editorialRemark));
    stopButton.hidden = !activeGeneration;
    stopButton.disabled = Boolean(activeGeneration?.stopping);
    setStatus("rewrite-generating", generating, true);
    $("rewrite-undo-action").hidden = !session.accepted;
    $("rewrite-undo-action").disabled = Boolean(blocked);
    $("rewrite-apply").disabled = !session.selected.size || Boolean(blocked);
    $("rewrite-reject").disabled = Boolean(running);
    $("rewrite-regenerate").disabled = Boolean(blocked) || !session.firstInstruction;
    // A version of an opinion is the author's text or an answer to it.
    $("rewrite-regenerate").hidden = Boolean(session.version);
    // Choosing among changes only makes sense when there are several.
    const total = session.proposal?.changes.length ?? 0;
    const every = session.selected.size === total;
    const selectAll = $("rewrite-select-all");
    $("rewrite-select").hidden = total < 2;
    selectAll.disabled = session.pending;
    selectAll.checked = every;
    selectAll.indeterminate = !every && session.selected.size > 0;
    $("rewrite-selection").textContent = total > 1
      ? `${formatNumber(session.selected.size)} / ${formatNumber(total)} ${t("rewrite-selected")}` : "";
    $("rewrite-apply").textContent = t(total === 1 ? "rewrite-apply-one" : every ? "rewrite-apply-all" : "rewrite-apply");
    const notice = session.error || generating || (running ? workspace && generation ? "" : t("rewrite-working") : stale ? t("rewrite-stale")
      : session.stopped ? t("rewrite-stopped") : "");
    const liveStatus = $("rewrite-status");
    if (liveStatus.textContent !== notice) liveStatus.textContent = notice;
    setStatus("rewrite-document-status", panel.hidden && reviewing && (session.error || session.pending) ? notice : "",
      Boolean(session.pending && !session.error));
    if (reviewing) for (const input of inline.querySelectorAll("input")) input.disabled = session.pending;
    notes.render(Boolean(running || background.pending));
    shapePrompt();
    keepPassageInSight();
    syncPassagePreview();
    commandHints.sync();
  }

  function checkbox(index) {
    const check = element("input");
    check.type = "checkbox";
    check.dataset.group = String(index);
    check.addEventListener("change", () => {
      if (check.checked) session.selected.add(index);
      else session.selected.delete(index);
      syncSelection();
      render();
      assistant.refresh();
    });
    return check;
  }

  function groupLabel(index) {
    const number = `${t("rewrite-change")} ${formatNumber(index + 1)}`;
    return session.proposal.changes[index].length > 1 ? `${number} · ${t("rewrite-linked")}` : number;
  }

  const diffRow = row => renderDiffRow(element, row);

  function appendContext(rows, index, length) {
    const leading = index > 0 ? 2 : 0;
    const trailing = index < length - 1 ? 2 : 0;
    if (rows.length <= leading + trailing + 1) {
      rows.forEach(row => inline.append(diffRow(row)));
      return;
    }
    rows.slice(0, leading).forEach(row => inline.append(diffRow(row)));
    const hiddenRows = rows.slice(leading, rows.length - trailing);
    const fold = element("details", undefined, "rewrite-context-fold");
    fold.append(element("summary", `${formatNumber(hiddenRows.length)} ${t("rewrite-context-lines")}`));
    fold.addEventListener("toggle", () => {
      if (fold.open && fold.childElementCount === 1) hiddenRows.forEach(row => fold.append(diffRow(row)));
    });
    inline.append(fold);
    rows.slice(rows.length - trailing).forEach(row => inline.append(diffRow(row)));
  }

  function drawInline(current) {
    renderedProposal = session.proposal;
    inline.replaceChildren();
    if (!session.proposal?.changes.length || isStale(current)) return;
    try {
      const blocks = rewriteDiff(current.source, current.sourceStart, session.proposal.changes);
      for (const [index, block] of blocks.entries()) {
        if (!block.groups.length) {
          appendContext(block.rows, index, blocks.length);
          continue;
        }
        const hunk = element("section", undefined, "rewrite-hunk");
        hunk.dataset.groups = block.groups.join(",");
        if (session.proposal.changes.length > 1) {
          const header = element("div", undefined, "rewrite-hunk-head");
          for (const group of block.groups) {
            const label = element("label", undefined, "rewrite-pick");
            label.append(checkbox(group), element("span", groupLabel(group)));
            header.append(label);
          }
          hunk.append(header);
        }
        for (const row of block.rows) hunk.append(diffRow(row));
        inline.append(hunk);
      }
    } catch (error) {
      session.showDiff = false;
      session.error = String(error?.message ?? error);
      reportError(error);
    }
  }

  function redraw(force = false) {
    reconcileDraft(context());
    if (force || session.proposal !== renderedProposal) drawInline(context());
    syncSelection();
    render();
  }

  async function run(work, active = session) {
    if (inProgress()) return;
    const beside = context().workspace;
    active.pending = true;
    active.error = "";
    active.stopped = false;
    render();
    try { await work(active); }
    catch (error) {
      active.error = String(error?.message ?? error);
      // A note may be the reason: the author sees it as it is now before trying again.
      notes.check();
      // Sent again from another chapter, the request would apply to that one.
      if (beside) assistant.fail(active.error, session === active ? active.prompt : undefined);
      else if (session === active) reportError(error);
    }
    finally {
      active.pending = false;
      assistant.refresh();
      if (session === active) {
        redraw();
        if (!panel.hidden && !prompt.disabled && document.activeElement === document.body) prompt.focus({ preventScroll: true });
      }
    }
  }

  const attachedNotes = () => {
    const attached = notes.references();
    return { ...(attached.length ? { notes: attached } : {}), ...notes.context() };
  };

  async function prepareTurn(active, target, instruction, afresh) {
    if (!active.passage && !active.passageSession) {
      const turn = { target, instruction, previous: afresh ? null : active.proposal?.proposal ?? null, research: Boolean(context().research), ...attachedNotes() };
      return { turn, plan: await request("preview_rewrite", { turn }), generate: "generate_rewrite" };
    }

    if (!active.passageSession) {
      const { passage } = active;
      const pinned = await request("pin_range", { buffer: target.buffer, selection_utf16: passage.range });
      if (!kept(active) || active.passage !== passage) return null;
      const operation = passage.insert ? "start_passage_insertion" : "start_passage_revision";
      const started = await request(operation, { scope: pinned.scope_sha256, instruction });
      if (!kept(active) || active.passage !== passage) return null;
      active.passageSession = started.session.id;
      active.target = { binding: target.binding, scene_id: target.scene_id };
    }
    if (!kept(active)) return null;
    const turn = { id: active.passageSession, instruction, refine: Boolean(active.proposal) && !afresh, research: Boolean(context().research), ...attachedNotes() };
    return { turn, plan: await request("preview_passage_revision", { turn }), generate: "generate_passage_revision" };
  }

  /** Sends a request to the model. It is bound to a saved text, so it goes on
   * when the author opens another chapter meanwhile. With a proposal open it
   * refines that proposal, or writes a new one from the original text when
   * `afresh`. */
  async function send(active, instruction, transcriptText, afresh = false) {
    if (!instruction) return;
    const first = active.proposal ? active.firstInstruction : instruction;
    const originalPrompt = active.prompt;
    const version = viewVersion;
    const beside = context().workspace;
    const isOpen = () => session === active;
    const target = active.target ?? { ...await snapshot(active.passage), ...(active.scene ? { scene_id: active.scene } : {}) };
    if (!kept(active)) return;
    const prepared = await prepareTurn(active, target, instruction, afresh);
    if (!prepared) return;
    const { turn, plan, generate } = prepared;
    if (!kept(active) || (isOpen() && !context().available)) return;
    if (["metered_api", "subscription_allowance"].includes(plan.route.billing_mode) && !await approveMetered(plan, Boolean(active.passageSession), turn.refine)) return;
    const current = context();
    if (!kept(active)) return;
    if (isOpen() && (!current.available || current.dirty || !sameBinding(target.binding, current.binding) || shownIn(active, target) !== current.scene_id)) {
      throw new Error(t("rewrite-stale"));
    }
    active.target = { binding: target.binding, scene_id: target.scene_id };
    const ticket = assistant.begin(transcriptText, target.binding).catch(error => { reportError(error); return null; });
    const attachment = active.passage;
    // Sent once, a prepared edit is spent: the same words later are a request of their own.
    const seeded = { editorialInstruction: active.editorialInstruction, editorialBinding: active.editorialBinding };
    active.passage = active.editorialInstruction = active.editorialBinding = null;
    active.prompt = "";
    if (isOpen()) prompt.value = "";
    active.generation = { runId: plan.run_id, stopping: false, text: transcriptText, insert: Boolean(attachment?.insert), document: target.binding.document_id };
    const generation = active.generation;
    assistant.followEdit(generation);
    const unwatch = watchRun(() => request("run_progress", { run_id: plan.run_id }), live => {
      generation.live = live;
      if (active.generation !== generation || !(live.tools?.length > (generation.tools?.length ?? 0))) return;
      generation.tools = live.tools;
      assistant.followEdit(generation);
      redraw();
    });
    redraw();
    if (!panel.hidden && document.activeElement === document.body) stopButton.focus({ preventScroll: true });
    let completed = false;
    try {
      const generated = await request(generate, { turn, run_id: plan.run_id, approval: plan.approval });
      if (generated === null) {
        active.stopped = true;
        return;
      }
      let proposal = generated;
      if (active.passageSession) {
        const candidate = generated.candidates.find(entry => entry.reference.sha256 === generated.session.active_candidate?.sha256);
        if (!candidate) throw new Error(t("rewrite-no-changes"));
        proposal = {
          proposal: candidate.reference.sha256,
          result: candidate.diff.result_sha256,
          changes: [candidate.diff.hunks],
        };
      }
      active.proposal = proposal;
      active.firstInstruction = first;
      active.selected = new Set(proposal.changes.map((_, index) => index));
      // The conversation shows the changes; the review opens when asked for.
      active.showDiff = Boolean(proposal.changes.length) && (active.showDiff || !beside);
      active.reviewOpened = active.showDiff;
      completed = true;
      notes.sent(turn.notes);
      const simulated = plan.route.provider === "mock";
      const reply = proposal.changes.length ? { kind: "proposal", reference: proposalReference(active), status: "ready", simulated }
        : { kind: "text", text: proposal.message || t("rewrite-no-changes"), simulated, references: [], execution: null };
      active.assistantTicket = ticket.then(async entry => {
        if (entry) await assistant.record(entry, reply);
        return entry;
      }).catch(error => {
        reportError(error);
        return null;
      });
      // Without a card in the conversation, the review is the only way in.
      if (beside && proposal.changes.length) void active.assistantTicket.then(entry => {
        if (entry || active.proposal !== proposal) return;
        active.showDiff = active.reviewOpened = true;
        if (session === active) render();
      });
      // The answer takes the place of the progress line.
      void active.assistantTicket.then(() => assistant.followEdit(generation, true));
      if (session === active && active.showDiff) {
        requestAnimationFrame(() => { if (!page.hidden) inline.querySelector(".rewrite-hunk")?.scrollIntoView({ block: "center" }); });
      }
    } finally {
      unwatch();
      active.generation = null;
      if (!completed) {
        assistant.followEdit(generation, true);
        active.passage = viewVersion === version ? attachment : null;
        Object.assign(active, seeded, { prompt: originalPrompt });
        if (session === active) prompt.value = originalPrompt;
      }
    }
  }

  async function stopGeneration() {
    const active = inProgress() ?? session;
    const generation = active.generation;
    if (!generation) return assistant.cancel();
    if (generation.stopping) return;
    generation.stopping = true;
    assistant.followEdit(generation);
    render();
    try {
      if (!await request("stop_rewrite", { run_id: generation.runId })) generation.stopping = false;
    } catch (error) {
      generation.stopping = false;
      if (active.generation === generation) reportError(error);
    } finally {
      if (active.generation === generation) assistant.followEdit(generation);
      if (active.generation === generation) render();
    }
  }

  function drawHistory() {
    const filter = $("rewrite-history-filter").value;
    historyList.replaceChildren();
    const visible = historyRows.filter(entry => filter === "all" ||
      entry.groups.some(group => group.approved) === (filter === "approved"));
    for (const entry of visible) {
      const details = element("details");
      const summary = element("summary");
      const approved = entry.groups.filter(group => group.approved).length;
      const decision = entry.undone ? "rewrite-history-undone" : approved === entry.groups.length
        ? "rewrite-approved" : approved ? "rewrite-partial" : "rewrite-history-rejected";
      summary.append(element("strong", entry.chapter),
        element("span", t(`rewrite-history-${entry.kind}`)),
        element("span", t(decision), "muted"));
      if (entry.recorded_at != null) {
        const date = new Date(entry.recorded_at);
        const when = element("time", date.toLocaleString(locale), "muted");
        when.dateTime = date.toISOString();
        summary.append(when);
      }
      details.append(summary);
      details.addEventListener("toggle", () => {
        if (!details.open || details.childElementCount > 1) return;
        if (entry.instruction) details.append(element("p", entry.instruction, "rewrite-history-instruction"));
        for (const [index, group] of entry.groups.entries()) {
          const disposition = group.approved ? "rewrite-approved" : approved ? "rewrite-not-selected" : "rewrite-history-rejected";
          details.append(element("p", `${t("rewrite-change")} ${formatNumber(index + 1)} · ${t(disposition)}`,
            "rewrite-history-disposition"));
          for (const { before, after } of group.changes) {
            details.append(diffRow({
              before: before ? { text: before } : null,
              after: after ? { text: after } : null,
              same: false,
            }));
          }
        }
      });
      historyList.append(details);
    }
    setStatus("rewrite-history-status", visible.length ? "" : t("rewrite-history-empty"));
  }

  async function openHistory() {
    if (historyDialog.open) return;
    actions.open = false;
    historyRows = [];
    historyList.replaceChildren();
    $("rewrite-history-filter").disabled = true;
    setStatus("rewrite-history-status", t("rewrite-working"), true);
    historyDialog.showModal();
    const project = context().projectKey;
    const version = ++historyRequest;
    try {
      const entries = await request("ai_change_history");
      if (!historyDialog.open || project !== context().projectKey || version !== historyRequest) return;
      historyRows = entries;
      drawHistory();
    } catch (error) {
      if (historyDialog.open && version === historyRequest) setStatus("rewrite-history-status", String(error?.message ?? error));
    } finally {
      if (version === historyRequest) $("rewrite-history-filter").disabled = false;
    }
  }

  function undoApplied() {
    void run(async active => {
      const { selection, binding } = active.accepted;
      if (active.passageSession) {
        await write("authoring", { command: { operation: "undo", id: active.passageSession } }, binding);
      } else {
        await write("undo_rewrite", { selection, accepted: binding }, binding);
      }
      active.accepted = null;
      markProposal(active, "undone");
      active.target = active.scene = null;
      active.proposal = null;
      active.passageSession = null;
    });
  }

  function refresh(edit) {
    const current = context();
    const sameProject = current.projectKey === projectKey;
    if (!sameProject || (!current.assisted && (sessions.size || open))) {
      sessions.clear();
      projectKey = current.projectKey;
      activeKey = null;
      activeView = null;
      open = false;
      session = newSession();
      prompt.value = "";
    }
    const key = current.assisted ? current.key : undefined;
    if (key !== activeKey) {
      viewVersion += 1;
      const previous = session;
      const previousKey = activeKey;
      // A request under way keeps its passage and its words.
      const passage = key && activeView && !previous.pending ? rewritePassageForView(previous.passage, activeView, current) : null;
      activeKey = key;
      hidePassagePreview();
      session = sessions.get(activeKey) ?? newSession();
      if (sameProject && key && !session.pending && !previous.pending && (previous.prompt || previous.passage)) {
        session = newDraft(previous.prompt || session.prompt, passage);
        previous.prompt = "";
      }
      if (previousKey && previous.passage && !previous.pending) sessions.set(previousKey, newDraft(previous.prompt));
      if (activeKey && current.assisted) sessions.set(activeKey, session);
      prompt.value = session.prompt;
      actions.open = false;
      redraw(true);
    } else {
      reconcileDraft(current, edit);
      render();
    }
    activeView = current;
  }

  function attachPassage(passage) {
    if (!context().available || session.pending) return;
    if (context().away) showAssistant();
    assistant.clearReview();
    open = true;
    actions.open = false;
    if (samePassage(session.passage, passage)) {
      render();
      if (!prompt.disabled) prompt.focus();
      return;
    }
    setSession(newDraft(session.prompt, passage));
  }

  function togglePanel(passage) {
    if (!context().available) return;
    if (context().workspace) {
      if (passage) attachPassage(passage);
      else {
        if (context().away) showAssistant();
        if (!prompt.disabled) prompt.focus({ preventScroll: true });
      }
      return;
    }
    if (rewriteShortcutAttaches(open, session.passage, passage)) {
      attachPassage(passage);
      return;
    }
    open = !open;
    actions.open = false;
    render();
    if (open && !prompt.disabled) prompt.focus();
    // Back to the text, where the selection still is.
    if (!open) leave();
  }

  function localize() {
    toggle.title = `${t("rewrite-chat")} (${shortcut.label})`;
    toggle.setAttribute("aria-keyshortcuts", shortcut.aria);
    redraw(true);
    commandHints.sync(true);
  }

  // Opened from its button, the prompt takes the selected passage as it does from the keyboard,
  // unless a proposal still waits there for its answer.
  toggle.addEventListener("click", () => togglePanel(open || (session.proposal && !session.accepted && !session.version) ? null : selectedPassage()));
  // The text stays selected in the manuscript, where the next message would find it again.
  passageChip.addEventListener("click", () => {
    if (!target()?.insert) assistant.dropSelection();
    if (session.passage) setSession(newDraft(session.prompt));
    else { render(); prompt.focus(); }
  });
  passageChip.addEventListener("pointerenter", () => syncPassagePreview());
  passageChip.addEventListener("pointerleave", () => syncPassagePreview());
  form.addEventListener("focusin", event => syncPassagePreview(event.target));
  form.addEventListener("focusout", event => syncPassagePreview(event.relatedTarget));
  actionsTrigger.addEventListener("click", () => {
    $("rewrite-passage-action").disabled = session.pending || !canRevisePassage();
    $("rewrite-insert-action").disabled = session.pending || !canInsertHere();
  });
  document.addEventListener("pointerdown", event => {
    if (actions.open && !actions.contains(event.target)) actions.open = false;
  });
  actions.addEventListener("keydown", event => {
    if (actions.open && event.key === "Escape") {
      event.preventDefault();
      actions.open = false;
      actionsTrigger.focus();
    }
  });
  actions.addEventListener("focusout", event => {
    if (!actions.contains(event.relatedTarget)) actions.open = false;
  });
  $("rewrite-passage-action").addEventListener("click", () => {
    actions.open = false;
    if (!session.pending && canRevisePassage()) revisePassage();
  });
  $("rewrite-insert-action").addEventListener("click", () => {
    actions.open = false;
    if (!session.pending && canInsertHere()) insertHere();
  });
  $("rewrite-open-history").addEventListener("click", () => void openHistory());
  $("rewrite-undo-action").addEventListener("click", () => { actions.open = false; undoApplied(); });
  $("rewrite-close-history").addEventListener("click", () => historyDialog.close());
  $("rewrite-history-filter").addEventListener("change", drawHistory);
  $("rewrite-show").addEventListener("click", () => {
    session.showDiff = true;
    render();
    inline.focus({ preventScroll: true });
  });
  prompt.addEventListener("input", () => {
    session.prompt = prompt.value;
    session.error = "";
    session.stopped = false;
    render();
  });
  prompt.addEventListener("keydown", event => {
    if (commandHints.handleKey(event)) return;
    if (event.key === "Escape" && !event.isComposing && open && !context().workspace && !inProgress()) {
      event.preventDefault();
      togglePanel();
      return;
    }
    if (event.key === "Enter" && !event.shiftKey && !event.isComposing && !event.altKey) {
      event.preventDefault();
      if (!event.repeat) form.requestSubmit();
    }
  });
  form.addEventListener("submit", event => {
    event.preventDefault();
    const text = session.prompt.trim();
    const remark = session.passage ? session.editorialRemark : null;
    if (panel.hidden || prompt.disabled || (!text && !remark)) return;
    if (session.version && !session.accepted) setSession(newDraft(session.prompt));
    const prepared = Boolean(remark) || text === session.editorialInstruction?.trim();
    const refining = !prepared && refines(text) && !isStale(context());
    if (!prepared && !refining && assistant.route(text, session.passage)) return;
    if (isStale(context())) { reportError(t("rewrite-stale")); return; }
    if (prepared && session.editorialBinding && (context().dirty || !sameBinding(context().binding, session.editorialBinding))) {
      reportError(t("rewrite-stale"));
      // Sent again, the author's words are read against the text as it is now.
      if (!remark) session.editorialInstruction = session.editorialBinding = null;
      return;
    }
    const target = refining || (prepared && session.editorialBinding) ? null
      : assistant.editTarget(text, session.passage, Boolean(session.proposal && !session.accepted), session.scene);
    if (target === false) return;
    if (session.accepted) setSession(newDraft(session.prompt));
    if (target) session.passage = target;
    const instruction = remark ? remarkInstruction(text, remark) : prepared ? text : assistant.instruction(text);
    const transcriptText = remark ? text || [...`${t("assistant-council-correct")} · ${remark}`].slice(0, 4000).join("")
      : !prepared && assistantCommand(text) && [...text].length <= 4000 ? text : instruction;
    session.editorialRemark = null;
    void run(active => send(active, instruction, transcriptText));
  });
  stopButton.addEventListener("click", () => void stopGeneration());
  function showLayout(unified) {
    page.classList.toggle("rewrite-unified-view", unified);
    $("rewrite-split").setAttribute("aria-pressed", String(!unified));
    $("rewrite-unified").setAttribute("aria-pressed", String(unified));
  }
  const diffResize = new ResizeObserver(([entry]) => {
    const width = entry.contentRect.width;
    if (preferredLayout === undefined && width > 0) showLayout(width < 600);
  });
  diffResize.observe(page);
  for (const [mode, unified] of [["rewrite-split", false], ["rewrite-unified", true]]) {
    $(mode).addEventListener("click", () => {
      preferredLayout = unified;
      showLayout(unified);
    });
  }
  $("rewrite-select-all").addEventListener("change", event => {
    session.selected = new Set(event.target.checked ? session.proposal.changes.map((_, index) => index) : []);
    syncSelection();
    render();
    assistant.refresh();
  });
  const reject = () => run(async active => {
    const identity = proposalReference(active);
    if (active.passageSession) {
      await request("authoring", { command: { operation: "reject", id: active.passageSession, proposal: active.proposal.proposal } });
      active.passageSession = null;
    } else await request("dismiss_rewrite", { proposal: active.proposal.proposal });
    markProposal(active, "rejected", identity);
    active.proposal = null;
    active.target = active.scene = null;
    active.showDiff = false;
  });
  $("rewrite-reject").addEventListener("click", () => void reject());
  // Closing decides nothing: the proposal stays in the conversation.
  $("rewrite-close-review").addEventListener("click", () => {
    session.showDiff = false;
    render();
    assistant.leaveReview();
  });
  // Both read the comment written in the chat box, so there is one place to
  // say what is wrong with a proposal.
  function regenerate() {
    const comment = session.prompt.trim();
    const { changes } = session.proposal;
    const earlier = session.passageSession && changes[0]?.length === 1 ? changes[0][0].after : "";
    const label = [t("rewrite-regenerate"), comment].filter(Boolean).join(" · ");
    void run(active => send(active, regenerateInstruction(active.firstInstruction, comment, earlier), [...label].slice(0, 4000).join(""), true));
  }
  $("rewrite-regenerate").addEventListener("click", regenerate);
  const apply = () => run(async active => {
    const selection = { proposal: active.proposal.proposal, groups: [...active.selected] };
    const chapter = active.passageSession
      ? await write("authoring", { command: { operation: "apply", id: active.passageSession, proposal: selection.proposal,
        result: active.proposal.result } }, active.target.binding)
      : await write("apply_rewrite", { selection }, active.target.binding);
    active.accepted = { selection, binding: chapter.binding };
    markProposal(active, "applied");
    active.showDiff = false;
    if (session === active) open = true;
  });
  $("rewrite-apply").addEventListener("click", () => void apply());
  function markProposal(active, status, reference = active.proposal && proposalReference(active)) {
    if (reference && active.assistantTicket) {
      void active.assistantTicket.then(ticket => assistant.mark(ticket, reference, status)).catch(reportError);
    }
  }

  /** Whether a session, the open one by default, holds this proposal, still undecided. */
  function holds(reference, active = session) {
    const current = active.proposal && !active.accepted && proposalReference(active);
    return Boolean(current) && current.kind === reference.kind && current.sha256 === reference.sha256
      && (current.run_id ?? current.session_id) === (reference.run_id ?? reference.session_id);
  }

  /** Makes a stored proposal the one under review, opening its text if
   * needed. False while something else is under way. */
  async function takeUp({ reference }, ticket) {
    if (inProgress()) return false;
    if (holds(reference) && !isStale(context())) return true;
    // Left behind in another chapter, it is still there with its choices.
    const left = [...sessions.values()].find(item => holds(reference, item));
    if (left && await assistant.openTarget({ binding: left.target.binding, scene_id: shownIn(left, left.target) })
        && !inProgress() && holds(reference) && !isStale(context())) return true;
    const saved = await assistant.restore(reference);
    if (!await assistant.openTarget(saved.target) || !sameBinding(context().binding, saved.target.binding)) {
      throw new Error(t("rewrite-stale"));
    }
    if (inProgress()) return false;
    setSession({ ...newDraft(session.prompt), target: saved.target, proposal: saved.review, firstInstruction: saved.instruction,
      passageSession: reference.session_id, assistantTicket: Promise.resolve(ticket),
      selected: new Set(saved.review.changes.map((_, index) => index)) });
    return true;
  }

  return {
    refresh, toggle: togglePanel, attachPassage, localize, openHistory,
    /** Shows what the next message is about after the author selects other text. */
    followSelection() { if (context().workspace && !session.passage && target() !== drawnTarget) render(); },
    refreshCommandHints: () => commandHints.sync(true),
    resetThread() {
      setSession(newDraft(session.prompt, isStale(context()) ? null : session.passage));
    },
    editorialDraft: () => ({ prompt: session.prompt, blocked: Boolean(session.pending || undecided()) }),
    clearPassage() {
      if (!session.passage) return;
      session.passage = session.editorialInstruction = session.editorialRemark = null;
      hidePassagePreview();
      render();
    },
    editingBusy: () => Boolean(inProgress()),
    fillPrompt(text, replace = false) {
      if (session.pending || (!replace && session.prompt.trim())) return false;
      session.prompt = prompt.value = text;
      open = true;
      render();
      if (!prompt.disabled) prompt.focus({ preventScroll: true });
      return true;
    },
    /** Sends `text` again through the composer, so routing and scope are current. */
    retryPrompt(text) {
      if (session.pending) return;
      session.prompt = prompt.value = text;
      session.error = "";
      open = true;
      render();
      form.requestSubmit();
    },
    clearPrompt(text) {
      if (session.prompt.trim() === text) {
        session.prompt = prompt.value = "";
        session.passage = null;
        render();
      }
    },
    async showProposal(entry, ticket) {
      if (entry.status !== "ready") { await openHistory(); return; }
      if (!await takeUp(entry, ticket)) return;
      session.showDiff = session.reviewOpened = true;
      session.version = entry.version;
      render();
      assistant.refresh();
      inline.focus({ preventScroll: true });
    },
    /** Asks for another version of a proposal, like the button of the review
     * does, with the comment in the prompt if there is one. */
    async regenerateProposal(entry, ticket) {
      if (await takeUp(entry, ticket) && !$("rewrite-regenerate").disabled) regenerate();
    },
    /** Applies the changes selected in a proposal, or rejects it. */
    async decideProposal(entry, ticket, accept) {
      if (await takeUp(entry, ticket) && !$(accept ? "rewrite-apply" : "rewrite-reject").disabled) await (accept ? apply() : reject());
    },
    /** How many changes of the proposal under review are selected. */
    selection: reference => holds(reference) ? { count: session.selected.size, total: session.proposal.changes.length, reviewed: Boolean(session.reviewOpened) } : null,
    seedEditorialEdit(passage, instruction, expectedPrompt, binding, { asRemark = false, scene = null } = {}) {
      if (!context().available || !(passage || binding) || session.pending || undecided()
          || session.prompt !== expectedPrompt) return false;
      open = true;
      actions.open = false;
      assistant.clearReview();
      // A council finding goes along as the remark to address: the prompt
      // stays free for the author's own words, and sending it empty asks
      // for a correction of what the finding says.
      setSession(asRemark
        ? { ...newDraft("", passage), editorialRemark: instruction, editorialBinding: binding }
        : { ...newDraft(instruction, passage), editorialInstruction: instruction, editorialBinding: binding, scene });
      return true;
    },
    /** Sends the edit just seeded, shown as `label` in the conversation. An
     * edit that cannot start now stays in the prompt, ready to send. Settles
     * once the edit is done. */
    sendEditorialEdit(label) {
      const instruction = session.editorialInstruction?.trim();
      if (!instruction || session.pending || panel.hidden || prompt.disabled) return;
      return run(active => send(active, instruction, label));
    },
    /** Runs an edit of a saved text the author is no longer looking at. Null
     * when that text already has a proposal to decide on. */
    editElsewhere({ key, binding, sceneId, scene, passage, buffer, instruction, label }) {
      const earlier = sessions.get(key);
      if (inProgress() || (earlier?.proposal && !earlier.accepted)) return null;
      const active = { ...newDraft(instruction, passage), scene, target: { binding, scene_id: sceneId, ...(buffer ? { buffer } : {}) } };
      sessions.set(key, active);
      return run(() => send(active, instruction, label), active);
    },
    hideDiff() { session.showDiff = false; render(); },
    reviewing: () => !page.hidden,
  };
}
