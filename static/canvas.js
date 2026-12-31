// Canvas view (M10): one Obsidian .canvas per presentation, slides as
// image nodes, the user's text and picture boxes free on it. Each box is linked to a slide by
// one rule (arrow > overlap > nearest; ties: earlier slide), computed here live while
// dragging and by the server (src/canvas.rs) on every save - the server's result is
// stored in the file. Desktop: pan/zoom, drag, resize, new text boxes, pictures, arrows,
// saved on every drop (hash-checked: a canvas changed elsewhere is never overwritten).
// Phone: every slide with its boxes underneath (reading order), read only.
"use strict";
import * as Ink from "./ink.js";

// ---- the link rule (same as src/canvas.rs) --------------------------------------
const SLIDE_FILE = /^(.+)-p(\d{3,})\.png$/i;
const PAGE_FILE = /^page[_-]?(\d{1,4})\.(?:png|webp|jpe?g)$/i;   // PDF2Image: <deck>/page_N.webp -> <deck>.pdf
const BOX_TYPES = new Set(["text", "file", "link"]);
const round4 = (v) => Math.round(v * 1e4) / 1e4;
const explicit = (n) => n.type === "file" && n.notesApp && typeof n.notesApp === "object"
  && n.notesApp.role === "slide" && Number.isInteger(n.notesApp.page);
// slides are found by file name only when no node is marked as a slide (see canvas.rs by_name)
export const byName = (c) => !c.nodes.some(explicit);
export function slideMeta(n, names = true) {
  if (n.type !== "file" || typeof n.file !== "string") return null;
  if (explicit(n)) return n.notesApp;
  if (!names) return null;
  const name = n.file.split("/").pop();
  const folder = n.file.includes("/") ? n.file.slice(0, n.file.lastIndexOf("/") + 1) : "";
  const m = SLIDE_FILE.exec(name);
  if (m) return { role: "slide", pdf: folder + m[1] + ".pdf", page: parseInt(m[2], 10) };
  const q = PAGE_FILE.exec(name);
  if (q && folder) return { role: "slide", pdf: folder.slice(0, -1) + ".pdf", page: parseInt(q[1], 10) };
  return null;
}
export function slidesOf(c) {
  const names = byName(c);
  return c.nodes.filter((n) => slideMeta(n, names))
    .sort((a, b) => (slideMeta(a).page - slideMeta(b).page) || (a.y - b.y) || (a.x - b.x));
}
// the drawing layer (src/ink.rs): a file node showing "<canvas>.ink.svg" - not a box
export const isNoteBox = (n) => n.type === "file" && typeof n.file === "string" && /\.md$/i.test(n.file)
  && n.notesApp && typeof n.notesApp === "object" && n.notesApp.role === "note";
export const isInkNode = (n) => n.type === "file" && typeof n.file === "string" && /\.ink\.svg$/i.test(n.file);
export const isBox = (n, names = true) => BOX_TYPES.has(n.type) && !slideMeta(n, names === true) && !isInkNode(n);
const boxIn = (c) => { const names = byName(c); return (n) => isBox(n, names); };
const rectDist = (px, py, x, y, w, h) => Math.hypot(Math.max(x - px, 0, px - (x + w)), Math.max(y - py, 0, py - (y + h)));
const overlap = (a, b) => Math.max(Math.min(a.x + a.width, b.x + b.width) - Math.max(a.x, b.x), 0)
  * Math.max(Math.min(a.y + a.height, b.y + b.height) - Math.max(a.y, b.y), 0);
const SIDE_MID = { top: [0.5, 0], bottom: [0.5, 1], left: [0, 0.5], right: [1, 0.5] };
// blank "Extra" pages (canvas.rs extras_of) and "General" boxes (is_general)
export const isExtra = (n) => n.type === "group" && n.notesApp && n.notesApp.role === "extra" && Number.isInteger(n.notesApp.n);
export const extrasOf = (c) => c.nodes.filter(isExtra).sort((a, b) => (a.notesApp.n - b.notesApp.n) || (a.y - b.y));
export const isGeneral = (n) => !!(n.notesApp && n.notesApp.general === true);
export const targetsOf = (c) => slidesOf(c).concat(extrasOf(c));
export function linkFor(box, slides, edges) {
  if (!slides.length || isGeneral(box)) return null;
  const byId = new Map(slides.map((s) => [s.id, s]));
  let s = null, how = null, rx, ry;
  for (const e of edges) {
    if (e.fromNode === box.id && byId.has(e.toNode)) {
      s = byId.get(e.toNode); how = "arrow";
      const at = e.notesApp && e.notesApp.at;
      if (at && Number.isFinite(at.x) && Number.isFinite(at.y)) { rx = round4(at.x); ry = round4(at.y); }
      else [rx, ry] = SIDE_MID[e.toSide] || [0.5, 0.5];
      break;
    }
  }
  if (!s) {
    const cx = box.x + box.width / 2, cy = box.y + box.height / 2;
    let best = slides[0], bestA = overlap(box, best);
    for (const t of slides.slice(1)) { const a = overlap(box, t); if (a > bestA) { best = t; bestA = a; } }
    if (bestA > 0) { s = best; how = "overlap"; } else {
      let d = Infinity;
      for (const t of slides) { const dt = rectDist(cx, cy, t.x, t.y, t.width, t.height); if (dt < d) { d = dt; s = t; } }
      how = "nearest";
    }
    rx = round4((cx - s.x) / s.width); ry = round4((cy - s.y) / s.height);
  }
  if (s.type === "group") return { slide: null, slideNode: s.id, page: null, x: rx, y: ry, tag: "Extra " + s.notesApp.n, by: how, extra: s.notesApp.n };
  const page = slideMeta(s).page;
  return { slide: s.file, slideNode: s.id, page, x: rx, y: ry, tag: "Slide " + page, by: how };
}

// ---- view -------------------------------------------------------------------------------
const HOW = { arrow: "arrow → exact", overlap: "on the slide", nearest: "beside it" };
let S = null;           // state of the open canvas
let ctx = null;         // helpers from app.js

export function current() { return S; }
export function leave() {
  if (!S) return true;
  document.removeEventListener("keydown", onKey);
  document.removeEventListener("keyup", onKeyUp);
  document.removeEventListener("paste", onPaste);
  window.removeEventListener("resize", onResize);
  if (S.editing && document.activeElement && document.activeElement.classList.contains("cv-edit")) document.activeElement.blur();
  const me = S;
  S = null;
  finishLater(me);   // what is not on the server yet is sent, or stays in this browser
  return true;
}

export async function showCanvas(context, path, boxId) {
  ctx = context;
  leave();
  await pending.get(draftKey(path));      // the same canvas, just left: its last save first
  const { view, esc } = ctx;
  delete view.dataset.notesCopied;
  view.className = "canvas-view";
  view.innerHTML = '<p class="empty-state">Loading…</p>';
  let data;
  try { data = await ctx.api("/api/canvas?path=" + encodeURIComponent(path)); } catch (e) {
    view.className = "";
    view.innerHTML = `<p class="empty-state error">Cannot open ${esc(path)}: ${esc(e.message)}</p>`;
    return;
  }
  S = { path: data.path, zoom: 1, pan: { x: 40, y: 24 }, sel: null, selEdge: null, status: "", timer: null,
    saving: false, dirty: false, conflict: null, editing: null, arrowMode: false,
    drawMode: false, inkUndo: [], inkRedo: [], inkSel: new Set(), inkDirty: false, gesture: null, touches: new Map(), penDown: null,
    hlMode: false, hlSel: null, slideText: new Map() };
  loadDrawPrefs();
  take(data);
  const restored = restoreDraft(data);
  document.title = data.title + " · " + (ctx.spaceName() || "Lectaria");
  build();
  document.addEventListener("keydown", onKey);
  document.addEventListener("keyup", onKeyUp);
  document.addEventListener("paste", onPaste);
  window.addEventListener("resize", onResize);
  if (ctx.narrow()) { if (boxId) scrollListTo(boxId); } else if (boxId && nodeById(boxId)) focusBox(boxId);
  else if (!restoreView()) fit(false);   // the zoom/position last used for this canvas (this browser)
  S.viewReady = true;
  view.dataset.ready = "canvas";
  if (restored === "conflict") showConflict(data);
  else if (restored) { changed(); clearTimeout(S.timer); await save(); }
  if (S && S.writable) { if (!S.dirty) autoCopyNotes(); ensureSlideText(); }
}

function take(data) {
  S.hash = data.hash; S.canvas = data.canvas; S.html = data.html || {}; S.files = data.files || {};
  S.presentation = data.presentation; S.note = data.note || null; S.writable = !!data.writable && !ctx.space; S.title = data.title;
  if (!Array.isArray(S.canvas.nodes)) S.canvas.nodes = [];
  if (!Array.isArray(S.canvas.edges)) S.canvas.edges = [];
  const ink = data.ink || { items: [], hash: "", path: null, node: null };
  S.ink = { items: ink.items || [], hash: ink.hash || "", path: ink.path, node: ink.node, foreign: !!ink.foreign };
  S.inkDirty = false;
  if (S.inkSel) S.inkSel.clear();
}
const nodeById = (id) => S.canvas.nodes.find((n) => n.id === id);
const fileUrl = (p) => ctx.sq("/api/file?path=" + encodeURIComponent(p));

function build() {
  const { view, esc } = ctx;
  const folder = S.path.includes("/") ? S.path.slice(0, S.path.lastIndexOf("/")) : "";
  const slides = slidesOf(S.canvas).length, boxes = S.canvas.nodes.filter(boxIn(S.canvas)).length;
  const items = [S.presentation && S.presentation.note
    ? '<button type="button" data-act="copy-notes" role="menuitem" title="Put the text written under each slide in the note into a box beside that slide (the note is not changed)">Copy slide notes into boxes</button>' : "",
  ctx.rename ? `<button type="button" data-act="rename" role="menuitem">Rename or move${S.note ? " (canvas and note)" : ""} <small>F2</small></button>` : ""].join("");
  const more = S.writable && items
    ? `<span class="menu"><button type="button" class="btn round" aria-haspopup="true" aria-expanded="false" aria-label="More for this canvas" title="More for this canvas">…</button>
        <div class="menu-pop" role="menu" hidden>${items}</div></span>` : "";
  const tools = S.writable ? `<span class="cv-tools"><span class="cv-btns">
      <button type="button" data-act="text" title="New text box (or double-click on the canvas)">Text</button>
      <button type="button" data-act="picture" title="Add a picture (or paste one with Ctrl+V)">Picture</button>
      <button type="button" data-act="page" title="Add a blank page at the end of the slide column (Extra 1, 2 …) to write and draw on">+ Page</button>
      <button type="button" data-act="arrow" title="${PIN_HINT} (or Alt+drag the box to the spot)">${PIN_ICON}Pin to slide</button>
      <button type="button" data-act="highlight" aria-pressed="false" title="${HL_HINT}">${HL_ICON}Highlight</button>
      <button type="button" data-act="draw" aria-pressed="false" ${S.ink.foreign ? `disabled title="${esc(S.ink.path)} was not made by Lectaria, so it is not changed here"` : 'title="Draw: pen, highlighter, eraser, lasso and shapes (mouse, finger or pencil)"'}>${DRAW_ICON}Draw</button>
      <button type="button" data-act="fit" title="Fit everything (0)">Fit</button></span>
      <span class="cv-right"><span class="zoom"></span><span class="cv-status" aria-live="polite"></span>${more}</span></span>`
    : `<span class="cv-tools"><span class="cv-btns"><button type="button" data-act="fit" title="Fit everything (0)">Fit</button></span><span class="cv-right"><span class="zoom"></span></span></span>`;
  const note = S.note;
  const noteView = note ? `<a class="cv-noteview" href="${esc(ctx.noteHref(note))}?view=note" title="Show the note ${esc(note)} as text">Note view</a>` : "";
  view.innerHTML = `<div class="cv-bar">${ctx.barStart ? ctx.barStart() : ""}<span class="crumbs"><b title="${esc(folder ? folder + "/" : "")}${esc(S.title)}" data-slides="${slides}" data-boxes="${boxes}">${esc(S.title)}</b>${noteView}</span>${tools}</div>
    ${S.writable ? drawBar() : ""}
    <div class="cv-conflict banner warn" hidden></div>
    <div class="cv-area" tabindex="0"><div class="cv-world"><svg class="cv-links" width="1" height="1"></svg>
      <svg class="cv-ink" width="1" height="1"><g class="ink-items" fill="none" stroke-linecap="round" stroke-linejoin="round"></g>
        <g class="ink-live" fill="none" stroke-linecap="round" stroke-linejoin="round"></g><g class="ink-ui"></g></svg></div>
      <div class="cv-hint" hidden></div><div class="cv-empty-hint" hidden>Double-click empty space to add text</div></div>
    <div class="cv-list"></div>
    <input type="file" class="cv-file" accept="image/png,image/jpeg,image/webp" hidden>`;
  S.area = view.querySelector(".cv-area");
  S.world = view.querySelector(".cv-world");
  S.svg = view.querySelector(".cv-links");
  S.hint = view.querySelector(".cv-hint");
  S.inkG = view.querySelector(".cv-ink .ink-items"); S.liveG = view.querySelector(".cv-ink .ink-live"); S.uiG = view.querySelector(".cv-ink .ink-ui");
  view.querySelector(".cv-bar").onclick = (e) => { const b = e.target.closest("button[data-act]"); if (b) act(b.dataset.act); };
  const db = view.querySelector(".cv-drawbar");
  if (db) db.onclick = onDrawBar;
  view.querySelector(".cv-file").onchange = (e) => { const f = e.target.files[0]; e.target.value = ""; if (f) addPicture(f); };
  renderNodes();
  renderInk();
  renderList();
  renderPanel();
  setStatus(S.status || "");
  if (S.drawMode) setDrawMode(true);
  if (S.hlMode) setHlMode(true);
  renderHls();
  if (S.writable) initEditing();
  else initPanOnly();
  applyTransform();
}

function act(a) {
  if (a === "fit") return fit(true);
  if (a === "text") return newTextBox(centre());
  if (a === "picture") return S.area.parentElement.querySelector(".cv-file").click();
  if (a === "arrow") {
    if (S.drawMode) setDrawMode(false);
    if (S.hlMode) setHlMode(false);
    S.arrowMode = !S.arrowMode; ctx.view.querySelector('[data-act="arrow"]').classList.toggle("on", S.arrowMode);
    S.area.classList.toggle("arrow-mode", S.arrowMode);
    showPinHint(S.arrowMode);
    return;
  }
  if (a === "draw") return setDrawMode(!S.drawMode);
  if (a === "highlight") return setHlMode(!S.hlMode);
  if (a === "copy-notes") return copyNotes();
  if (a === "page") return addBlankPage();
  if (a === "rename" && ctx.rename) {
    if (S.dirty || S.saving) { ctx.toast("Saving first, try again in a moment"); return; }
    return ctx.rename(S.path);
  }
}

// ---- rendering ---------------------------------------------------------------------------
function renderNodes() {
  const { esc } = ctx;
  S.world.querySelectorAll(".cv-node").forEach((el) => el.remove());
  const frag = document.createDocumentFragment();
  // groups first (behind), then slides, then boxes
  const names = byName(S.canvas);
  const order = (n) => (n.type === "group" ? 0 : slideMeta(n, names) ? 1 : 2);
  for (const n of [...S.canvas.nodes].sort((a, b) => order(a) - order(b))) {
    if (isInkNode(n) && n.id === S.ink.node && !S.ink.foreign) continue;   // drawn in the ink layer (renderInk)
    const el = document.createElement("div");
    el.dataset.id = n.id;
    const meta = slideMeta(n, names);
    el.className = "cv-node " + (n.type === "group" ? (isExtra(n) ? "group extra" : "group") : meta ? "slide" : "box " + n.type);
    if (n.color) { el.dataset.color = n.color; if (/^#[0-9a-f]{6}$/i.test(n.color)) el.style.setProperty("--c", n.color); }
    place(el, n);
    const f = S.files[n.id] || {};
    if (n.type === "group") el.innerHTML = n.label ? `<span class="cv-glabel">${esc(n.label)}</span>` : "";
    else if (meta) {
      el.innerHTML = (f.exists ? `<img src="${esc(fileUrl(n.file))}" alt="Slide ${meta.page}" loading="lazy" draggable="false">`
        : `<span class="cv-missing">missing: ${esc(n.file)}</span>`)
        + (f.overlay ? `<img class="overlay" src="${esc(fileUrl(n.file + ".excalidraw.svg"))}" alt="" draggable="false">` : "")
        + `<span class="cv-hls">${hlSpans(n)}</span><span class="cv-pno">${meta.page}</span>`;
    } else el.innerHTML = boxInner(n) + '<span class="cv-tag"></span>' + (S.writable ? '<span class="cv-resize" title="Resize"></span>' : "");
    frag.appendChild(el);
  }
  S.world.appendChild(frag);
  refreshLinks();
}
function boxInner(n) {
  const { esc } = ctx;
  if (n.type === "text") return `<div class="cv-text">${S.html[n.id] !== undefined ? S.html[n.id] : `<p>${esc(n.text || "")}</p>`}</div>`;
  if (n.type === "link") {
    const ok = /^https?:\/\//i.test(n.url || "");
    return `<div class="cv-text">${ok ? `<a href="${esc(n.url)}" target="_blank" rel="noopener noreferrer">${esc(n.url)}</a>` : esc(n.url || "")}</div>`;
  }
  const f = S.files[n.id] || {};
  if (isNoteBox(n)) {     // the note itself (a note canvas): rendered live, edited in the editor
    const href = ctx.noteHref(n.file);
    return `<div class="cv-text cv-notebox"><div class="cv-notehead"><a href="${esc(href)}?view=note" title="${esc(n.file)}">${esc(n.file.split("/").pop().replace(/\.md$/i, ""))}</a>`
      + (S.writable ? `<a class="cv-noteedit" href="${esc(href)}?view=note&amp;edit=1" title="Edit the note's text in the editor">Edit text</a>` : "")
      + `</div><article class="note">${S.html[n.id] !== undefined ? S.html[n.id] : (f.exists ? "" : `missing: ${esc(n.file)}`)}</article></div>`;
  }
  if (S.preview && S.preview[n.id]) return `<img src="${esc(S.preview[n.id])}" alt="${esc(n.file.split("/").pop())}" draggable="false">`;
  if (f.exists && f.image) return `<img src="${esc(fileUrl(n.file))}" alt="${esc(n.file.split("/").pop())}" loading="lazy" draggable="false">`;
  const href = n.file.toLowerCase().endsWith(".md") ? ctx.noteHref(n.file) : (f.exists ? fileUrl(n.file) : "");
  return `<div class="cv-text cv-filebox">${href ? `<a href="${esc(href)}">${esc(n.file.split("/").pop())}</a>` : `missing: ${esc(n.file)}`}</div>`;
}
function place(el, n) {
  el.style.left = n.x + "px"; el.style.top = n.y + "px";
  el.style.width = n.width + "px"; el.style.height = n.height + "px";
}
const elOf = (id) => S.world.querySelector(`.cv-node[data-id="${CSS.escape(id)}"]`);

// tags + link lines + arrows, from the CURRENT geometry (live while dragging)
function refreshLinks(dragId) {
  placeBoxBar();
  const slides = targetsOf(S.canvas), edges = S.canvas.edges, box = boxIn(S.canvas);
  // no text or picture boxes yet: say how to start (gone with the first box)
  const eh = S.area && S.area.querySelector(".cv-empty-hint");
  if (eh) { eh.hidden = !S.writable || S.canvas.nodes.some((n) => box(n) && !isNoteBox(n));
    eh.textContent = S.canvas.nodes.some(isNoteBox) ? "Double-click the free space to add text, or Draw" : "Double-click empty space to add text"; eh.classList.toggle("center", !S.canvas.nodes.length); }
  const lines = [];
  for (const n of S.canvas.nodes) {
    if (!box(n)) continue;
    const L = linkFor(n, slides, edges);
    const el = elOf(n.id);
    const tag = el && el.querySelector(".cv-tag");
    if (tag) {
      tag.textContent = L ? L.tag : isGeneral(n) ? "General" : "";
      tag.className = "cv-tag" + (L ? " by-" + L.by : isGeneral(n) ? " general" : "");
      tag.title = L ? `${L.tag} · ${HOW[L.by]} · x ${L.x.toFixed(2)} y ${L.y.toFixed(2)}` + (n.notesApp && n.notesApp.near ? ` · near “${n.notesApp.near}”` : "") : "";
      tag.hidden = !L && !isGeneral(n);
    }
    if (!L || L.by === "arrow") continue;
    const s = slides.find((t) => t.id === L.slideNode);
    const ax = s.x + Math.min(Math.max(L.x, 0), 1) * s.width, ay = s.y + Math.min(Math.max(L.y, 0), 1) * s.height;
    const cx = n.x + n.width / 2, cy = n.y + n.height / 2;
    const cls = n.id === S.sel || n.id === dragId ? "lk sel" : "lk";
    lines.push(`<line class="${cls}" x1="${cx}" y1="${cy}" x2="${ax}" y2="${ay}"/><circle class="anc" cx="${ax}" cy="${ay}" r="5"/>`);
  }
  for (const e of edges) {
    const a = nodeById(e.fromNode), b = nodeById(e.toNode);
    if (!a || !b) continue;
    const at = e.notesApp && e.notesApp.at;
    const [x1, y1] = sidePoint(a, e.fromSide, b);
    let x2, y2;
    if (slides.includes(b) && at && Number.isFinite(at.x)) { x2 = b.x + at.x * b.width; y2 = b.y + at.y * b.height; }
    else [x2, y2] = sidePoint(b, e.toSide, a);
    const head = e.toEnd === "none" ? "" : ' marker-end="url(#cv-head)"';
    lines.push(`<line class="edge${e.id === S.selEdge ? " sel" : ""}" data-edge="${ctx.esc(e.id)}" x1="${x1}" y1="${y1}" x2="${x2}" y2="${y2}"${head}/>`
      + `<line class="edge-hit" data-edge="${ctx.esc(e.id)}" x1="${x1}" y1="${y1}" x2="${x2}" y2="${y2}"/>`
      + (e.label ? `<text class="elabel" x="${(x1 + x2) / 2}" y="${(y1 + y2) / 2}">${ctx.esc(e.label)}</text>` : ""));
  }
  S.svg.innerHTML = '<defs><marker id="cv-head" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="8" markerHeight="8" orient="auto-start-reverse"><path d="M0,0 L10,5 L0,10 z"/></marker></defs>' + lines.join("");
}
function sidePoint(n, side, other) {
  if (!SIDE_MID[side]) {   // no side: the side facing the other node
    const dx = (other.x + other.width / 2) - (n.x + n.width / 2), dy = (other.y + other.height / 2) - (n.y + n.height / 2);
    side = Math.abs(dx) * n.height > Math.abs(dy) * n.width ? (dx > 0 ? "right" : "left") : (dy > 0 ? "bottom" : "top");
  }
  const [fx, fy] = SIDE_MID[side];
  return [n.x + fx * n.width, n.y + fy * n.height];
}

// reading order: every slide, then its boxes (phone + side panel)
function grouped() {
  const slides = targetsOf(S.canvas), edges = S.canvas.edges, box = boxIn(S.canvas);
  const by = new Map(slides.map((s) => [s.id, []])), loose = [], general = [];
  for (const n of S.canvas.nodes) {
    if (!box(n)) continue;
    const L = linkFor(n, slides, edges);
    (L ? by.get(L.slideNode) : isGeneral(n) ? general : loose).push({ n, L });
  }
  for (const list of [...by.values(), loose, general]) list.sort((a, b) => (a.n.y - b.n.y) || (a.n.x - b.n.x));
  return { slides, by, loose, general };
}
const pageName = (s) => (isExtra(s) ? "Extra " + s.notesApp.n : "Slide " + slideMeta(s).page);
function renderList() {
  const { esc } = ctx;
  const box = ctx.view.querySelector(".cv-list");
  const { slides, by, loose, general } = grouped();
  const card = ({ n, L }) => `<div class="cv-card${n.color ? " c" + esc(n.color) : ""}" data-id="${esc(n.id)}">${boxInner(n)}`
    + (L ? `<div class="cv-meta"><span class="cv-tag by-${L.by}">${L.tag}</span> ${HOW[L.by]}</div>` : isGeneral(n) ? '<div class="cv-meta"><span class="cv-tag general">General</span></div>' : "") + "</div>";
  box.innerHTML = (general.length ? `<section class="cv-pslide general"><div class="cv-ghead">General</div>${general.map(card).join("")}</section>` : "") + slides.map((s) => {
    if (isExtra(s)) return `<section class="cv-pslide extra" data-slide="${esc(s.id)}"><div class="cv-pimg cv-blank">${slideInk(s)}<span class="cv-pno">${esc(pageName(s))}</span></div>${by.get(s.id).map(card).join("")}</section>`;
    const f = S.files[s.id] || {}, page = slideMeta(s).page;
    return `<section class="cv-pslide" data-slide="${esc(s.id)}"><div class="cv-pimg">${f.exists ? `<img src="${esc(fileUrl(s.file))}" alt="Slide ${page}" loading="lazy">` : `<span class="cv-missing">missing: ${esc(s.file)}</span>`}`
      + `${f.overlay ? `<img class="overlay" src="${esc(fileUrl(s.file + ".excalidraw.svg"))}" alt="">` : ""}${slideInk(s)}<span class="cv-hls">${hlSpans(s)}</span><span class="cv-pno">${page}</span></div>`
      + by.get(s.id).map(card).join("") + "</section>";
  }).join("") + (loose.length ? `<section class="cv-pslide loose">${loose.map(card).join("")}</section>` : "")
    || '<p class="empty-state">This canvas is empty.</p>';
}
// phone: the ink that lies on a slide, drawn over it (cut at the slide's edges)
function slideInk(s) {
  const items = S.ink.foreign ? [] : S.ink.items.filter((it) => { const b = Ink.bounds([it]);
    return b && b.x < s.x + s.width && b.x + b.w > s.x && b.y < s.y + s.height && b.y + b.h > s.y; });
  return items.length ? `<svg class="overlay ink" viewBox="${s.x} ${s.y} ${s.width} ${s.height}" preserveAspectRatio="none"><g fill="none" stroke-linecap="round" stroke-linejoin="round">${Ink.svgBody(items)}</g></svg>` : "";
}
// box text for one line in the side panel: Markdown marks and [[link|alias]] brackets dropped
const plain = (t) => t.replace(/!?\[\[([^\]|]+)(?:\|([^\]]+))?\]\]/g, (m, a, b) => b || a)
  .replace(/(\*\*|__|\*|_|`|~~|==)(?=\S)(.+?)\1/g, "$2").replace(/^#+\s*/gm, "").replace(/\s+/g, " ").trim();
function renderPanel() {
  const { esc } = ctx;
  const panel = document.getElementById("cv-boxes");
  if (!panel) return;
  const { slides, by, loose, general } = grouped();
  const item = ({ n, L }) => {
    const label = n.type === "text" ? plain(n.text || "").slice(0, 90) || "(empty)"
      : isNoteBox(n) ? "Note: " + n.file.split("/").pop().replace(/\.md$/i, "") : n.type === "file" ? "🖼 " + n.file.split("/").pop() : n.url || "";
    const near = n.notesApp && n.notesApp.near;
    return `<li><a href="#" data-id="${esc(n.id)}"${n.id === S.sel ? ' class="sel"' : ""}>${esc(label)}`
      + (L ? `<small><span class="cv-tag by-${L.by}">${L.tag}</span> ${HOW[L.by]}${near ? ` · near „${esc(near)}“` : ""}</small>` : "") + "</a></li>";
  };
  const parts = slides.filter((s) => by.get(s.id).length).map((s) =>
    `<div class="panel-sub">${esc(pageName(s))}</div><ul class="cv-boxlist">${by.get(s.id).map(item).join("")}</ul>`);
  if (general.length) parts.unshift(`<div class="panel-sub">General</div><ul class="cv-boxlist">${general.map(item).join("")}</ul>`);
  const hls = slidesOf(S.canvas).flatMap((s) => hlOf(s).map((h) => ({ s, h })));
  if (hls.length) parts.unshift(`<div class="panel-sub">Highlights (${hls.length})</div><ul class="cv-boxlist cv-hllist">${hls.map(({ s, h }) =>
    `<li><a href="#" data-hls="${esc(s.id)}" data-hl="${esc(h.id)}"${S.hlSel && S.hlSel.id === h.id ? ' class="sel"' : ""}><mark>${esc(h.t || "(no text known for this slide)")}</mark>`
    + `<small><span class="cv-tag">Slide ${slideMeta(s).page}</span></small></a></li>`).join("")}</ul>`);
  if (loose.length) parts.push(`<div class="panel-sub">${slides.length ? "No slide" : "Boxes"}</div><ul class="cv-boxlist">${loose.map(item).join("")}</ul>`);
  panel.innerHTML = parts.join("") || '<p class="cv-empty">No boxes yet.' + (S.writable ? " Double-click the canvas to add one." : "") + "</p>";
  panel.onclick = (e) => {
    const h = e.target.closest("a[data-hl]");
    if (h) { e.preventDefault(); focusHl(h.dataset.hls, h.dataset.hl); return; }
    const a = e.target.closest("a[data-id]"); if (a) { e.preventDefault(); focusBox(a.dataset.id); }
  };
}
function scrollListTo(id) {
  const el = ctx.view.querySelector(`.cv-card[data-id="${CSS.escape(id)}"]`);
  if (el) { el.classList.add("sel"); el.scrollIntoView({ block: "center" }); }
}

// ---- pan / zoom ---------------------------------------------------------------------------
const viewKey = () => "canvas.view:" + (ctx.space || "") + ":" + S.path;
function rememberView() {
  clearTimeout(rememberView.t);
  const me = S;
  rememberView.t = setTimeout(() => {
    if (S !== me) return;
    try { localStorage.setItem(viewKey(), JSON.stringify({ zoom: S.zoom, x: S.pan.x, y: S.pan.y })); } catch { /* private mode */ }
  }, 400);
}
function restoreView() {
  try {
    const v = JSON.parse(localStorage.getItem(viewKey()) || "null");
    if (v && Number.isFinite(v.zoom) && Number.isFinite(v.x) && Number.isFinite(v.y)) {
      S.zoom = Math.min(2.5, Math.max(0.05, v.zoom)); S.pan = { x: v.x, y: v.y }; applyTransform(); return true;
    }
  } catch { /* none or unreadable */ }
  return false;
}
function applyTransform() {
  S.world.style.transform = `translate(${S.pan.x}px, ${S.pan.y}px) scale(${S.zoom})`;
  placeBoxBar();
  if (S.viewReady) rememberView();
  const z = ctx.view.querySelector(".zoom");
  if (z) z.textContent = Math.round(S.zoom * 100) + " %";
}
function bbox(nodes) {
  if (!nodes.length) return { x: 0, y: 0, w: 800, h: 450 };
  const x = Math.min(...nodes.map((n) => n.x)), y = Math.min(...nodes.map((n) => n.y));
  const X = Math.max(...nodes.map((n) => n.x + n.width)), Y = Math.max(...nodes.map((n) => n.y + n.height));
  return { x, y, w: X - x, h: Y - y };
}
function fit(all = true) {
  // Fit (0): everything. First view (all = false): the width of the content, from the top
  // (a presentation is a tall column; its text must stay readable).
  const r = S.area.getBoundingClientRect(), b = bbox(S.canvas.nodes);
  // a note canvas (note box, no slides), first view: the note readable at the left from the top,
  // the free space right of it in view for writing and drawing
  const nb = S.canvas.nodes.find(isNoteBox);
  if (nb && !all && !slidesOf(S.canvas).length) {
    S.zoom = Math.max(0.3, Math.min(1, (r.width * 0.6) / nb.width));
    S.pan = { x: 24 - nb.x * S.zoom, y: 24 - nb.y * S.zoom };
    return applyTransform();
  }
  const zw = (r.width - 48) / b.w, zh = (r.height - 48) / b.h;
  S.zoom = Math.max(0.05, Math.min(all ? Math.min(zw, zh) : zw, 1));
  const top = b.h * S.zoom > r.height - 48;
  S.pan = { x: (r.width - b.w * S.zoom) / 2 - b.x * S.zoom,
    y: top ? 24 - b.y * S.zoom : (r.height - b.h * S.zoom) / 2 - b.y * S.zoom };
  applyTransform();
}
function focusBox(id) {
  const n = nodeById(id);
  if (!n) return;
  const r = S.area.getBoundingClientRect();
  S.zoom = Math.min(1, Math.max(S.zoom, 0.6));
  S.pan = { x: r.width / 2 - (n.x + n.width / 2) * S.zoom, y: r.height / 2 - (n.y + n.height / 2) * S.zoom };
  applyTransform();
  select(id);
}
function zoomAt(f, sx, sy) {
  const z = Math.min(2.5, Math.max(0.05, S.zoom * f));
  S.pan.x = sx - (sx - S.pan.x) * (z / S.zoom);
  S.pan.y = sy - (sy - S.pan.y) * (z / S.zoom);
  S.zoom = z;
  applyTransform();
}
const toWorld = (cx, cy) => { const r = S.area.getBoundingClientRect(); return { x: (cx - r.left - S.pan.x) / S.zoom, y: (cy - r.top - S.pan.y) / S.zoom }; };
function centre() { const r = S.area.getBoundingClientRect(); return toWorld(r.left + r.width / 2, r.top + r.height / 2); }
function onResize() { if (S && S.area) applyTransform(); }

function initPanOnly() {
  S.area.addEventListener("wheel", onWheel, { passive: false });
  S.area.addEventListener("pointerdown", (e) => {
    if (e.button !== 0 && e.button !== 1) return;
    if (e.target.closest("a")) return;
    const box = e.target.closest(".cv-node.box");
    if (box) select(box.dataset.id);
    startPan(e);
  });
}
function onWheel(e) {
  e.preventDefault();
  const r = S.area.getBoundingClientRect();
  if (e.ctrlKey || e.metaKey) zoomAt(Math.exp(-e.deltaY * 0.0015), e.clientX - r.left, e.clientY - r.top);
  else { S.pan.x -= e.deltaX; S.pan.y -= e.deltaY; applyTransform(); }
}
function startPan(e) {
  const sx = e.clientX, sy = e.clientY, p0 = { ...S.pan };
  S.area.setPointerCapture(e.pointerId);
  S.area.classList.add("panning");
  const move = (ev) => { S.pan.x = p0.x + ev.clientX - sx; S.pan.y = p0.y + ev.clientY - sy; applyTransform(); };
  onGesture(move, () => S.area.classList.remove("panning"));
}
function select(id, edgeId = null) {
  if (S.cropping && S.cropping !== id) endCrop();
  S.sel = id; S.selEdge = edgeId;
  S.world.querySelectorAll(".cv-node.sel").forEach((el) => el.classList.remove("sel"));
  if (id) { const el = elOf(id); if (el) el.classList.add("sel"); }
  refreshLinks();
  renderPanel();
}

// ---- box bar: "General" for any box; rotate / flip / crop / reset for pictures ----------
const isPicture = (n) => n && n.type === "file" && !isNoteBox(n) && !isInkNode(n) && (S.files[n.id] || {}).image;
function placeBoxBar() {
  if (!S || !S.area) return;
  let bar = S.area.querySelector(".cv-boxbar");
  const n = S.sel && nodeById(S.sel);
  if (!S.writable || !n || !boxIn(S.canvas)(n) || S.drawMode || ctx.narrow()) { if (bar) bar.hidden = true; return; }
  if (!bar) {
    bar = document.createElement("div");
    bar.className = "cv-boxbar";
    bar.onpointerdown = (e) => e.stopPropagation();
    bar.onclick = (e) => { const b = e.target.closest("button[data-img], button[data-general]"); if (b) boxBarAct(b); };
    S.area.appendChild(bar);
  }
  const want = (isPicture(n) ? "p" : "t") + (isGeneral(n) ? "g" : "") + (S.cropping ? "c" : "") + ((n.notesApp && n.notesApp.img) || (S.imgPending && S.imgPending.id === n.id) ? "e" : "");
  if (bar.dataset.for !== n.id || bar.dataset.want !== want) {
    bar.dataset.for = n.id; bar.dataset.want = want;
    const pic = isPicture(n) ? `<span class="sep"></span>
      <button type="button" data-img="left" title="Turn left 90°">⟲</button><button type="button" data-img="right" title="Turn right 90°">⟳</button>
      <button type="button" data-img="fh" title="Flip left-right">⇋</button><button type="button" data-img="fv" title="Flip up-down">⇵</button>
      <button type="button" data-img="crop" aria-pressed="${!!S.cropping}" title="Crop: drag a rectangle over the picture">Crop</button>
      ${(n.notesApp && n.notesApp.img) || (S.imgPending && S.imgPending.id === n.id) ? '<button type="button" data-img="reset" title="Back to the original picture">Reset</button>' : ""}` : "";
    bar.innerHTML = `<button type="button" data-general="1" aria-pressed="${isGeneral(n)}" title="Belongs to the whole lecture, not to a slide">General</button>${pic}`;
  }
  const el = elOf(n.id), ar = S.area.getBoundingClientRect();
  if (!el) { bar.hidden = true; return; }
  // the bar belongs to its box (it must not stay stuck at the edge of the view when the
  // box is panned away): hidden while the box is out of view; above the box, or inside its top
  // edge when there is no room above; never pinned to the view's edge
  const r = el.getBoundingClientRect();
  const top = r.top - ar.top, left = r.left - ar.left, bottom = r.bottom - ar.top, right = r.right - ar.left;
  bar.hidden = false;
  const bh = bar.offsetHeight, bw = bar.offsetWidth;
  const y = top - bh - 8 >= 0 ? top - bh - 8 : top + 4;
  if (bottom <= 0 || right <= 0 || left >= ar.width || y < 0 || y + bh > ar.height) {    // box (top) out of view
    bar.hidden = true; return;
  }
  bar.style.left = Math.max(left, Math.min(left + Math.max(0, r.width - bw), Math.max(4, Math.min(left, ar.width - bw - 4)))) + "px";
  bar.style.top = y + "px";
}
function boxBarAct(b) {
  const n = S.sel && nodeById(S.sel);
  if (!n) return;
  if (b.dataset.general) {
    const on = !isGeneral(n);
    n.notesApp = Object.assign({}, n.notesApp || {});
    if (on) n.notesApp.general = true; else delete n.notesApp.general;
    if (!Object.keys(n.notesApp).length) delete n.notesApp;
    // a box pinned to a slide by an arrow stays pinned in the file; General wins for its link
    refreshLinks(); renderPanel(); renderList(); changed();
    return;
  }
  const op = b.dataset.img;
  if (op === "crop") return S.cropping ? endCrop() : startCrop(n);
  editPicture(n, op);
}
// non-destructive: notesApp.img = {src, rot, fh, fv, crop} (crop 0..1 of the turned/flipped picture);
// the node shows a baked copy "<name> (bearbeitet).png" (new file, Obsidian shows it as edited);
// the original is never changed; Reset shows it again.
function nextImg(st, op, crop) {
  const c = st.crop;
  const t = { ...st, crop: c ? { ...c } : null };
  if (op === "right") { t.rot = (st.rot + 90) % 360; if (c) t.crop = { x: 1 - c.y - c.h, y: c.x, w: c.h, h: c.w }; }
  if (op === "left") { t.rot = (st.rot + 270) % 360; if (c) t.crop = { x: c.y, y: 1 - c.x - c.w, w: c.h, h: c.w }; }
  if (op === "fh") { t.fh = !st.fh; if (c) t.crop.x = 1 - c.x - c.w; }
  if (op === "fv") { t.fv = !st.fv; if (c) t.crop.y = 1 - c.y - c.h; }
  if (op === "crop") { const o = c || { x: 0, y: 0, w: 1, h: 1 };
    t.crop = { x: o.x + crop.x * o.w, y: o.y + crop.y * o.h, w: crop.w * o.w, h: crop.h * o.h }; }
  if (t.crop) for (const k of ["x", "y", "w", "h"]) t.crop[k] = round4(t.crop[k]);
  return t;
}
const loadImg = (url) => new Promise((res, rej) => { const i = new Image(); i.onload = () => res(i); i.onerror = () => rej(new Error("picture not readable")); i.src = url; });
async function bake(st) {
  const img = await loadImg(fileUrl(st.src));
  const w = img.naturalWidth, h = img.naturalHeight, turn = st.rot % 180 !== 0;
  const W = turn ? h : w, H = turn ? w : h;
  const full = document.createElement("canvas"); full.width = W; full.height = H;
  const g = full.getContext("2d");
  g.translate(W / 2, H / 2); g.scale(st.fh ? -1 : 1, st.fv ? -1 : 1); g.rotate(st.rot * Math.PI / 180);
  g.drawImage(img, -w / 2, -h / 2);
  const c = st.crop || { x: 0, y: 0, w: 1, h: 1 };
  const cx = Math.round(c.x * W), cy = Math.round(c.y * H), cw = Math.max(1, Math.round(c.w * W)), ch = Math.max(1, Math.round(c.h * H));
  const out = document.createElement("canvas"); out.width = cw; out.height = ch;
  out.getContext("2d").drawImage(full, cx, cy, cw, ch, 0, 0, cw, ch);
  return { blob: await new Promise((res) => out.toBlob(res, "image/png")), w: cw, h: ch };
}
// Clicks are batched(one stored file per finished edit, not per click):
// turn/flip show a local preview at once and are stored after a short pause (or when leaving);
// a crop is stored at once. The stored copy is REPLACED when the node already shows a copy this
// app made (its sha recorded on the node, checked by the server); otherwise a new copy is added.
const BAKE_PAUSE = 1200;
const currentImg = (n) => (S.imgPending && S.imgPending.id === n.id ? S.imgPending.st
  : (n.notesApp && n.notesApp.img) || { src: n.file, rot: 0, fh: false, fv: false, crop: null });
// clicks run one after another: a click during the previous bake starts from ITS result (a fast
// second "turn" was lost before: both started from the same state, seen in the full suite)
function editPicture(n, op, crop) {
  const me = S;
  S.imgChain = (S.imgChain || Promise.resolve()).then(() => (S === me ? editPictureNow(nodeById(n.id) || n, op, crop) : null))
    .catch((e) => setStatus(e.message || "picture edit failed", "error"));
  return S.imgChain;
}
async function editPictureNow(n, op, crop) {
  if (op === "reset") return resetPicture(n);
  const st = nextImg(currentImg(n), op, crop);
  let b;
  try { b = await bake(st); } catch (e) { setStatus(e.message, "error"); return; }
  if (S.imgPending && S.imgPending.id !== n.id) await commitPicture();
  clearTimeout(S.imgPending && S.imgPending.timer);
  const url = URL.createObjectURL(b.blob);
  if (S.preview && S.preview[n.id]) URL.revokeObjectURL(S.preview[n.id]);
  S.preview = Object.assign(S.preview || {}, { [n.id]: url });
  ctx.dropPicture(`edit:${S.path}:${n.id}`);        // this newer edit replaces a kept one
  S.imgPending = { id: n.id, st, bake: b, height: Math.max(40, intRound(n.width * b.h / b.w)), timer: setTimeout(() => commitPicture(), op === "crop" ? 0 : BAKE_PAUSE) };
  n.height = Math.max(40, intRound(n.width * b.h / b.w));
  setStatus("editing picture…");
  renderNodes(); select(n.id);
}
async function commitPicture(me = S) {
  const p = me && me.imgPending;
  if (!p) return;
  me.imgPending = null;
  clearTimeout(p.timer);
  const key = `edit:${me.path}:${p.id}`;
  const n = me.canvas.nodes.find((x) => x.id === p.id);
  if (!n) { ctx.dropPicture(key); return true; }
  n.height = p.height;
  let data;
  const st = { ...p.st };
  const old = (n.notesApp && n.notesApp.img) || {};
  if (!st.rot && !st.fh && !st.fv && !st.crop) {      // turned back to the original
    n.file = st.src;
    n.notesApp = Object.assign({}, n.notesApp); delete n.notesApp.img;
    if (!Object.keys(n.notesApp).length) delete n.notesApp;
  } else {
    let r = null;
    if (old.copy && old.copySha && n.file === old.copy) {
      r = await upload(`replace=${encodeURIComponent(old.copy)}&base=${old.copySha}`, "image/png", p.bake.blob);
      if (r.status === 409) r = null;               // not ours any more: a new copy instead
    }
    if (!r) {
      const stem = st.src.split("/").pop().replace(/\.[^.]+$/, "");
      r = await upload(`note=${encodeURIComponent(me.path)}&name=${encodeURIComponent(stem + " (bearbeitet).png")}`, "image/png", p.bake.blob);
    }
    if (!r.ok) {
      me.imgPending = p;         // the edit stays: shown here, and tried again with the next one
      ctx.keepPicture(key, st.src.split("/").pop(), p.bake.blob, r.why, () => {
        if (!S || S.path !== me.path || !S.writable) { ctx.toast("Open that canvas first, then try again"); return false; }
        if (!S.imgPending || S.imgPending.id !== p.id) S.imgPending = p;
        return commitPicture(S);
      });
      if (S === me) setStatus("picture not stored: kept, see above", "error");
      return false;
    }
    data = r.data;
    st.copy = data.path; st.copySha = data.sha;
    n.file = data.path;
    n.notesApp = Object.assign({}, n.notesApp, { img: st });
  }
  if (me.preview && me.preview[n.id]) { URL.revokeObjectURL(me.preview[n.id]); delete me.preview[n.id]; }
  me.files[n.id] = { exists: true, image: true, overlay: false };
  if (S === me) { renderNodes(); if (S.sel === n.id) select(n.id); }
  ctx.dropPicture(key);
  changed(me);
  return true;
}
async function resetPicture(n) {
  ctx.dropPicture(`edit:${S.path}:${n.id}`);
  if (S.imgPending && S.imgPending.id === n.id) { clearTimeout(S.imgPending.timer); S.imgPending = null; }
  if (S.preview && S.preview[n.id]) { URL.revokeObjectURL(S.preview[n.id]); delete S.preview[n.id]; }
  const src = currentImg(n).src;
  const img = await loadImg(fileUrl(src)).catch(() => null);
  n.file = src;
  n.notesApp = Object.assign({}, n.notesApp); delete n.notesApp.img;
  if (!Object.keys(n.notesApp).length) delete n.notesApp;
  if (img) n.height = Math.max(40, intRound(n.width * img.naturalHeight / img.naturalWidth));
  S.files[n.id] = { exists: true, image: true, overlay: false };
  renderNodes(); select(n.id); changed();
}
function startCrop(n) {
  S.cropping = n.id; placeBoxBar();
  const el = elOf(n.id);
  if (!el) return;
  const ov = document.createElement("div");
  ov.className = "cv-cropper";
  ov.innerHTML = '<div class="cv-croprect" hidden></div><span class="cv-crophint">Drag over the part to keep</span>';
  el.appendChild(ov);
  ov.onpointerdown = (e) => {
    e.stopPropagation(); e.preventDefault();
    const img = el.querySelector("img") || el, r = img.getBoundingClientRect(), rect = ov.querySelector(".cv-croprect");
    const er = el.getBoundingClientRect();
    const x0 = e.clientX, y0 = e.clientY;
    ov.setPointerCapture(e.pointerId);
    const clamp = (v, a, b) => Math.min(Math.max(v, a), b);
    let box = null;
    ov.onpointermove = (ev) => {
      const ax = clamp(Math.min(x0, ev.clientX), r.left, r.right), bx = clamp(Math.max(x0, ev.clientX), r.left, r.right);
      const ay = clamp(Math.min(y0, ev.clientY), r.top, r.bottom), by = clamp(Math.max(y0, ev.clientY), r.top, r.bottom);
      box = { x: (ax - r.left) / r.width, y: (ay - r.top) / r.height, w: (bx - ax) / r.width, h: (by - ay) / r.height };
      Object.assign(rect.style, { left: (ax - er.left) / S.zoom + "px", top: (ay - er.top) / S.zoom + "px",
        width: (bx - ax) / S.zoom + "px", height: (by - ay) / S.zoom + "px" });
      rect.hidden = false;
    };
    ov.onpointerup = () => {
      ov.onpointermove = ov.onpointerup = ov.onpointercancel = null;
      if (box && box.w > 0.02 && box.h > 0.02) { endCrop(); editPicture(nodeById(n.id), "crop", box); }
    };
    ov.onpointercancel = () => {      // cancelled: nothing is cropped, the rectangle goes
      ov.onpointermove = ov.onpointerup = ov.onpointercancel = null;
      rect.hidden = true;
    };
  };
}
function endCrop() {
  const id = S.cropping;
  S.cropping = null;
  const el = id && elOf(id), ov = el && el.querySelector(".cv-cropper");
  if (ov) ov.remove();
  placeBoxBar();
}
function addBlankPage() {
  const cols = targetsOf(S.canvas);
  const k = Math.max(0, ...extrasOf(S.canvas).map((x) => x.notesApp.n)) + 1;
  const ref = slidesOf(S.canvas)[0];
  const w = ref ? ref.width : 800, h = ref ? ref.height : 450, x = ref ? ref.x : 0;
  const y = cols.length ? Math.max(...cols.map((s) => s.y + s.height)) + 60 : 0;
  let id = "extra-" + k;
  while (nodeById(id)) id += "x";
  const n = { id, type: "group", label: "Extra " + k, x, y, width: w, height: h, notesApp: { role: "extra", n: k } };
  S.canvas.nodes.push(n);
  renderNodes(); renderList(); renderPanel();
  focusBox(id);
  changed();
  setStatus(`Extra ${k} added`, "ok");
}

// ---- editing (writable) -------------------------------------------------------------------
function initEditing() {
  S.area.addEventListener("wheel", onWheel, { passive: false });
  S.area.addEventListener("pointerdown", onPointerDown);
  S.area.addEventListener("pointermove", (e) => { if (S.drawMode) onDrawMove(e); });
  for (const t of ["pointerup", "pointercancel"]) S.area.addEventListener(t, (e) => { if (S.drawMode) onDrawUp(e); });
  S.area.addEventListener("dblclick", onDblClick);
}
const intRound = (v) => Math.round(v);
// A gesture ends on pointerup AND on pointercancel: the browser cancels a pointer when it takes the
// gesture over (a native drag of selected text, a touch scroll); before, a cancelled drag left the
// box moved on screen but never saved(test_bursts_are_debounced under load).
function onGesture(move, end) {
  const done = (ev) => {
    S.area.removeEventListener("pointermove", move);
    S.area.removeEventListener("pointerup", done); S.area.removeEventListener("pointercancel", done);
    end(ev, ev.type === "pointercancel");
  };
  S.area.addEventListener("pointermove", move);
  S.area.addEventListener("pointerup", done); S.area.addEventListener("pointercancel", done);
}

function onPointerDown(e) {
  if (S.drawMode) return onDrawDown(e);
  if (e.button === 1 || S.space) return startPan(e);
  if (e.button !== 0 || S.editing) return;
  if (e.target.closest("a")) return;
  const hl = e.target.closest(".cv-hl[data-hl]");
  const onSlide = e.target.closest(".cv-node.slide");
  if (S.hlMode && onSlide) { e.preventDefault(); return startHighlight(e, nodeById(onSlide.dataset.id), hl); }
  if (hl && onSlide) { e.preventDefault(); selectHl(onSlide.dataset.id, hl.dataset.hl); return; }
  if (S.hlSel) selectHl(null);
  const edge = e.target.closest("[data-edge]");
  if (edge) { select(null, edge.dataset.edge); return; }
  const el = e.target.closest(".cv-node.box");
  if (!el && S.arrowMode && S.sel && nodeById(S.sel)) {     // Pin to slide: click the spot on a slide
    const p = toWorld(e.clientX, e.clientY), s = slideAt(p);
    if (s) { pinTo(nodeById(S.sel), s, p); act("arrow"); return; }
  }
  if (!el) { select(null); return startPan(e); }
  const n = nodeById(el.dataset.id);
  select(n.id);
  if (S.arrowMode || e.altKey) return startArrow(e, n);
  e.preventDefault();        // no text selection / native drag of the box text (it cancels the pointer)
  if (e.target.classList.contains("cv-resize")) return startResize(e, n, el);
  startDrag(e, n, el);
}

function hintFor(n, L, ev) {
  if (!L) { S.hint.hidden = true; return; }
  const r = S.area.getBoundingClientRect();
  S.hint.hidden = false;
  S.hint.innerHTML = `drop → <b>${L.tag}</b> · x ${L.x.toFixed(2)} y ${L.y.toFixed(2)} · ${HOW[L.by]}`;
  S.hint.style.left = (ev.clientX - r.left + 14) + "px";
  S.hint.style.top = (ev.clientY - r.top + 18) + "px";
  S.world.querySelectorAll(".cv-node.slide.target").forEach((x) => x.classList.remove("target"));
  const t = elOf(L.slideNode);
  if (t) t.classList.add("target");
}
function endHint() {
  S.hint.hidden = true;
  S.world.querySelectorAll(".cv-node.slide.target").forEach((x) => x.classList.remove("target"));
}

function startDrag(e, n, el) {
  const p0 = toWorld(e.clientX, e.clientY), x0 = n.x, y0 = n.y;
  let moved = false;
  S.area.setPointerCapture(e.pointerId);
  el.classList.add("dragging");
  const move = (ev) => {
    const p = toWorld(ev.clientX, ev.clientY);
    if (!moved && Math.hypot(p.x - p0.x, p.y - p0.y) * S.zoom < 3) return;
    moved = true;
    n.x = intRound(x0 + p.x - p0.x); n.y = intRound(y0 + p.y - p0.y);
    place(el, n);
    refreshLinks(n.id);
    hintFor(n, linkFor(n, targetsOf(S.canvas), S.canvas.edges), ev);
  };
  onGesture(move, () => {           // cancelled too: the box stays where it is shown, and that is saved
    el.classList.remove("dragging"); endHint();
    if (moved) changed();
  });
}
function startResize(e, n, el) {
  const p0 = toWorld(e.clientX, e.clientY), w0 = n.width, h0 = n.height, lock = isPicture(n);
  S.area.setPointerCapture(e.pointerId);
  let moved = false;
  const move = (ev) => {
    const p = toWorld(ev.clientX, ev.clientY);
    moved = true;
    n.width = Math.max(60, intRound(w0 + p.x - p0.x)); n.height = Math.max(40, intRound(h0 + p.y - p0.y));
    if (lock && !ev.shiftKey) n.height = Math.max(20, intRound(n.width * h0 / w0));    // pictures keep their shape (Shift: free)
    place(el, n);
    refreshLinks(n.id);
    hintFor(n, linkFor(n, targetsOf(S.canvas), S.canvas.edges), ev);
  };
  onGesture(move, () => {
    endHint();
    if (moved) changed();
  });
}
function startArrow(e, n) {
  S.area.setPointerCapture(e.pointerId);
  const ghost = document.createElementNS("http://www.w3.org/2000/svg", "line");
  ghost.setAttribute("class", "edge ghost");
  ghost.setAttribute("marker-end", "url(#cv-head)");
  const [x1, y1] = [n.x + n.width / 2, n.y + n.height / 2];
  ghost.setAttribute("x1", x1); ghost.setAttribute("y1", y1); ghost.setAttribute("x2", x1); ghost.setAttribute("y2", y1);
  S.svg.appendChild(ghost);
  const slides = slidesOf(S.canvas);
  const hit = slideAt;
  const move = (ev) => {
    const p = toWorld(ev.clientX, ev.clientY);
    ghost.setAttribute("x2", p.x); ghost.setAttribute("y2", p.y);
    const s = hit(p);
    if (s) hintFor(n, { tag: "Slide " + slideMeta(s).page, x: (p.x - s.x) / s.width, y: (p.y - s.y) / s.height, by: "arrow", slideNode: s.id }, ev);
    else endHint();
  };
  onGesture(move, (ev, cancelled) => {
    ghost.remove(); endHint();
    if (cancelled) { if (S.arrowMode) act("arrow"); refreshLinks(); return; }   // no pin from a cancelled gesture
    const p = toWorld(ev.clientX, ev.clientY), s = hit(p);
    if (!s) { if (S.arrowMode && Math.hypot(ev.clientX - e.clientX, ev.clientY - e.clientY) < 4) { refreshLinks(); showPinHint(true); return; }   // a click: now click the slide
      if (S.arrowMode) act("arrow"); refreshLinks(); return; }
    if (S.arrowMode) act("arrow");
    pinTo(n, s, p);
  });
}
function slideAt(p) {
  return slidesOf(S.canvas).find((s) => p.x >= s.x && p.x <= s.x + s.width && p.y >= s.y && p.y <= s.y + s.height);
}
// the box belongs to slide s at point p: an arrow with the exact point (one per box; a new one replaces the old)
function pinTo(n, s, p) {
  const slides = slidesOf(S.canvas);
  const at = { x: round4((p.x - s.x) / s.width), y: round4((p.y - s.y) / s.height) };
  S.canvas.edges = S.canvas.edges.filter((x) => !(x.fromNode === n.id && slides.some((t) => t.id === x.toNode)));
  const fromSide = sideToward(n, { x: p.x, y: p.y });
  const toSide = sideToward(s, { x: n.x + n.width / 2, y: n.y + n.height / 2 });
  S.canvas.edges.push({ id: newId(), fromNode: n.id, fromSide, toNode: s.id, toSide, toEnd: "arrow", notesApp: { at } });
  refreshLinks();
  changed();
}
function showPinHint(on) {
  if (!on) { S.hint.hidden = true; S.hint.classList.remove("pin"); return; }
  S.hint.classList.add("pin");
  S.hint.hidden = false;
  S.hint.style.left = ""; S.hint.style.top = "";
  S.hint.textContent = S.sel && nodeById(S.sel) ? "Click the spot on a slide this box belongs to (Esc: cancel)"
    : "Click a box, then the spot on a slide (or drag from the box to the spot)";
}
function sideToward(n, p) {
  const dx = p.x - (n.x + n.width / 2), dy = p.y - (n.y + n.height / 2);
  return Math.abs(dx) * n.height > Math.abs(dy) * n.width ? (dx > 0 ? "right" : "left") : (dy > 0 ? "bottom" : "top");
}
function newId() {
  const b = new Uint8Array(8);
  crypto.getRandomValues(b);
  return [...b].map((x) => x.toString(16).padStart(2, "0")).join("");
}

function onDblClick(e) {
  if (S.editing || S.drawMode) return;
  const el = e.target.closest(".cv-node.box.text");
  if (el) return editText(nodeById(el.dataset.id));
  const hit = e.target.closest(".cv-node");
  if (hit && !hit.classList.contains("group")) return;          // on a blank page (group): a box there
  const p = toWorld(e.clientX, e.clientY);
  newTextBox(p);
}
function newTextBox(p) {
  const n = { id: newId(), type: "text", text: "", x: intRound(p.x - 150), y: intRound(p.y - 40), width: 300, height: 120 };
  S.canvas.nodes.push(n);
  renderNodes();
  select(n.id);
  editText(n, true);
}
function editText(n, fresh = false) {
  const el = elOf(n.id);
  if (!el) return;
  S.editing = n.id;
  const ta = document.createElement("textarea");
  ta.className = "cv-edit";
  ta.value = n.text || "";
  ta.spellcheck = true;
  el.querySelector(".cv-text").replaceWith(ta);
  ta.focus();
  const before = n.text || "";
  let done = false;
  const finish = (keep) => {
    if (done) return;
    done = true;
    S.editing = null;
    const text = keep ? ta.value : before;
    if (fresh && !text.trim()) {          // an empty new box is not kept
      S.canvas.nodes = S.canvas.nodes.filter((x) => x.id !== n.id);
      renderNodes(); renderPanel(); renderList();
      return;
    }
    n.text = text;
    if (text !== before) delete S.html[n.id];
    renderNodes(); select(n.id);
    if (text !== before || fresh) changed();
  };
  ta.addEventListener("blur", () => finish(true));
  const me = S;
  ta.addEventListener("input", () => { clearTimeout(me.draftTimer); me.draftTimer = setTimeout(() => { if (!done) writeDraft(me, { id: n.id, text: ta.value }); }, 250); });
  ta.addEventListener("keydown", (ev) => {
    if (ev.key === "Escape") { ev.preventDefault(); ev.stopPropagation(); ta.blur(); }
    if (ev.key === "Enter" && (ev.ctrlKey || ev.metaKey)) { ev.preventDefault(); ta.blur(); }
  });
}

async function addPicture(file, key) {
  if (!/^image\/(png|jpeg|webp)$/.test(file.type)) { ctx.toast("Only PNG, JPEG or WebP pictures", "error"); return false; }
  const name = file.name && file.name !== "image.png" ? file.name
    : "Pasted image " + new Date().toISOString().replace(/[-:T]/g, "").slice(0, 14) + ".png";
  const me = S, c = centre();
  key = key || `new:${me.path}:${newId()}`;
  setStatus("uploading…");
  const { ok, data, why } = await upload(`note=${encodeURIComponent(me.path)}&name=${encodeURIComponent(name)}`, file.type, file);
  if (!ok) {
    ctx.keepPicture(key, name, file, why, () => {
      if (!S || S.path !== me.path || !S.writable) { ctx.toast("Open that canvas first, then try again"); return false; }
      return addPicture(file, key);
    });
    if (S === me) setStatus("picture not stored: kept, see above", "error");
    return false;
  }
  ctx.dropPicture(key);
  const size = await imageSize(file).catch(() => ({ w: 300, h: 200 }));
  const w = 300, h = Math.max(40, Math.round(w * size.h / size.w));
  const n = { id: newId(), type: "file", file: data.path, x: intRound(c.x - w / 2), y: intRound(c.y - h / 2), width: w, height: h };
  me.canvas.nodes.push(n);
  me.files[n.id] = { exists: true, image: true, overlay: false };
  if (S === me) { renderNodes(); select(n.id); }
  changed(me);                 // also when the canvas was left while uploading
  return true;
}
// -> {ok, status, data, why}: ok only when the answer names the stored file (drafts.js stored)
async function upload(query, type, body) {
  const r = await fetch(ctx.sq("/api/attachments?" + query), { method: "POST", headers: { "Content-Type": type }, body }).catch(() => null);
  const data = r ? await r.json().catch(() => ({})) : {};
  const ok = !!r && window.NotesDrafts.stored(r.status, data);
  const why = ok ? "" : data.error || (!r ? "offline" : r.ok ? "no answer from the app (logged out?)" : `upload failed (${r.status})`);
  return { ok, status: r ? r.status : 0, data, why };
}
function imageSize(file) {
  return new Promise((res, rej) => {
    const img = new Image();
    img.onload = () => { res({ w: img.naturalWidth || 300, h: img.naturalHeight || 200 }); URL.revokeObjectURL(img.src); };
    img.onerror = rej;
    img.src = URL.createObjectURL(file);
  });
}
function onPaste(e) {
  if (!S || !S.writable || S.editing || ctx.narrow()) return;
  if (/^(INPUT|TEXTAREA)$/.test(document.activeElement && document.activeElement.tagName)) return;
  const f = [...(e.clipboardData ? e.clipboardData.files : [])].find((x) => x.type.startsWith("image/"));
  if (f) { e.preventDefault(); addPicture(f); }
}
function deleteSelected() {
  if (S.selEdge) {
    S.canvas.edges = S.canvas.edges.filter((x) => x.id !== S.selEdge);
    S.selEdge = null; refreshLinks(); changed(); return;
  }
  const n = S.sel && nodeById(S.sel);
  if (!n || !boxIn(S.canvas)(n)) return;
  S.canvas.nodes = S.canvas.nodes.filter((x) => x.id !== n.id);
  S.canvas.edges = S.canvas.edges.filter((x) => x.fromNode !== n.id && x.toNode !== n.id);
  S.sel = null;
  renderNodes();
  changed();
}
function onKey(e) {
  if (!S || !S.area || ctx.narrow()) return;
  const typing = /^(INPUT|TEXTAREA|SELECT)$/.test(e.target.tagName) || e.target.isContentEditable;
  if (typing) return;
  if (S.writable && (e.ctrlKey || e.metaKey) && !e.altKey) {             // drawing: undo / redo
    const k = e.key.toLowerCase();
    if (k === "z" && !e.shiftKey) { e.preventDefault(); undoInk(); return; }
    if (k === "y" || (k === "z" && e.shiftKey)) { e.preventDefault(); redoInk(); return; }
  }
  if (e.ctrlKey || e.metaKey || e.altKey) return;
  if (e.key === " " && S.writable) { e.preventDefault(); S.space = true; S.area.classList.add("space"); return; }
  if (e.key === "0") { e.preventDefault(); fit(true); }
  else if (e.key === "+" || e.key === "=") { e.preventDefault(); const r = S.area.getBoundingClientRect(); zoomAt(1.25, r.width / 2, r.height / 2); }
  else if (e.key === "-") { e.preventDefault(); const r = S.area.getBoundingClientRect(); zoomAt(0.8, r.width / 2, r.height / 2); }
  else if (S.writable && (e.key === "Delete" || e.key === "Backspace")) { e.preventDefault(); if (!deleteHl() && !deleteInkSelection()) deleteSelected(); }
  else if (e.key === "Escape") {
    if (S.hlSel) selectHl(null);
    else if (S.hlMode) setHlMode(false);
    else if (S.inkSel.size) selectInk(new Set());
    else if (S.drawMode) setDrawMode(false);
    else if (S.arrowMode) act("arrow");
    else select(null);
  }
}

// ---- drawing ----------
// Draw mode: pen, highlighter, stroke eraser, lasso (move / delete), rectangle, ellipse, line,
// arrow (Shift: square / circle / 45 degrees). Pointer Events: mouse, finger and pencil draw;
// a pencil's pressure changes the width; while a pencil is down, fingers are ignored (palm);
// two fingers, Space+drag or the middle button move the view. Ctrl+Z / Ctrl+Y undo / redo.
// The strokes are saved with the canvas (same debounce and hash rules), as src/ink.rs.
const PIN_HINT = "Pins the selected box to a spot on a slide, so it belongs to that slide";
const PIN_ICON = '<svg class="ic" viewBox="0 0 16 16" aria-hidden="true"><path d="M8 15V9M4.5 9h7L10 6V2H6v4z" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round"/></svg>';
const DRAW_ICON = '<svg class="ic" viewBox="0 0 16 16" aria-hidden="true"><path d="M2 14l1-4 8-8 3 3-8 8zM9.5 3.5l3 3" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round"/></svg>';
const TOOLS = [
  ["lasso", "Lasso", "Lasso: draw a loop around strokes and shapes, then drag them or press Del",
    '<path d="M8 3c3.5 0 6 1.6 6 3.6S11.5 10 8 10 2 8.6 2 6.6 4.5 3 8 3zM5 9.5c-1 1-1 3 1 3.5" fill="none" stroke="currentColor" stroke-width="1.4" stroke-dasharray="2.2 1.6"/>'],
  ["pen", "Pen", "Pen (a pencil's pressure changes the width)", '<path d="M2 14l1-4 8-8 3 3-8 8z" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round"/>'],
  ["hl", "Highlighter", "Highlighter (see-through)", '<path d="M3 13h5M5 11l-1-3 6-6 3 3-6 6z" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round"/>'],
  ["eraser", "Eraser", "Eraser: removes every stroke or shape it touches", '<path d="M6 14h8M2.5 10.5l6-6 4 4-4.5 4.5H5z" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round"/>'],
];
const SHAPES = [
  ["rect", "Rectangle", "Rectangle (Shift: square)", '<rect x="2.5" y="4" width="11" height="8" fill="none" stroke="currentColor" stroke-width="1.5"/>'],
  ["ellipse", "Ellipse", "Ellipse (Shift: circle)", '<ellipse cx="8" cy="8" rx="6" ry="4.5" fill="none" stroke="currentColor" stroke-width="1.5"/>'],
  ["line", "Line", "Line (Shift: straight)", '<path d="M2.5 13.5l11-11" stroke="currentColor" stroke-width="1.5"/>'],
  ["arrow", "Arrow", "Arrow (Shift: straight)", '<path d="M2.5 13.5l10-10M7 3h6v6" fill="none" stroke="currentColor" stroke-width="1.5"/>'],
];
const ic = (path) => `<svg class="ic" viewBox="0 0 16 16" aria-hidden="true">${path}</svg>`;
const prefs = { tool: "pen", color: { pen: 1, hl: 4, shape: 1 }, width: { pen: 1, hl: 1, shape: 1 } };
function loadDrawPrefs() {
  try { const p = JSON.parse(localStorage.getItem("canvas.draw") || "null"); if (p && typeof p === "object") Object.assign(prefs, p); } catch { /* none */ }
}
function saveDrawPrefs() { try { localStorage.setItem("canvas.draw", JSON.stringify(prefs)); } catch { /* private mode */ } }
const family = (t) => (t === "hl" ? "hl" : t === "pen" ? "pen" : "shape");
const curColor = () => Ink.COLORS[prefs.color[family(prefs.tool)] ?? 1] || Ink.COLORS[1];
const curWidth = () => (prefs.tool === "hl" ? Ink.WIDTHS.hl : Ink.WIDTHS.pen)[prefs.width[family(prefs.tool)] ?? 1];

function drawBar() {
  const btn = ([id, label, title, path], short) => `<button type="button" data-tool="${id}" title="${title}" aria-label="${label}">${ic(path)}${short ? "" : `<span>${label}</span>`}</button>`;
  return `<div class="cv-drawbar" role="toolbar" aria-label="Draw" hidden>
    <span class="dgroup">${TOOLS.map((t) => btn(t, false)).join("")}</span>
    <span class="dgroup" aria-label="Shapes">${SHAPES.map((t) => btn(t, true)).join("")}</span>
    <span class="dgroup colors" aria-label="Colour">${Ink.COLORS.map((c, i) => `<button type="button" data-color="${i}" title="${Ink.COLOR_NAMES[i]}" aria-label="${Ink.COLOR_NAMES[i]}"><i style="background:${c}"></i></button>`).join("")}</span>
    <span class="dgroup widths" aria-label="Width">${["Thin", "Medium", "Thick"].map((w, i) => `<button type="button" data-width="${i}" title="${w}" aria-label="${w}"><i class="w${i}"></i></button>`).join("")}</span>
    <span class="dgroup"><button type="button" data-ink="undo" title="Undo drawing (Ctrl+Z)" aria-label="Undo">${ic('<path d="M5 3L2 6l3 3M2.5 6H10a4 4 0 010 8H6" fill="none" stroke="currentColor" stroke-width="1.5"/>')}</button><button type="button" data-ink="redo" title="Redo drawing (Ctrl+Y)" aria-label="Redo">${ic('<path d="M11 3l3 3-3 3M13.5 6H6a4 4 0 000 8h4" fill="none" stroke="currentColor" stroke-width="1.5"/>')}</button></span>
    <span class="dhint">Space+drag or two fingers: move · Shift: straight, square</span>
    <button type="button" class="ddone" data-ink="done" title="Stop drawing (Esc)">Done</button></div>`;
}
function syncDrawBar() {
  const db = ctx.view.querySelector(".cv-drawbar");
  if (!db) return;
  const fam = family(prefs.tool);
  db.querySelectorAll("[data-tool]").forEach((b) => { const on = b.dataset.tool === prefs.tool; b.classList.toggle("on", on); b.setAttribute("aria-pressed", String(on)); });
  db.querySelectorAll("[data-color]").forEach((b) => b.classList.toggle("on", +b.dataset.color === prefs.color[fam]));
  db.querySelectorAll("[data-width]").forEach((b) => b.classList.toggle("on", +b.dataset.width === prefs.width[fam]));
  db.querySelector('[data-ink="undo"]').disabled = !S.inkUndo.length;
  db.querySelector('[data-ink="redo"]').disabled = !S.inkRedo.length;
  S.area.dataset.tool = prefs.tool;
}
function onDrawBar(e) {
  const b = e.target.closest("button");
  if (!b) return;
  const fam = family(prefs.tool);
  if (b.dataset.tool) { prefs.tool = b.dataset.tool; if (prefs.tool !== "lasso") selectInk(new Set()); }
  else if (b.dataset.color !== undefined) { prefs.color[fam] = +b.dataset.color; recolourSelection(); }
  else if (b.dataset.width !== undefined) prefs.width[fam] = +b.dataset.width;
  else if (b.dataset.ink === "undo") return undoInk();
  else if (b.dataset.ink === "redo") return redoInk();
  else if (b.dataset.ink === "done") return setDrawMode(false);
  saveDrawPrefs(); syncDrawBar();
}
function setDrawMode(on) {
  if (on && (!S.writable || S.ink.foreign)) return;
  if (on && S.arrowMode) act("arrow");
  if (on && S.hlMode) setHlMode(false);
  S.drawMode = on;
  const btn = ctx.view.querySelector('[data-act="draw"]');
  if (btn) { btn.classList.toggle("on", on); btn.setAttribute("aria-pressed", String(on)); }
  const db = ctx.view.querySelector(".cv-drawbar");
  if (db) db.hidden = !on;
  S.area.classList.toggle("draw", on);
  ctx.view.dataset.draw = on ? "1" : "";
  if (!on) { selectInk(new Set()); cancelGesture(); }
  else select(null);
  syncDrawBar();
}

function renderInk() {
  if (!S.inkG) return;
  S.inkG.innerHTML = S.ink.foreign ? "" : Ink.svgBody(S.ink.items, (it) => (S.inkSel.has(it.id) ? "isel" : ""));
  S.inkG.dataset.count = String(S.ink.items.length);
  const sel = S.ink.items.filter((it) => S.inkSel.has(it.id)), b = Ink.bounds(sel), pad = 6 / S.zoom;
  S.uiG.innerHTML = b ? `<rect class="ink-selbox" x="${b.x - pad}" y="${b.y - pad}" width="${b.w + 2 * pad}" height="${b.h + 2 * pad}"/>` : "";
}
function selectInk(set) { S.inkSel = set; renderInk(); }
function recolourSelection() {
  if (!S.inkSel.size) return;
  const c = curColor();
  commitInk(S.ink.items.map((it) => (S.inkSel.has(it.id) ? { ...it, c } : it)));
}
function commitInk(items) {
  S.inkUndo.push(S.ink.items);
  if (S.inkUndo.length > 200) S.inkUndo.shift();
  S.inkRedo = [];
  setInk(items);
}
function setInk(items) {
  S.ink.items = items;
  const ids = new Set(items.map((it) => it.id));
  S.inkSel = new Set([...S.inkSel].filter((id) => ids.has(id)));
  renderInk(); syncDrawBar();
  S.inkDirty = true;
  changed();
}
function undoInk() { if (!S.inkUndo.length) return; S.inkRedo.push(S.ink.items); setInk(S.inkUndo.pop()); }
function redoInk() { if (!S.inkRedo.length) return; S.inkUndo.push(S.ink.items); setInk(S.inkRedo.pop()); }
function deleteInkSelection() {
  if (!S.inkSel.size) return false;
  commitInk(S.ink.items.filter((it) => !S.inkSel.has(it.id)));
  return true;
}

const r1 = (v) => Math.round(v * 10) / 10;
function inkPoint(ev) {
  const p = toWorld(ev.clientX, ev.clientY);
  return ev.pointerType === "pen" ? [r1(p.x), r1(p.y), Math.round((ev.pressure > 0 ? ev.pressure : 0.5) * 100) / 100] : [r1(p.x), r1(p.y)];
}
function cancelGesture() {
  if (S.gesture && S.gesture.cancel) S.gesture.cancel();
  S.gesture = null;
  if (S.liveG) S.liveG.innerHTML = "";
}
function onDrawDown(e) {
  if (e.pointerType === "touch") {
    if (S.penDown !== null) return;                                    // palm on the screen while the pencil writes
    S.touches.set(e.pointerId, { x: e.clientX, y: e.clientY });
    if (S.touches.size >= 2) { cancelGesture(); return startPinch(); }   // two fingers: move / zoom
  } else if (e.pointerType === "pen") {
    S.penDown = e.pointerId;
    if (S.gesture && S.gesture.touch) cancelGesture();                 // the palm came first: drop its line
  }
  if (e.button === 1 || S.space) return startPan(e);
  if (e.button !== 0) return;
  e.preventDefault();
  try { S.area.setPointerCapture(e.pointerId); } catch { /* synthetic */ }
  const tool = prefs.tool, touch = e.pointerType === "touch";
  if (tool === "pen" || tool === "hl") {
    const it = { id: newId(), k: tool, c: curColor(), w: curWidth(), p: [inkPoint(e)] };
    const draw = () => { S.liveG.innerHTML = Ink.itemSvg(it); };
    draw();
    S.gesture = { id: e.pointerId, touch,
      move(ev) {
        for (const c of (ev.getCoalescedEvents && ev.getCoalescedEvents().length ? ev.getCoalescedEvents() : [ev])) {
          const q = inkPoint(c), l = it.p[it.p.length - 1];
          if (Math.hypot(q[0] - l[0], q[1] - l[1]) * S.zoom >= 1) it.p.push(q);
        }
        draw();
      },
      up() { S.liveG.innerHTML = ""; commitInk([...S.ink.items, it]); } };
  } else if (tool === "eraser") {
    const gone = new Set();
    let last = toWorld(e.clientX, e.clientY);
    const rub = (p) => {
      const r = 8 / S.zoom, steps = Math.max(1, Math.ceil(Math.hypot(p.x - last.x, p.y - last.y) / (r / 2)));
      for (let i = 1; i <= steps; i++) {
        const x = last.x + (p.x - last.x) * i / steps, y = last.y + (p.y - last.y) * i / steps;
        for (const it of S.ink.items) if (!gone.has(it.id) && Ink.touches(it, x, y, r)) gone.add(it.id);
      }
      last = p;
      S.inkG.querySelectorAll("[data-id]").forEach((el) => { if (gone.has(el.dataset.id)) el.style.display = "none"; });
    };
    rub(last);
    S.gesture = { id: e.pointerId, touch, move(ev) { rub(toWorld(ev.clientX, ev.clientY)); },
      up() { if (gone.size) commitInk(S.ink.items.filter((it) => !gone.has(it.id))); else renderInk(); },
      cancel() { renderInk(); } };
  } else if (tool === "lasso") {
    const p0 = toWorld(e.clientX, e.clientY), sel = S.ink.items.filter((it) => S.inkSel.has(it.id)), b = Ink.bounds(sel), pad = 6 / S.zoom;
    if (b && p0.x >= b.x - pad && p0.x <= b.x + b.w + pad && p0.y >= b.y - pad && p0.y <= b.y + b.h + pad) {
      let dx = 0, dy = 0;                                                // drag the selection
      S.gesture = { id: e.pointerId, touch,
        move(ev) { const p = toWorld(ev.clientX, ev.clientY); dx = p.x - p0.x; dy = p.y - p0.y;
          S.inkG.querySelectorAll(".isel").forEach((el) => el.setAttribute("transform", `translate(${dx} ${dy})`));
          S.uiG.setAttribute("transform", `translate(${dx} ${dy})`); },
        up() { S.uiG.removeAttribute("transform");
          if (Math.hypot(dx, dy) * S.zoom >= 1) commitInk(S.ink.items.map((it) => (S.inkSel.has(it.id) ? Ink.moved(it, dx, dy) : it))); else renderInk(); },
        cancel() { S.uiG.removeAttribute("transform"); renderInk(); } };
      return;
    }
    const poly = [[p0.x, p0.y]];
    S.gesture = { id: e.pointerId, touch,
      move(ev) { const p = toWorld(ev.clientX, ev.clientY); poly.push([p.x, p.y]);
        S.liveG.innerHTML = `<path class="ink-lasso" d="M${poly.map((q) => q.join(" ")).join(" L")} Z"/>`; },
      up() { S.liveG.innerHTML = ""; selectInk(new Set(S.ink.items.filter((it) => Ink.inLasso(it, poly)).map((it) => it.id))); } };
  } else {                                                               // shapes
    const a = toWorld(e.clientX, e.clientY), A = [r1(a.x), r1(a.y)];
    const it = { id: newId(), k: tool, c: curColor(), w: curWidth(), p: [A, A] };
    S.gesture = { id: e.pointerId, touch,
      move(ev) { const p = toWorld(ev.clientX, ev.clientY); let B = [p.x, p.y];
        if (ev.shiftKey) B = Ink.constrain(tool, A, B);
        it.p = [A, [r1(B[0]), r1(B[1])]]; S.liveG.innerHTML = Ink.itemSvg(it); },
      up() { S.liveG.innerHTML = "";
        if (Math.hypot(it.p[1][0] - A[0], it.p[1][1] - A[1]) * S.zoom >= 3) commitInk([...S.ink.items, it]); } };
  }
}
function onDrawMove(e) {
  if (S.pinch && S.touches.has(e.pointerId)) { S.touches.set(e.pointerId, { x: e.clientX, y: e.clientY }); return pinchMove(); }
  if (S.gesture && e.pointerId === S.gesture.id) S.gesture.move(e);
}
function onDrawUp(e) {
  if (e.pointerType === "pen" && S.penDown === e.pointerId) S.penDown = null;
  if (e.pointerType === "touch") { S.touches.delete(e.pointerId); if (S.pinch) { if (S.touches.size < 2) S.pinch = null; return; } }
  if (S.gesture && e.pointerId === S.gesture.id) {
    const g = S.gesture; S.gesture = null;
    if (e.type === "pointercancel") { if (g.cancel) g.cancel(); S.liveG.innerHTML = ""; } else g.up(e);
  }
}
function startPinch() {
  const [a, b] = [...S.touches.values()];
  S.pinch = { d: Math.hypot(a.x - b.x, a.y - b.y) || 1, m: { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 }, zoom: S.zoom, pan: { ...S.pan } };
}
function pinchMove() {
  const [a, b] = [...S.touches.values()], P = S.pinch, r = S.area.getBoundingClientRect();
  const d = Math.hypot(a.x - b.x, a.y - b.y), m = { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 };
  const z = Math.min(2.5, Math.max(0.05, P.zoom * d / P.d));
  const wx = (P.m.x - r.left - P.pan.x) / P.zoom, wy = (P.m.y - r.top - P.pan.y) / P.zoom;
  S.zoom = z; S.pan = { x: m.x - r.left - wx * z, y: m.y - r.top - wy * z };
  applyTransform();
}
function onKeyUp(e) { if (S && e.key === " ") { S.space = false; if (S.area) S.area.classList.remove("space"); } }

// ---- save on drop (canvases only) ---------------------------
// Every drop / resize / edit end saves at once (bursts debounced); always against the
// hash the view was loaded from, so a canvas changed elsewhere (Obsidian, another device,
// the AI) is never overwritten: the view shows "conflict" and offers to reload theirs or
// to save this version as a copy.
// Nothing is lost by leaving: every change is also kept in this browser
// ("cvdraft:<space>:<path>") until the server has it, so offline, a conflict, a failed save or a
// closed tab only delay it. Opening the canvas again brings it back.
const DEBOUNCE = 300, RETRY_EVERY = 5000;
const pending = new Map();       // draft key -> the save still running for a canvas that was left
const draftKey = (path) => "cvdraft:" + ((ctx && ctx.space) || "") + ":" + path;
const nameOf = (path) => path.split("/").pop().replace(/\.canvas$/i, "");
function writeDraft(me, typing) {
  if (!me.writable) return;
  const canvas = typing ? { ...me.canvas, nodes: me.canvas.nodes.map((n) => (n.id === typing.id ? { ...n, text: typing.text } : n)) } : me.canvas;
  const ink = me.inkDirty || me.inkSending ? { items: me.ink.items, base: me.ink.hash } : null;
  try { window.NotesDrafts.write(draftKey(me.path), { canvas, ink, base: me.hash, t: Date.now() }); me.kept = true; }
  catch { me.kept = false; ctx.toast("This browser cannot keep a copy of the unsaved canvas: stay until it says saved", "error"); }
}
const dropDraft = (path) => window.NotesDrafts.drop(draftKey(path));
// after take(): put unsaved work back. "conflict" = the file changed since it was made.
function restoreDraft(data) {
  if (!S.writable) return false;
  const d = window.NotesDrafts.restore(draftKey(S.path));
  if (!d || !d.canvas || !Array.isArray(d.canvas.nodes)) return false;
  const theirs = new Map(data.canvas.nodes.map((n) => [n.id, n]));
  S.canvas = d.canvas;
  for (const n of S.canvas.nodes) {
    if (n.type === "text" && (!theirs.get(n.id) || theirs.get(n.id).text !== n.text)) delete S.html[n.id];
    if (n.type === "file" && !S.files[n.id]) S.files[n.id] = { exists: true, image: true, overlay: false };
  }
  const moved = d.base !== S.hash || (!!d.ink && d.ink.base !== S.ink.hash);
  if (d.ink) { S.ink.items = d.ink.items; S.inkDirty = true; }
  S.dirty = true;
  // the draft keeps the version it was made from: written again, it still counts as conflicting
  S.hash = d.base;
  if (d.ink) S.ink.hash = d.ink.base;
  return moved ? "conflict" : true;
}
function finishLater(me) {
  clearTimeout(me.timer); clearTimeout(me.retryTimer); clearTimeout(me.draftTimer);
  const picture = me.imgPending ? commitPicture(me) : null;
  if (me.dirty || me.saving || picture) {
    const key = draftKey(me.path);
    const done = Promise.resolve(picture).then(() => (me.saving ? me.chain : save(me))).then(() => {
      clearTimeout(me.retryTimer);
      if (me.dirty) ctx.toast(`“${nameOf(me.path)}” is not saved yet: your change is kept on this device and comes back when you open it`, "error");
    }).finally(() => { if (pending.get(key) === done) pending.delete(key); });
    pending.set(key, done);
  }
}
window.addEventListener("online", () => { if (S) save(); });
window.addEventListener("pagehide", () => {
  const ta = S && S.editing && ctx.view.querySelector("textarea.cv-edit");
  if (ta) writeDraft(S, { id: S.editing, text: ta.value });
});
function changed(me = S) {
  me.dirty = true;
  writeDraft(me);
  if (S !== me) { if (!me.saving) return save(me); return; }
  renderPanel(); renderList();
  if (S.conflict) return;
  setStatus("saving…");
  clearTimeout(S.timer);
  S.timer = setTimeout(save, DEBOUNCE);
}
function save(me = S) {
  if (!me || me.saving || me.conflict || !me.dirty) return Promise.resolve();
  me.chain = send(me);
  return me.chain;
}
async function send(me) {
  clearTimeout(me.retryTimer);
  me.saving = true; me.dirty = false;
  const sentInk = me.inkDirty;
  me.inkDirty = false; me.inkSending = sentInk;
  const body = { path: me.path, base: me.hash, canvas: me.canvas };
  if (sentInk) body.ink = { items: me.ink.items, base: me.ink.hash };
  let r;
  try { r = await ctx.post("/api/canvas/save", body); } catch { r = { status: 0, data: {} }; }
  me.saving = false; me.inkSending = false;
  const here = S === me;
  if (window.NotesDrafts.saved(r.status, r.data)) {
    me.hash = r.data.hash;
    if (r.data.ink) {           // the drawing layer as the server wrote it (file, rectangle, hash)
      const layer = r.data.canvas.nodes.find((n) => n.id === r.data.ink.node);
      me.canvas.nodes = me.canvas.nodes.filter((n) => n.id !== me.ink.node);
      if (layer) me.canvas.nodes.push(layer);
      Object.assign(me.ink, { hash: r.data.ink.hash, path: r.data.ink.path, node: r.data.ink.node });
      if (here) ctx.view.dataset.inkSaved = me.ink.hash;
    }
    // the server's links are the stored truth; keep local geometry (it may have moved on)
    const server = new Map(r.data.canvas.nodes.map((n) => [n.id, n]));
    for (const n of me.canvas.nodes) { const s = server.get(n.id); if (s && s.notesApp) n.notesApp = s.notesApp; }
    for (const [id, html] of Object.entries(r.data.html || {})) {
      const n = me.canvas.nodes.find((x) => x.id === id);
      if (n && server.get(id) && server.get(id).text === n.text) me.html[id] = html;
    }
    Object.assign(me.files, r.data.files || {});
    me.presentation = r.data.presentation;
    if (me.dirty) writeDraft(me); else dropDraft(me.path);
    if (here) {
      for (const n of S.canvas.nodes) { if (n.type === "text" && S.editing !== n.id) { const el = elOf(n.id); const t = el && el.querySelector(".cv-text"); if (t && S.html[n.id] !== undefined) t.innerHTML = S.html[n.id]; } }
      refreshLinks(); renderHls(); renderPanel(); renderList();
      ctx.view.dataset.saved = S.hash;
    }
    if (me.dirty) return save(me);
    if (here) setStatus("saved " + new Date().toTimeString().slice(0, 5), "ok");
    return;
  }
  me.dirty = true;
  if (sentInk) me.inkDirty = true;
  writeDraft(me);
  if (!here) return;             // finishLater() says so
  if (r.status === 409) return showConflict(r.data.current);
  setStatus(r.status ? (r.data.error || (r.status === 200 ? "not saved: no answer from the app (logged out?)" : "not saved (" + r.status + ")")) + " — kept on this device" : "offline: kept on this device, saving when back", "error");
  me.retryTimer = setTimeout(() => { if (S === me) save(me); }, RETRY_EVERY);
}
function setStatus(text, cls = "") {
  S.status = text;
  const el = ctx.view.querySelector(".cv-status");
  if (el) { el.textContent = text; el.className = "cv-status " + cls; }
  ctx.view.dataset.cvStatus = cls === "ok" ? "saved" : cls === "conflict" ? "conflict" : cls === "error" ? "error" : text ? "busy" : "";
}
function showConflict(current) {
  S.conflict = current;
  clearTimeout(S.timer);
  setStatus("conflict", "conflict");
  const bar = ctx.view.querySelector(".cv-conflict");
  bar.hidden = false;
  bar.innerHTML = `<strong>This canvas was changed elsewhere</strong> (Obsidian, another device or the AI) since it was loaded. Your last change was <em>not</em> saved.
    <button type="button" data-act="theirs">Reload their version</button> <button type="button" data-act="copy">Save mine as a copy</button>`;
  bar.onclick = async (e) => {
    const a = e.target.dataset.act;
    if (a === "theirs" && !bar.dataset.busy) return reloadTheirs();
    if (a === "copy" && !bar.dataset.busy) {
      bar.dataset.busy = "1";
      try { await copyMine(S); } finally { delete bar.dataset.busy; }
    }
  };
}
// "Save mine as a copy": work goes on while the request runs, so the copy is brought up to date
// until it holds what is here; only then their version is loaded and the draft dropped.
async function copyMine(me) {
  const now = () => {
    if (S === me && me.editing) { const ta = ctx.view.querySelector("textarea.cv-edit"); if (ta) ta.blur(); }
    return JSON.stringify([me.canvas, me.ink.items]);
  };
  const call = async (p) => { try { return await p; } catch { return { status: 0, data: {} }; } };
  const failed = (r) => ctx.toast(r.data.error || "could not save the copy", "error");
  if (me.imgPending) await commitPicture(me);
  let sent = now();
  const first = await call(ctx.post("/api/canvas/save-copy", { path: me.path, canvas: me.canvas, ink: { items: me.ink.items } }));
  if (!window.NotesDrafts.saved(first.status, first.data)) return failed(first);
  const copy = first.data.path;
  while (S === me) {
    if (me.imgPending) await commitPicture(me);
    const next = now();
    if (next === sent) break;
    let theirs;      // the copy as stored: it has its own drawing file
    try { theirs = await ctx.api("/api/canvas?path=" + encodeURIComponent(copy)); } catch (e) { return ctx.toast(e.message, "error"); }
    const [canvas, items] = JSON.parse(next);
    const body = { path: copy, base: theirs.hash, canvas };
    if (!me.ink.foreign) {
      const layer = theirs.canvas.nodes.find((n) => n.id === theirs.ink.node);
      canvas.nodes = canvas.nodes.filter((n) => n.id !== me.ink.node && n.id !== theirs.ink.node);
      if (layer) canvas.nodes.unshift(layer);
      if (layer || items.length) body.ink = { items, base: theirs.ink.hash };
    }
    const r = await call(ctx.post("/api/canvas/save", body));
    if (!window.NotesDrafts.saved(r.status, r.data)) return failed(r);
    sent = next;
  }
  ctx.toast("Your version saved as " + copy.split("/").pop());
  ctx.loadTree();
  if (S === me) reloadTheirs();
  else if (now() === sent) window.NotesDrafts.drop(draftKey(me.path));   // else: newer work stays kept
}
function reloadTheirs() {
  const cur = S.conflict;
  dropDraft(S.path);
  S.conflict = null; S.dirty = false;
  take(cur);
  build();
  setStatus("loaded their version");
  ctx.view.querySelector(".cv-conflict").hidden = true;
}

// ---- slide text + copy slide notes (step 3) ---------------------------------------------
async function ensureSlideText() {
  const pdf = S.presentation && S.presentation.pdf;
  if (!pdf) return;
  try { const d = await ctx.api("/api/slide-text?pdf=" + encodeURIComponent(pdf)); S.slideText.set(pdf, d.pages); ctx.view.dataset.slideText = "1"; return; } catch { /* not known yet */ }
  const me = S;
  try {
    const mod = await import("/static/attach.js");
    const pages = await mod.pdfText(fileUrl(pdf));
    const r = await ctx.post("/api/slide-text", { pdf, pages });
    if (r.status === 200 && S === me) {
      S.slideText.set(pdf, pages);
      // only the "near" texts change: merged into the open canvas (a drag may be running)
      const data = await ctx.api("/api/canvas?path=" + encodeURIComponent(S.path));
      if (S !== me) return;
      const fresh = new Map(data.canvas.nodes.map((n) => [n.id, n]));
      for (const n of S.canvas.nodes) {
        const f = fresh.get(n.id), L = linkFor(n, slidesOf(S.canvas), S.canvas.edges);
        if (f && f.notesApp && n.notesApp && L && f.notesApp.slide === L.slide) n.notesApp.near = f.notesApp.near;
      }
      refreshLinks(); renderPanel();
      ctx.view.dataset.slideText = "1";
    }
  } catch (e) { /* no text (scanned PDF, missing file): boxes keep slide + x/y */ }
}
async function copyNotes() {
  if (!S.presentation || !S.presentation.note) return;
  if (S.dirty || S.saving) { ctx.toast("Saving first, try again in a moment"); return; }
  setStatus("copying…");
  const r = await ctx.post("/api/canvas/copy-notes", { path: S.path, base: S.hash, note: S.presentation.note }).catch(() => ({ status: 0, data: {} }));
  if (r.status === 409) return showConflict(r.data.current);
  if (r.status !== 200) { setStatus(r.data.error || "copy failed", "error"); return; }
  take(r.data); build();
  setStatus(r.data.added ? `${r.data.added} box${r.data.added === 1 ? "" : "es"} added` : "nothing new to copy", "ok");
}
// Notes appear inside the canvas: on open, the text under each slide in
// the note lands in a box beside it, each slide once (a deleted box stays deleted; the
// "Copy slide notes" button brings it back). The note is never written. dataset.notesCopied =
// boxes added (tests wait for it).
async function autoCopyNotes() {
  const me = S, view = ctx.view;
  if (!S.presentation || !S.presentation.note) { view.dataset.notesCopied = "-"; return; }
  const r = await ctx.post("/api/canvas/copy-notes", { path: S.path, base: S.hash, note: S.presentation.note, auto: true })
    .catch(() => ({ status: 0, data: {} }));
  if (S !== me) return;                                   // left the canvas meanwhile
  if (r.status !== 200) { view.dataset.notesCopied = "error"; return; }   // e.g. changed on disk: the next open tries again
  if (r.data.added) {
    if (S.dirty) return showConflict(r.data);             // edited during the request: let the user choose
    take(r.data); build();
    setStatus(`${r.data.added} note${r.data.added === 1 ? "" : "s"} from ${S.presentation.note.split("/").pop().replace(/\.md$/i, "")}`, "ok");
  }
  view.dataset.notesCopied = String(r.data.added || 0);
}

// ---- slide highlights (Lectaria extras) -------------------------------------------
// "Highlight" (writable): drag over text on a slide. The mark is notesApp.hl on the SLIDE node
// ({id, x, y, w, h} as 0..1 of the slide, t = the words under it), saved with the canvas like every
// change (same debounce, hash and conflict rules). Its words come from the slide text: shown at once
// here (hlText), recomputed by the server on save (canvas.rs highlight_text). Click a mark to select
// it, Del removes it; the side panel lists them ("Highlights") and the course page per lecture.
const HL_HINT = "Highlight: drag over text on a slide to mark it (listed in the side panel and on the course page)";
const HL_ICON = '<svg class="ic" viewBox="0 0 16 16" aria-hidden="true"><path d="M2 12h12v2.5H2z" fill="#fde047" stroke="none"/><path d="M4 10L9.5 2.5l3 2L7 12H4z" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linejoin="round"/></svg>';
const hlOf = (s) => (s.notesApp && Array.isArray(s.notesApp.hl) ? s.notesApp.hl.filter((h) => h && typeof h.id === "string") : []);
function hlSpans(s) {
  const { esc } = ctx;
  return hlOf(s).map((h) => `<span class="cv-hl${S.hlSel && S.hlSel.id === h.id ? " sel" : ""}" data-hl="${esc(h.id)}" title="${esc(h.t || "")}"`
    + ` style="left:${h.x * 100}%;top:${h.y * 100}%;width:${h.w * 100}%;height:${h.h * 100}%"></span>`).join("");
}
function renderHls() {
  if (!S.world) return;
  for (const s of slidesOf(S.canvas)) {
    const box = S.world.querySelector(`.cv-node[data-id="${CSS.escape(s.id)}"] .cv-hls`);
    if (box) box.innerHTML = hlSpans(s);
  }
  ctx.view.dataset.highlights = String(slidesOf(S.canvas).reduce((n, s) => n + hlOf(s).length, 0));
}
function setHlMode(on) {
  if (on && !S.writable) return;
  if (on && S.drawMode) setDrawMode(false);
  if (on && S.arrowMode) act("arrow");
  S.hlMode = on;
  const b = ctx.view.querySelector('[data-act="highlight"]');
  if (b) { b.classList.toggle("on", on); b.setAttribute("aria-pressed", String(on)); }
  S.area.classList.toggle("hl-mode", on);
  S.hint.hidden = !on; S.hint.classList.toggle("pin", on);
  if (on) { S.hint.style.left = ""; S.hint.style.top = ""; S.hint.textContent = "Drag over text on a slide to highlight it (Esc: done)"; }
}
function selectHl(slideId, id) {
  S.hlSel = slideId ? { slide: slideId, id } : null;
  if (slideId) select(null);
  renderHls(); renderPanel();
}
function focusHl(slideId, id) {
  const s = nodeById(slideId), h = s && hlOf(s).find((x) => x.id === id);
  if (!h) return;
  const r = S.area.getBoundingClientRect();
  S.zoom = Math.min(1.5, Math.max(S.zoom, 0.8));
  const cx = s.x + (h.x + h.w / 2) * s.width, cy = s.y + (h.y + h.h / 2) * s.height;
  S.pan = { x: r.width / 2 - cx * S.zoom, y: r.height / 2 - cy * S.zoom };
  applyTransform();
  selectHl(slideId, id);
}
function deleteHl() {
  if (!S.hlSel) return false;
  const s = nodeById(S.hlSel.slide);
  if (s && s.notesApp && Array.isArray(s.notesApp.hl)) {
    s.notesApp.hl = s.notesApp.hl.filter((h) => h.id !== S.hlSel.id);
    if (!s.notesApp.hl.length) delete s.notesApp.hl;
  }
  S.hlSel = null;
  renderHls(); changed();
  return true;
}
// the words under a rectangle (same rule as canvas.rs highlight_text)
export function hlText(lines, W, H, r) {
  const x0 = r.x * W, y0 = r.y * H, x1 = (r.x + r.w) * W, y1 = (r.y + r.h) * H, parts = [];
  for (const ln of [...lines].sort((a, b) => (a.y - b.y) || (a.x - b.x))) {
    if (ln.h <= 0 || ln.w <= 0) continue;
    if (Math.min(y1, ln.y + ln.h) - Math.max(y0, ln.y) < 0.4 * ln.h) continue;
    const a = Math.max(x0, ln.x), b = Math.min(x1, ln.x + ln.w);
    if (b <= a) continue;
    const t = ln.t, n = t.length;
    let i0 = Math.max(0, Math.min(n, Math.floor((a - ln.x) / ln.w * n + 1e-6))), i1 = Math.max(0, Math.min(n, Math.ceil((b - ln.x) / ln.w * n - 1e-6)));
    while (i0 > 0 && i0 < n && !/\s/.test(t[i0]) && !/\s/.test(t[i0 - 1])) i0--;   // started inside a word
    while (i1 > 0 && i1 < n && !/\s/.test(t[i1 - 1]) && !/\s/.test(t[i1])) i1++;   // ended inside a word
    const w = t.slice(i0, i1).trim();
    if (w) parts.push(w);
  }
  return parts.join(" ").slice(0, 2000);
}
async function pageText(s) {
  const m = slideMeta(s);
  if (!m || typeof m.pdf !== "string") return null;
  if (!S.slideText.has(m.pdf)) {
    try { const d = await ctx.api("/api/slide-text?pdf=" + encodeURIComponent(m.pdf)); S.slideText.set(m.pdf, d.pages); } catch { S.slideText.set(m.pdf, null); }
  }
  const pages = S.slideText.get(m.pdf);
  return pages ? pages[String(m.page)] || null : null;
}
function startHighlight(e, s, hitHl) {
  const el = elOf(s.id);
  if (!el) return;
  const p0 = toWorld(e.clientX, e.clientY);
  S.area.setPointerCapture(e.pointerId);
  const live = document.createElement("span");
  live.className = "cv-hl live";
  el.querySelector(".cv-hls").appendChild(live);
  const clamp = (v) => Math.min(1, Math.max(0, v));
  let rect = null;
  const move = (ev) => {
    const p = toWorld(ev.clientX, ev.clientY);
    const xa = clamp((Math.min(p0.x, p.x) - s.x) / s.width), xb = clamp((Math.max(p0.x, p.x) - s.x) / s.width);
    const ya = clamp((Math.min(p0.y, p.y) - s.y) / s.height), yb = clamp((Math.max(p0.y, p.y) - s.y) / s.height);
    rect = { x: xa, y: ya, w: xb - xa, h: yb - ya };
    Object.assign(live.style, { left: xa * 100 + "%", top: ya * 100 + "%", width: (xb - xa) * 100 + "%", height: (yb - ya) * 100 + "%" });
  };
  onGesture(move, async (ev, cancelled) => {
    live.remove();
    // a click (no drag) on a mark selects it; a click elsewhere does nothing
    if (cancelled || !rect || rect.w * s.width * S.zoom < 6 || rect.h * s.height * S.zoom < 4) {
      if (hitHl) selectHl(s.id, hitHl.dataset.hl);
      return;
    }
    const e2 = await pageText(s);
    let r = rect;
    if (e2 && Array.isArray(e2.lines) && e2.w > 0 && e2.h > 0) {
      // snap to the lines it covers (top of the first to the bottom of the last), like a text marker
      const hit = e2.lines.filter((ln) => ln.h > 0 && Math.min((r.y + r.h) * e2.h, ln.y + ln.h) - Math.max(r.y * e2.h, ln.y) >= 0.4 * ln.h
        && Math.min((r.x + r.w) * e2.w, ln.x + ln.w) > Math.max(r.x * e2.w, ln.x));
      if (hit.length) {
        const ya = Math.min(...hit.map((l) => l.y)) / e2.h, yb = Math.max(...hit.map((l) => l.y + l.h)) / e2.h;
        r = { x: r.x, y: clamp(ya - 0.004), w: r.w, h: Math.min(1 - clamp(ya - 0.004), yb - ya + 0.008) };
      }
    }
    const h = { id: newId(), x: round4(r.x), y: round4(r.y), w: round4(r.w), h: round4(r.h),
      t: e2 && Array.isArray(e2.lines) ? hlText(e2.lines, e2.w, e2.h, r) : "" };
    if (!s.notesApp || typeof s.notesApp !== "object") s.notesApp = {};   // a slide found by its name stays found by its name
    if (!Array.isArray(s.notesApp.hl)) s.notesApp.hl = [];
    s.notesApp.hl.push(h);
    S.hlSel = { slide: s.id, id: h.id };
    renderHls();
    changed();
  });
}
