/** What the two buttons, the gaps and the paddings take beside a prompt of one line. */
const BESIDE = 94;

/** Whether a text needs more than the one line between the buttons. */
export function needsRoom(text, width, measure) {
  // A very long text needs no measure.
  return text.includes("\n") || text.length > 400 || measure(text) > width - BESIDE;
}

/** A short message shares one line with the buttons. A longer one stands above them, in the full width. */
export function createPromptShape({ form, prompt }) {
  const canvas = document.createElement("canvas").getContext("2d");
  function measure(text) {
    canvas.font = getComputedStyle(prompt).font;
    return canvas.measureText(text).width;
  }
  function update() {
    if (form.clientWidth) form.toggleAttribute("data-tall", needsRoom(prompt.value || prompt.placeholder, form.clientWidth, measure));
  }
  new ResizeObserver(update).observe(form);
  return update;
}
