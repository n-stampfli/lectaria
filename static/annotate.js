// Draw and write ON a slide image (milestone 5). Loaded on demand by app.js.
// Excalidraw 0.17.6 (MIT) + React 18.3.1 (MIT) are vendored under static/vendor and
// loaded only here; EXCALIDRAW_ASSET_PATH points at our copy so nothing comes from a CDN.
// Stored next to the image (the image itself is never changed):
//   <image>.excalidraw.json  scene; the slide is a locked background element that
//                            references the vault path (no image data copied)
//   <image>.excalidraw.svg   the drawing alone, transparent, in slide pixels: the
//                            reading view lays it over the image
const V = "/static/vendor/";
// reading a drawing inside a read-only space (M9): the page URL carries ?space=
const SPACE = new URLSearchParams(location.search).get("space") || "";
const sq = (url) => SPACE ? url + "&space=" + encodeURIComponent(SPACE) : url;
const BG = "slide-bg";
let libPromise = null;

function loadScript(src) {
  return new Promise((resolve, reject) => {
    const s = document.createElement("script");
    s.src = src;
    s.onload = resolve;
    s.onerror = () => reject(new Error("could not load " + src));
    document.head.appendChild(s);
  });
}

export function loadExcalidraw() {
  if (!libPromise) {
    libPromise = (async () => {
      window.EXCALIDRAW_ASSET_PATH = V + "excalidraw/"; // fonts/chunks from us, never unpkg
      if (!window.React) await loadScript(V + "react/react.production.min.js");
      if (!window.ReactDOM) await loadScript(V + "react/react-dom.production.min.js");
      if (!window.ExcalidrawLib) await loadScript(V + "excalidraw/excalidraw.production.min.js");
      return window.ExcalidrawLib;
    })();
  }
  return libPromise;
}

// Excalidraw's SVG export points its fonts at "<asset path>/dist/excalidraw-assets/…"
// (wrong for our layout, and an absolute http URL). Inline drawings get our real font
// paths; overlays stored in the vault get no font URLs at all (fonts do not load
// inside <img> anyway, and a file in the vault must not contain this server's address).
function fixFonts(svg, keep) {
  svg.querySelectorAll("style.style-fonts, style").forEach((st) => {
    if (!/@font-face/.test(st.textContent)) return;
    if (!keep) { st.remove(); return; }
    st.textContent = st.textContent.replace(/url\("[^"]*?excalidraw-assets\/([A-Za-z0-9_.-]+)"\)/g,
      (_, f) => `url("${V}excalidraw/excalidraw-assets/${f}")`);
  });
  return svg;
}

const esc = (s) => String(s).replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));

async function imageData(path) {
  const r = await fetch(sq("/api/file?path=" + encodeURIComponent(path)));
  if (!r.ok) throw new Error("cannot load the image");
  const blob = await r.blob();
  const dataURL = await new Promise((res) => { const f = new FileReader(); f.onload = () => res(f.result); f.readAsDataURL(blob); });
  const size = await new Promise((res, rej) => { const i = new Image(); i.onload = () => res([i.naturalWidth, i.naturalHeight]); i.onerror = rej; i.src = dataURL; });
  return { dataURL, mimeType: blob.type || "image/png", width: size[0], height: size[1] };
}

// Overlay SVG in slide pixel coordinates: Excalidraw exports only the drawn elements,
// translated to their own bounds; we place that inside a W x H frame at the bounds'
// position, so the overlay scales exactly with the image (anything outside is clipped).
async function overlaySvg(lib, drawn, W, H) {
  const [minX, minY, maxX, maxY] = lib.getCommonBounds(drawn);
  const svg = await lib.exportToSvg({
    elements: drawn, files: null, exportPadding: 0,
    appState: { exportBackground: false, viewBackgroundColor: "transparent", exportWithDarkMode: false },
  });
  fixFonts(svg, false);
  svg.setAttribute("x", String(minX));
  svg.setAttribute("y", String(minY));
  svg.setAttribute("width", String(maxX - minX));
  svg.setAttribute("height", String(maxY - minY));
  svg.removeAttribute("style");
  const inner = new XMLSerializer().serializeToString(svg);
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${W} ${H}" width="${W}" height="${H}" overflow="hidden">${inner}</svg>`;
}

/**
 * openAnnotator(imagePath, {onSaved, dark}) -> Promise (resolves when the dialog closes)
 */
export async function openAnnotator(image, opts = {}) {
  const modal = document.createElement("div");
  modal.id = "annotator";
  modal.innerHTML = `<div class="ann-bar"><strong>Draw on ${esc(image.split("/").pop())}</strong>
    <span class="ann-hint">Pen is active · text tool: T · the slide itself is never changed</span>
    <button type="button" class="primary" data-act="save" title="Save (Ctrl+S)">Save</button>
    <button type="button" data-act="cancel" title="Close (Esc)">Cancel</button>
    <span class="ann-status"></span></div><div class="ann-canvas"><p class="ann-loading">Loading the drawing tools…</p></div>`;
  document.body.appendChild(modal);
  const status = (t, cls = "") => { const s = modal.querySelector(".ann-status"); s.textContent = t; s.className = "ann-status " + cls; };
  let root = null, api = null, base = "", initialVersion = null, closing = false, done;
  const finished = new Promise((r) => { done = r; });

  const close = () => {
    if (closing) return;
    closing = true;
    if (root) root.unmount();
    modal.remove();
    document.removeEventListener("keydown", onKey, true);
    done();
  };
  const dirty = () => api && window.ExcalidrawLib.getSceneVersion(api.getSceneElementsIncludingDeleted()) !== initialVersion;
  const cancel = () => { if (!dirty() || confirm("Discard the changes to this drawing?")) close(); };

  async function save() {
    if (!api) return;
    const lib = window.ExcalidrawLib;
    const all = api.getSceneElements();
    const bg = all.find((e) => e.id === BG);
    const drawn = all.filter((e) => e.id !== BG);
    const W = bg ? bg.width : modal.slideW, H = bg ? bg.height : modal.slideH;
    const scene = {
      type: "excalidraw", version: 2, source: "notes-app",
      elements: [...(bg ? [{ ...bg, customData: { vaultPath: image } }] : []), ...drawn],
      appState: { viewBackgroundColor: "#ffffff" }, files: {},
    };
    status("saving…");
    let svg = "";
    try { svg = drawn.length ? await overlaySvg(lib, drawn, W, H) : `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${W} ${H}"/>`; }
    catch (e) { status("could not export the drawing: " + e.message, "error"); return; }
    const r = await fetch("/api/annotations/save", {
      method: "POST", headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ image, scene, svg, base }),
    });
    const data = await r.json().catch(() => ({}));
    if (r.status === 409) { status("This drawing was changed elsewhere meanwhile. Close and open it again.", "error"); return; }
    if (!r.ok) { status(data.error || "save failed", "error"); return; }
    base = data.hash;
    initialVersion = lib.getSceneVersion(api.getSceneElementsIncludingDeleted());
    modal.dataset.saved = data.removed ? "removed" : data.hash;
    close();
    if (opts.onSaved) opts.onSaved(data);
  }

  function onKey(e) {
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "s") { e.preventDefault(); e.stopPropagation(); save(); }
    else if (e.key === "Escape" && !document.querySelector(".excalidraw .popover, .excalidraw .Modal")) { e.stopPropagation(); cancel(); }
  }
  document.addEventListener("keydown", onKey, true);
  modal.querySelector('[data-act="save"]').onclick = save;
  modal.querySelector('[data-act="cancel"]').onclick = cancel;

  try {
    const [lib, img, ann] = await Promise.all([
      loadExcalidraw(), imageData(image),
      fetch(sq("/api/annotation?image=" + encodeURIComponent(image))).then((r) => r.json()),
    ]);
    if (closing) return finished;
    if (ann.error) throw new Error(ann.error);
    base = ann.hash || "";
    modal.slideW = img.width;
    modal.slideH = img.height;
    const saved = ann.scene && Array.isArray(ann.scene.elements) ? ann.scene.elements.filter((e) => e.id !== BG) : [];
    const bg = { type: "image", id: BG, x: 0, y: 0, width: img.width, height: img.height, fileId: "slide",
      status: "saved", locked: true, scale: [1, 1], strokeColor: "transparent", backgroundColor: "transparent" };
    const elements = lib.restoreElements([bg, ...saved], null);
    const holder = modal.querySelector(".ann-canvas");
    holder.innerHTML = "";
    root = window.ReactDOM.createRoot(holder);
    root.render(window.React.createElement(lib.Excalidraw, {
      initialData: {
        elements,
        appState: { viewBackgroundColor: "#ffffff", currentItemStrokeColor: "#e03131", currentItemFontFamily: 2,
          currentItemStrokeWidth: 2, currentItemRoughness: 0 },
        files: { slide: { id: "slide", dataURL: img.dataURL, mimeType: img.mimeType, created: Date.now() } },
        scrollToContent: true,
      },
      theme: opts.dark ? "dark" : "light",
      langCode: "en",
      UIOptions: { canvasActions: { loadScene: false, export: false, saveAsImage: false, saveToActiveFile: false,
        clearCanvas: false, toggleTheme: false } },
      excalidrawAPI: (a) => {
        if (!a || api) return;
        api = a;
        modal.api = a; // for tests and tooling (not a global)
        setTimeout(() => {
          a.setActiveTool({ type: "freedraw" });
          a.scrollToContent(undefined, { fitToContent: true });
          initialVersion = lib.getSceneVersion(a.getSceneElementsIncludingDeleted());
          modal.dataset.ready = "1";
        }, 0);
      },
    }));
  } catch (e) {
    status(e.message, "error");
    modal.dataset.error = e.message;
  }
  return finished;
}

/**
 * renderDrawing(container, path) -> true if drawn. Shows an Obsidian-Excalidraw file
 * (*.excalidraw.md) as a drawing (read only; editing those stays in Obsidian).
 */
export async function renderDrawing(container, path) {
  const [lib, d] = await Promise.all([
    loadExcalidraw(),
    fetch(sq("/api/drawing?path=" + encodeURIComponent(path))).then((r) => r.json()),
  ]);
  if (!d.scene) {
    container.innerHTML = `<p class="soft">Drawing not shown: ${esc(d.error || "no drawing data")}.</p>`;
    return false;
  }
  const files = {};
  for (const [id, p] of Object.entries(d.files || {})) {
    if (!p) continue;
    try {
      const im = await imageData(p);
      files[id] = { id, dataURL: im.dataURL, mimeType: im.mimeType, created: Date.now() };
    } catch { /* a missing image shows as an empty frame */ }
  }
  const svg = await lib.exportToSvg({
    elements: lib.restoreElements(d.scene.elements, null), files, exportPadding: 16,
    appState: { exportBackground: true, viewBackgroundColor: d.scene.appState.viewBackgroundColor, exportWithDarkMode: false },
  });
  fixFonts(svg, true);
  svg.classList.add("drawing-svg");
  container.replaceChildren(svg);
  return true;
}
