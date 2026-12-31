// Paste / drop / attach files in the editor (milestone 4). Loaded on demand by app.js.
//   PDF   -> stored once in the attachment folder, every page rendered in the browser
//            (pdf.js) to "<name>-p001.png", ... and embedded below a source link
//   image -> stored ("Pasted image <timestamp>.png" for clipboard screenshots) and embedded
// The server stores files only via POST /api/attachments (never overwrites, picks
// Obsidian's attachment folder, answers the link text to use).
import * as pdfjs from "./vendor/pdfjs/pdf.min.mjs";

pdfjs.GlobalWorkerOptions.workerSrc = "/static/vendor/pdfjs/pdf.worker.min.mjs";

const PAGE_WIDTH = 1600;   // px of the rendered page images: slides stay readable, files stay small
const MAX_PAGES = 300;

async function upload(note, name, blob, type) {
  const r = await fetch(`/api/attachments?note=${encodeURIComponent(note)}&name=${encodeURIComponent(name)}`,
    { method: "POST", headers: { "Content-Type": type }, body: blob }).catch(() => null);
  const data = r ? await r.json().catch(() => ({})) : {};
  if (!r || !window.NotesDrafts.stored(r.status, data)) {
    throw new Error(data.error || (!r ? "offline" : r.ok ? "no answer from the app (logged out?)" : `upload failed (${r.status})`));
  }
  return data; // {path, name, link}
}

const stamp = () => {
  const d = new Date(), p = (n) => String(n).padStart(2, "0");
  return `${d.getFullYear()}${p(d.getMonth() + 1)}${p(d.getDate())}${p(d.getHours())}${p(d.getMinutes())}${p(d.getSeconds())}`;
};

export async function pageCount(file) {
  const doc = await pdfjs.getDocument({ data: new Uint8Array(await file.arrayBuffer()), isEvalSupported: false }).promise;
  const n = doc.numPages;
  await doc.destroy();
  return n;
}

async function attachPdf(note, file, progress, maxPages) {
  const bytes = new Uint8Array(await file.arrayBuffer());
  progress(`Storing ${file.name}…`);
  const pdf = await upload(note, file.name, new Blob([bytes], { type: "application/pdf" }), "application/pdf");
  const stem = pdf.name.replace(/\.pdf$/i, "");
  // pdf.js takes ownership of the buffer it is given: pass a copy
  const doc = await pdfjs.getDocument({ data: bytes.slice(), isEvalSupported: false }).promise;
  const n = Math.min(doc.numPages, maxPages);
  const lines = [`Quelle: [[${pdf.link}]]`];
  try {
    for (let i = 1; i <= n; i++) {
      progress(`Page ${i} of ${n}…`, i / n);
      const page = await doc.getPage(i);
      const base = page.getViewport({ scale: 1 });
      const viewport = page.getViewport({ scale: Math.min(4, PAGE_WIDTH / base.width) });
      const canvas = document.createElement("canvas");
      canvas.width = Math.round(viewport.width);
      canvas.height = Math.round(viewport.height);
      const ctx = canvas.getContext("2d");
      ctx.fillStyle = "#fff"; // slides with transparent background stay white
      ctx.fillRect(0, 0, canvas.width, canvas.height);
      await page.render({ canvasContext: ctx, viewport }).promise;
      const blob = await new Promise((res) => canvas.toBlob(res, "image/png"));
      const img = await upload(note, `${stem}-p${String(i).padStart(3, "0")}.png`, blob, "image/png");
      lines.push("", `![[${img.link}]]`);
      page.cleanup();
    }
  } finally {
    await doc.destroy();
  }
  if (doc.numPages > n) lines.push("", `(pages ${n + 1}–${doc.numPages} not imported)`);
  return lines.join("\n");
}

export async function attachImage(note, file) {
  const type = file.type || "image/png";
  const ext = { "image/png": ".png", "image/jpeg": ".jpg", "image/webp": ".webp" }[type];
  if (!ext) throw new Error(`${file.name || "this file"}: only PDF, PNG, JPEG or WebP`);
  // clipboard screenshots arrive as "image.png": name them like Obsidian does
  const name = !file.name || /^image\.(png|jpe?g|webp)$/i.test(file.name) ? `Pasted image ${stamp()}${ext}` : file.name;
  const img = await upload(note, name, file, type);
  return `![[${img.link}]]`;
}

/**
 * attachFiles(note, files, {progress(msg, fraction), confirmPages(n) -> bool|number})
 * -> Markdown to insert at the cursor. Throws with a readable message.
 */
export async function attachFiles(note, files, opts = {}) {
  const progress = opts.progress || (() => {});
  const blocks = [];
  for (const file of files) {
    const isPdf = file.type === "application/pdf" || /\.pdf$/i.test(file.name || "");
    if (isPdf) {
      let max = MAX_PAGES;
      if (opts.confirmPages) {
        const n = await pageCount(file);
        const answer = await opts.confirmPages(n, file.name);
        if (answer === false) continue;
        if (typeof answer === "number") max = Math.min(answer, MAX_PAGES);
      }
      blocks.push(await attachPdf(note, file, progress, max));
    } else {
      // a picture that is not stored is handed to opts.keep; the others still go in
      try { blocks.push(await attachImage(note, file)); } catch (e) { if (!opts.keep) throw e; opts.keep(file, e.message); }
    }
  }
  return blocks.join("\n\n");
}

/**
 * pdfText(url) -> {"<page>": {w, h, lines: [{t, x, y, w, h}]}} in the pixels of the page
 * images above (1600 wide), for "nearest slide text" of canvas boxes (M10). Text pieces on
 * the same baseline are joined into one line. Scanned pages give no lines.
 */
export async function pdfText(url, maxPages = MAX_PAGES) {
  const r = await fetch(url);
  if (!r.ok) throw new Error("PDF not readable (" + r.status + ")");
  const doc = await pdfjs.getDocument({ data: new Uint8Array(await r.arrayBuffer()), isEvalSupported: false }).promise;
  const out = {};
  try {
    for (let i = 1; i <= Math.min(doc.numPages, maxPages); i++) {
      const page = await doc.getPage(i);
      const base = page.getViewport({ scale: 1 });
      const viewport = page.getViewport({ scale: Math.min(4, PAGE_WIDTH / base.width) });
      const tc = await page.getTextContent();
      const pieces = [];
      for (const it of tc.items) {
        if (!it.str || !it.str.trim()) continue;
        const tx = pdfjs.Util.transform(viewport.transform, it.transform);
        const fh = Math.hypot(tx[2], tx[3]) || 10;
        pieces.push({ t: it.str, x: tx[4], y: tx[5] - fh, w: it.width * viewport.scale, h: fh });
      }
      pieces.sort((a, b) => (a.y - b.y) || (a.x - b.x));
      const lines = [];
      for (const p of pieces) {
        const last = lines[lines.length - 1];
        if (last && Math.abs(last.y - p.y) < Math.max(last.h, p.h) * 0.5 && p.x - (last.x + last.w) < p.h * 2) {
          last.t += (p.x - (last.x + last.w) > p.h * 0.2 ? " " : "") + p.t;
          const right = Math.max(last.x + last.w, p.x + p.w);
          last.x = Math.min(last.x, p.x); last.w = right - last.x; last.h = Math.max(last.h, p.h);
        } else lines.push({ ...p });
      }
      out[String(i)] = { w: Math.round(viewport.width), h: Math.round(viewport.height), lines: lines.slice(0, 400) };
      page.cleanup();
    }
  } finally {
    await doc.destroy();
  }
  return out;
}
