import { editorText } from "./buffer.mjs";
import { createChatCommit } from "./git-chat-commit.mjs";
import { drawTextDiff } from "./disk-changes.mjs";
import { formatNumber, t } from "./localization.mjs";

export function gitComparisons({ committed, staged, disk, conflicted }) {
  const changed = (a, b) => (a == null) !== (b == null) || editorText(a ?? "") !== editorText(b ?? "");
  if (conflicted) {
    return changed(committed, disk)
      ? [["git-conflicted", "git-committed", "git-on-disk", committed, disk]] : [];
  }
  const sections = [];
  if (changed(committed, staged)) {
    sections.push(["git-staged", "git-committed", "git-index", committed, staged]);
  }
  if (changed(staged, disk)) {
    sections.push(["git-unstaged", "git-index", "git-on-disk", staged, disk]);
  }
  return sections;
}

export const gitDiffSide = (before, after) => before == null ? "new" : after == null ? "old" : undefined;

export function defaultCommitMessage(files) {
  if (!files.length) return "";
  if (files.length === 1) return `${t("git-update-chapter")} ${files[0].file_name.replace(/\.md$/i, "")}`;
  return t("git-update-chapters").replace("%count%", formatNumber(files.length));
}

export function createGitComparison({ $, element, request, chapter, inManuscript, canOpen, remember, saveDraft, hint, aiEnabled, approveMessage, planNotice, availabilityChanged }) {
  const trigger = $("git-status");
  const panel = $("git-comparison");
  const workspace = panel.parentElement;
  const list = $("git-chapters");
  const back = $("git-back");
  const title = $("git-chapter-title");
  const message = $("git-comparison-message");
  const diffs = $("git-diffs");
  const openCommit = $("git-open-commit");
  const commitDialog = $("git-commit");
  const commitForm = $("git-commit-form");
  const choices = $("git-commit-choices");
  const commitMessage = $("git-commit-message");
  const feedback = $("git-commit-feedback");
  const cancel = $("git-cancel-commit");
  const confirm = $("git-confirm-commit");
  const suggest = $("git-draft-message");
  let project;
  let status;
  let pending;
  let timer;
  let poll;
  let selection = 0;
  let restore;
  let previousFocus;
  let committing = false;
  let drafting = false;
  let offered = [];
  let commitVersion = 0;
  const chatCommit = createChatCommit({
    panel: $("assistant-git-commit"), element, request, saveDraft, aiEnabled, planNotice,
    defaultMessage: defaultCommitMessage,
    openDiff: () => { if (panel.hidden) trigger.click(); },
    async refresh() {
      await pending?.catch(() => {});
      await refresh().catch(() => {});
    },
  });
  const selectedFiles = () => Array.from(choices.querySelectorAll(":checked"), input => offered[Number(input.value)]);
  const available = () => Boolean(project && status);

  function renderStatus() {
    trigger.disabled = trigger.hidden = !available() || !inManuscript();
    if (!status) return;
    const count = status.files.length;
    const branch = status.detached ? `${t("git-detached")} ${status.branch}` : status.branch;
    const changes = t(count === 1 ? "git-changed-file" : "git-changed-files");
    const label = `${branch} · ${formatNumber(count)} ${changes}`;
    $("git-status-text").textContent = label;
    trigger.title = `Git · ${label}`;
    trigger.setAttribute("aria-label", trigger.title);
  }

  function setStatus(result) {
    const wasAvailable = available();
    status = result;
    renderStatus();
    if (wasAvailable === available()) return;
    if (!available()) {
      close(false);
      if (commitDialog.open) commitDialog.close();
      chatCommit.reset();
    }
    availabilityChanged();
  }

  function refresh() {
    if (!project) return Promise.resolve(null);
    if (pending) return pending;
    const active = project;
    pending = request("git_status", {}, active.id).then(result => {
      if (project === active) setStatus(result);
      return result;
    }).catch(error => {
      if (project === active) setStatus(null);
      throw error;
    }).finally(() => { if (project === active) pending = null; });
    return pending;
  }

  function schedule() {
    clearTimeout(timer);
    if (project) timer = setTimeout(() => { void refresh().catch(() => {}); }, 400);
  }

  function notice(id) {
    message.textContent = t(id);
    message.hidden = false;
    diffs.hidden = true;
    diffs.replaceChildren();
  }

  async function showChapter(file) {
    if (!file || !available()) return;
    const active = ++selection;
    title.textContent = file;
    for (const button of list.querySelectorAll("button")) {
      button.setAttribute("aria-current", String(button.dataset.fileName === file));
    }
    notice("git-loading-diff");
    try {
      const result = await request("git_chapter_diff", { file_name: file }, project.id);
      if (active !== selection || panel.hidden) return;
      if (!result) { notice("git-chapter-changed"); return; }
      const sections = gitComparisons(result);
      if (!sections.length) { notice("git-no-text-changes"); return; }
      for (const [heading, beforeLabel, afterLabel, before, after] of sections) {
        const section = element("section", undefined, "git-diff-section");
        const labels = element("div", undefined, "rewrite-diff-head");
        const side = gitDiffSide(before, after);
        if (side) section.dataset.singleSide = side;
        if (side !== "new") labels.append(element("span", t(beforeLabel)));
        if (side !== "old") labels.append(element("span", t(afterLabel)));
        const text = element("div", undefined, "git-text-diff");
        section.append(element("h3", t(heading)), labels, text);
        drawTextDiff(text, element, before, after, side);
        diffs.append(section);
      }
      diffs.hidden = false;
      diffs.scrollTop = 0;
      message.hidden = true;
    } catch {
      if (active === selection && !panel.hidden) notice("git-diff-error");
    }
  }

  function close(focus = true) {
    if (panel.hidden) return false;
    selection += 1;
    panel.hidden = true;
    workspace.classList.remove("git-comparing");
    trigger.setAttribute("aria-expanded", "false");
    restore?.(focus);
    restore = null;
    list.replaceChildren();
    diffs.replaceChildren();
    return true;
  }

  async function loadChapters() {
    const active = ++selection;
    title.textContent = "";
    list.replaceChildren();
    openCommit.disabled = true;
    notice("git-loading");
    try {
      const latest = await refresh();
      if (active !== selection || panel.hidden) return;
      openCommit.disabled = !latest;
      if (!latest?.files.length) { notice("git-no-changes"); return; }
      openCommit.disabled = latest.files.every(file => file.state === "conflicted");
      list.replaceChildren(...latest.files.map(file => {
        const item = element("li");
        const button = element("button", undefined, "git-chapter-button");
        button.type = "button";
        button.dataset.fileName = button.title = file.file_name;
        button.setAttribute("aria-controls", "git-diffs");
        button.append(element("span", file.file_name), element("small", t(`git-${file.state}`)));
        button.addEventListener("click", () => void showChapter(file.file_name));
        item.append(button);
        return item;
      }));
      const current = chapter();
      const file = latest.files.find(file => file.file_name === current) ?? latest.files[0];
      await showChapter(file.file_name);
    } catch {
      if (active === selection && !panel.hidden) notice("git-status-error");
    }
  }

  function commitFeedback(value) {
    feedback.textContent = value;
    feedback.hidden = !value;
  }

  function updateConfirm() {
    const disabled = committing || drafting || !choices.querySelector(":checked");
    confirm.disabled = disabled || !commitMessage.value.trim();
    suggest.hidden = !aiEnabled();
    suggest.disabled = disabled;
  }

  async function showCommit(initialMessage = "") {
    const activeProject = project;
    if (!available() || panel.hidden || commitDialog.open || !canOpen()) return false;
    const version = ++commitVersion;
    openCommit.disabled = true;
    offered = [];
    choices.replaceChildren();
    commitMessage.value = initialMessage;
    commitFeedback(t("git-loading"));
    updateConfirm();
    commitDialog.showModal();
    try {
      if (!await saveDraft()) throw new Error(t("git-save-before-commit"));
      if (project !== activeProject || version !== commitVersion || !commitDialog.open) return;
      const files = await request("git_commit_files", {}, activeProject.id);
      if (project !== activeProject || version !== commitVersion || !commitDialog.open) return;
      offered = files;
      choices.replaceChildren(...files.map((file, index) => {
        const item = element("li");
        const label = element("label");
        label.append(Object.assign(element("input"), { type: "checkbox", value: String(index) }), file.file_name);
        item.append(label);
        return item;
      }));
      commitFeedback(files.length ? "" : t("git-no-changes"));
      updateConfirm();
    } catch (error) {
      if (version === commitVersion && commitDialog.open) commitFeedback(error.message ?? String(error));
    } finally {
      if (version === commitVersion) openCommit.disabled = false;
    }
    return version === commitVersion && commitDialog.open;
  }
  openCommit.addEventListener("click", () => void showCommit());
  commitForm.addEventListener("input", updateConfirm);
  async function draftMessage() {
    if (suggest.disabled || !available() || !commitDialog.open) return;
    const version = commitVersion;
    const projectId = project.id;
    const files = selectedFiles();
    const original = commitMessage.value;
    const matchesForm = () => {
      const selected = selectedFiles();
      return commitDialog.open && version === commitVersion && original === commitMessage.value
        && selected.length === files.length && selected.every((file, i) => file === files[i]);
    };
    drafting = true;
    updateConfirm();
    commitFeedback(t("git-preparing-message"));
    try {
      const prepared = await request("preview_git_commit_message", { files }, projectId);
      if (!matchesForm() || !await approveMessage(prepared) || !matchesForm()) return;
      const { run_id, approval } = prepared.preview;
      const message = await request("run_git_commit_message", { files, run_id, approval }, projectId);
      if (matchesForm()) {
        if (message) {
          commitMessage.value = message;
          commitMessage.focus();
        } else {
          commitFeedback(t("git-message-fallback"));
        }
      }
    } catch (error) {
      if (version === commitVersion && commitDialog.open) commitFeedback(error.message ?? String(error));
    } finally {
      drafting = false;
      if (version === commitVersion && commitDialog.open) {
        if (feedback.textContent === t("git-preparing-message")) commitFeedback("");
        updateConfirm();
      } else if (commitDialog.open) updateConfirm();
    }
  }
  suggest.addEventListener("click", () => void draftMessage());
  cancel.addEventListener("click", () => commitDialog.close());
  commitDialog.addEventListener("cancel", event => { if (committing) event.preventDefault(); });
  commitDialog.addEventListener("close", () => {
    commitVersion += 1;
    openCommit.disabled = false;
  });
  commitForm.addEventListener("submit", async event => {
    event.preventDefault();
    if (confirm.disabled || !available() || !commitDialog.open) return;
    const activeProject = project;
    const files = selectedFiles();
    committing = cancel.disabled = commitMessage.disabled = true;
    updateConfirm();
    commitFeedback(t("git-writing-commit"));
    let committed = false;
    try {
      const head = await request("git_commit", { files, message: commitMessage.value }, activeProject.id);
      if (project !== activeProject) return;
      committed = true;
      commitDialog.close();
      hint(`${t("git-commit-created")} ${head}`);
      await pending?.catch(() => {});
      if (project === activeProject && !panel.hidden) await loadChapters();
      else if (project === activeProject) await refresh();
    } catch (error) {
      commitFeedback(error.message ?? String(error));
    } finally {
      committing = cancel.disabled = commitMessage.disabled = false;
      if (!committed) updateConfirm();
    }
  });

  trigger.addEventListener("pointerdown", () => { previousFocus = document.activeElement; });
  trigger.addEventListener("click", async event => {
    if (close()) return;
    if (trigger.disabled || !available() || !canOpen()) return;
    restore = remember(event.detail ? previousFocus : null);
    workspace.classList.add("git-comparing");
    panel.hidden = false;
    trigger.setAttribute("aria-expanded", "true");
    back.focus({ preventScroll: true });
    await loadChapters();
  });
  back.addEventListener("click", () => close());
  window.addEventListener("focus", () => { void refresh().catch(() => {}); });

  return {
    schedule,
    renderStatus,
    available,
    resetChatCommit: chatCommit.reset,
    chatCommit(message) {
      if (!available() || !canOpen()) return false;
      void chatCommit.begin(project.id, message);
      return true;
    },
    close,
    active: () => !panel.hidden,
    openProject(id) {
      close(false);
      if (commitDialog.open) commitDialog.close();
      chatCommit.reset();
      selection += 1;
      clearTimeout(timer);
      clearInterval(poll);
      setStatus(null);
      project = id ? { id } : null;
      pending = null;
      if (!project) return;
      void refresh().catch(() => {});
      poll = setInterval(() => {
        if (status && !document.hidden) void refresh().catch(() => {});
      }, 5000);
    },
  };
}
