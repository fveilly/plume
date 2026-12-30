/** The images of a page of the Story Bible: shown beside its text, and changed with it. */
import { createImagePrompt } from "./image-prompt.mjs";
import { t } from "./localization.mjs";

/** What the project takes as it is. Anything else the window can draw becomes a JPEG. */
const KEPT_TYPES = ["image/png", "image/jpeg", "image/gif", "image/webp"];
const MOST_BYTES = 4 * 1024 * 1024;
const LONGEST_SIDE = 2400;
const CAPTION_LENGTH = 300;

const isKept = file => KEPT_TYPES.includes(file.type) && file.size <= MOST_BYTES;

/** The size an image is drawn at when it has to be made smaller. */
export function reduced(width, height, longest = LONGEST_SIDE) {
  const scale = Math.min(1, longest / Math.max(width, height));
  return [width, height].map(side => Math.max(1, Math.round(side * scale)));
}

/** A chosen file as a data URL the project can keep. */
export async function readImage(file) {
  let picture;
  try {
    picture = await createImageBitmap(file);
  } catch { throw new Error(`${t("image-unreadable")} ${file.name}`); }
  try {
    if (isKept(file)) return await new Promise((resolve, reject) => {
      const reader = new FileReader();
      reader.onload = () => resolve(reader.result);
      reader.onerror = () => reject(reader.error);
      reader.readAsDataURL(file);
    });
    const canvas = document.createElement("canvas");
    [canvas.width, canvas.height] = reduced(picture.width, picture.height);
    const pen = canvas.getContext("2d");
    // A JPEG has no transparent parts: they would turn black.
    pen.fillStyle = "#fff";
    pen.fillRect(0, 0, canvas.width, canvas.height);
    pen.drawImage(picture, 0, 0, canvas.width, canvas.height);
    return canvas.toDataURL("image/jpeg", .88);
  } finally { picture.close(); }
}

/** The images as the author changes them: `{ file, source, caption }`, without a file while new. */
export function imageDraft(images) {
  const list = images.map(image => ({ ...image }));
  const said = () => JSON.stringify(list.map(({ file, source, caption }) => [file ?? source, caption.trim()]));
  const first = said();
  return {
    list,
    dirty: () => said() !== first,
    add(source) {
      if (list.some(image => image.source === source)) return;
      list.push({ file: null, source, caption: "" });
    },
    remove(image) { list.splice(list.indexOf(image), 1); },
    /** The first image is the one beside the text. */
    lead(image) { list.unshift(...list.splice(list.indexOf(image), 1)); },
    values: () => ({
      shown: images.map(({ file }) => file),
      images: list.map(({ file, source, caption }) => ({
        image: file ? { file } : { data: source.slice(source.indexOf(",") + 1) }, caption: caption.trim() })),
    }),
  };
}

export function createPageImages({ element, button, request, action, copy, style }) {
  const view = document.getElementById("image-view");
  const part = name => view.querySelector(`[data-image="${name}"]`);
  /** The images last shown, so that a page drawn again does not blink. */
  const last = { id: null, list: null, images: [] };
  let open = null;

  const read = async id => {
    const list = await request("page_images", { id });
    // An image whose file is gone still has its place and its caption.
    return Promise.all(list.map(async image => ({ caption: "", ...image,
      source: await request("page_image", { file: image.file }).catch(() => null) })));
  };

  function picture({ source, caption }, name) {
    const node = element("img");
    Object.assign(node, { src: source, alt: caption || name, decoding: "async" });
    return node;
  }

  function enlarge(images, index, name) {
    open = { images, index, name };
    const image = images[index];
    part("title").textContent = name;
    part("picture").replaceChildren(picture(image, name));
    part("caption").textContent = image.caption;
    for (const [move, to] of [["previous", index - 1], ["next", index + 1]]) {
      part(move).hidden = images.length < 2;
      part(move).disabled = !images[to];
    }
    if (!view.open) view.showModal();
  }
  const turn = by => { if (open?.images[open.index + by]) enlarge(open.images, open.index + by, open.name); };
  part("previous").addEventListener("click", () => turn(-1));
  part("next").addEventListener("click", () => turn(1));
  part("close").addEventListener("click", () => view.close());
  view.addEventListener("keydown", event => {
    const by = { ArrowLeft: -1, ArrowRight: 1 }[event.key];
    if (by) turn(by);
  });
  // The dialog has no padding, so only a click beside it lands on the dialog itself.
  view.addEventListener("click", event => { if (event.target === view) view.close(); });
  view.addEventListener("close", () => { open = null; part("picture").replaceChildren(); });

  function draw(figure, all, name) {
    const images = all.filter(({ source }) => source);
    figure.hidden = !images.length;
    if (!images.length) return figure.replaceChildren();
    const show = index => {
      const image = images[index];
      const main = button("", () => enlarge(images, index, name), "article-image");
      main.title = t("image-enlarge");
      main.append(picture(image, name));
      figure.replaceChildren(main);
      if (image.caption) figure.append(element("figcaption", image.caption));
      if (images.length < 2) return;
      const others = element("div", undefined, "article-thumbs");
      images.forEach((other, at) => {
        const thumb = button("", () => { show(at); figure.querySelectorAll(".article-thumbs button")[at].focus(); }, "article-thumb");
        thumb.setAttribute("aria-pressed", String(at === index));
        thumb.append(picture(other, `${name} ${at + 1}`));
        others.append(thumb);
      });
      figure.append(others);
    };
    show(0);
  }

  return {
    /** The images of a page, filled in once they are read. */
    figure(id, name) {
      const node = element("figure", undefined, "article-images");
      if (last.id === id) draw(node, last.images, name);
      else node.hidden = true;
      void (async () => {
        const list = JSON.stringify(await request("page_images", { id }));
        if (last.id === id && last.list === list) return;
        const images = await read(id);
        if (!node.isConnected) return;
        Object.assign(last, { id, list, images });
        draw(node, images, name);
      })().catch(() => {});
      return node;
    },

    /** The images of a page being edited. None are kept before the page is saved. `facts` reads
        what the page says of its subject. */
    async editor(id, facts) {
      const draft = imageDraft(id ? await read(id) : []);
      const node = element("section", undefined, "image-editor");
      const grid = element("div", undefined, "image-editor-list");
      const pick = element("input");
      Object.assign(pick, { type: "file", accept: "image/*", multiple: true, hidden: true });
      const add = files => action(async () => {
        const refused = [];
        for (const file of files) {
          try { draft.add(await readImage(file)); } catch (reason) { refused.push(reason); }
        }
        render();
        if (refused.length) throw refused[0];
      });
      pick.addEventListener("change", () => {
        const files = [...pick.files];
        pick.value = "";
        void add(files);
      });
      const more = button(t("image-add"), () => pick.click(), "text-button");

      function render() {
        grid.hidden = !draft.list.length;
        grid.replaceChildren(...draft.list.map((image, index) => {
          const tile = element("div", undefined, "image-tile");
          const name = image.caption || `${t("image")} ${index + 1}`;
          tile.append(image.source ? picture(image, name) : element("p", t("image-missing")));
          const caption = element("input");
          Object.assign(caption, { type: "text", value: image.caption, maxLength: CAPTION_LENGTH, placeholder: t("image-caption"), spellcheck: true });
          caption.setAttribute("aria-label", `${t("image-caption")} · ${name}`);
          caption.addEventListener("input", () => { image.caption = caption.value; });
          const tools = element("div", undefined, "image-tile-tools");
          const change = (label, work) => {
            const tool = button(label, () => { work(image); render(); more.focus(); }, "text-button");
            tool.setAttribute("aria-label", `${label} · ${name}`);
            return tool;
          };
          tools.append(index ? change(t("image-lead"), draft.lead) : element("span", t("image-is-lead")), change(t("image-remove"), draft.remove));
          tile.append(caption, tools);
          return tile;
        }));
      }
      node.append(element("h3", t("images")), grid, more, pick, createImagePrompt({ element, button, facts, style, copy }));
      render();
      return {
        node, dirty: draft.dirty, values: draft.values,
        /** An image copied elsewhere. Copied text stays text, even when it comes with a picture of it. */
        paste(event) {
          const files = [...event.clipboardData?.files ?? []].filter(({ type }) => type.startsWith("image/"));
          if (!files.length || event.clipboardData.types.includes("text/plain")) return;
          event.preventDefault();
          void add(files);
        },
      };
    },
  };
}
