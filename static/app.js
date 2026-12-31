// Lectaria frontend (the notes-app repo; no build step).
// Routes: #/n/<path>[?h=<heading-id>]   note
//         #/graph                       whole-vault graph
//         #/graph?n=<path>[&d=1..3]      local graph around a note
//         #/graph?since=YYYY-MM-DD       whole graph, notes new since the date ringed
//         #/new[?since=YYYY-MM-DD]       notes and links added since a date
//         #/settings                     subjects, groups, semesters, ignore list
//         #/search?q=words               full-text search
//         #/ai                           AI change log (M6)
//         #/tags, #/tag/<name>           tags, notes with a tag (M7)
//         #/semesters                    semester archive + start the next semester (M7)
//         #/c/<path>[?box=<id>]          canvas (M10, static/canvas.js), centred on a box
//         #/review[?subject=<name>]      review cards from the Begriff notes (static/study.js)
//         #/courses, #/course/<name>     course index: Begriffe, law articles, lectures, highlights
//         #/                            home note
// Read-only extra spaces (M9): the page URL carries ?space=<id> (/?space=<id>#/...);
// every API call of the page then goes to that space. No ?space = the vault.
"use strict";
(() => {
  const $ = (s) => document.querySelector(s);
  const app = $("#app"), view = $("#view");
  const narrow = () => window.matchMedia("(max-width: 900px)").matches;
  const HOME_CANDIDATES = ["Home.md", "Welcome.md", "Willkommen.md", "index.md", "README.md"];
  const SPACE = new URLSearchParams(location.search).get("space") || "";
  // add ?space= to an API URL when this page shows a read-only space (M9)
  const sq = (url) => SPACE ? url + (url.includes("?") ? "&" : "?") + "space=" + encodeURIComponent(SPACE) : url;
  let spaceName = "";      // name of the space shown ("" = the vault)
  let notes = [];          // all note paths (incl. drawings), from the tree
  let currentPath = null;  // note shown in the view (null in graph views)
  let currentPlain = false;   // a slide-picture note shown as text (?view=note)
  let lastNote = null;     // last note shown (for "l" from the graph)
  let graphInstance = null, miniInstance = null, graphToken = 0;

  const esc = (s) => String(s).replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));
  const enc = (p) => p.split("/").map(encodeURIComponent).join("/");
  const isCanvas = (p) => /\.canvas$/i.test(p);
  const noteHref = (p) => (isCanvas(p) ? "#/c/" : "#/n/") + enc(p);
  const localHref = (p, d) => "#/graph?n=" + encodeURIComponent(p) + (d ? "&d=" + d : "");
  const title = (p) => p.split("/").pop().replace(/\.excalidraw\.md$/i, "").replace(/\.md$/i, "").replace(/\.canvas$/i, "");
  const fmt = (n) => n.toLocaleString("de-CH");
  const tagHref = (t) => "#/tag/" + encodeURIComponent(t);
  const notesN = (n) => fmt(n) + (n === 1 ? " note" : " notes");

  // Offline (M7): the service worker answers from its copy when the server cannot be
  // reached and marks it with X-Offline; the banner says so until the server answers again.
  function setOffline(on, when) {
    const b = $("#offline");
    if (!b) return;
    b.hidden = !on;
    if (on) b.textContent = "Offline (or not signed in): showing the copy this device saved"
      + (when ? " on " + new Date(when).toLocaleString("de-CH", { dateStyle: "medium", timeStyle: "short" }) : "")
      + ". Changes cannot be saved.";
  }
  async function api(url) {
    let r;
    try { r = await fetch(sq(url), { headers: { Accept: "application/json" } }); } catch (e) {
      setOffline(true); throw new Error("offline: the server cannot be reached");
    }
    setOffline(!!r.headers.get("X-Offline"), r.headers.get("X-Cached-At"));
    const data = await r.json().catch(() => ({}));
    if (!r.ok) throw new Error(data.error || r.statusText);
    return data;
  }
  if ("serviceWorker" in navigator) navigator.serviceWorker.register("/sw.js").catch(() => { /* http on a LAN name: no offline */ });

  // ---- settings (per browser) ---------------------------------------------
  const store = {
    get(k, d) { try { const v = localStorage.getItem(k); return v === null ? d : v; } catch { return d; } },
    set(k, v) { try { localStorage.setItem(k, v); } catch { /* private mode */ } },
  };
  const flag = (k, d) => store.get(k, d ? "1" : "0") === "1";

  // ---- panels --------------------------------------------------------------
  function initPanels() {
    if (narrow()) { app.classList.remove("show-left", "show-right"); return; }
    if (store.get("panel.left") === "0") app.classList.remove("show-left");
    if (store.get("panel.right") === "0") app.classList.remove("show-right");
  }
  function toggle(side) {
    if (narrow()) app.classList.remove(side === "left" ? "show-right" : "show-left");
    const on = app.classList.toggle("show-" + side);
    if (!narrow()) store.set("panel." + side, on ? "1" : "0");
    setTimeout(() => { if (graphInstance) graphInstance.resize(); if (miniInstance) miniInstance.resize(); }, 0);
  }
  $("#btn-left").onclick = () => toggle("left");
  // the canvas's "Boxes by slide" panel folds away on its own, remembered
  // per device; notes keep their panel. On a phone the panel is a closed drawer anyway.
  if (store.get("canvas.panel") === "0") app.classList.add("cv-fold");
  function foldCanvasPanel(fold) {
    if (fold === undefined) fold = !(app.classList.contains("cv-fold") || !app.classList.contains("show-right"));
    app.classList.toggle("cv-fold", fold);
    if (!fold && !app.classList.contains("show-right")) { app.classList.add("show-right"); store.set("panel.right", "1"); }
    store.set("canvas.panel", fold ? "0" : "1");
    setTimeout(() => { const c = canvasMod && canvasMod.current(); if (c) window.dispatchEvent(new Event("resize")); }, 0);
  }
  $("#cv-fold").onclick = () => foldCanvasPanel(true);
  $("#cv-unfold").onclick = () => foldCanvasPanel(false);
  $("#btn-panels").onclick = () => {
    closeMenus();
    const on = !(app.classList.contains("show-left") || app.classList.contains("show-right"));
    for (const side of ["left", "right"]) { app.classList.toggle("show-" + side, on); if (!narrow()) store.set("panel." + side, on ? "1" : "0"); }
    $("#btn-panels").firstChild.textContent = on ? "Hide side panels " : "Show side panels ";
    setTimeout(() => { if (graphInstance) graphInstance.resize(); if (miniInstance) miniInstance.resize(); }, 0);
  };
  // ---- menus (More, the note's ..., the graph's Options, the canvas's ...): one kind -------
  function closeMenus(except) {
    document.querySelectorAll(".menu-pop:not([hidden])").forEach((m) => {
      if (m === except) return;
      m.hidden = true;
      const b = m.parentElement.querySelector("[aria-haspopup]");
      if (b) b.setAttribute("aria-expanded", "false");
    });
  }
  document.addEventListener("click", (e) => {
    const b = e.target.closest("[aria-haspopup]");
    const inMenu = e.target.closest(".menu-pop");
    if (b && b.parentElement.querySelector(".menu-pop")) {
      const m = b.parentElement.querySelector(".menu-pop");
      closeMenus(m);
      m.hidden = !m.hidden;
      b.setAttribute("aria-expanded", String(!m.hidden));
      return;
    }
    if (inMenu && (e.target.closest("a, button") || e.target.closest("[data-close]"))) { closeMenus(); return; }
    if (!inMenu) closeMenus();
  });
  $("#scrim").onclick = () => app.classList.remove("show-left", "show-right");
  const setMode = (mode) => { app.dataset.mode = mode; };

  // ---- settings changed from the current page (hide a folder in the tree or graph) ----------
  // read, change, write with the hash the server gave (409 = someone saved meanwhile: once more)
  async function patchSettings(change) {
    for (let i = 0; i < 2; i++) {
      const st = await api("/api/settings");
      const next = change(JSON.parse(JSON.stringify(st.settings)));
      const r = await fetch("/api/settings", { method: "PUT", headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ settings: next, base: st.hash }) });
      if (r.status === 409) continue;
      const data = await r.json().catch(() => ({}));
      if (!r.ok) throw new Error(data.error || r.statusText);
      return data.settings;
    }
    throw new Error("the settings changed meanwhile; try again");
  }
  // one small menu at the pointer (right-click / "..." on a folder, right-click in the graph)
  const ctxMenu = document.createElement("div");
  ctxMenu.className = "menu-pop ctx-menu";
  ctxMenu.id = "ctx-menu";
  ctxMenu.setAttribute("role", "menu");
  ctxMenu.hidden = true;
  document.body.appendChild(ctxMenu);
  function openCtxMenu(x, y, items) {
    closeMenus();
    ctxMenu.innerHTML = items.map((it, i) => it === "-" ? '<div class="sep"></div>'
      : `<button type="button" role="menuitem" data-i="${i}">${esc(it.label)}</button>`).join("");
    ctxMenu.querySelectorAll("button").forEach((b) => { b.onclick = () => { ctxMenu.hidden = true; items[+b.dataset.i].act(); }; });
    ctxMenu.hidden = false;
    const r = ctxMenu.getBoundingClientRect();
    ctxMenu.style.left = Math.max(8, Math.min(x, innerWidth - r.width - 8)) + "px";
    ctxMenu.style.top = Math.max(8, Math.min(y, innerHeight - r.height - 8)) + "px";
    const first = ctxMenu.querySelector("button");
    if (first) first.focus();
  }
  async function hideFolder(path) {
    try { await patchSettings((st) => ({ ...st, ignore: [...st.ignore.filter((x) => x !== path), path] })); }
    catch (e) { toast("Could not hide: " + e.message, "error"); return; }
    await loadTree();
    toast(`Hidden: ${path} (More > Settings > Hidden folders to show it again)`);
    const cur = currentPath || "";
    if (cur.startsWith(path + "/")) location.hash = "#/";
    else if (app.dataset.mode === "graph" || app.dataset.mode === "page") route();
  }

  // ---- tree ------------------------------------------------------------------
  // Server order: notes first, then folders with notes; attachment-only folders
  // only when "attachments" is on. Folders start collapsed; the active note's
  // folders open.
  function renderTree(node) {
    const items = node.children.map((c) => {
      if (c.type === "dir") {
        const badge = c.notes ? `<span class="count">${fmt(c.notes)}</span>` : "";
        const more = settingsWritable ? `<button type="button" class="folder-more" title="More for ${esc(c.path)}" aria-label="More for folder ${esc(c.name)}">…</button>` : "";
        return `<li><details data-path="${esc(c.path)}"${c.notes ? "" : ' class="att"'}><summary><span class="nm">${esc(c.name)}</span>${more}${badge}</summary>${renderTree(c)}</details></li>`;
      }
      if (c.type === "note" || c.type === "drawing" || c.type === "canvas") {
        notes.push(c.path);
        const cls = [c.type === "drawing" || c.type === "canvas" ? c.type : "", c.cur === false ? "old" : ""].filter(Boolean).join(" ");
        const tip = c.path + (c.note ? ` · lecture canvas of the note ${c.note}` : "") + (c.sem ? ` · ${c.sem}` : "") + (c.subject ? ` · ${c.subject}` : "");
        if (c.note) notes.push(c.note);
        return `<li><a href="${noteHref(c.path)}"${cls ? ` class="${cls}"` : ""} data-path="${esc(c.path)}"${c.note ? ` data-note="${esc(c.note)}"` : ""} title="${esc(tip)}">${esc(title(c.path))}</a></li>`;
      }
      return `<li><a class="file" href="${esc(sq("/api/file?path=" + enc(c.path)))}" target="_blank" rel="noopener" title="${esc(c.path)}">${esc(c.name)}</a></li>`;
    });
    return `<ul>${items.join("")}</ul>`;
  }
  let currentSemester = "";
  let settingsWritable = false;   // hide/unhide folders from the tree (settings file; not in spaces)
  let writable = false;      // server started with NOTES_APP_WRITE=1
  let diagramAi = false;     // "Describe diagram" available (NOTES_APP_RUNNER_URL set, M8)
  async function loadTree() {
    notes = [];
    const att = flag("tree.attachments", false);
    const tree = await api("/api/tree" + (att ? "?attachments=1" : ""));
    currentSemester = tree.current_semester || "";
    settingsWritable = !!tree.settings_writable;
    writable = !!tree.writable;
    diagramAi = !!tree.diagram_ai;
    renderSpaces(tree.spaces || [], tree.space);
    app.classList.toggle("writable", writable);
    $("#btn-new").hidden = !writable || !!SPACE;
    swInput.placeholder = writable ? "Type to open, search or create a note…" : "Type to open or search a note…";
    $("#tree").innerHTML = tree.groups.filter((g) => g.children.length).map((g) =>
      `<details class="group" open data-group="${esc(g.name)}"><summary><i style="background:${esc(g.color)}"></i>${esc(g.name)}<span class="count">${fmt(g.notes)}</span></summary>${renderTree(g)}</details>`).join("");
    if (tree.hidden && settingsWritable) $("#tree").insertAdjacentHTML("beforeend",
      `<a class="tree-hidden" href="#/settings?hidden">${tree.hidden} hidden folder${tree.hidden === 1 ? "" : "s"}</a>`);
    $("#tree").dataset.notes = String(tree.notes);
    $("#tree").classList.toggle("dim-old", !SPACE && flag("tree.dimOld", true));
    markActive(currentPath);
  }
  function folderMenu(path, x, y) {
    openCtxMenu(x, y, [writable && !SPACE && { label: "Rename or move folder… (F2)", act: () => openRename(path) },
                       settingsWritable && { label: "Hide folder", act: () => hideFolder(path) },
                       settingsWritable && { label: "Hide in the graph only", act: () => hideInGraph([path]) }].filter(Boolean));
  }
  $("#tree").addEventListener("click", (e) => {
    const b = e.target.closest(".folder-more");
    if (!b) return;
    e.preventDefault(); e.stopPropagation();          // not: open/close the folder
    const r = b.getBoundingClientRect();
    folderMenu(b.closest("details").dataset.path, r.left, r.bottom + 4);
  });
  function entryMenu(a, x, y) {
    if (!writable || SPACE) return false;
    const lecture = !!a.dataset.note;
    openCtxMenu(x, y, [{ label: lecture ? "Rename or move lecture… (F2)" : "Rename or move… (F2)", act: () => renameEntry(a) }]);
    return true;
  }
  function treeMenuAt(target, x, y) {
    const a = target.closest("a[data-path]");
    if (a) return entryMenu(a, x, y);
    const sm = target.closest("details[data-path] > summary");
    if (sm && (settingsWritable || writable)) { folderMenu(sm.parentElement.dataset.path, x, y); return true; }
    return false;
  }
  $("#tree").addEventListener("contextmenu", (e) => {
    if (longPress.fired) { e.preventDefault(); return; }
    if (treeMenuAt(e.target, e.clientX, e.clientY)) e.preventDefault();
  });
  // phone: long-press an entry (500 ms, finger still) opens the same menu; the click after it is dropped
  const longPress = { timer: 0, fired: false, x: 0, y: 0 };
  $("#tree").addEventListener("pointerdown", (e) => {
    longPress.fired = false;
    if (e.pointerType === "mouse" || !(writable && !SPACE)) return;
    const t = e.target, x = e.clientX, y = e.clientY;
    longPress.x = x; longPress.y = y;
    clearTimeout(longPress.timer);
    longPress.timer = setTimeout(() => { if (treeMenuAt(t, x, y)) { longPress.fired = true; if (navigator.vibrate) navigator.vibrate(10); } }, 500);
  });
  const cancelLong = (e) => { if (e.type !== "pointermove" || Math.hypot(e.clientX - longPress.x, e.clientY - longPress.y) > 8) clearTimeout(longPress.timer); };
  ["pointerup", "pointercancel", "pointermove"].forEach((t) => $("#tree").addEventListener(t, cancelLong));
  $("#tree").addEventListener("click", (e) => { if (longPress.fired) { e.preventDefault(); e.stopPropagation(); longPress.fired = false; } }, true);
  function markActive(path) {
    document.querySelectorAll("#tree a.active").forEach((a) => a.classList.remove("active"));
    if (!path) return;
    // a lecture note shows as its canvas in the list (one entry): its Note view marks the canvas
    const all = [...document.querySelectorAll("#tree a[data-path]")];
    const a = all.find((x) => x.dataset.path === path) || all.find((x) => x.dataset.note === path);
    if (!a) return;
    a.classList.add("active");
    for (let d = a.closest("details"); d; d = d.parentElement.closest("details")) d.open = true;
    const box = $("#left"), r = a.getBoundingClientRect(), b = box.getBoundingClientRect();
    if (r.top < b.top + 40 || r.bottom > b.bottom) box.scrollTop += r.top - b.top - b.height / 3;
    box.scrollLeft = 0;
  }

  // ---- note view -------------------------------------------------------------
  function sidePanels(note) {
    // the title is shown big above the text: a first heading with the same words is not listed again
    const hs = note ? note.headings.filter((h, i) => !(i === 0 && h.level === 1 && h.text.trim().toLocaleLowerCase() === note.title.trim().toLocaleLowerCase())) : [];
    $("#outline").innerHTML = note && hs.length
      ? hs.map((h) => `<li class="l${h.level}"><a href="${noteHref(note.path)}?h=${encodeURIComponent(h.id)}">${esc(h.text)}</a></li>`).join("")
      : "";
    $("#outline-section").hidden = hs.length < 2;
    $("#backlinks").innerHTML = note && note.backlinks.length
      ? note.backlinks.map((b) => `<li><a href="${noteHref(b)}" title="${esc(b)}">${esc(title(b))}</a></li>`).join("")
      : '<li class="empty">Nothing links here yet</li>';
    $("#tags").innerHTML = note && note.tags && note.tags.length
      ? note.tags.map((t) => `<li><a class="tag" href="${tagHref(t)}">#${esc(t)}</a></li>`).join("")
      : "";
    $("#tags-section").hidden = !(note && note.tags && note.tags.length);
    $("#local-open").href = note ? localHref(note.path, 2) : "#/graph";
    if (!note) slideConcepts(null);
  }

  // "Concepts on these slides" (concepts.rs): concept notes whose name is on the lecture's slides.
  // Derived by the server from the slide text; nothing is written into the note.
  let conceptsToken = 0;
  async function slideConcepts(path) {
    const me = ++conceptsToken, sec = $("#concepts-section");
    if (!path) { sec.hidden = true; return; }
    let r;
    try { r = await api("/api/slide-concepts?path=" + encodeURIComponent(path)); } catch { r = null; }
    if (me !== conceptsToken) return;
    const lec = r && r.lecture;
    sec.hidden = !lec;
    if (!lec) return;
    const slides = (s) => (s.length === 1 ? "Slide " : "Slides ") + s.join(", ");
    $("#concepts").innerHTML = lec.concepts.length
      ? lec.concepts.map((c) => `<li><a href="${noteHref(c.path)}" title="${esc(c.path)} (on the slide: ${esc(c.words.join(", "))})">${esc(c.title)}</a>`
        + `<small>${slides(c.slides)}${c.linked ? " · linked" : ""}</small></li>`).join("")
      : `<li class="empty">${lec.slides_with_text ? `No concept note named on the ${lec.slides_with_text} slides` : "The slide text is not read yet"}</li>`;
  }

  // Render one block at a time with our own unique ids (mermaid.run derives ids
  // from Date.now(), which can collide and makes diagrams overwrite each other).
  // Returns [{line, message}] with 0-based SOURCE lines (pre[data-line] is the ```mermaid line).
  // svgCache avoids re-rendering unchanged diagrams in the live preview.
  let mermaidSeq = 0;
  const svgCache = new Map();
  async function renderMermaid(container = view) {
    const errors = [];
    if (!window.mermaid) return errors;
    const D = window.NotesDiagrams;
    for (const pre of container.querySelectorAll("pre.mermaid")) {
      const code = pre.textContent;
      const start = pre.dataset.line !== undefined ? +pre.dataset.line : -1;
      let id = null;
      try {
        let svg = svgCache.get(code);
        if (!svg) {
          await window.mermaid.parse(code); // throws with a line number; render() would leave error SVGs behind
          id = "mmd-" + ++mermaidSeq;
          svg = (await window.mermaid.render(id, code)).svg;
          if (svgCache.size > 50) svgCache.clear();
          svgCache.set(code, svg);
        }
        pre.innerHTML = svg;
        pre.dataset.rendered = "1";
      } catch (e) {
        // a render that fails half-way leaves its working element at the end of the page
        const left = id && document.getElementById("d" + id);
        if (left) left.remove();
        const rel = D ? D.errorLine(e) : null;
        const msg = D ? D.errorText(e) : String((e && e.message) || e);
        const line = start >= 0 ? start + (rel || 1) : -1; // fence line + n = n-th line of the diagram
        errors.push({ line, message: msg });
        pre.classList.add("mermaid-error");
        pre.dataset.errorLine = String(line);
        pre.innerHTML = `<span class="mermaid-error-msg">Diagram error${line >= 0 ? ` on line ${line + 1}` : ""}: ${esc(msg)}</span>\n${esc(code)}`;
      }
    }
    return errors;
  }

  async function miniGraph(path) {
    const box = $("#mini-graph");
    if (miniInstance) { miniInstance.destroy(); miniInstance = null; }
    box.innerHTML = "";
    if (narrow() || !app.classList.contains("show-right")) return;
    try {
      const g = await api("/api/graph?path=" + encodeURIComponent(path) + "&depth=1");
      if (currentPath !== path) return;
      if (g.nodes.length <= 1) { box.innerHTML = '<p class="empty">No links</p>'; return; }
      const m = window.NotesGraph.mount(box, g, { small: true, center: g.center || path, onOpen: (id) => { location.hash = noteHref(id); } });
      miniInstance = m.graph;
    } catch (e) { box.innerHTML = `<p class="empty error">${esc(e.message)}</p>`; }
  }

  async function showNote(path, heading, plain = false) {
    setMode("note");
    if (path !== currentPath || plain !== currentPlain) {
      view.className = "";
      view.innerHTML = '<p class="empty-state">Loading…</p>';
      let note;
      try { note = await api("/api/note?path=" + encodeURIComponent(path)); } catch (e) {
        view.innerHTML = `<p class="empty-state error">Cannot open ${esc(path)}: ${esc(e.message)}</p>`;
        sidePanels(null); currentPath = null; return;
      }
      // a note made of slide pictures opens as its canvas; made on first open like the button does, the note is never written.
      // "Note view" (?view=note) and links to a heading show the note itself.
      // A note that has a canvas opens it, and
      // a note in a lecture/Übung folder (Settings > canvas folders) gets one on first open, slides
      // or not (no slides: the note as a box on the left, free space on the right).
      const toCanvas = !plain && !heading && note.kind === "note";
      const make = toCanvas && writable && !SPACE;
      if (toCanvas && note.canvas && !(make && note.decks && note.decks.length && !note.canvas_slides)) {
        if (fromGraph()) graphReturn.page = noteHref(note.canvas);
        location.replace(noteHref(note.canvas));
        return;
      }
      if (make && ((note.decks && note.decks.length) || note.canvas_default)) {
        const body = note.decks && note.decks.length ? { deck: note.decks[0].key, note: path } : { note: path, plain: true };
        if (body.deck && /^VL \d{2,3}\b/.test(title(path))) body.name = title(path);   // "VL NN Thema": canvas = note name
        const r = await post("/api/canvas/create", body).catch(() => ({ status: 0, data: {} }));
        if (r.status === 200) {
          if (r.data.created) await loadTree();
          if (fromGraph()) graphReturn.page = noteHref(r.data.path);    // Back to graph shows on the canvas
          location.replace(noteHref(r.data.path));
          return;
        }
        toast((r.data && r.data.error) || "could not open the canvas: showing the note", "error");
      }
      currentPath = lastNote = path;
      currentPlain = plain;
      currentNoteCanvas = note.canvas || null;
      document.title = note.title + " · " + (spaceName || "Lectaria");
      const folder = path.includes("/") ? path.slice(0, path.lastIndexOf("/")) : "";
      const banner = note.kind === "drawing"
        ? '<div class="drawing-view"><p class="soft">Loading the drawing…</p></div>' : "";
      const chips = [note.subject && (SPACE ? `<span class="subject" style="--c:${esc(note.color)}"><i></i>${esc(note.subject)}</span>`
        : `<a class="subject" href="#/course/${encodeURIComponent(note.subject)}" title="Course index: Begriffe, law articles, lectures" style="--c:${esc(note.color)}"><i></i>${esc(note.subject)}</a>`),
        note.sem && !SPACE && `<span class="sem${note.cur === false ? " old" : ""}" title="${note.cur === false ? "Past semester" : "Semester"}">${esc(note.sem)}</span>`].filter(Boolean).join("");
      const pdfs = writable ? [...new Set((note.html.match(/href="\/api\/file\?path=[^"]+\.pdf"/gi) || [])
        .map((h) => decodeURIComponent(h.slice(h.indexOf("path=") + 5, -1))))] : [];
      const items = [
        writable && !SPACE && (note.kind === "note" || note.kind === "drawing") && `<button type="button" id="btn-rename" role="menuitem">Rename or move${note.canvas ? " (note and canvas)" : ""} <small>F2</small></button>`,
        writable && folder && '<button type="button" id="btn-rename-folder" role="menuitem">Rename folder…</button>',
        note.frontmatter && '<button type="button" id="btn-props" role="menuitem">Show properties</button>',
        ...pdfs.map((f, i) => `<button type="button" class="pdf-canvas" data-pdf="${esc(f)}" role="menuitem">Open ${esc(f.split("/").pop())} as canvas</button>`),
        writable && note.kind === "note" && '<div class="sep"></div><button type="button" id="btn-delete" class="danger" role="menuitem">Move to the trash</button>',
      ].filter(Boolean).join("");
      const tools = `<span class="tools">${writable && note.kind === "note" ? '<button id="btn-edit" class="btn" title="Edit (e)">Edit</button>' : ""}${
        items ? `<span class="menu"><button type="button" class="btn round" id="btn-note-menu" aria-haspopup="true" aria-expanded="false" aria-label="More for this note" title="More for this note">…</button><div class="menu-pop" role="menu" hidden>${items}</div></span>` : ""}</span>`;
      const conflicts = note.conflicts && note.conflicts.length
        ? `<p class="banner warn">Syncthing kept ${note.conflicts.length} conflicting version(s) of this note (edited on two devices): ${
          note.conflicts.map((c) => `<a href="${noteHref(c)}">${esc(c.split("/").pop())}</a>`).join(", ")}. Compare and merge by hand, then delete the copy.</p>` : "";
      const body = note.kind === "drawing"
        ? `<details class="drawing-text"><summary>Text elements and links</summary><article class="note">${note.html}</article></details>`
        : `<article class="note">${note.html}</article>`;
      const crumb = `<span class="path" title="${esc(path)}">${esc(folder.split("/").join(" / "))}</span>`;
      // slide pictures in the note (PDF2Image layout, M4 page images, ...) -> "Open as canvas" at the top
      const decks = (note.decks || []).map((d, i) => `<button type="button" class="canvas-btn deck-btn" data-deck="${i}" title="${
        esc(`One canvas with these ${d.slides} slide pictures (used as they are, in the note's order): move text and pictures freely beside them. This note is not changed.`)}">▦ Canvas view${
        note.decks.length > 1 ? " · " + esc(d.name) : ""} <span class="soft">(${d.slides} slides)</span></button>`).join(" ");
      // no slide pictures, but a canvas (or a canvas folder): one click back to the canvas view
      const plainCv = !decks && note.kind === "note" && (note.canvas || (writable && !SPACE && note.canvas_default))
        ? `<button type="button" class="canvas-btn note-canvas-btn" title="${esc(note.canvas ? `Open ${note.canvas}` : "The note on a canvas, with free space beside it to write and draw. This note is not changed.")}">▦ Canvas view</button>` : "";
      const deckBar = (writable && decks) || plainCv ? `<div class="deck-bar">${decks || plainCv}</div>` : "";
      // the one big thing: the note's name (its own first heading is not repeated under it)
      const back = backToGraphBtn();
      const head = `${back ? `<div class="back-bar">${back}</div>` : ""}<div class="note-head">${crumb}${chips}${tools}</div><h1 class="note-title">${esc(note.title)}</h1>`;
      view.innerHTML = `${head}<pre class="note-props" hidden></pre>${deckBar}${banner}${conflicts}${body}`;
      const h1 = view.querySelector("article.note > h1:first-child");
      if (h1 && h1.textContent.trim().toLocaleLowerCase() === note.title.trim().toLocaleLowerCase()) h1.hidden = true;
      if ($("#btn-props")) $("#btn-props").onclick = () => {
        const pr = view.querySelector(".note-props"); pr.textContent = note.frontmatter; pr.hidden = !pr.hidden;
        $("#btn-props").textContent = pr.hidden ? "Show properties" : "Hide properties";
      };
      if ($("#btn-rename-folder")) $("#btn-rename-folder").onclick = () => openRename(folder);
      view.querySelectorAll(".pdf-canvas").forEach((b) => { b.onclick = () => openCanvas(b, { pdf: b.dataset.pdf, note: path }); });
      view.querySelectorAll(".note-canvas-btn").forEach((b) => { b.onclick = () => (note.canvas
        ? (location.hash = noteHref(note.canvas)) : openCanvas(b, { note: path, plain: true })); });
      view.querySelectorAll(".deck-btn").forEach((b) => { b.onclick = () => openCanvas(b, { deck: note.decks[+b.dataset.deck].key, note: path }); });
      if (note.kind === "drawing") showDrawing(path);
      if (writable) addDrawButtons(path);
      if ($("#btn-edit")) $("#btn-edit").onclick = startEdit;
      if ($("#btn-rename")) $("#btn-rename").onclick = () => openRename();
      if ($("#btn-delete")) $("#btn-delete").onclick = deleteNote;
      noteHash = note.hash;
      initTasks(path);
      sidePanels(note);
      slideConcepts(path);
      markActive(path);
      await renderMermaid();
      view.dataset.ready = "note";
      miniGraph(path);
      if (pendingEdit === path) { pendingEdit = null; startEdit(); }
    }
    const target = heading && document.getElementById(heading);
    if (target) target.scrollIntoView(); else $("#main").scrollTop = 0;
  }

  // ---- task lists (M7) ----------------------------------------------------------------
  // Clicking a checkbox is an explicit edit of exactly that line ("[ ]" <-> "[x]"),
  // saved like the editor saves: against the hash of the text this view shows, so a
  // note changed meanwhile (Obsidian, Syncthing, AI) is never overwritten.
  let noteHash = null;
  const TASK_LINE = /^((?:[ \t]*>)*[ \t]*(?:[-*+]|\d+[.)])[ \t]+\[)([^\[\]\n])(\])/;
  function initTasks(path) {
    for (const box of view.querySelectorAll("article.note .task-list-item-checkbox")) {
      if (!writable || box.dataset.line === undefined) { box.disabled = true; continue; }
      box.title = "Mark as " + (box.checked ? "open" : "done") + " (saves the note)";
      box.onclick = (e) => { e.preventDefault(); toggleTask(path, box); };
    }
  }
  async function reloadNote(path) { const plain = currentPlain; currentPath = null; await showNote(path, null, plain); }
  // Reading a note while another device writes it: the shown note follows the
  // file every 5 s (only while it is on screen and not being edited), scroll position kept.
  setInterval(async () => {
    if (app.dataset.mode !== "note" || editor || !currentPath || !noteHash || document.visibilityState !== "visible") return;
    const path = currentPath, shown = noteHash;
    let src;
    try { src = await api("/api/source?path=" + encodeURIComponent(path)); } catch { return; }
    if (editor || currentPath !== path || noteHash !== shown || src.hash === shown) return;
    const main = $("#main"), top = main.scrollTop;
    await reloadNote(path);
    main.scrollTop = top;
    view.dataset.followed = String(+(view.dataset.followed || 0) + 1);
  }, 5000);
  async function toggleTask(path, box) {
    const line = +box.dataset.line;
    view.dataset.task = "saving";
    let src;
    try { src = await api("/api/source?path=" + encodeURIComponent(path)); } catch (e) { toast(e.message, "error"); view.dataset.task = "error"; return; }
    const lines = src.text.split("\n");
    const m = TASK_LINE.exec(lines[line] || "");
    if (src.hash !== noteHash || !m) {
      view.dataset.task = "conflict";
      toast("The note changed on disk; reloaded it. Click again.", "error");
      return reloadNote(path);
    }
    lines[line] = lines[line].replace(TASK_LINE, (all, a, c, b) => a + (c === " " ? "x" : " ") + b);
    const r = await post("/api/notes/save", { path, text: lines.join("\n"), base: src.hash }).catch(() => ({ status: 0, data: {} }));
    if (r.status === 200) {
      noteHash = r.data.hash;
      box.checked = !box.checked;
      const li = box.closest("li");
      if (li) {
        li.dataset.task = box.checked ? "x" : " ";
        li.classList.toggle("is-checked", box.checked);
      }
      box.title = "Mark as " + (box.checked ? "open" : "done") + " (saves the note)";
      view.dataset.task = "saved";
    } else if (r.status === 409) {
      view.dataset.task = "conflict";
      toast("The note changed on disk; reloaded it. Click again.", "error");
      reloadNote(path);
    } else {
      view.dataset.task = "error";
      toast(r.status ? (r.data.error || "Could not save") : "Offline: not saved", "error");
    }
  }

  // ---- editing (M2) ------------------------------------------------------------------
  // Saving (writing must never lose text):
  // - autosave ~1.5 s after typing stops, at the latest every 10 s while typing; Ctrl+S at once.
  // - every keystroke is also kept in this browser (localStorage "draft:<space>:<path>") until the
  //   server has it: a crash, a reload, a dead network or a closed tab never loses text; the
  //   draft comes back when the note is edited again.
  // - every save sends the hash of the text it started from; if the note changed elsewhere
  //   (the other device, Obsidian, Syncthing, the AI) the server answers 409, nothing is
  //   overwritten, and the conflict bar offers the choices. While nothing is unsaved here, the
  //   editor follows the file (the other device's text comes in by itself).
  let editor = null, editing = null, pendingEdit = null;
  const AUTOSAVE_IDLE = 1500, AUTOSAVE_MAX = 10000, FOLLOW_EVERY = 4000, RETRY_EVERY = 5000;
  const draftKey = (path) => "draft:" + (SPACE || "") + ":" + path;
  const readDraft = (path) => window.NotesDrafts.mine(draftKey(path));      // the one this tab wrote or restored
  const writeDraft = (path, text, base) => { try { window.NotesDrafts.write(draftKey(path), { text, base, t: Date.now(), overwrite: (editing && editing.path === path && editing.overwrite) || undefined }); } catch { /* full/private */ } };
  const dropDraft = (path) => window.NotesDrafts.drop(draftKey(path));
  let quietEdit = false;            // a change made by the app (other device's text, restore): no autosave
  function onEdited() {
    if (!editor || !editing || quietEdit) return;
    const dirty = editor.isDirty();
    clearTimeout(editing.draftTimer);
    if (!dirty) { dropDraft(editing.path); editStatus(editing.savedAt ? "saved " + editing.savedAt : "", "ok"); return; }
    editStatus(editing.offline ? "offline: kept on this device" : "unsaved", editing.offline ? "error" : "dirty");
    editing.draftTimer = setTimeout(() => { if (editor && editing) writeDraft(editing.path, editor.getText(), editing.base); }, 250);
    scheduleAutosave();
  }
  function scheduleAutosave() {
    if (!editing || editing.conflict) return;
    clearTimeout(editing.saveTimer);
    if (!editing.firstDirty) editing.firstDirty = Date.now();
    const wait = Math.max(0, Math.min(AUTOSAVE_IDLE, editing.firstDirty + AUTOSAVE_MAX - Date.now()));
    editing.saveTimer = setTimeout(() => saveEdit(), wait);
  }
  function flushDraft() { if (editor && editing && editor.isDirty()) writeDraft(editing.path, editor.getText(), editing.base); }
  // the tab goes to the background (phone: another app, screen off) or is closed: keep and send
  document.addEventListener("visibilitychange", () => { if (document.visibilityState === "hidden" && editor && editor.isDirty()) { flushDraft(); saveEdit(); } });
  window.addEventListener("pagehide", flushDraft);
  window.addEventListener("online", () => { if (editor && editing && editing.offline) saveEdit(); });

  // ---- drafts that never reached the server -----------------------------
  // Notes ("draft:") and canvases ("cvdraft:") are sent again at start and on reconnect, each with
  // the hash it started from, so nothing is overwritten. What cannot be sent (changed, renamed or
  // deleted meanwhile) is listed, with "Save as new note". A very fresh draft waits: another tab
  // may still be typing it.
  const DRAFT_SETTLE = 12000, RESEND_EVERY = 60000;
  let resending = null, resendTimer = null;
  function draftEntries() {
    const out = [];
    for (const [prefix, canvas] of [["draft:", false], ["cvdraft:", true]]) {
      for (const e of window.NotesDrafts.list(prefix + (SPACE || "") + ":")) out.push({ ...e, canvas });
    }
    return out;
  }
  const isOpen = (e) => (e.canvas ? ((canvasMod && canvasMod.current()) || {}).path === e.path : !!editing && editing.path === e.path);
  function resendDrafts() {
    if (!writable || SPACE) return Promise.resolve();
    resending = resending || sendDrafts().finally(() => { resending = null; });
    return resending;
  }
  async function sendDrafts() {
    clearTimeout(resendTimer);
    const stuck = [];
    let wait = Infinity;
    const entries = draftEntries();
    for (const e of entries) {
      if (isOpen(e)) continue;
      let raw, d;
      try { raw = localStorage.getItem(e.key); d = JSON.parse(raw); } catch { continue; }
      if (!d) continue;
      // two tabs' work on one file: neither is sent over the other, both are listed
      if (entries.some((x) => x !== e && x.base === e.base)) { stuck.push({ ...e, d, status: "two" }); continue; }
      const age = Date.now() - (d.t || 0);
      if (age < DRAFT_SETTLE) { wait = Math.min(wait, DRAFT_SETTLE - age); continue; }
      let r;
      try {
        r = await (e.canvas ? post("/api/canvas/save", { path: e.path, base: d.base, canvas: d.canvas, ...(d.ink ? { ink: d.ink } : {}) })
          : post("/api/notes/save", { path: e.path, text: d.text, base: d.base, overwrite: d.overwrite }));
      } catch { wait = Math.min(wait, RESEND_EVERY); continue; }       // offline: later
      const there = r.status === 409 && !e.canvas && r.data.current && r.data.current.text === d.text;
      if (window.NotesDrafts.saved(r.status, r.data) || there) { if (localStorage.getItem(e.key) === raw) localStorage.removeItem(e.key); }
      else if (r.status === 200) wait = Math.min(wait, RESEND_EVERY);        // not the app: later
      else stuck.push({ ...e, d, status: r.status });
    }
    showUnsent(stuck);
    if (wait !== Infinity) resendTimer = setTimeout(resendDrafts, wait + 100);
  }
  function showUnsent(stuck) {
    const box = $("#unsent");
    box.hidden = !stuck.length;
    box.innerHTML = stuck.length ? "<strong>Unsaved work kept on this device</strong> (the file was changed, renamed or deleted meanwhile, or two tabs have unsent work on it)."
      + stuck.map((e, i) => `<div>${esc(e.path)}${e.d.t ? ` <small>${new Date(e.d.t).toTimeString().slice(0, 5)}</small>` : ""} ${e.status === 409 ? `<button type="button" data-act="open" data-i="${i}">Open</button> ` : ""}`
        + `<button type="button" data-act="new" data-i="${i}">Save as new ${e.canvas ? "canvas" : "note"}</button></div>`).join("")
      + '<button type="button" data-act="later">Later</button>' : "";
    box.onclick = async (ev) => {
      const act = ev.target.dataset.act;
      if (act === "later") { box.hidden = true; return; }
      const e = stuck[+ev.target.dataset.i];
      if (!act || !e) return;
      if (act === "open") {
        location.hash = e.canvas ? "#/c/" + e.path.split("/").map(encodeURIComponent).join("/") : noteHref(e.path) + "?edit=1";
        return;
      }
      // the draft as it is now, not as it was when the banner appeared
      const raw = localStorage.getItem(e.key);
      let d = null;
      try { d = JSON.parse(raw); } catch { /* unreadable */ }
      if (!d) { showUnsent(stuck.filter((x) => x !== e)); return; }     // gone meanwhile
      ev.target.disabled = true;
      const r = await saveAsNew({ ...e, d }).catch(() => ({ status: 0, data: {} }));
      if (!window.NotesDrafts.saved(r.status, r.data)) { ev.target.disabled = false; toast(r.data.error || "Could not save it", "error"); return; }
      const same = localStorage.getItem(e.key) === raw;     // written again while saving: kept
      if (same) localStorage.removeItem(e.key);
      toast("Saved as " + r.data.path + (same ? "" : " (newer unsaved work is still kept)"));
      showUnsent(same ? stuck.filter((x) => x !== e) : stuck);
      loadTree();
    };
  }
  async function saveAsNew(e) {
    if (e.canvas) return post("/api/canvas/save-copy", { path: e.path, canvas: e.d.canvas, ...(e.d.ink ? { ink: { items: e.d.ink.items } } : {}) });
    const folder = e.path.includes("/") ? e.path.slice(0, e.path.lastIndexOf("/") + 1) : "";
    const stamp = new Date().toISOString().slice(0, 16).replace("T", " ").replace(":", "-");
    const name = `${title(e.path)} (unsaved ${stamp}).md`;
    const r = await post("/api/notes/create", { path: folder + name, text: e.d.text });
    return r.status === 404 ? post("/api/notes/create", { path: name, text: e.d.text }) : r;   // folder now ignored
  }
  window.addEventListener("online", () => resendDrafts());

  // ---- pictures that were not stored ------------------------------------
  // Held in this tab until stored or discarded: "Try again", or "Download" to keep the file.
  const keptPictures = new Map();
  let keptSeq = 0;
  function keepPicture(key, name, blob, why, retry) {
    dropPicture(key);
    keptPictures.set(key, { name, why, retry, url: URL.createObjectURL(blob) });
    renderKept();
  }
  function dropPicture(key) {
    const p = keptPictures.get(key);
    if (!p) return;
    URL.revokeObjectURL(p.url);
    keptPictures.delete(key);
    renderKept();
  }
  function renderKept() {
    const box = $("#kept-pictures");
    box.hidden = !keptPictures.size;
    box.innerHTML = keptPictures.size ? "<strong>Picture not stored.</strong> It is kept in this tab only: closing or reloading loses it."
      + [...keptPictures].map(([key, p]) => `<div data-key="${esc(key)}">${esc(p.name)}: ${esc(p.why)} <button type="button" data-act="retry">Try again</button>`
        + `<a download="${esc(p.name)}" href="${esc(p.url)}">Download</a> <button type="button" data-act="discard">Discard</button></div>`).join("") : "";
    box.onclick = async (ev) => {
      const act = ev.target.dataset.act, row = ev.target.closest("[data-key]");
      const p = row && keptPictures.get(row.dataset.key);
      if (!act || !p) return;
      if (act === "discard") { if (confirm(`Discard “${p.name}”? It is not stored anywhere else by the app.`)) dropPicture(row.dataset.key); return; }
      ev.target.disabled = true;
      let ok = false;
      try { ok = await p.retry(); } catch (e) { p.why = e.message; }
      if (ok) dropPicture(row.dataset.key); else renderKept();
    };
  }
  window.addEventListener("beforeunload", (e) => { if (keptPictures.size) { e.preventDefault(); e.returnValue = ""; } });
  function keepNotePicture(path, file, why) {
    const name = file.name || "pasted.png";
    keepPicture(`note:${path}:${++keptSeq}`, name, file, why, async () => {
      if (!editor || !editing || editing.path !== path) { toast(`Edit “${title(path)}” first, then try again`); return false; }
      const link = await (await import("/static/attach.js")).attachImage(path, file);
      if (editor && editing && editing.path === path) editor.insertBlock(link); else toast("Stored. Its link: " + link);
      loadTree();
      return true;
    });
  }

  async function post(url, body) {
    const r = await fetch(sq(url), { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) });
    return { status: r.status, data: await r.json().catch(() => ({})) };
  }
  function toast(msg, cls = "") {
    const t = $("#toast");
    t.textContent = msg; t.className = cls; t.hidden = false;
    clearTimeout(toast.timer);
    toast.timer = setTimeout(() => { t.hidden = true; }, 4000);
  }
  const hhmm = () => new Date().toTimeString().slice(0, 5);

  function editStatus(text, cls = "") {
    const el = $("#ed-status");
    if (el) { el.textContent = text; el.className = cls; }
  }

  async function startEdit() {
    if (!writable || editor) return;
    const path = currentPath;
    if (!path) return;
    if (resending) await resending;          // its draft may be on the way right now
    let src;
    try { src = await api("/api/source?path=" + encodeURIComponent(path)); } catch (e) { toast(e.message, "error"); return; }
    if (!src.editable) { toast(src.reason || "This note cannot be edited here.", "error"); return; }
    let mod;
    try { mod = await import("/static/editor.js"); } catch (e) { toast("Editor failed to load: " + e.message, "error"); return; }
    if (currentPath !== path) return;
    const showPreview = flag("edit.preview", window.innerWidth >= 1200);
    view.className = "editing" + (showPreview ? " with-preview" : "");
    const tpl = (window.NotesDiagrams ? window.NotesDiagrams.templates : []).map((t) =>
      `<li><button type="button" data-tpl="${esc(t.id)}"><strong>${esc(t.name)}</strong><small>${esc(t.hint)}</small></button></li>`).join("");
    const fmtBtn = (k, label, tip) => `<button type="button" data-fmt="${k}" title="${tip}">${label}</button>`;
    view.innerHTML = `<div class="edit-bar"><strong>${esc(title(path))}</strong>
        <span class="fmt-bar" role="toolbar" aria-label="Format">${fmtBtn("h1", "H1", "Heading 1")}${fmtBtn("h2", "H2", "Heading 2")}${fmtBtn("h3", "H3", "Heading 3")}${
          fmtBtn("bold", "<b>B</b>", "Bold (Ctrl+B)")}${fmtBtn("italic", "<i>I</i>", "Italic (Ctrl+I)")}${fmtBtn("list", "• List", "Bullet list (Enter continues it)")}${
          fmtBtn("task", "☐ Task", "Task")}${fmtBtn("link", "[[ ]]", "Link to a note")}</span>
        <span class="menu"><button id="ed-diagram" title="Insert a diagram (Alt+M)">Diagram ▾</button><ul id="ed-templates" hidden>${tpl}</ul></span>
        ${diagramAi ? '<button id="ed-describe" title="Describe a diagram in words; the AI writes the Mermaid code">Describe diagram…</button>' : ""}
        <button id="ed-attach" title="Add a PDF or image (or paste / drop it into the text)">Attach…</button>
        <input id="ed-file" type="file" accept=".pdf,application/pdf,image/png,image/jpeg,image/webp" multiple hidden>
        <button id="ed-preview" title="Live preview (Alt+P)" aria-pressed="${showPreview}">Preview</button>
        <button id="ed-save" class="primary" title="Save (Ctrl+S)">Save</button>
        <button id="ed-done" title="Back to reading (Esc)">Done</button>
        <span id="ed-status"></span></div>
      <div id="ed-conflict" class="banner warn" hidden></div>
      ${diagramAi ? `<form id="describe" class="describe" hidden>
        <label for="describe-words">Describe the diagram in your own words (only these words go to the AI, not the note):</label>
        <textarea id="describe-words" rows="3" maxlength="4000" placeholder="z.B. Prüfungsschema Notwehr: Notwehrlage, Notwehrhandlung, Verteidigungswille"></textarea>
        <p class="actions"><button type="submit" class="primary" id="describe-go">Write diagram</button>
          <button type="button" id="describe-close">Close</button> <span id="describe-msg" role="status"></span></p>
        <div id="describe-result" hidden>
          <div class="describe-split"><textarea id="describe-code" rows="10" spellcheck="false" aria-label="Mermaid code (editable)"></textarea>
            <div id="describe-view" class="note"></div></div>
          <p class="actions"><button type="button" class="primary" id="describe-insert">Insert at cursor</button>
            <span class="soft">You can change the code here or later in the note.</span></p>
        </div></form>` : ""}
      <div class="edit-split"><div id="editor"></div><div id="preview" class="note" aria-label="Live preview"></div></div>`;
    editing = { path, base: src.hash };
    editor = mod.createEditor($("#editor"), {
      text: src.text, getNotes: () => notes, onSave: saveEdit, onExit: () => endEdit(),
      onChange: () => { onEdited(); schedulePreview(); },
      onCursor: (line) => followCursor(line),
      onFiles: (files) => attachToNote(files),
      keys: [{ key: "Alt-p", run: () => { togglePreview(); return true; } },
        { key: "Alt-m", run: () => { toggleTemplates(); return true; } }],
    });
    $("#editor").cmHandle = editor; // for tests and tooling (not a global)
    $("#ed-save").onclick = saveEdit;
    const bar = view.querySelector(".fmt-bar");
    bar.onmousedown = (e) => { if (e.target.closest("[data-fmt]")) e.preventDefault(); };   // the editor keeps focus
    bar.onclick = (e) => { const b = e.target.closest("[data-fmt]"); if (b && editor) editor.format(b.dataset.fmt); };
    $("#ed-done").onclick = () => endEdit();
    $("#ed-preview").onclick = togglePreview;
    $("#ed-attach").onclick = () => $("#ed-file").click();
    $("#ed-file").onchange = (e) => { const f = [...e.target.files]; e.target.value = ""; if (f.length) attachToNote(f); };
    $("#ed-diagram").onclick = toggleTemplates;
    if (diagramAi) initDescribe();
    $("#ed-templates").onclick = (e) => {
      const b = e.target.closest("button[data-tpl]");
      if (!b) return;
      const t = window.NotesDiagrams.templates.find((x) => x.id === b.dataset.tpl);
      $("#ed-templates").hidden = true;
      editor.insertBlock("```mermaid\n" + t.code + "\n```");
    };
    $("#preview").onclick = (e) => {
      const err = e.target.closest("pre.mermaid-error");
      if (err && editor) editor.gotoLine(+err.dataset.errorLine);
    };
    if (showPreview) updatePreview();
    editStatus(src.crlf ? "Windows line endings kept" : "");
    // text typed here before and not saved (crash, reload, offline, closed tab): back in
    const dr = window.NotesDrafts.restore(draftKey(path));
    if (dr && dr.text !== src.text) {
      editor.replaceText(dr.text);
      editing.overwrite = dr.overwrite;
      const when = new Date(dr.t).toTimeString().slice(0, 5);
      if (dr.base === src.hash) { editStatus(`restored your unsaved text from ${when}`, "dirty"); scheduleAutosave(); }
      else { editing.base = dr.base; showConflict({ text: src.text, hash: src.hash }, `Your unsaved text from ${when} (this device) is in the editor, but the note was changed elsewhere since.`); }
      view.dataset.draftRestored = "1";
    } else if (dr) dropDraft(path);
    editing.follow = setInterval(followDisk, FOLLOW_EVERY);
    view.dataset.ready = "edit";
    editor.focus();
  }
  // nothing unsaved here and the file changed (the other device saved): take its text
  async function followDisk() {
    if (!editor || !editing || editing.saving || editing.conflict || editor.isDirty() || document.visibilityState === "hidden") return;
    const ed = editing;
    let src;
    try { src = await api("/api/source?path=" + encodeURIComponent(ed.path)); } catch { return; }
    if (editing !== ed || !editor || editor.isDirty() || ed.saving || src.hash === ed.base) return;
    quietEdit = true;
    try { editor.replaceText(src.text); editor.markClean(); } finally { quietEdit = false; }
    ed.base = src.hash;
    editStatus("updated from elsewhere " + hhmm(), "ok");
    view.dataset.followed = String(+(view.dataset.followed || 0) + 1);
  }

  // ---- live preview (M3) ------------------------------------------------------------
  // The unsaved text is rendered by the server's renderer (same wikilinks/embeds as the
  // reading view), Mermaid in the browser; diagram errors are marked at their editor line.
  let previewTimer = null, previewSeq = 0;
  function schedulePreview() {
    if (!view.classList.contains("with-preview")) return;
    clearTimeout(previewTimer);
    previewTimer = setTimeout(updatePreview, 300);
  }
  async function updatePreview() {
    if (!editor || !editing) return;
    const seq = ++previewSeq;
    const { status, data } = await post("/api/render", { path: editing.path, text: editor.getText() });
    const box = $("#preview");
    if (!box || seq !== previewSeq || !editor) return;
    if (status !== 200) { box.innerHTML = `<p class="error">${esc(data.error || "preview failed")}</p>`; return; }
    const scroll = box.scrollTop;
    const tmp = document.createElement("div");
    tmp.innerHTML = data.html;
    const errors = await renderMermaid(tmp);
    if (seq !== previewSeq || !editor) return;
    box.replaceChildren(...tmp.childNodes);
    box.scrollTop = scroll;
    editor.setErrors(errors);
    view.dataset.previewErrors = String(errors.length);
    view.dataset.preview = String(seq);
    if (lastCursor !== null) followCursor(lastCursor);
  }
  // keep the diagram the cursor is in visible in the preview
  let lastCursor = null;
  function followCursor(line) {
    lastCursor = line;
    const box = $("#preview");
    if (!box || !view.classList.contains("with-preview")) return;
    let current = null; // last diagram starting at or before the cursor line
    for (const pre of box.querySelectorAll("pre.mermaid[data-line]")) {
      if (+pre.dataset.line > line) break;
      current = pre;
    }
    box.querySelectorAll("pre.mermaid.current").forEach((p) => p.classList.remove("current"));
    if (current && editor) {
      const code = editor.getText().split("\n");
      let close = +current.dataset.line + 1;
      while (close < code.length && !/^\s*```/.test(code[close])) close++;
      if (line <= close) {
        current.classList.add("current");
        const r = current.getBoundingClientRect(), b = box.getBoundingClientRect();
        if (r.top < b.top || r.bottom > b.bottom) box.scrollTop += r.top - b.top - 20;
      }
    }
  }
  // ---- PDF / image paste (M4) -------------------------------------------------------
  let attaching = false;
  async function attachToNote(files) {
    if (!editor || !editing || !writable) return;
    if (attaching) { toast("Still adding the previous files…"); return; }
    attaching = true;
    const path = editing.path;
    const bar = $("#ed-status");
    const progress = (msg, frac) => {
      if (!bar) return;
      bar.className = "";
      bar.innerHTML = esc(msg) + (frac !== undefined ? ` <progress max="1" value="${frac}"></progress>` : "");
    };
    try {
      const mod = await import("/static/attach.js");
      let notStored = 0;
      const text = await mod.attachFiles(path, files, {
        progress,
        keep: (file, why) => { notStored++; keepNotePicture(path, file, why); },
        confirmPages: (n, name) => (n <= 40 ? true
          : confirm(`${name} has ${n} pages. Add all of them as images? (Cancel adds nothing.)`)),
      });
      if (!editor || !editing || editing.path !== path) return;
      if (text) editor.insertBlock(text);
      if (notStored) editStatus(`${notStored} picture${notStored === 1 ? "" : "s"} not stored: kept, see above`, "error");
      else editStatus(text ? "added — not saved yet" : "nothing added", text ? "dirty" : "");
      // a PDF into today's "Vorlesung YYYY-MM-DD": offer the lecture's name from the PDF
      const pdf = files.find((f) => f.type === "application/pdf" || /\.pdf$/i.test(f.name || ""));
      if (text && pdf && /^Vorlesung \d{4}-\d{2}-\d{2}$/.test(title(path))) offerLectureName(path, pdf.name);
      view.dataset.attached = String(+(view.dataset.attached || 0) + files.length - notStored);
      loadTree();
    } catch (e) {
      editStatus(e.message, "error");
    } finally {
      attaching = false;
    }
  }

  async function offerLectureName(path, pdfName) {
    const folder = path.includes("/") ? path.slice(0, path.lastIndexOf("/")) : "";
    let r;
    try { r = await api(`/api/lecture-name?pdf=${encodeURIComponent(pdfName)}&folder=${encodeURIComponent(folder)}`); } catch { return; }
    const el = $("#ed-status");
    if (!el || !editing || editing.path !== path) return;
    el.className = "dirty";
    el.innerHTML = `added — <button type="button" id="ed-name-lecture" title="Save, then rename this note (and its canvas) to the PDF's lecture name">Name it “${esc(r.name)}”</button>`;
    $("#ed-name-lecture").onclick = async () => {
      if (!(await endEdit())) return;
      openRename(undefined, { path });
      const input = $("#rename-to");
      input.value = (folder ? folder + "/" : "") + r.name;
      previewRename();
    };
  }

  function togglePreview() {
    const on = !view.classList.contains("with-preview");
    view.classList.toggle("with-preview", on);
    store.set("edit.preview", on ? "1" : "0");
    const b = $("#ed-preview");
    if (b) b.setAttribute("aria-pressed", String(on));
    if (on) updatePreview(); else if (editor) editor.setErrors([]);
  }
  // ---- "Describe diagram" (M8): words -> Mermaid by the AI (claude-runner), checked here,
  // inserted only on click (an ordinary unsaved edit).
  function initDescribe() {
    const form = $("#describe"), msg = $("#describe-msg"), code = $("#describe-code");
    let ok = false, seq = 0;
    $("#ed-describe").onclick = () => { form.hidden = !form.hidden; if (!form.hidden) $("#describe-words").focus(); };
    $("#describe-close").onclick = () => { form.hidden = true; if (editor) editor.focus(); };
    const check = async () => {
      const n = ++seq, box = $("#describe-view");
      box.innerHTML = `<pre class="mermaid" data-line="0">${esc(code.value)}</pre>`;
      const errors = await renderMermaid(box);
      if (n !== seq) return;
      ok = !errors.length;
      $("#describe-insert").textContent = ok ? "Insert at cursor" : "Insert anyway";
    };
    let t = null;
    code.oninput = () => { clearTimeout(t); t = setTimeout(check, 400); };
    form.onsubmit = async (e) => {
      e.preventDefault();
      const words = $("#describe-words").value.trim();
      if (!words) return;
      $("#describe-go").disabled = true;
      msg.className = ""; msg.textContent = "The AI is writing the diagram… (up to 2 minutes)";
      try {
        const { status, data } = await post("/api/diagram/describe", { words });
        if (status !== 200) throw new Error(data.error || "failed");
        code.value = data.mermaid;
        $("#describe-result").hidden = false;
        msg.textContent = "";
        await check();
        if (!ok) { msg.className = "error"; msg.textContent = "Mermaid cannot read this diagram; fix the code or try other words."; }
      } catch (err) { msg.className = "error"; msg.textContent = err.message; }
      finally { $("#describe-go").disabled = false; }
    };
    $("#describe-insert").onclick = () => {
      if (!editor || !code.value.trim()) return;
      editor.insertBlock("```mermaid\n" + code.value.replace(/\n+$/, "") + "\n```");
      form.hidden = true;
      $("#describe-result").hidden = true;
      $("#describe-words").value = "";
      msg.textContent = "";
      editor.focus();
    };
  }

  function toggleTemplates() {
    const m = $("#ed-templates");
    if (!m) return;
    m.hidden = !m.hidden;
    if (!m.hidden) m.querySelector("button").focus();
  }

  async function saveEdit() {
    if (!editor || !editing) return false;
    const ed = editing;
    clearTimeout(ed.saveTimer); clearTimeout(ed.retryTimer);
    if (ed.conflict) return false;
    if (!editor.isDirty()) { if (!ed.savedAt) editStatus("no changes"); return true; }
    if (ed.saving) { ed.again = true; return ed.saving; }
    const text = editor.getText();
    writeDraft(ed.path, text, ed.base);
    editStatus("saving…");
    ed.saving = post("/api/notes/save", { path: ed.path, text, base: ed.base, overwrite: ed.overwrite })
      .catch(() => ({ status: 0, data: {} }))
      .then(({ status, data }) => {
        ed.saving = null;
        if (window.NotesDrafts.saved(status, data)) {
          ed.base = data.hash; ed.overwrite = false; ed.offline = false; ed.firstDirty = 0; ed.savedAt = hhmm();
          if (editing === ed && editor && editor.getText() === text) { editor.markClean(); dropDraft(ed.path); }
          else { const d = readDraft(ed.path); if (d && d.text === text) dropDraft(ed.path); else if (d) writeDraft(ed.path, d.text, data.hash); }
          if (editing === ed) {
            editStatus(editor && editor.isDirty() ? "unsaved" : "saved " + ed.savedAt, editor && editor.isDirty() ? "dirty" : "ok");
            $("#ed-conflict").hidden = true;
            view.dataset.saved = data.hash;
          }
          if (ed.again) { ed.again = false; if (editing === ed) return saveEdit(); }
          return true;
        }
        if (editing !== ed) return false;
        if (status === 409) { showConflict(data.current); return false; }
        // offline or server trouble: the text stays in this browser; try again by itself
        ed.offline = status === 0;
        editStatus(status === 0 ? "offline: kept on this device, saving when back" : (data.error || (status === 200 ? "not saved: no answer from the app (logged out?)" : "save failed (" + status + ")")) + " — kept on this device", "error");
        ed.retryTimer = setTimeout(() => { if (editing === ed) saveEdit(); }, RETRY_EVERY);
        return false;
      });
    return ed.saving;
  }

  // The file changed on disk while editing (Obsidian, Syncthing, AI).
  function showConflict(current, intro) {
    const box = $("#ed-conflict");
    box.hidden = false;
    editing.conflict = true;
    clearTimeout(editing.saveTimer);
    box.innerHTML = `${intro ? `<strong>${esc(intro)}</strong>` : "<strong>This note was changed elsewhere since you opened it</strong> (Obsidian, another device, or the AI)."}
      Nothing was overwritten; your text stays here and on this device until you choose. <button data-act="theirs">Load their version (drop mine)</button>
      <button data-act="copy">Save mine as a copy</button> <button data-act="mine">Overwrite with mine</button>`;
    editStatus("conflict", "error");
    view.dataset.conflict = "1";
    box.onclick = async (e) => {
      const act = e.target.dataset.act;
      if (!act || box.dataset.busy) return;
      if (act !== "copy") editing.conflict = false;    // a copy: no autosave until it is stored
      if (act === "theirs") {
        editor.setText(current.text); editor.markClean(); editing.base = current.hash;
        dropDraft(editing.path);
        box.hidden = true; editStatus("loaded their version");
      } else if (act === "mine") {
        editing.base = current.hash; editing.overwrite = true; box.hidden = true; await saveEdit();
      } else if (act === "copy") {
        const ed = editing;
        const folder = ed.path.includes("/") ? ed.path.slice(0, ed.path.lastIndexOf("/") + 1) : "";
        const stamp = new Date().toISOString().slice(0, 16).replace("T", " ").replace(":", "-");
        const copy = `${folder}${title(ed.path)} (Konflikt ${stamp}).md`;
        let sent = editor.getText(), r;       // the text as it is now, not as it was at the conflict
        box.dataset.busy = "1";
        try {
          r = await post("/api/notes/create", { path: copy, text: sent });
          // typed while it was being stored: into the copy too, before the editor changes
          while (window.NotesDrafts.saved(r.status, r.data) && editing === ed && editor.getText() !== sent) {
            sent = editor.getText();
            r = await post("/api/notes/save", { path: copy, text: sent, base: r.data.hash });
          }
        } catch { r = { status: 0, data: {} }; }
        delete box.dataset.busy;
        if (editing !== ed) return;           // left meanwhile: the draft stays
        if (!window.NotesDrafts.saved(r.status, r.data)) { editStatus(r.data.error || "copy failed", "error"); return; }
        ed.conflict = false;
        editor.setText(current.text); editor.markClean(); ed.base = current.hash;
        dropDraft(ed.path);
        box.hidden = true; editStatus("your version saved as " + title(copy), "ok");
        loadTree();
      }
      delete view.dataset.conflict;
    };
  }

  function closeEditor() {
    clearInterval(editing.follow); clearTimeout(editing.saveTimer); clearTimeout(editing.retryTimer); clearTimeout(editing.draftTimer);
    editor.destroy(); editor = null; editing = null;
  }
  // Done / Esc: save first (never "discard?"); if it cannot be saved now, stay in the editor
  async function endEdit(force = false) {
    if (!editor) return true;
    if (editor.isDirty() && !force) {
      if (editing.conflict) { editStatus("choose in the bar above first", "error"); return false; }
      const ok = await saveEdit();
      if (!ok || !editor || editor.isDirty()) return false;
    }
    if (!editor) return true;
    const path = editing.path;
    closeEditor();
    currentPath = null; // re-render from disk; stay in the note (a slide note would otherwise jump to its canvas)
    showNote(path, null, true);
    return true;
  }

  // leaving the editor by a link / Back: the text goes to the server on the way out and stays in
  // this browser until the server has it (the next edit of this note brings it back otherwise)
  function endEditForNavigation() {
    if (editor.isDirty() && !editing.conflict) {
      const path = editing.path, text = editor.getText(), base = editing.base;
      writeDraft(path, text, base);
      const overwrite = editing.overwrite;
      fetch(sq("/api/notes/save"), { method: "POST", keepalive: true, headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ path, text, base, overwrite }) })
        .then(async (r) => {
          if (!window.NotesDrafts.saved(r.status, await r.json())) return;
          const d = readDraft(path);
          if (d && d.text === text) dropDraft(path);
        }).catch(() => {});
    } else if (editor.isDirty()) flushDraft();
    closeEditor(); currentPath = null;
    return true;
  }

  async function deleteNote() {
    const path = currentPath;
    if (!path || !confirm(`Move "${title(path)}" to the trash?\n(It is kept in .notes-app/trash in the vault.)`)) return;
    let src;
    try { src = await api("/api/source?path=" + encodeURIComponent(path)); } catch (e) { toast(e.message, "error"); return; }
    const { status, data } = await post("/api/notes/delete", { path, base: src.hash });
    if (status !== 200) { toast(data.error || "delete failed", "error"); return; }
    toast(`Moved to ${data.trash}`);
    await loadTree();
    currentPath = null;
    location.hash = "#/";
  }

  // Rename/move: preview which notes link here, user unticks what should stay, then apply.
  let renameState = null;
  let currentCanvas = null, currentNoteCanvas = null;   // for F2 / r on a canvas page and a note that has one
  const canvasNoteOf = (p) => { const a = [...document.querySelectorAll("#tree a[data-path]")].find((x) => x.dataset.path === p); return a ? a.dataset.note || null : null; };
  function renameEntry(a) {          // a file-list link: note, drawing, canvas, lecture (canvas + note)
    openRename(undefined, { path: a.dataset.path, lecture: /\.canvas$/i.test(a.dataset.path), note: a.dataset.note || null });
  }
  // folder (M8): rename/move a whole folder; links to everything in it are updated the same way.
  // Also from the file list (right-click, long-press, F2) for every entry: a
  // lecture (canvas with its note, or a note that has a canvas) renames its note AND its canvas
  // together (/api/lecture-rename-preview), a canvas alone the same way.
  function openRename(folder, opts = {}) {
    const isFolder = typeof folder === "string";
    const path = isFolder ? folder : (opts.path || currentPath || (app.dataset.mode === "canvas" ? currentCanvas : null));
    if (!writable || SPACE || !path) return;
    const lecture = !isFolder && (/\.canvas$/i.test(path) || !!opts.lecture || (path === currentPath && !!currentNoteCanvas));
    const pair = lecture && (opts.note || (path === currentPath && currentNoteCanvas) || (/\.canvas$/i.test(path) && canvasNoteOf(path)));
    renameState = { path, plan: null, folder: isFolder, lecture };
    closeMenus();
    $("#rename").hidden = false;
    $("#rename-title").textContent = isFolder ? `Rename or move folder “${path}”`
      : pair ? "Rename or move lecture (its note and canvas together)" : "Rename or move";
    $("#rename-label").textContent = isFolder ? "New folder path (parent/name)"
      : lecture ? "New name (folder/name, without .md or .canvas)" : "New name (folder/name, without .md)";
    const input = $("#rename-to");
    input.value = isFolder ? path : path.replace(lecture ? /\.(md|canvas)$/i : /\.md$/i, "");
    $("#rename-plan").innerHTML = '<p class="soft">Type the new name, then Enter for a preview of the link changes.</p>';
    $("#rename-go").disabled = true;
    $("#rename-msg").textContent = "";
    input.focus();
    input.select();
  }
  async function previewRename() {
    if (!renameState) return;
    const raw = $("#rename-to").value.trim().replace(/^\/+|\/+$/g, "");
    const to = renameState.folder ? raw : renameState.lecture ? raw.replace(/\.(md|canvas)$/i, "") : raw.replace(/\.md$/i, "") + ".md";
    if (!raw || to === renameState.path || (renameState.lecture && to === renameState.path.replace(/\.(md|canvas)$/i, ""))) return;
    let plan;
    const route = renameState.folder ? "/api/folder-rename-preview" : renameState.lecture ? "/api/lecture-rename-preview" : "/api/rename-preview";
    try { plan = await api(`${route}?path=${encodeURIComponent(renameState.path)}&new=${encodeURIComponent(to)}`); }
    catch (e) { $("#rename-msg").textContent = e.message; return; }
    renameState.plan = plan;
    renameState.to = to;
    if (renameState.folder) return showFolderPlan(plan);
    if (renameState.lecture) return showLecturePlan(plan);
    $("#rename-plan").innerHTML = plan.links.length
      ? `<p>Links will be written as <code>[[${esc(plan.link)}]]</code>. Update these notes:</p><ul class="rename-list">${plan.links.map((x, i) =>
        `<li><label><input type="checkbox" data-i="${i}" checked> ${esc(x.path)} <span class="soft">(${x.count} link${x.count > 1 ? "s" : ""})</span></label>
         ${x.examples.map((e) => `<code>${esc(e)}</code>`).join("")}</li>`).join("")}</ul>`
      : "<p>No other note links here.</p>";
    $("#rename-go").disabled = false;
    $("#rename-plan").dataset.count = String(plan.links.length);
  }
  function showLecturePlan(plan) {
    const moves = `<ul class="rename-moves">${plan.moves.map((m) => `<li><code>${esc(m.old)}</code> → <code>${esc(m.new)}</code></li>`).join("")}</ul>`;
    const list = plan.links.length
      ? `<p>Links will be written as <code>[[${esc(plan.link)}]]</code>. Update these:</p><ul class="rename-list">${plan.links.map((x, i) =>
        `<li><label><input type="checkbox" data-i="${i}" checked${x.required ? ' disabled title="Needed so the lecture keeps working (its own links and the canvas\'s note)"' : ""}> ${esc(x.path)} <span class="soft">(${x.count} change${x.count > 1 ? "s" : ""}${x.required ? ", needed" : ""})</span></label>
         ${x.examples.map((e) => `<code>${esc(e)}</code>`).join("")}</li>`).join("")}</ul>`
      : "<p>No link needs to change.</p>";
    $("#rename-plan").innerHTML = `<p>${plan.moves.length > 1 ? "Both files move:" : "Moves:"}</p>${moves}${list}`;
    $("#rename-go").disabled = false;
    $("#rename-plan").dataset.count = String(plan.links.length);
  }
  async function applyLectureRename(st, confirmed) {
    const { status, data } = await post("/api/lectures/rename", { path: st.path, new: st.to, bases: st.plan.bases, confirmed });
    if (status !== 200) { $("#rename-msg").textContent = data.error || "rename failed"; return; }
    closeModals();
    renameState = null;
    toast(`Renamed. ${data.updated.length} file(s) updated` + (data.skipped.length ? `, ${data.skipped.length} skipped (changed meanwhile)` : ""));
    await loadTree();
    // stay where we were, at the new name (the canvas if we were on it)
    const here = app.dataset.mode === "canvas" ? currentCanvas : currentPath;
    const m = data.moves.find((x) => x.old === here);
    currentPath = null;
    if (m) location.hash = noteHref(m.new) + (/\.md$/i.test(m.new) && data.moves.length > 1 ? "?view=note" : "");
    else route();
  }
  function showFolderPlan(plan) {
    const list = plan.links.length
      ? `<p>Update links in these notes:</p><ul class="rename-list">${plan.links.map((x, i) =>
        `<li><label><input type="checkbox" data-i="${i}" checked> ${esc(x.path)} <span class="soft">(${x.count} link${x.count > 1 ? "s" : ""})</span></label>
         ${x.examples.map((e) => `<code>${esc(e)}</code>`).join("")}</li>`).join("")}</ul>`
      : "<p>No link needs to change.</p>";
    const st = plan.settings.length
      ? `<p>Settings follow the folder:</p><ul class="rename-settings">${plan.settings.map((c) =>
        `<li>${esc(c.what)}: <code>${esc(c.from)}</code> → <code>${esc(c.to)}</code></li>`).join("")}</ul>` : "";
    $("#rename-plan").innerHTML = `<p>${fmt(plan.files)} file${plan.files === 1 ? "" : "s"} move to <code>${esc(plan.new)}</code>.</p>${list}${st}`;
    $("#rename-go").disabled = false;
    $("#rename-plan").dataset.count = String(plan.links.length);
  }
  async function applyFolderRename(st, confirmed) {
    const { status, data } = await post("/api/folders/rename", { path: st.path, new: st.plan.new, confirmed });
    if (status !== 200) { $("#rename-msg").textContent = data.error || "rename failed"; return; }
    closeModals();
    renameState = null;
    const err = data.settings && data.settings.error ? " " + data.settings.error : "";
    toast(`Folder moved. ${data.updated.length} note(s) updated` + (data.skipped.length ? `, ${data.skipped.length} skipped (changed meanwhile)` : "") + err);
    await loadTree();
    const here = currentPath;
    currentPath = null;
    if (here && (here + "/").toLowerCase().startsWith(data.old.toLowerCase() + "/")) location.hash = noteHref(data.new + here.slice(data.old.length));
    else route();
  }
  async function applyRename() {
    const st = renameState;
    if (!st || !st.plan) return;
    if (st.folder) {
      const confirmed = [...document.querySelectorAll("#rename-plan input[data-i]")].filter((c) => c.checked)
        .map((c) => ({ path: st.plan.links[+c.dataset.i].path, hash: st.plan.links[+c.dataset.i].hash }));
      return applyFolderRename(st, confirmed);
    }
    const confirmed = [...document.querySelectorAll("#rename-plan input[data-i]")].filter((c) => c.checked)
      .map((c) => ({ path: st.plan.links[+c.dataset.i].path, hash: st.plan.links[+c.dataset.i].hash }));
    if (st.lecture) return applyLectureRename(st, confirmed);
    let src;
    try { src = await api("/api/source?path=" + encodeURIComponent(st.path)); } catch (e) { $("#rename-msg").textContent = e.message; return; }
    const { status, data } = await post("/api/notes/rename", { path: st.path, new: st.plan.new, base: src.hash, confirmed });
    if (status !== 200) { $("#rename-msg").textContent = data.error || "rename failed"; return; }
    closeModals();
    renameState = null;
    toast(`Renamed. ${data.updated.length} note(s) updated` + (data.skipped.length ? `, ${data.skipped.length} skipped (changed meanwhile)` : ""));
    await loadTree();
    currentPath = null;
    location.hash = noteHref(data.new);
  }
  $("#rename-to").addEventListener("keydown", (e) => { if (e.key === "Enter") { e.preventDefault(); if ($("#rename-go").disabled) previewRename(); else applyRename(); } });
  $("#rename-to").addEventListener("input", () => { $("#rename-go").disabled = true; });
  $("#rename-go").onclick = applyRename;
  $("#rename-cancel").onclick = () => closeModals();

  // ---- drawing on slide images (M5) -----------------------------------------------------
  function addDrawButtons(notePath) {
    view.querySelectorAll("article.note span.slide").forEach((span) => {
      if (!/\.(png|jpe?g|webp|gif)$/i.test(span.dataset.path) || span.querySelector(".draw-btn")) return;
      const b = document.createElement("button");
      b.type = "button";
      b.className = "draw-btn";
      b.textContent = span.querySelector("img.overlay") ? "✎ Edit drawing" : "✎ Draw";
      b.title = "Draw and write on this slide (stored next to the image; the image is not changed)";
      b.onclick = () => openDrawing(span.dataset.path, notePath);
      span.appendChild(b);
    });
  }
  async function openCanvas(b, body) {
    b.disabled = true;
    const r = await post("/api/canvas/create", body).catch(() => ({ status: 0, data: {} }));
    b.disabled = false;
    if (r.status !== 200) { toast(r.data.error || "could not open the canvas", "error"); return; }
    if (r.data.created) await loadTree();
    location.hash = noteHref(r.data.path);
  }
  async function showDrawing(path) {
    const box = view.querySelector(".drawing-view");
    try {
      const mod = await import("/static/annotate.js");
      const ok = await mod.renderDrawing(box, path);
      if (currentPath === path) view.dataset.drawing = ok ? "rendered" : "failed";
    } catch (e) {
      if (box) box.innerHTML = `<p class="error">Drawing not shown: ${esc(e.message)}</p>`;
      if (currentPath === path) view.dataset.drawing = "failed";
    }
  }
  async function openDrawing(image, notePath) {
    let mod;
    try { mod = await import("/static/annotate.js"); } catch (e) { toast("Drawing tools failed to load: " + e.message, "error"); return; }
    const dark = window.matchMedia("(prefers-color-scheme: dark)").matches;
    await mod.openAnnotator(image, {
      dark,
      onSaved: (r) => {
        toast(r.removed ? "Drawing removed" : "Drawing saved");
        if (currentPath === notePath) { const plain = currentPlain; currentPath = null; showNote(notePath, null, plain); }
      },
    });
  }

  async function createNote(name) {
    const base = currentPath || lastNote || "";
    const folder = base.includes("/") ? base.slice(0, base.lastIndexOf("/") + 1) : "";
    const path = folder + name.replace(/\.md$/i, "") + ".md";
    const { status, data } = await post("/api/notes/create", { path, text: `# ${name}\n\n` });
    if (status !== 200) { toast(data.error || "could not create the note", "error"); return; }
    await loadTree();
    pendingEdit = path;
    location.hash = noteHref(path);
  }

  // ---- "+ New": today's lecture note in a subject, in 1-2 clicks ------------
  // <subject folder>/[Vorlesung… subfolder/]Vorlesung YYYY-MM-DD.md, "# Vorlesung DD.MM.YYYY";
  // the same subject again the same day opens that note (never a second one, never overwritten).
  const isoToday = () => { const d = new Date(); return new Date(d - d.getTimezoneOffset() * 6e4).toISOString().slice(0, 10); };
  function lectureFolder(subject) {
    const f = subject.folders[0];
    const fold = (x) => x.normalize("NFC").toLocaleLowerCase();
    // an existing "Vorlesung…" subfolder (the one with the most notes) takes the lectures
    const counts = new Map();
    for (const p of notes) {
      if (!p.startsWith(f + "/")) continue;
      const sub = p.slice(f.length + 1).split("/");
      if (sub.length > 1 && fold(sub[0]).startsWith("vorlesung")) counts.set(sub[0], (counts.get(sub[0]) || 0) + 1);
    }
    const best = [...counts].sort((a, b) => b[1] - a[1])[0];
    return best ? f + "/" + best[0] : f;
  }
  async function openOrCreate(path, text) {
    if (!notes.includes(path)) {
      const { status, data } = await post("/api/notes/create", { path, text });
      if (status !== 200 && !(status === 409 || /exists/i.test(data.error || ""))) { toast(data.error || "could not create the note", "error"); return; }
      await loadTree();
    }
    pendingEdit = path;
    // "?view=note": a lecture note with slides would otherwise open as its canvas, not the editor
    const href = noteHref(path) + "?view=note";
    if (sameHash(location.hash, href) && currentPath === path) { pendingEdit = null; startEdit(); }
    else location.hash = href;
  }
  async function newLecture(subject) {
    const day = isoToday(), [y, m, d] = day.split("-");
    store.set("new.lastSubject", subject.name);
    await openOrCreate(`${lectureFolder(subject)}/Vorlesung ${day}.md`, `# Vorlesung ${d}.${m}.${y}\n\n`);
  }
  async function openNewMenu() {
    if (!writable) return;
    let st;
    try { st = (await api("/api/settings")).settings; } catch (e) { toast(e.message, "error"); return; }
    const last = store.get("new.lastSubject", "");
    const subs = st.subjects.filter((x) => x.folders && x.folders.length);
    const cur = subs.filter((x) => !st.current_semester || !x.semester || x.semester === st.current_semester);
    const list = (cur.length ? cur : subs).sort((a, b) => (b.name === last) - (a.name === last));
    const here = currentPath && currentPath.includes("/") ? currentPath.slice(0, currentPath.lastIndexOf("/")) : "";
    const items = list.map((x) => ({ label: `Lecture today: ${x.name}`, act: () => newLecture(x) }));
    if (items.length) items.push("-");
    if (list.length) items.push({ label: "Lecture from PDF…", act: () => pickLecturePdf(list) });
    items.push({ label: here ? `Note in ${here.split("/").pop()}…` : "Note…", act: () => { openSwitcher(); } });
    const r = $("#btn-new").getBoundingClientRect();
    openCtxMenu(r.left, r.bottom + 6, items);
    ctxMenu.dataset.for = "new";
  }
  $("#btn-new").onclick = (e) => { e.stopPropagation(); openNewMenu(); };

  // ---- "Lecture from PDF": note AND canvas get one name, "VL NN Thema"
  // proposed from the PDF's name (editable here); the PDF and its pages go to the attachment folder.
  let lp = null;
  function pickLecturePdf(subjects) {
    const inp = $("#lp-input");
    inp.value = "";
    inp.onchange = () => { const f = inp.files[0]; if (f) openLecturePdf(f, subjects); };
    inp.click();
  }
  async function proposeLecture() {
    const sub = lp.subjects[+$("#lp-subject").value];
    const folder = lectureFolder(sub);
    try {
      const r = await api(`/api/lecture-name?pdf=${encodeURIComponent(lp.file.name)}&folder=${encodeURIComponent(folder)}`);
      lp.folder = folder;
      if (!lp.edited) $("#lp-name").value = r.name;
      $("#lp-where").textContent = `Note and canvas in ${folder}/ · PDF and pages in ${r.attachments}`;
    } catch (e) { $("#lp-msg").textContent = e.message; }
  }
  async function openLecturePdf(file, subjects) {
    lp = { file, subjects, edited: false, folder: "" };
    $("#lp-file").textContent = file.name;
    $("#lp-subject").innerHTML = subjects.map((x, i) => `<option value="${i}">${esc(x.name)}</option>`).join("");
    $("#lp-msg").textContent = "";
    $("#lp-go").disabled = false;
    $("#lecture-pdf").hidden = false;
    await proposeLecture();
    $("#lp-name").focus(); $("#lp-name").select();
  }
  $("#lp-subject").onchange = () => proposeLecture();
  $("#lp-name").oninput = () => { lp.edited = true; };
  $("#lp-cancel").onclick = () => { $("#lecture-pdf").hidden = true; lp = null; };
  $("#lp-name").addEventListener("keydown", (e) => { if (e.key === "Enter") { e.preventDefault(); $("#lp-go").click(); } });
  $("#lp-go").onclick = async () => {
    const name = $("#lp-name").value.trim().replace(/\.md$/i, "");
    const msg = $("#lp-msg");
    if (!lp || !name) return;
    $("#lp-go").disabled = true;
    const path = `${lp.folder}/${name}.md`;
    const fail = (t) => { msg.textContent = t; $("#lp-go").disabled = false; };
    const c = await post("/api/notes/create", { path, text: `# ${name}\n\n` });
    if (c.status !== 200) return fail(c.data.error || "could not create the note");
    store.set("new.lastSubject", lp.subjects[+$("#lp-subject").value].name);
    let md;
    try {
      const mod = await import("/static/attach.js");
      md = await mod.attachFiles(path, [lp.file], { progress: (t) => { msg.textContent = t; } });
    } catch (e) { return fail(e.message + " (the note was created)"); }
    const s = await post("/api/notes/save", { path, text: `# ${name}\n\n${md}\n`, base: c.data.hash });
    if (s.status !== 200) return fail(s.data.error || "could not save the note");
    msg.textContent = "Making the canvas…";
    const note = await api("/api/note?path=" + encodeURIComponent(path)).catch(() => null);
    const r = note && note.decks && note.decks.length
      ? await post("/api/canvas/create", { deck: note.decks[0].key, note: path, name }).catch(() => ({ status: 0, data: {} })) : { status: 0, data: {} };
    $("#lecture-pdf").hidden = true; lp = null;
    await loadTree();
    location.hash = r.status === 200 ? noteHref(r.data.path) : noteHref(path) + "?view=note";
  };

  window.addEventListener("beforeunload", (e) => { if (editor && editor.isDirty()) { flushDraft(); saveEdit(); e.preventDefault(); e.returnValue = ""; } });

  // ---- Ask -----------------------------------
  // a question -> the best notes, boxes and slides (+ the AI's answer citing them as [n], when an AI
  // is set up in Settings > AI); every source opens the exact note / canvas box / slide.
  let askSeq = 0;
  // Ask from a lecture (its note or canvas): the question also gets that lecture's transcript
  const askHref = () => {
    const from = app.dataset.mode === "canvas" ? currentCanvas : app.dataset.mode === "note" ? currentPath : null;
    return "#/ask" + (from ? "?from=" + encodeURIComponent(from) : "");
  };
  $("#nav-ask").onclick = (e) => { e.preventDefault(); location.hash = askHref(); };
  async function showAsk(q, from = "") {
    setMode("page");
    currentPath = null;
    markActive(null);
    document.title = (q ? q + " · " : "") + "Ask · Lectaria";
    view.className = "page ask-page";
    view.innerHTML = `<h1>Ask</h1>
      ${from ? `<p class="ask-from">About the lecture <a href="${noteHref(from)}">${esc(title(from))}</a> (with its transcript, if there is one)
        <a class="ask-from-x" href="#/ask${q ? "?q=" + encodeURIComponent(q) : ""}" title="Ask about all notes instead">✕</a></p>` : ""}
      <form id="ask-form" class="ask-form"><input id="ask-q" type="search" enterkeyhint="search" autocomplete="off"
        placeholder="Ask your notes and slides, e.g. Was ist Eventualvorsatz?" value="${esc(q)}"><button type="submit" class="primary">Ask</button></form>
      <div id="ask-out"></div>`;
    const input = $("#ask-q");
    $("#ask-form").onsubmit = (e) => {
      e.preventDefault();
      const v = input.value.trim();
      if (!v) return;
      const h = "#/ask?q=" + encodeURIComponent(v) + (from ? "&from=" + encodeURIComponent(from) : "");
      if (location.hash === h) runAsk(v, from); else location.hash = h;
    };
    if (q) runAsk(q, from); else { input.focus(); view.dataset.ready = "ask"; }
  }
  async function runAsk(q, from = "") {
    const out = $("#ask-out"), n = ++askSeq;
    out.innerHTML = '<p class="soft ask-wait">Looking through your notes and slides…</p>';
    delete view.dataset.ready;
    const r = await post("/api/ask", from ? { q, from } : { q }).catch(() => ({ status: 0, data: { error: "no answer from Lectaria" } }));
    if (n !== askSeq || !$("#ask-out")) return;
    if (r.status !== 200) { out.innerHTML = `<p class="error">${esc(r.data.error || "failed")}</p>`; view.dataset.ready = "ask"; return; }
    const d = r.data, src = new Map(d.sources.map((s) => [s.n, s]));
    const kindName = { note: "note", box: "box on a canvas", slide: "on the slide", pdf: "PDF page", transcript: "what was said in the lecture" };
    let html = "";
    if (d.answer) {
      const body = esc(d.answer).replace(/\[(\d{1,2})\]/g, (m, k) => {
        const s = src.get(+k);
        return s ? `<a class="cite" href="${esc(s.href)}" title="${esc(s.label)}">[${k}]</a>` : m;
      }).replace(/\n/g, "<br>");
      html += `<div class="ask-answer">${body}</div>`;
    }
    if (d.error) html += `<p class="banner warn">The AI could not answer: ${esc(d.error)} Here are the best matches:</p>`;
    else if (d.note) html += `<p class="soft">${esc(d.note)}</p>`;
    if (d.sources.length) {
      html += `<h2>${d.answer ? "Sources" : "Best matches"}</h2><ol class="ask-sources">${d.sources.map((s) => `<li value="${s.n}"${
        d.cited && d.cited.includes(s.n) ? ' class="cited"' : ""}><a href="${esc(s.href)}">${esc(s.label)}</a> <small>${kindName[s.kind] || s.kind}</small>${
        s.snippet ? `<p>${esc(s.snippet)}</p>` : ""}</li>`).join("")}</ol>`;
    } else if (!d.note) html += '<p class="soft">Nothing in your notes or slides matches.</p>';
    out.innerHTML = html;
    view.dataset.ready = "ask";
    view.dataset.askMode = d.mode;
  }

  // ---- full-text search ---------------------------------------------------------------
  async function showSearch(q) {
    setMode("page");
    currentPath = null;
    markActive(null);
    document.title = (q ? q + " · " : "") + "Search · Lectaria";
    view.className = "page";
    view.innerHTML = `<h1>Search</h1><input id="search-q" type="search" value="${esc(q || "")}" placeholder="Words in notes (all must match)…" autocomplete="off"><div id="search-results"></div>`;
    const input = $("#search-q");
    input.focus();
    let timer;
    input.oninput = () => {
      clearTimeout(timer);
      timer = setTimeout(() => {
        history.replaceState(null, "", "#/search?q=" + encodeURIComponent(input.value)); // no hashchange
        lastHash = location.hash;
    const navOf = { "#/graph": "nav-graph", "#/new": "nav-new", "#/tags": "nav-tags", "#/tag/": "nav-tags", "#/review": "nav-review" };
    document.querySelectorAll("#topbar nav > a").forEach((a) => a.removeAttribute("aria-current"));
    const cur = Object.keys(navOf).find((k) => location.hash === k || location.hash.startsWith(k + (k.endsWith("/") ? "" : "?")));
    if (cur) $("#" + navOf[cur]).setAttribute("aria-current", "page");
        run(input.value);
      }, 250);
    };
    const words = (s) => s.split(/\s+/).filter(Boolean).map((w) => w.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"));
    const mark = (text, q) => {
      const ws = words(q);
      if (!ws.length) return esc(text);
      return esc(text).replace(new RegExp("(" + ws.map(esc).join("|") + ")", "gi"), "<mark>$1</mark>");
    };
    async function run(q) {
      const box = $("#search-results");
      if (!box) return;
      if (!q.trim()) { box.innerHTML = ""; view.dataset.ready = "search"; return; }
      const r = await api("/api/search?q=" + encodeURIComponent(q));
      if ($("#search-q") !== input) return;
      box.innerHTML = `<p class="soft">${fmt(r.total)} hit${r.total === 1 ? "" : "s"}${r.total > r.results.length ? `, first ${r.results.length}` : ""}</p>` +
        r.results.map((h) => h.kind === "box"
          ? `<div class="hit box"><a href="${noteHref(h.path)}?box=${encodeURIComponent(h.node)}">${mark(h.label, q)}</a> <small>${esc(h.path)}${h.box_type === "file" ? " · picture" : ""}</small>
          <p>${mark(h.snippet, q)}</p>${h.near ? `<p class="near">near „${mark(h.near, q)}“</p>` : ""}</div>`
          : h.kind === "pdf"
          ? `<div class="hit slide"><a href="${esc(sq("/api/file?path=" + enc(h.path)))}#page=${h.page}" target="_blank" rel="noopener">${mark(h.label, q)}</a> <small>${esc(h.path)} · words on the slide</small>
          <p>${mark(h.snippet, q)}</p></div>`
          : `<div class="hit${h.kind === "slide" ? " slide" : ""}"><a href="${noteHref(h.path)}">${mark(h.label, q)}</a> <small>${esc(h.path)}${h.kind === "slide" ? " · words on the slide" : ""}</small>
          <p>${mark(h.snippet, q)}</p></div>`).join("");
      view.dataset.ready = "search";
      view.dataset.hits = String(r.total);
    }
    await run(q || "");
  }

  // ---- graph views -------------------------------------------------------------
  const graphOpts = () => ({
    group: flag("graph.pull", false), unresolved: flag("graph.unresolved", false),   // off: one round graph like Obsidian
    drawings: flag("graph.drawings", false), orphans: flag("graph.orphans", true),
    dimOld: !SPACE && flag("graph.dimOld", true),   // a space has no semesters (M9)
  });
  // Options > Display / Forces (this browser), Obsidian's sliders and defaults
  const jsonStore = (k) => { try { return JSON.parse(store.get(k, "{}")) || {}; } catch { return {}; } };
  const SLIDERS = {
    display: [["colour", "Colour strength", 0, 1, 0.05], ["nodeSize", "Node size", 0.25, 3, 0.05], ["lineSize", "Link thickness", 0.25, 4, 0.05]],
    forces: [["center", "Centre force", 0, 1, 0.01], ["repel", "Repel force", 0, 20, 0.1], ["linkStrength", "Link force", 0, 1, 0.01], ["linkDistance", "Link distance", 30, 500, 1]],
  };
  const hiddenGroups = () => { try { return new Set(JSON.parse(store.get("graph.hiddenGroups", "[]"))); } catch { return new Set(); } };

  // ---- folders hidden in the graph only (settings graph_hidden) -------------
  let graphRerender = null;            // the open graph page re-draws itself (keeps positions)
  async function setGraphHidden(change, msg) {
    try { await patchSettings((st) => ({ ...st, graph_hidden: change(st.graph_hidden || []) })); }
    catch (e) { toast("Could not save: " + e.message, "error"); return; }
    if (msg) toast(msg);
    if (graphRerender && app.dataset.mode === "graph") graphRerender(true);
  }
  const hideInGraph = (folders) => setGraphHidden((h) => [...new Set([...h, ...folders])],
    `Hidden in the graph: ${folders.join(", ")} (still in the tree)`);
  const showInGraph = (folders) => setGraphHidden((h) => h.filter((f) => !folders.includes(f)));
  const showAllInGraph = () => setGraphHidden(() => []);
  const inFolders = (id, folders) => folders.some((f) => id.startsWith(f + "/"));
  // Back to graph: the graph's state when it was left (positions, zoom, filter), by its URL
  const graphCache = new Map();
  let graphReturn = null;              // {graph, page}: the note/canvas opened from the graph
  const sameHash = (a, b) => { try { return decodeURIComponent(a) === decodeURIComponent(b); } catch { return a === b; } };
  const fromGraph = () => !!(graphReturn && sameHash(location.hash, graphReturn.page));
  const backToGraphBtn = () => fromGraph()
    ? '<button type="button" class="btn back-graph" id="btn-back-graph" title="Back to the graph as you left it (Esc)">← Back to graph</button>' : "";

  function legend(lg, graph, nodesById) {
    const bySubject = (name) => graph.idsWhere((n) => nodesById[n.id] && nodesById[n.id].subject === name && nodesById[n.id].kind !== "unresolved");
    const gh = lg.graph_hidden || [], canHide = settingsWritable && !SPACE;
    const groups = lg.groups.map((g) => {
      const subs = lg.subjects.filter((s) => s.group === g.name && s.count > 0); // empty subjects: only in Settings
      return `<li class="lg-group">${esc(g.name)}<span class="count">${fmt(g.count)}</span></li>` + subs.map((s) => {
        const off = s.folders && s.folders.length && s.folders.every((f) => gh.includes(f));
        const eye = canHide && s.folders && s.folders.length
          ? `<button type="button" class="eye${off ? " off" : ""}" data-eye="${esc(s.name)}" aria-pressed="${off ? "false" : "true"}"
              title="${off ? "Show" : "Hide"} ${esc(s.name)} in the graph" aria-label="${off ? "Show" : "Hide"} ${esc(s.name)} in the graph">${off ? EYE_OFF : EYE}</button>` : "";
        return `<li${off ? ' class="off"' : ""}><a href="#" data-subject="${esc(s.name)}"><i style="background:${esc(s.color)}"></i><span class="nm" title="${esc(s.name)}">${esc(s.name)}</span>${s.semester ? ` <small>${esc(s.semester)}</small>` : ""}<span class="count">${fmt(s.count)}</span></a>${eye}</li>`;
      }).join("");
    }).join("");
    const un = lg.subjects.find((s) => s.name === "");
    $("#legend").innerHTML = groups + (un && un.count ? `<li><a href="#" data-subject=""><i style="background:${esc(un.color)}"></i>no subject (by folder)<span class="count">${fmt(un.count)}</span></a></li>` : "")
      + (canHide && gh.length ? `<li class="lg-hint"><a href="#" id="graph-show-all">Show all (${gh.length} hidden)</a></li>` : "")
      + (SPACE ? "" : '<li class="lg-hint"><a href="#/settings">Edit subjects…</a></li>');
    $("#legend").onclick = (e) => {
      const eye = e.target.closest("[data-eye]");
      if (eye) {
        const sub = lg.subjects.find((x) => x.name === eye.dataset.eye);
        if (sub) (eye.classList.contains("off") ? showInGraph : hideInGraph)(sub.folders);
        return;
      }
      if (e.target.id === "graph-show-all") { e.preventDefault(); showAllInGraph(); return; }
      const a = e.target.closest("a[data-subject]");
      if (!a) return;
      e.preventDefault();
      const eles = bySubject(a.dataset.subject);
      if (eles.length) graph.fit(eles);
    };
  }

  const EYE = '<svg viewBox="0 0 24 24" width="16" height="16" aria-hidden="true"><path d="M2 12s3.6-7 10-7 10 7 10 7-3.6 7-10 7S2 12 2 12z" fill="none" stroke="currentColor" stroke-width="1.6"/><circle cx="12" cy="12" r="3" fill="none" stroke="currentColor" stroke-width="1.6"/></svg>';
  const EYE_OFF = '<svg viewBox="0 0 24 24" width="16" height="16" aria-hidden="true"><path d="M2 12s3.6-7 10-7 10 7 10 7-3.6 7-10 7S2 12 2 12z" fill="none" stroke="currentColor" stroke-width="1.6"/><path d="M4 4l16 16" stroke="currentColor" stroke-width="1.6"/></svg>';
  async function showGraph(center, depth, since, back) {
    setMode("graph");
    currentPath = null;
    const local = !!center;
    // a graph shown again (Options, 2D/3D): stop the old one first (a 3D graph turns until destroyed)
    if (graphInstance) { graphInstance.destroy(); graphInstance = null; }
    // only the latest call mounts: a rerender while this one waits for data (Options, the date)
    // would otherwise mount a second graph that nobody destroys
    const token = ++graphToken;
    document.title = (local ? title(center) + " · Local graph" : "Graph") + " · " + (spaceName || "Lectaria");
    view.className = "graph-view";
    const o = graphOpts();
    const NG = window.NotesGraph;
    const disp = { ...NG.DEFAULT_DISPLAY, ...jsonStore("graph.display") }, forces = { ...NG.DEFAULT_FORCES, ...jsonStore("graph.forces") };
    const fmtV = (v, step) => (step >= 1 ? String(Math.round(v)) : (+v).toFixed(2));
    const sliders = (kind, vals) => SLIDERS[kind].map(([k, label, lo, hi, step]) =>
      `<label class="slider">${label} <input type="range" data-${kind}="${k}" min="${lo}" max="${hi}" step="${step}" value="${vals[k]}"><output>${fmtV(vals[k], step)}</output></label>`).join("");
    const chk = (k, label) => `<label><input type="checkbox" data-opt="${k}"${o[k] ? " checked" : ""}> ${label}</label>`;
    view.innerHTML = `
      <div class="graph-bar">
        ${local ? `<a href="${noteHref(center)}" class="back">← ${esc(title(center))}</a>
          <span class="depth">Depth ${[1, 2, 3].map((d) => `<a href="${localHref(center, d)}"${d === depth ? ' class="on"' : ""}>${d}</a>`).join("")}</span>`
          : `<strong>${esc(spaceName || "Vault")}</strong>`}
        <input id="graph-filter" type="search" placeholder="Find in the graph (f)" autocomplete="off" spellcheck="false">
        <span class="dim-switch" role="group" aria-label="Graph view">${["2d", "3d"].map((v) =>
          `<button type="button" data-graph-dim="${v}" aria-pressed="${disp.dim === v}" title="${v === "3d" ? "3D: drag the background to rotate (Shift+drag pans)" : "Flat graph"}">${v.toUpperCase()}</button>`).join("")}</span>
        <button id="graph-fit" title="Fit to screen (0)">Fit</button>
        <span class="menu"><button type="button" id="graph-options" aria-haspopup="true" aria-expanded="false">Options</button>
          <div class="menu-pop graph-options" role="menu" hidden data-keep>
            <div class="group-title">Show</div>
            <span id="graph-groups"></span>
            ${chk("orphans", "Notes without links")}
            ${chk("unresolved", "Links to notes not written yet")}
            ${chk("drawings", "Drawings")}
            <div class="sep"></div>
            ${local ? "" : chk("group", "Pull notes of a subject together")}
            ${SPACE ? "" : chk("dimOld", "Fade notes from past semesters")}
            <label class="since">Ring notes new since <input id="graph-since" type="date" value="${esc(since || "")}"></label>
            <div class="sep"></div>
            <div class="group-title">Display</div>
            <label><input type="checkbox" id="graph-names"${disp.names === "always" ? " checked" : ""}> Always show names</label>
            ${sliders("display", disp)}
            <div class="group-title">Forces</div>
            ${sliders("forces", forces)}
            <button type="button" class="reset" id="graph-reset" data-keep>Reset to Obsidian's defaults</button>
          </div></span>
        <span id="graph-status" class="status">Loading graph…</span>
      </div>
      <div id="graph"></div>`;
    sidePanels(null);
    markActive(null);
    const rerender = (keep) => showGraph(center, depth, $("#graph-since") ? $("#graph-since").value : since,
      keep && graphInstance ? { state: graphInstance.state(), filter: ($("#graph-filter") || {}).value || "" } : undefined);
    graphRerender = rerender;
    view.querySelectorAll("[data-opt]").forEach((el) => {
      el.onchange = () => { store.set("graph." + el.dataset.opt, el.checked ? "1" : "0"); rerender(); };
    });
    $("#graph-since").onchange = (e) => {
      const v = e.target.value;
      if (local) { rerender(); return; }
      location.hash = v ? "#/graph?since=" + v : "#/graph";
    };
    const status = $("#graph-status");
    const t0 = performance.now();
    let data;
    try {
      data = await api(local ? "/api/graph?path=" + encodeURIComponent(center) + "&depth=" + depth : "/api/graph");
    } catch (e) { status.textContent = "Error: " + e.message; status.classList.add("error"); return; }
    const loadMs = Math.round(performance.now() - t0);
    if (!$("#graph") || token !== graphToken) return; // navigated away / shown again meanwhile
    const cid = (local && data.center) || center;     // a lecture's note is its canvas node
    const hidden = hiddenGroups();
    const groupNames = data.legend.groups.map((g) => g.name);
    $("#graph-groups").innerHTML = groupNames.map((g) =>
      `<label title="Show ${esc(g)} notes"><input type="checkbox" data-group="${esc(g)}"${hidden.has(g) ? "" : " checked"}> ${esc(g)}</label>`).join("");
    $("#graph-groups").onchange = (e) => {
      const g = e.target.dataset.group, h = hiddenGroups();
      if (e.target.checked) h.delete(g); else h.add(g);
      store.set("graph.hiddenGroups", JSON.stringify([...h]));
      rerender();
    };
    const visible = new Set(groupNames.filter((g) => !hidden.has(g)));
    let shown = window.NotesGraph.filterData(data, { ...o, orphans: local ? true : o.orphans, groups: visible });
    const gh = SPACE ? [] : (data.legend.graph_hidden || []);
    if (gh.length) {          // hidden in the graph only: out, with their links (unwritten notes left without a link too)
      const keepIds = new Set(shown.nodes.filter((n) => n.id === cid || (n.kind !== "unresolved" && !inFolders(n.id, gh))).map((n) => n.id));
      const edges = shown.edges.filter((e) => (keepIds.has(e.source) || e.source.startsWith("?")) && (keepIds.has(e.target) || e.target.startsWith("?")));
      const linked = new Set(edges.flatMap((e) => [e.source, e.target]));
      const nodes = shown.nodes.filter((n) => keepIds.has(n.id) || (n.kind === "unresolved" && linked.has(n.id)));
      const ids = new Set(nodes.map((n) => n.id));
      shown = { nodes, edges: edges.filter((e) => ids.has(e.source) && ids.has(e.target)) };
    }
    status.textContent = `Laying out ${fmt(shown.nodes.length)} notes…`;
    await new Promise((r) => setTimeout(r, 0)); // let the status paint before the synchronous layout
    if (!$("#graph") || token !== graphToken) return;
    let m;
    try {
      m = window.NotesGraph.mount($("#graph"), shown, {
        rootLabel: spaceName ? spaceName + " (top level)" : "",
        group: !local && o.group, groupOrder: groupNames, center: cid, dimOld: o.dimOld, since: since || "",
        restore: back && back.state, display: disp, forces,
        onOpen: (id) => { graphReturn = { graph: location.hash, page: noteHref(id) }; location.hash = noteHref(id); },
        onContext: (t) => {
          const items = [];
          const sub = t.subject && data.legend.subjects.find((x) => x.name === t.subject);
          const folders = sub && sub.folders.length ? sub.folders : t.folder ? [t.folder] : null;
          if (t.id && !t.id.startsWith("?")) items.push({ label: `Open ${t.label}`, act: () => { location.hash = noteHref(t.id); } });
          if (folders && !SPACE && settingsWritable) items.push({ label: `Hide ${sub ? sub.name : t.folder} in the graph`, act: () => hideInGraph(folders) });
          if (gh.length && settingsWritable) items.push({ label: `Show all (${gh.length} hidden)`, act: showAllInGraph });
          if (items.length) openCtxMenu(t.x, t.y, items);
        },
      });
    } catch (e) { status.textContent = "Graph error: " + e.message; status.classList.add("error"); return; }
    graphInstance = m.graph;
    const byId = Object.fromEntries(data.nodes.map((x) => [x.id, x]));
    legend(data.legend, m.graph, byId);
    const notesShown = shown.nodes.filter((n) => n.kind !== "unresolved").length;
    const newCount = since ? shown.nodes.filter((x) => x.kind !== "unresolved" && (x.created || x.modified) >= since).length : 0;
    status.textContent = `${fmt(notesShown)} notes, ${fmt(shown.edges.length)} links${since ? `, ${fmt(newCount)} new` : ""}${data.truncated ? " (first 250)" : ""}`;
    view.dataset.newCount = String(newCount);
    Object.assign(view.dataset, { ready: "graph", nodes: String(shown.nodes.length), edges: String(shown.edges.length), loadMs: String(loadMs), layoutMs: String(m.layoutMs) });
    const filter = $("#graph-filter");
    filter.oninput = () => {
      const n = m.graph.highlight(filter.value.trim());
      filter.title = filter.value ? `${n} matches` : "";
    };
    filter.onkeydown = (e) => {
      if (e.key === "Enter") { const hits = m.graph.matchIds(); if (hits.length) m.graph.fit(hits); }
      if (e.key === "Escape") { filter.value = ""; filter.oninput(); filter.blur(); }
    };
    $("#graph-fit").onclick = () => m.graph.fit();
    if (back && back.filter) { filter.value = back.filter; filter.oninput(); }
    // Display / Forces: live, saved in this browser
    const save = (kind, k, v) => { const cur = jsonStore("graph." + kind); cur[k] = v; store.set("graph." + kind, JSON.stringify(cur)); };
    view.querySelectorAll("input[data-display], input[data-forces]").forEach((el) => {
      el.oninput = () => {
        const kind = el.dataset.display ? "display" : "forces", k = el.dataset.display || el.dataset.forces, v = +el.value;
        el.nextElementSibling.textContent = fmtV(v, +el.step);
        save(kind, k, v);
        if (kind === "display") m.graph.setDisplay({ [k]: v }); else m.graph.setForces({ [k]: v });
      };
    });
    // 2D / 3D: saved with the other display options (graph.display.dim), the graph is mounted again
    view.querySelectorAll("[data-graph-dim]").forEach((el) => {
      el.onclick = () => { if (el.dataset.graphDim !== disp.dim) { save("display", "dim", el.dataset.graphDim); rerender(); } };
    });
    view.dataset.dim = disp.dim === "2d" ? "2d" : "3d";
    $("#graph-names").onchange = (e) => { const v = e.target.checked ? "always" : "hover"; save("display", "names", v); m.graph.setDisplay({ names: v }); };
    $("#graph-reset").onclick = () => { store.set("graph.forces", "{}"); store.set("graph.display", "{}"); rerender(); };
    view.dataset.restored = back && back.state ? "1" : "0";
  }

  // ---- "new since" view --------------------------------------------------------
  const isoDaysAgo = (d) => new Date(Date.now() - d * 864e5).toISOString().slice(0, 10);
  async function defaultSince() {
    try {
      const st = await api("/api/settings");
      const cur = st.settings.semesters.find((x) => x.name === st.settings.current_semester);
      if (cur) return cur.start;
    } catch { /* fall through */ }
    return isoDaysAgo(14);
  }

  async function showNew(since) {
    setMode("page");
    currentPath = null;
    markActive(null);
    if (!since) since = await defaultSince();
    document.title = "New since " + since + " · " + (spaceName || "Lectaria");
    view.className = "page";
    view.innerHTML = `<h1>New since <input id="new-since" type="date" value="${esc(since)}"></h1><p class="empty-state">Loading…</p>`;
    $("#new-since").onchange = (e) => { if (e.target.value) location.hash = "#/new?since=" + e.target.value; };
    let r;
    try { r = await api("/api/new?since=" + encodeURIComponent(since)); } catch (e) {
      view.querySelector(".empty-state").textContent = e.message; return;
    }
    const noteRows = r.notes.map((n) => `<tr><td>${esc(n.date)}</td><td><a href="${noteHref(n.path)}" title="${esc(n.path)}">${esc(n.label)}</a></td>
      <td>${esc(n.subject || "")}</td><td>${esc(n.sem || "")}</td><td class="soft">${n.basis === "created" ? "created" : "changed"}</td></tr>`).join("");
    const linkRows = r.links.map((l) => `<li><a href="${noteHref(l.source)}">${esc(title(l.source))}</a> → ${
      l.target.startsWith("?") ? `<span class="unresolved">${esc(l.target.slice(1))}</span>` : `<a href="${noteHref(l.target)}">${esc(title(l.target))}</a>`}</li>`).join("");
    view.querySelector(".empty-state").outerHTML = `
      <p><a href="#/graph?since=${esc(since)}">Show them in the graph →</a></p>
      <h2>${fmt(r.notes.length)} notes</h2>
      <p class="soft">"created" = date from the note's frontmatter (created/erstellt/date); otherwise the file's last change.</p>
      ${r.notes.length ? `<table class="list"><thead><tr><th>Date</th><th>Note</th><th>Subject</th><th>Semester</th><th></th></tr></thead><tbody>${noteRows}</tbody></table>` : "<p>None.</p>"}
      <h2>${fmt(r.links.length)} links added</h2>
      <p class="soft">${esc(r.links_basis)}</p>
      ${r.links.length ? `<ul class="links">${linkRows}</ul>` : "<p>None.</p>"}`;
    view.dataset.ready = "new";
    view.dataset.notes = String(r.notes.length);
    view.dataset.links = String(r.links.length);
  }

  // ---- AI change log (M6) -------------------------------------------------------------
  const OPS = { write: "rewrote", append: "appended to", create: "created" };
  function diffHtml(diff) {
    return diff.split("\n").slice(2).map((l) => {
      const c = l.startsWith("@@") ? "hunk" : l.startsWith("+") ? "add" : l.startsWith("-") ? "del" : "";
      return `<span class="${c}">${esc(l)}</span>`;
    }).join("\n");
  }
  async function showAi() {
    setMode("page");
    currentPath = null;
    markActive(null);
    document.title = "AI changes · Lectaria";
    view.className = "page";
    view.innerHTML = `<h1>AI changes</h1><p class="soft">Every change an AI made through the notes tools
      (MCP server or <code>/api/ai</code>), newest first. The previous version of each changed note is kept in
      <code>.notes-app/trash</code>.</p><div id="ai-list"><p class="empty-state">Loading…</p></div>`;
    let r;
    try { r = await api("/api/ai/log?limit=200"); } catch (e) {
      $("#ai-list").innerHTML = `<p class="empty-state error">${esc(e.message)}</p>`; return;
    }
    const when = (t) => { const d = new Date(t); return isNaN(d) ? t : d.toLocaleString("de-CH", { dateStyle: "medium", timeStyle: "short" }); };
    $("#ai-list").innerHTML = r.changes.length ? r.changes.map((c) => `
      <article class="ai-change">
        <header><time datetime="${esc(c.time)}">${esc(when(c.time))}</time>
          <span class="ai-client">${esc(c.client)}</span> ${esc(OPS[c.op] || c.op)}
          ${notes.includes(c.path) ? `<a href="${noteHref(c.path)}">${esc(c.path)}</a>` : `<span class="gone" title="no longer there">${esc(c.path)}</span>`}
          <span class="ai-count"><span class="add">+${fmt(c.added)}</span> <span class="del">−${fmt(c.removed)}</span></span></header>
        ${c.reason ? `<p class="ai-reason">${esc(c.reason)}</p>` : ""}
        <details><summary>Diff${c.diff_truncated ? " (shortened)" : ""}</summary><pre class="diff">${diffHtml(c.diff || "")}</pre>
          ${c.backup ? `<p class="soft">Previous version: <code>${esc(c.backup)}</code></p>` : ""}</details>
      </article>`).join("") + (r.total > r.changes.length ? `<p class="soft">${fmt(r.total - r.changes.length)} older changes not shown.</p>` : "")
      : `<p class="empty-state">No AI changes yet.</p>`;
    view.dataset.ready = "ai";
    view.dataset.changes = String(r.changes.length);
  }

  // ---- tags (M7) -------------------------------------------------------------------------
  function pageStart(titleText) {
    setMode("page");
    currentPath = null;
    markActive(null);
    document.title = titleText + " · " + (spaceName || "Lectaria");
    view.className = "page";
  }
  async function showTags() {
    pageStart("Tags");
    view.innerHTML = '<h1>Tags</h1><p class="empty-state">Loading…</p>';
    let r;
    try { r = await api("/api/tags"); } catch (e) { view.querySelector(".empty-state").textContent = e.message; return; }
    const max = Math.max(1, ...r.tags.map((t) => t.count));
    view.innerHTML = `<h1>Tags</h1><p class="soft">#tags in the text and <code>tags:</code> in the properties; a nested tag (#a/b) also counts for #a.</p>`
      + (r.tags.length ? `<ul class="tag-cloud">${r.tags.map((t) => `<li style="--w:${(0.4 + 0.6 * t.count / max).toFixed(2)}" class="${t.name.includes("/") ? "nested" : ""}">
          <a class="tag" href="${tagHref(t.name)}">#${esc(t.name)}</a> <span class="soft">${fmt(t.count)}</span></li>`).join("")}</ul>`
        : '<p class="empty-state">No tags in this vault yet.</p>');
    view.dataset.ready = "tags";
  }
  async function showTag(name) {
    pageStart("#" + name);
    view.innerHTML = `<h1>#${esc(name)}</h1><p class="empty-state">Loading…</p>`;
    let r;
    try { r = await api("/api/tag?name=" + encodeURIComponent(name)); } catch (e) { view.querySelector(".empty-state").textContent = e.message; return; }
    view.innerHTML = `<h1><a class="tag" href="#/tags" title="All tags">#</a>${esc(name)}</h1>
      <p class="soft">${notesN(r.notes.length)} (also those with tags under #${esc(name)}/…)</p>
      <table class="list tag-notes"><thead><tr><th>Note</th><th>Subject</th><th>Semester</th><th>Tags</th></tr></thead><tbody>${
        r.notes.map((n) => `<tr><td><a href="${noteHref(n.path)}" title="${esc(n.path)}">${esc(n.label)}</a></td><td>${esc(n.subject || "")}</td>
          <td>${esc(n.sem || "")}</td><td class="soft">${n.tags.map((t) => `<a class="tag" href="${tagHref(t)}">#${esc(t)}</a>`).join(" ")}</td></tr>`).join("")}</tbody></table>`;
    view.dataset.ready = "tag";
  }

  // ---- semester archive (M7) ---------------------------------------------------------------
  async function showSemesters() {
    pageStart("Semesters");
    view.innerHTML = '<h1>Semesters</h1><p class="empty-state">Loading…</p>';
    let r, st;
    try { [r, st] = await Promise.all([api("/api/semesters"), api("/api/settings")]); } catch (e) {
      view.querySelector(".empty-state").textContent = e.message; return;
    }
    const sem = (s) => `
      <section class="semester${s.current ? " current" : ""}">
        <h2>${esc(s.name || "No semester")}${s.current ? ' <span class="chip">current</span>' : ""}
          <span class="soft">${s.start ? "from " + esc(s.start) + " · " : ""}${notesN(s.count)}</span></h2>
        <p class="sem-subjects">${s.subjects.map((x) => `<span class="chip" style="--c:${esc(x.color)}">${esc(x.name || "no subject")} ${fmt(x.count)}</span>`).join(" ")}</p>
        ${s.count ? `<details><summary>${notesN(s.count)} by subject</summary>${s.subjects.map((x) => `
          <h3>${esc(x.name || "No subject")} <span class="soft">${fmt(x.count)}</span></h3><ul class="sem-notes">${
          s.notes.filter((n) => n.subject === x.name).map((n) =>
            `<li><a href="${noteHref(n.path)}" title="${esc(n.path)}">${esc(n.label)}</a></li>`).join("")}</ul>`).join("")}</details>` : ""}
      </section>`;
    const next = r.next;
    const roll = next && st.writable ? `
      <form id="rollover-form" class="rollover">
        <h2>Start the next semester</h2>
        <p class="soft">Adds it to the calendar and makes it the current semester; older semesters stay in the graph and the tree (dimmed) and here.
          New subjects or folders for it: <a href="#/settings">Settings</a>. No note or folder is moved.</p>
        <label>Name <input id="next-name" value="${esc(next.name)}" pattern="[A-Za-z]{2}\\s?\\d{2,4}" required></label>
        <label>Starts <input id="next-start" type="date" value="${esc(next.start)}" required></label>
        <button type="submit" id="rollover" class="primary">Make it the current semester</button> <span id="rollover-msg" class="soft"></span>
      </form>` : "";
    view.innerHTML = `<h1>Semesters</h1><p class="soft">Every semester with its notes (by subject). The current one is highlighted; older ones are the archive.</p>
      ${roll}${r.semesters.map(sem).join("")}`;
    const form = $("#rollover-form");
    if (form) form.onsubmit = async (e) => {
      e.preventDefault();
      const name = $("#next-name").value.trim(), start = $("#next-start").value;
      const s = JSON.parse(JSON.stringify(st.settings));
      if (!s.semesters.some((x) => x.name === name)) s.semesters.push({ name, start });
      s.semesters.sort((a, b) => a.start.localeCompare(b.start));
      s.current_semester = name;
      const res = await fetch("/api/settings", { method: "PUT", headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ settings: s, base: st.hash }) }).catch(() => null);
      const data = res ? await res.json().catch(() => ({})) : {};
      if (!res || !res.ok) { $("#rollover-msg").textContent = res ? (data.error || "Could not save") : "Offline: not saved"; return; }
      await loadTree();
      showSemesters();
    };
    view.dataset.ready = "semesters";
  }

  // ---- settings view ---------------------------------------------------------------
  // Settings > AI
  async function initAiForm() {
    let cfg;
    try { cfg = await api("/api/ai-provider"); } catch (e) { $("#ai-msg").textContent = e.message; return; }
    const prov = $("#ai-provider"), url = $("#ai-url"), key = $("#ai-key"), model = $("#ai-model"), msg = $("#ai-msg");
    const say = (t, cls = "") => { msg.textContent = t; msg.className = cls; };
    prov.value = cfg.provider;
    url.value = cfg.url; model.value = cfg.model;
    const sync = () => {
      const p = prov.value;
      $(".ai-fields").hidden = p === "none";
      $(".ai-key-row").hidden = p !== "api";
      url.placeholder = cfg.defaults[p] || "";
      // the stored key is only used for the saved api provider at the saved URL (never sent elsewhere)
      const same = p === "api" && cfg.provider === "api" && url.value.trim().replace(/\/+$/, "") === (cfg.url || "");
      key.placeholder = same && cfg.key_set ? `stored (${cfg.key_hint}); type to replace` : same && cfg.key_env ? "from NOTES_APP_AI_KEY"
        : cfg.key_set && p === "api" ? "the stored key is only used for the saved URL: type the key for this one" : "paste your key";
      $("#ai-test").hidden = p === "none";
    };
    prov.onchange = () => { url.value = ""; sync(); say(""); };
    $("#ai-form").dataset.ready = "1";      // the saved choice is shown (the select's HTML default is "none" before)
    url.oninput = () => sync();
    sync();
    const form = () => ({ provider: prov.value, url: url.value.trim(), model: model.value.trim(),
      key: key.value ? key.value : null, clear_key: $("#ai-clear-key").checked });
    const send = async (route) => {
      const r = await post(route, form()).catch(() => ({ status: 0, data: { error: "no answer from Lectaria" } }));
      return r;
    };
    $("#ai-load").onclick = async () => {
      say("Loading models…");
      const r = await send("/api/ai-provider/models");
      if (r.status !== 200) return say(r.data.error || "failed", "error");
      $("#ai-models").innerHTML = r.data.models.map((m) => `<option value="${esc(m)}">`).join("");
      if (!model.value && r.data.models.length) model.value = r.data.models[0];
      say(r.data.models.length ? `${r.data.models.length} models: ${r.data.models.slice(0, 6).join(", ")}${r.data.models.length > 6 ? " …" : ""}` : "No models found", r.data.models.length ? "ok" : "error");
    };
    $("#ai-test").onclick = async () => {
      say("Testing…");
      const r = await send("/api/ai-provider/test");
      if (r.status === 200 && r.data.ok) say(`Works. The AI answered: “${r.data.answer}”`, "ok");
      else say("Does not work: " + (r.data.error || "failed"), "error");
    };
    $("#ai-form").onsubmit = async (e) => {
      e.preventDefault();
      const r = await send("/api/ai-provider/save");
      if (r.status !== 200) return say(r.data.error || "could not save", "error");
      cfg = r.data; key.value = ""; $("#ai-clear-key").checked = false; sync();
      say(cfg.provider === "none" ? "Saved: AI is off." : "Saved.", "ok");
      await loadTree();          // AI buttons follow
    };
  }
  async function showSettings(toHidden = false) {
    setMode("page");
    currentPath = null;
    markActive(null);
    document.title = "Settings · Lectaria";
    view.className = "page";
    let st;
    try { st = await api("/api/settings"); } catch (e) { view.innerHTML = `<p class="error">${esc(e.message)}</p>`; return; }
    const S = st.settings;
    const groupOpts = (sel) => S.groups.map((g) => `<option${g.name === sel ? " selected" : ""}>${esc(g.name)}</option>`).join("");
    const subjRow = (x) => `<tr>
      <td><input data-k="name" value="${esc(x.name)}" required></td>
      <td><select data-k="group">${groupOpts(x.group)}</select></td>
      <td><input data-k="semester" value="${esc(x.semester || "")}" size="6" placeholder="HS26"></td>
      <td><input data-k="folders" value="${esc((x.folders || []).join(", "))}" placeholder="Folder, Folder/Sub"></td>
      <td><input data-k="color" type="color" value="${esc(x.color || "#2563eb")}"></td>
      <td class="count-cell">${fmt((st.legend.subjects.find((l) => l.name === x.name) || {}).count || 0)}</td>
      <td><button type="button" class="del" title="Remove">✕</button></td></tr>`;
    const semRow = (x) => `<tr><td><input data-k="name" value="${esc(x.name)}" size="8"></td>
      <td><input data-k="start" type="date" value="${esc(x.start)}"></td><td><button type="button" class="del">✕</button></td></tr>`;
    view.innerHTML = `
      <h1>Settings</h1>
      ${(st.warnings || []).map((w) => `<p class="banner warn">${esc(w)}</p>`).join("")}
      <p class="soft">Stored outside the vault (${st.writable ? "settings file" : "not writable: NOTES_APP_SETTINGS unset"}; source: ${esc(st.source)}).
        Folders are only <em>mapped</em> to subjects, never moved. A subfolder can be its own subject (the longest folder wins).</p>
      <form id="settings-form">
      <h2>Subjects</h2>
      <table class="list edit" id="subjects"><thead><tr><th>Name</th><th>Group</th><th>Semester</th><th>Folders (comma-separated)</th><th>Colour</th><th>Notes</th><th></th></tr></thead>
        <tbody>${S.subjects.map(subjRow).join("")}</tbody></table>
      <button type="button" id="add-subject">+ Subject</button>
      <h3>Top-level folders</h3>
      <ul class="folders">${st.folders.map((f) => `<li>${esc(f.name)} <span class="soft">${fmt(f.notes)} notes</span> ${f.subject
        ? `→ ${esc(f.subject)}` : `<button type="button" class="add-folder" data-folder="${esc(f.name)}">+ as subject</button>`}</li>`).join("")}</ul>
      <h2>Semesters</h2>
      <p><label>Current semester <input id="current-semester" value="${esc(S.current_semester)}" size="8" placeholder="HS26"></label>
        <span class="soft">Notes from other semesters are dimmed in the tree and graph (not hidden).</span></p>
      <table class="list edit" id="semesters"><thead><tr><th>Name</th><th>Starts</th><th></th></tr></thead><tbody>${S.semesters.map(semRow).join("")}</tbody></table>
      <button type="button" id="add-semester">+ Semester</button>
      <p class="soft">For notes without a subject semester or a <code>semester:</code> in their frontmatter, the date decides
        (frontmatter created/erstellt/date, else file date). Without this list: Feb–Jul = FS, Aug–Jan = HS.</p>
      <h2 id="hidden">Hidden folders</h2>
      <p class="soft">Not in the file tree, the graph or search. Hide one with the <b>…</b> next to a folder in the tree
        (or right-click it).</p>
      <ul class="unhide" id="unhide-tree">${S.ignore.map((f) => `<li><span>${esc(f)}</span>
        <button type="button" data-unhide="${esc(f)}"${st.writable ? "" : " disabled"}>Unhide</button></li>`).join("") || '<li class="soft">None.</li>'}</ul>
      <details class="patterns"><summary>Patterns</summary>
      <p class="soft">One per line; folder names or patterns (e.g. <code>Laptop-alt</code>, <code>Archiv/Alt*</code>).
        Dot folders (.obsidian, .trash, .stversions) are always hidden.${st.env_ignore.length ? " Also hidden via NOTES_APP_IGNORE: " + esc(st.env_ignore.join(", ")) : ""}</p>
      <textarea id="ignore" rows="4">${esc(S.ignore.join("\n"))}</textarea></details>
      <h3>Only for Ask</h3>
      <p class="soft">Hidden in every list like the folders above, but Ask reads them (lecture transcripts): a question asked from a lecture also uses its transcript. One per line.</p>
      <textarea id="ai-only" rows="2">${esc((S.ai_only_folders || ["_Transkripte"]).join("\n"))}</textarea>
      <h3>Hidden in the graph only</h3>
      <p class="soft">Still in the tree and search. Hide one with the eye in the graph's Subjects list or a right-click in the graph.</p>
      <ul class="unhide" id="unhide-graph">${(S.graph_hidden || []).map((f) => `<li><span>${esc(f)}</span>
        <button type="button" data-unhide-graph="${esc(f)}"${st.writable ? "" : " disabled"}>Unhide</button></li>`).join("") || '<li class="soft">None.</li>'}</ul>
      ${(S.graph_hidden || []).length > 1 ? `<p><button type="button" id="graph-show-all-settings"${st.writable ? "" : " disabled"}>Show all in the graph</button></p>` : ""}
      <h2>Attachments</h2>
      <p><label>Folder for pasted PDFs and images <input id="attachment-folder" value="${esc(S.attachment_folder || "/")}" placeholder="/"></label></p>
      <p class="soft"><code>/</code> vault root, <code>./</code> the note's folder, <code>./Anhänge</code> a folder inside the note's folder,
        <code>Anhänge</code> one fixed folder. Obsidian's value was taken over once; <code>.obsidian</code> is not needed.</p>
      <h2>Canvas view</h2>
      <p><label>Notes in folders whose name starts with these open as a canvas (one per line)
        <textarea id="canvas-folders" rows="3">${esc((S.canvas_folders || ["Vorlesung", "Übung"]).join("\n"))}</textarea></label></p>
      <p class="soft">A note there opens on its canvas (made on first open: the slides, or the note on the left with free space on the right). Any note that has a canvas opens it too. <b>Note view</b> shows the plain note.</p>
      <h2>Review cards</h2>
      <p><label>Begriff notes: notes in folders whose name starts with these (one per line)
        <textarea id="term-folders" rows="2">${esc((S.term_folders || ["Begriff"]).join("\n"))}</textarea></label></p>
      <p class="soft">Each such note is a card in <a href="#/review">Review</a> (its name on the front, its text on the back) and a Begriff on its <a href="#/courses">course page</a>. The review schedule is kept next to this settings file, not in the vault.</p>
      <p class="actions"><button type="submit" class="primary"${st.writable ? "" : " disabled"}>Save</button> <span id="settings-msg"></span></p>
      </form>
      <h2>This device</h2>
      <p><button type="button" id="clear-offline">Clear offline copies</button> <span id="clear-offline-msg"></span></p>
      <p class="soft">Notes and pictures opened here are kept in this browser for reading without the server, also after the login has ended. They expire 30 days after they were last loaded; this removes them now. Unsaved text stays.</p>
      <h2 id="ai">AI</h2>
      <form id="ai-form" class="ai-form">
        <p class="soft">Optional. With <b>None</b> Lectaria works fully without AI and sends nothing anywhere; AI buttons are hidden.
          The key is stored outside the vault next to the settings file (never synced) and never shown again.</p>
        <p><label>Provider <select id="ai-provider">
          <option value="none">None (no AI)</option>
          <option value="local">Ollama or LM Studio on this PC / network</option>
          <option value="api">OpenAI-compatible API (Google AI Studio, Groq, OpenRouter …)</option>
          <option value="runner">Claude via claude-runner</option></select></label></p>
        <div class="ai-fields" hidden>
        <p><label>URL <input id="ai-url" type="url" autocomplete="off" spellcheck="false"></label></p>
        <p class="ai-key-row"><label>API key <input id="ai-key" type="password" autocomplete="off" spellcheck="false"></label>
          <label class="inline"><input type="checkbox" id="ai-clear-key"> remove the stored key</label></p>
        <p><label>Model <input id="ai-model" list="ai-models" autocomplete="off" spellcheck="false"></label>
          <datalist id="ai-models"></datalist> <button type="button" id="ai-load">Load models</button></p>
        </div>
        <p class="actions"><button type="submit" class="primary"${st.writable ? "" : " disabled"}>Save AI</button>
          <button type="button" id="ai-test">Test</button> <span id="ai-msg" aria-live="polite"></span></p>
      </form>
      <h2>File tree <span class="soft">(this browser)</span></h2>
      <p><label><input type="checkbox" id="opt-dim-old"${flag("tree.dimOld", true) ? " checked" : ""}> Fade notes from past semesters</label></p>
      <p><label><input type="checkbox" id="opt-attachments"${flag("tree.attachments", false) ? " checked" : ""}> Show pictures, PDFs and other attachments</label></p>
      <h2>Slide text for the AI</h2><p id="slide-text-status" class="soft">…</p>`;
    api("/api/slide-text/status").then((t) => {
      const el = $("#slide-text-status");
      if (!el) return;
      el.textContent = t.reading !== "on" ? "Reading slides: " + t.reading
        : `${fmt(t.pages_text || 0)} of ${fmt(t.pages || 0)} PDF pages have words (${fmt(t.pages_ocr || 0)} by OCR), `
          + `${fmt(t.pages_missing || 0)} without, ${fmt(t.pages_waiting || 0)} waiting · OCR ${t.ocr}`
          + (t.running ? " · reading now" : t.last_run ? ` · last run ${t.last_run}` : " · first run soon after start");
    }).catch(() => {});
    if (toHidden) $("#hidden").scrollIntoView({ block: "start" });
    $("#opt-dim-old").onchange = (e) => { store.set("tree.dimOld", e.target.checked ? "1" : "0"); $("#tree").classList.toggle("dim-old", e.target.checked); };
    $("#opt-attachments").onchange = (e) => { store.set("tree.attachments", e.target.checked ? "1" : "0"); loadTree(); };
    const tbody = $("#subjects tbody"), sbody = $("#semesters tbody");
    const unhide = async (change) => {
      try { await patchSettings(change); } catch (err) { toast("Could not save: " + err.message, "error"); return; }
      await loadTree();
      showSettings(true);
    };
    view.onclick = (e) => {      // one handler (was addEventListener: piled up on every visit); route() clears it
      const u = e.target.closest("[data-unhide]"), ug = e.target.closest("[data-unhide-graph]");
      if (u) return unhide((x) => ({ ...x, ignore: x.ignore.filter((f) => f !== u.dataset.unhide) }));
      if (ug) return unhide((x) => ({ ...x, graph_hidden: (x.graph_hidden || []).filter((f) => f !== ug.dataset.unhideGraph) }));
      if (e.target.id === "graph-show-all-settings") return unhide((x) => ({ ...x, graph_hidden: [] }));
      if (e.target.classList.contains("del")) e.target.closest("tr").remove();
      if (e.target.classList.contains("add-folder")) {
        tbody.insertAdjacentHTML("beforeend", subjRow({ name: e.target.dataset.folder, group: S.default_group, folders: [e.target.dataset.folder] }));
        e.target.remove();
      }
    };
    $("#add-subject").onclick = () => tbody.insertAdjacentHTML("beforeend", subjRow({ name: "", group: S.groups[0].name, folders: [] }));
    $("#add-semester").onclick = () => sbody.insertAdjacentHTML("beforeend", semRow({ name: "", start: new Date().toISOString().slice(0, 10) }));
    initAiForm();
    $("#clear-offline").onclick = async () => {
      const msg = $("#clear-offline-msg");
      try {
        for (const name of ["notes-data-v1", "notes-files-v1"]) await caches.delete(name);   // sw.js
        msg.textContent = "Offline copies cleared.";
      } catch { msg.textContent = "This browser keeps no offline copies here."; }
    };
    $("#settings-form").onsubmit = async (e) => {
      e.preventDefault();
      const rows = (body) => [...body.querySelectorAll("tr")].map((tr) => Object.fromEntries(
        [...tr.querySelectorAll("[data-k]")].map((el) => [el.dataset.k, el.value.trim()])));
      const next = {
        ...S,
        subjects: rows(tbody).map((r) => ({ ...r, folders: r.folders.split(",").map((f) => f.trim()).filter(Boolean) })),
        semesters: rows(sbody).filter((r) => r.name),
        current_semester: $("#current-semester").value.trim(),
        ignore: $("#ignore").value.split("\n").map((x) => x.trim()).filter(Boolean),
        attachment_folder: $("#attachment-folder").value.trim() || "/",
        canvas_folders: $("#canvas-folders").value.split("\n").map((x) => x.trim()).filter(Boolean),
        term_folders: $("#term-folders").value.split("\n").map((x) => x.trim()).filter(Boolean),
        ai_only_folders: $("#ai-only").value.split("\n").map((x) => x.trim()).filter(Boolean),
      };
      const msg = $("#settings-msg");
      msg.className = ""; msg.textContent = "Saving…";
      try {
        const r = await fetch("/api/settings", { method: "PUT", headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ settings: next, base: st.hash }) });
        const data = await r.json().catch(() => ({}));
        if (!r.ok) throw new Error(data.error || r.statusText);
        msg.textContent = "Saved."; msg.className = "ok";
        await loadTree();
        setTimeout(showSettings, 600);
      } catch (err) { msg.textContent = err.message; msg.className = "error"; }
    };
    view.dataset.ready = "settings";
  }

  // ---- What's where (one screen; replaces the shortcuts dialog) -------------------------
  function showWhere() {
    setMode("page");
    currentPath = null;
    markActive(null);
    document.title = "What's where · " + (spaceName || "Lectaria");
    view.className = "page";
    const rows = [
      ["Files", "Left: your notes by subject group. Click a note to read it. The <b>…</b> next to a folder (or a right-click) hides it; the hidden ones are listed at the bottom."],
      ["+ New", "Top bar: <b>Lecture today: <subject></b> makes (or opens) today's lecture note in that subject's folder and starts writing. Alt+N. It saves by itself."],
      ["Search", "The field at the top: type a name to open a note, or pick <b>Search all notes</b> for the full text. <b>Ctrl K</b>."],
      ["A note", "Its name, then the text. <b>Edit</b> to change it; the <b>…</b> next to it renames, moves, shows properties or moves it to the trash."],
      ["Right side", "The note's neighbours as a small graph, its outline, the notes that link to it, its tags."],
      ["Slides", "A note made of slide pictures, a note in a lecture or Übung folder (Settings > Canvas view) and any note that has a canvas open as a <b>canvas</b>: the slides (or, without slides, the note on the left) with your text boxes, pictures and drawing beside them. <b>Note view</b> shows the note; <b>Edit text</b> in the note box opens the editor. <b>Pin to slide</b> pins the selected box to a spot on a slide, so it belongs to that slide (or Alt+drag the box there). <b>Draw</b>: pen, highlighter, eraser, lasso and shapes, with the mouse, a finger or a pencil."],
      ["Graph", "All notes and their links, in 3D (or 2D: the switch beside Fit). 3D: drag the background to turn it (Shift+drag moves it), it turns slowly by itself until you touch it. Drag a note, hover to see its neighbours, scroll or pinch to zoom. <b>Options</b> chooses what is shown; the eye beside a subject (or a right-click) hides it in the graph only. A note opened from here has <b>Back to graph</b> (or Esc): the graph as you left it."],
      ["Recent", "Notes and links that are new since a date (the semester start by default)."],
      ["Tags", "Every #tag and the notes that carry it."],
      ["Review", "Top bar: cards from your Begriff notes (folders named like <b>Begriffe</b>; Settings &gt; Review cards): the name on the front, the note's text on the back. Space shows the answer, 1–4 grade it; each card comes back when it is due (spaced repetition). Your notes are never changed."],
      ["More > Courses", "Per course: every Begriff, every law article (Art. 41 OR …) and the lectures that mention them, and the text you highlighted on the slides. The subject chip on a note opens it too."],
      ["Highlight", "In a lecture canvas: <b>Highlight</b>, then drag over text on a slide. The marks are listed in the side panel and on the course page; click one and press Del to remove it."],
      ["More > Semesters", "Each semester with its notes; start the next semester."],
      ["More > AI changes", "What an AI assistant changed in your notes, with the exact differences."],
      ["More > Settings", "Subjects and their colours, semesters, hidden folders, where pasted files go, file-tree options."],
    ];
    if (spaceName || document.querySelector("#spaces")) rows.splice(1, 0, ["Vault / space", "The title above the files switches between your vault and read-only spaces (e.g. a second notes folder)."]);
    const keys = [["Ctrl K or /", "search or open"], ["e", "edit"], ["r or F2", "rename or move (also right-click or long-press an entry in the file list; a lecture renames its note and canvas together)"], ["g", "graph"], ["l", "graph around this note"],
      ["n", "recent"], ["t", "tags"], ["a", "AI changes"], ["f", "filter the graph"], ["h", "home note"], ["[ ]", "file tree / side panel"],
      ["Esc", "close, stop editing"], ["0 + -", "canvas and graph: fit, zoom"], ["double-click", "canvas: new text box"],
      ["Alt+drag", "canvas: Pin to slide. Pins the selected box to a spot on a slide, so it belongs to that slide"], ["Del", "canvas: delete the selected box, arrow or drawing"],
      ["Ctrl+Z, Ctrl+Y", "canvas drawing: undo, redo"], ["Space+drag", "canvas: move the view (also two fingers)"], ["Shift", "canvas shapes: straight line, square, circle"]];
    view.innerHTML = `<h1 class="page-title">What's where</h1>
      <dl class="where">${rows.map(([k, v]) => `<dt>${esc(k)}</dt><dd>${v}</dd>`).join("")}</dl>
      <h2>Keys</h2><div class="where-keys">${keys.map(([k, v]) => `<div><kbd>${esc(k)}</kbd> ${esc(v)}</div>`).join("")}</div>`;
    view.dataset.ready = "help";
  }

  // ---- spaces (M9): "Vault | second folder" in the header ---------------------------
  function spaceHref(id) {
    // keep the kind of page (graph, search, tags) when switching; notes differ per space
    const h = location.hash;
    const keep = h === "#/graph" || h === "#/search" || h === "#/tags" || h === "#/new";
    return "/" + (id ? "?space=" + encodeURIComponent(id) : "") + (keep ? h : "#/");
  }
  function renderSpaces(list, cur) {
    spaceName = cur ? cur.name : "";
    app.classList.toggle("in-space", !!cur);
    document.title = spaceName || "Lectaria";
    $("#brand").href = "#/";
    $("#topbar .ro").title = cur ? cur.name + " is read-only: the app never writes there"
      : "Start the server with NOTES_APP_WRITE=1 to edit";
    const box = $("#space-title");
    if (!list.length) { box.textContent = "Vault"; return; }
    const all = [{ id: "", name: "Vault" }, ...list];
    const curId = cur ? cur.id : "";
    box.innerHTML = '<select id="spaces" aria-label="Which notes: your vault or a read-only space">' + all.map((x) =>
      `<option value="${esc(x.id)}"${x.id === curId ? " selected" : ""}>${esc(x.name)}${x.id ? " (read only)" : ""}</option>`).join("") + "</select>";
    box.querySelector("select").onchange = (e) => location.assign(spaceHref(e.target.value));
  }


  // ---- canvases (M10) ------------------------------------------------------------------
  let canvasMod = null;
  async function showCanvasPage(path, box) {
    setMode("canvas");
    currentPath = null;
    currentCanvas = path;
    markActive(path);
    slideConcepts(path);
    try { canvasMod = canvasMod || await import("/static/canvas.js"); } catch (e) {
      view.innerHTML = `<p class="empty-state error">Canvas view failed to load: ${esc(e.message)}</p>`; return;
    }
    if (resending) await resending;
    await canvasMod.showCanvas({ view, api, post, sq, esc, toast, noteHref, loadTree, narrow, space: SPACE, keepPicture, dropPicture,
      rename: writable && !SPACE ? (p) => openRename(undefined, { path: p }) : null,
      spaceName: () => spaceName, barStart: backToGraphBtn }, path, box);
  }
  window.addEventListener("beforeunload", (e) => {
    const c = canvasMod && canvasMod.current();
    if (c && (c.dirty || c.saving)) { e.preventDefault(); e.returnValue = ""; }
  });

  // ---- review cards + course index (Lectaria extras, static/study.js) ------------------------
  let studyMod = null;
  async function showStudy(kind, arg) {
    try { studyMod = studyMod || await import("/static/study.js"); } catch (e) {
      view.innerHTML = `<p class="empty-state error">This page failed to load: ${esc(e.message)}</p>`; return;
    }
    const c = { view, api, post, esc, toast, noteHref, pageStart };
    if (kind === "review") return studyMod.showReview(c, arg);
    if (kind === "courses") return studyMod.showCourses(c);
    return studyMod.showCourse(c, arg);
  }

  // ---- router ------------------------------------------------------------------
  let lastHash = location.hash, ignoreHash = false;
  async function route() {
    if (ignoreHash) { ignoreHash = false; return; }
    if (editor) {
      if (!endEditForNavigation()) { ignoreHash = true; location.hash = lastHash; return; }
    }
    const prev = lastHash;
    lastHash = location.hash;
    if (graphInstance) {
      if (prev.startsWith("#/graph")) graphCache.set(prev, { state: graphInstance.state(), filter: ($("#graph-filter") || {}).value || "" });
      graphInstance.destroy(); graphInstance = null;
    }
    graphRerender = null;
    if (canvasMod) canvasMod.leave();
    if (studyMod) studyMod.leave();
    delete view.dataset.ready;
    view.onclick = null;
    if (narrow()) app.classList.remove("show-left", "show-right");
    const h = location.hash;
    if (graphReturn && !h.startsWith("#/graph") && !sameHash(h, graphReturn.page)) graphReturn = null;
    if (h === "#/graph" || h.startsWith("#/graph?")) {
      const q = new URLSearchParams(h.slice(8));
      const n = q.get("n");
      const d = Math.min(3, Math.max(1, parseInt(q.get("d") || "2", 10) || 2));
      return showGraph(n, n ? d : 0, q.get("since") || "", graphCache.get(h));
    }
    if (h === "#/new" || h.startsWith("#/new?")) return showNew(new URLSearchParams(h.slice(6)).get("since"));
    if (h === "#/settings" || h === "#/settings?hidden") return showSettings(h.endsWith("?hidden"));
    if (h === "#/help") return showWhere();
    if (h === "#/ask" || h.startsWith("#/ask?")) { const qs = new URLSearchParams(h.slice(6)); return showAsk(qs.get("q") || "", qs.get("from") || ""); }
    if (h === "#/ai") return showAi();
    if (h === "#/tags") return showTags();
    if (h.startsWith("#/tag/")) return showTag(decodeURIComponent(h.slice(6)));
    if (h === "#/semesters") return showSemesters();
    if (!SPACE && (h === "#/review" || h.startsWith("#/review?"))) return showStudy("review", new URLSearchParams(h.slice(9)).get("subject") || "");
    if (!SPACE && h === "#/courses") return showStudy("courses");
    if (!SPACE && h.startsWith("#/course/")) return showStudy("course", decodeURIComponent(h.slice(9).split("?")[0]));
    if (h === "#/search" || h.startsWith("#/search?")) return showSearch(new URLSearchParams(h.slice(9)).get("q") || "");
    if (h.startsWith("#/c/")) {
      const [p, q] = h.slice(4).split("?");
      return showCanvasPage(p.split("/").map(decodeURIComponent).join("/"), new URLSearchParams(q || "").get("box"));
    }
    if (h.startsWith("#/n/")) {
      const [p, q] = h.slice(4).split("?");
      const path = p.split("/").map(decodeURIComponent).join("/");
      const qs = new URLSearchParams(q || "");
      if (qs.get("edit") === "1" && writable) pendingEdit = path;    // "Edit text" in a note canvas
      return showNote(path, qs.get("h"), qs.get("view") === "note");
    }
    const home = (spaceName && notes.find((p) => title(p) === spaceName))   // a space's hub note
      || HOME_CANDIDATES.find((c) => notes.includes(c)) || notes[0];
    if (home) { location.replace(noteHref(home)); return; }
    view.innerHTML = '<p class="empty-state">This vault has no notes.</p>';
  }

  // ---- quick switcher ------------------------------------------------------------
  const sw = $("#switcher"), swInput = $("#switcher-input"), swList = $("#switcher-list");
  let swItems = [], swSel = 0;
  const fold = (s) => s.normalize("NFC").toLocaleLowerCase();
  function score(path, q) {
    // name prefix > name substring > subsequence over the path
    const name = fold(title(path)), p = fold(path);
    if (!q) return 1;
    if (name.startsWith(q)) return 100 - name.length / 100;
    if (name.includes(q)) return 80 - name.indexOf(q) / 100;
    let i = 0;
    for (const ch of p) if (ch === q[i]) i++;
    return i === q.length ? 10 - p.length / 1000 : -1;
  }
  function swRender() {
    const raw = swInput.value.trim();
    const q = fold(raw);
    swItems = notes.map((p) => [score(p, q), p]).filter((x) => x[0] > 0).sort((a, b) => b[0] - a[0]).slice(0, 50).map((x) => x[1]);
    // offer to create the note when nothing has exactly this name
    // special entries are objects (note entries are path strings)
    if (writable && raw && !notes.some((p) => fold(title(p)) === q)) swItems.push({ kind: "create", text: raw });
    if (raw) swItems.push({ kind: "search", text: raw });
    swSel = Math.min(swSel, Math.max(0, swItems.length - 1));
    const base = currentPath || lastNote || "";
    const folder = base.includes("/") ? base.slice(0, base.lastIndexOf("/")) : "vault root";
    swList.innerHTML = swItems.map((p, i) => {
      const cls = i === swSel ? "sel" : "";
      if (p.kind === "create") return `<li class="${cls} create" data-i="${i}"><span>＋ Create “${esc(p.text)}”</span><small>in ${esc(folder)}</small></li>`;
      if (p.kind === "search") return `<li class="${cls} search" data-i="${i}"><span>Search notes for “${esc(p.text)}”</span><small>full text</small></li>`;
      return `<li class="${cls}" data-i="${i}"><span>${esc(title(p))}</span><small>${esc(p)}</small></li>`;
    }).join("") || '<li class="empty">No match</li>';
    const sel = swList.querySelector("li.sel");
    if (sel) sel.scrollIntoView({ block: "nearest" });
  }
  function openSwitcher() { sw.hidden = false; swInput.value = ""; swSel = 0; swRender(); swInput.focus(); }
  function closeModals() {
    sw.hidden = true; $("#rename").hidden = true; $("#lecture-pdf").hidden = true; closeMenus();
    // a focused input inside a hidden dialog would swallow the next shortcut key
    if (document.activeElement && document.activeElement.closest(".modal")) document.activeElement.blur();
  }
  function swGo(i) {
    const p = swItems[i];
    if (!p) return;
    closeModals();
    if (p.kind === "create") createNote(p.text);
    else if (p.kind === "search") location.hash = "#/search?q=" + encodeURIComponent(p.text);
    else location.hash = noteHref(p);
  }
  swInput.addEventListener("input", () => { swSel = 0; swRender(); });
  swInput.addEventListener("keydown", (e) => {
    if (e.key === "ArrowDown") { swSel = Math.min(swSel + 1, swItems.length - 1); swRender(); e.preventDefault(); }
    else if (e.key === "ArrowUp") { swSel = Math.max(swSel - 1, 0); swRender(); e.preventDefault(); }
    else if (e.key === "Enter") { swGo(swSel); e.preventDefault(); }
  });
  swList.addEventListener("click", (e) => { const li = e.target.closest("li[data-i]"); if (li) swGo(+li.dataset.i); });
  document.querySelectorAll(".modal").forEach((m) => m.addEventListener("click", (e) => { if (e.target === m) closeModals(); }));
  $("#btn-switcher").onclick = openSwitcher;

  document.addEventListener("click", (e) => {
    if (e.target.closest("#btn-back-graph")) { e.preventDefault(); history.back(); }
  });

  // ---- keyboard ------------------------------------------------------------------
  document.addEventListener("keydown", (e) => {
    const typing = /^(INPUT|TEXTAREA|SELECT)$/.test(e.target.tagName) || e.target.isContentEditable;
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") { e.preventDefault(); openSwitcher(); return; }
    if (e.altKey && !e.ctrlKey && !e.metaKey && e.key.toLowerCase() === "n" && !editor) { e.preventDefault(); openNewMenu(); return; }
    if (e.key === "Escape") {
      const open = !sw.hidden || !$("#rename").hidden || document.querySelector(".menu-pop:not([hidden])");
      closeModals();
      // a note opened from the graph: Esc goes back to it (not while typing or editing)
      if (!open && !typing && !editor && app.dataset.mode === "note" && fromGraph()) { e.preventDefault(); history.back(); }
      return;
    }
    if (typing || e.ctrlKey || e.metaKey || e.altKey) return;
    const keys = {
      "/": openSwitcher,
      g: () => { location.hash = "#/graph"; },
      e: () => startEdit(),
      r: () => openRename(),
      F2: () => { const a = document.activeElement && document.activeElement.closest && document.activeElement.closest("#tree a[data-path], #tree details[data-path] > summary");
        if (a && a.tagName === "SUMMARY") openRename(a.parentElement.dataset.path); else if (a) renameEntry(a); else openRename(); },
      s: () => { location.hash = "#/search"; },
      q: () => { location.hash = askHref(); },
      n: () => { location.hash = "#/new"; },
      a: () => { location.hash = "#/ai"; },
      t: () => { location.hash = "#/tags"; },
      l: () => { const p = currentPath || lastNote; if (p) location.hash = localHref(p, 2); },
      f: () => { const f = $("#graph-filter"); if (f) f.focus(); },
      h: () => { location.hash = "#/"; },
      "[": () => toggle("left"),
      "]": () => (app.dataset.mode === "canvas" && !narrow() ? foldCanvasPanel() : toggle("right")),
      "?": () => { location.hash = "#/help"; },
    };
    if (keys[e.key]) { e.preventDefault(); keys[e.key](); }
  });

  // ---- start ---------------------------------------------------------------------
  const dark = window.matchMedia("(prefers-color-scheme: dark)").matches;
  if (window.mermaid) window.mermaid.initialize({ startOnLoad: false, securityLevel: "strict", theme: dark ? "dark" : "default" });
  initPanels();
  window.addEventListener("hashchange", route);
  loadTree().then(() => { resendDrafts(); return route(); }).catch((e) => { view.innerHTML = `<p class="empty-state error">${esc(e.message)}</p>`; });
})();
