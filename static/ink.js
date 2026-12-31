// Ink on a canvas:
// drawing the strokes and shapes, hit tests for the eraser and the lasso. The file format
// and the SVG the server writes are in src/ink.rs; the same picture is drawn here.
// Item: {id, k: pen|hl|rect|ellipse|line|arrow, c: "#rrggbb", w, p: [[x, y(, pressure)], ...]}
"use strict";

export const COLORS = ["#111111", "#1e5bd8", "#d62828", "#1f8a3b", "#f4c430", "#ffffff"];
export const COLOR_NAMES = ["Black", "Blue", "Red", "Green", "Yellow", "White"];
export const WIDTHS = { pen: [1.5, 3, 6], hl: [10, 18, 28] };   // thin, medium, thick
export const HL_OPACITY = 0.35;
const f = (v) => { const r = Math.round(v * 100) / 100; return String(r); };
const pt = (p) => `${f(p[0])} ${f(p[1])}`;

// pressure 0.5 (mouse, finger) = the chosen width; a pencil goes from 0.25x to 1.75x
const widthAt = (it, p) => it.w * (0.25 + 1.5 * (p.length === 3 ? p[2] : 0.5));
export function penRuns(it) {
  const pts = it.p;
  if (pts.length === 1) return [[widthAt(it, pts[0]), [pts[0], pts[0]]]];
  const runs = [];
  for (let i = 1; i < pts.length; i++) {
    const w = Math.max(0.5, Math.round((widthAt(it, pts[i - 1]) + widthAt(it, pts[i])) / 2 * 2) / 2);
    const last = runs[runs.length - 1];
    if (last && last[0] === w) last[1].push(pts[i]); else runs.push([w, [pts[i - 1], pts[i]]]);
  }
  return runs;
}
export function arrowHead(it) {
  const [[x1, y1], [x2, y2]] = it.p;
  const a = Math.atan2(y2 - y1, x2 - x1), s = Math.max(10, it.w * 4);
  return [[x2, y2], [x2 - s * Math.cos(a - 0.45), y2 - s * Math.sin(a - 0.45)], [x2 - s * Math.cos(a + 0.45), y2 - s * Math.sin(a + 0.45)]];
}
export function itemSvg(it, cls = "") {
  const c = it.c, w = it.w, pts = it.p, id = ` data-id="${it.id}"${cls ? ` class="${cls}"` : ""}`;
  const sw = `stroke="${c}" stroke-width="${f(w)}"`;
  if (it.k === "hl" || (it.k === "pen" && !pts.some((p) => p.length === 3))) {
    const q = pts.length === 1 ? [pts[0], pts[0]] : pts;
    return `<path${id} d="M${q.map(pt).join(" L")}" ${sw}${it.k === "hl" ? ` stroke-opacity="${HL_OPACITY}"` : ""}/>`;
  }
  if (it.k === "pen") return `<g${id} stroke="${c}">` + penRuns(it).map(([rw, run]) => `<path d="M${run.map(pt).join(" L")}" stroke-width="${f(rw)}"/>`).join("") + "</g>";
  const [[x1, y1], [x2, y2]] = pts;
  if (it.k === "rect") return `<rect${id} x="${f(Math.min(x1, x2))}" y="${f(Math.min(y1, y2))}" width="${f(Math.abs(x2 - x1))}" height="${f(Math.abs(y2 - y1))}" ${sw}/>`;
  if (it.k === "ellipse") return `<ellipse${id} cx="${f((x1 + x2) / 2)}" cy="${f((y1 + y2) / 2)}" rx="${f(Math.abs(x2 - x1) / 2)}" ry="${f(Math.abs(y2 - y1) / 2)}" ${sw}/>`;
  const line = `<path d="M${f(x1)} ${f(y1)} L${f(x2)} ${f(y2)}" ${sw}/>`;
  if (it.k === "line") return line.replace("<path ", `<path${id} `);
  return `<g${id}>${line}<path d="M${arrowHead(it).map(pt).join(" L")} Z" fill="${c}" stroke="${c}" stroke-width="${f(Math.max(1, w / 2))}"/></g>`;
}
export const svgBody = (items, cls = (it) => "") => items.map((it) => itemSvg(it, cls(it))).join("");

// the item as a polyline (for hit tests): strokes = their points, shapes = their outline
export function outline(it) {
  if (it.k === "pen" || it.k === "hl") return it.p;
  const [[x1, y1], [x2, y2]] = it.p;
  if (it.k === "line") return it.p;
  if (it.k === "arrow") { const h = arrowHead(it); return [[x1, y1], [x2, y2], h[1], [x2, y2], h[2]]; }
  if (it.k === "rect") return [[x1, y1], [x2, y1], [x2, y2], [x1, y2], [x1, y1]];
  const cx = (x1 + x2) / 2, cy = (y1 + y2) / 2, rx = Math.abs(x2 - x1) / 2, ry = Math.abs(y2 - y1) / 2, out = [];
  for (let i = 0; i <= 48; i++) { const a = i / 48 * 2 * Math.PI; out.push([cx + rx * Math.cos(a), cy + ry * Math.sin(a)]); }
  return out;
}
function segDist(px, py, a, b) {
  const dx = b[0] - a[0], dy = b[1] - a[1], l = dx * dx + dy * dy;
  const t = l ? Math.max(0, Math.min(1, ((px - a[0]) * dx + (py - a[1]) * dy) / l)) : 0;
  return Math.hypot(px - (a[0] + t * dx), py - (a[1] + t * dy));
}
// stroke eraser: does a circle of radius r at (x, y) touch the item?
export function touches(it, x, y, r) {
  const o = outline(it), reach = r + (it.k === "pen" ? it.w * 0.9 : it.w / 2);
  if (o.length === 1) return Math.hypot(x - o[0][0], y - o[0][1]) <= reach;
  for (let i = 1; i < o.length; i++) if (segDist(x, y, o[i - 1], o[i]) <= reach) return true;
  return false;
}
function inPoly(x, y, poly) {
  let inside = false;
  for (let i = 0, j = poly.length - 1; i < poly.length; j = i++) {
    const [xi, yi] = poly[i], [xj, yj] = poly[j];
    if ((yi > y) !== (yj > y) && x < (xj - xi) * (y - yi) / (yj - yi) + xi) inside = !inside;
  }
  return inside;
}
// lasso: an item is taken when most of it lies inside the loop (like OneNote)
export function inLasso(it, poly) {
  if (poly.length < 3) return false;
  const o = outline(it);
  return o.filter((p) => inPoly(p[0], p[1], poly)).length / o.length > 0.5;
}
export function bounds(items) {
  let x0 = Infinity, y0 = Infinity, x1 = -Infinity, y1 = -Infinity;
  for (const it of items) for (const p of outline(it)) { x0 = Math.min(x0, p[0]); y0 = Math.min(y0, p[1]); x1 = Math.max(x1, p[0]); y1 = Math.max(y1, p[1]); }
  return x0 === Infinity ? null : { x: x0, y: y0, w: x1 - x0, h: y1 - y0 };
}
export const moved = (it, dx, dy) => ({ ...it, p: it.p.map((p) => [Math.round((p[0] + dx) * 10) / 10, Math.round((p[1] + dy) * 10) / 10, ...p.slice(2)]) });
// Shift while drawing a shape: square / circle, or a line at a multiple of 45 degrees
export function constrain(kind, a, b) {
  const dx = b[0] - a[0], dy = b[1] - a[1];
  if (kind === "rect" || kind === "ellipse") { const s = Math.max(Math.abs(dx), Math.abs(dy)); return [a[0] + Math.sign(dx || 1) * s, a[1] + Math.sign(dy || 1) * s]; }
  const ang = Math.round(Math.atan2(dy, dx) / (Math.PI / 4)) * (Math.PI / 4), len = Math.hypot(dx, dy);
  return [a[0] + Math.cos(ang) * len, a[1] + Math.sin(ang) * len];
}
