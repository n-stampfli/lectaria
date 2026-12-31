// Graph view like Obsidian's (docs/GRAPH-PLAN.md): a live force simulation (d3-force model:
// velocity Verlet, Barnes-Hut repulsion, link springs, pull to the centre) drawn on a canvas.
// Small round nodes, thin grey links, names that fade in with zoom and never overlap, hover
// highlights a node and its neighbours, nodes can be dragged (the rest follows and settles),
// wheel/pinch zoom, pan, click opens. Used for the whole graph, the local graph page and the
// small local graph in the side panel. Own code, no library.
// 3D mode (whole graph and local graph page, not the
// side panel): the same simulation in x/y/z (Barnes-Hut octree), an orbit camera with perspective
// (far nodes smaller and fainter, drawn back to front), drag on the background rotates, a slow
// auto-rotate while idle (stops on any input), wheel/pinch zoom. Still a 2D canvas, no WebGL.
"use strict";
window.NotesGraph = (() => {
  const GREY = "#94a3b8";

  /**
   * filterData(data, opt) -> {nodes, edges}
   * opt: unresolved, drawings, orphans (bools), groups (Set of group names or null = all)
   */
  function filterData(data, opt) {
    const keep = new Set();
    const nodes = data.nodes.filter((n) => {
      if (n.kind === "unresolved") return false; // decided below
      if (n.kind === "drawing" && !opt.drawings) return false;
      if (opt.groups && !opt.groups.has(n.group) && n.dist !== 0) return false;
      keep.add(n.id);
      return true;
    });
    if (opt.unresolved) {
      const linked = new Set(data.edges.filter((e) => keep.has(e.source)).map((e) => e.target));
      data.nodes.forEach((n) => { if (n.kind === "unresolved" && linked.has(n.id)) { keep.add(n.id); nodes.push(n); } });
    }
    const edges = data.edges.filter((e) => keep.has(e.source) && keep.has(e.target));
    let out = nodes;
    if (!opt.orphans) {
      const linked = new Set();
      edges.forEach((e) => { linked.add(e.source); linked.add(e.target); });
      out = nodes.filter((n) => linked.has(n.id) || n.dist === 0);
    }
    return { nodes: out, edges };
  }

  const css = (name, fallback) => getComputedStyle(document.documentElement).getPropertyValue(name).trim() || fallback;
  // Obsidian's defaults
  const DEFAULT_FORCES = { center: 0.518713248970312, repel: 10, linkStrength: 1, linkDistance: 250 };
  // names: "hover" = only the hovered note, its neighbours and search matches;
  // colour: how much of a subject's colour a node shows (the rest is the background)
  // dim: "3d" or "2d" (the 2D/3D switch on the graph pages; the side panel is always 2D)
  const DEFAULT_DISPLAY = { names: "hover", colour: 0.5, nodeSize: 1, lineSize: 1, dim: "3d" };
  // "#rrggbb" or "rgb(...)"/"rgba(...)" -> [r, g, b]
  const rgbOf = (c) => {
    if (!c) return null;
    let m = /^#([0-9a-f]{6})$/i.exec(c.trim());
    if (m) return [0, 2, 4].map((i) => parseInt(m[1].slice(i, i + 2), 16));
    m = /^#([0-9a-f]{3})$/i.exec(c.trim());
    if (m) return [...m[1]].map((h) => parseInt(h + h, 16));
    m = /rgba?\(([^)]+)\)/.exec(c);
    return m ? m[1].split(",").slice(0, 3).map((v) => parseFloat(v)) : null;
  };
  const mix = (c, bg, t) => {          // t of c, the rest bg
    const a = rgbOf(c), b = rgbOf(bg);
    if (!a || !b) return c;
    return "rgb(" + a.map((v, i) => Math.round(v * t + b[i] * (1 - t))).join(",") + ")";
  };
  const nodeDate = (n) => n.created || n.modified || "";
  const clamp = (v, a, b) => Math.max(a, Math.min(b, v));
  const smooth = (a, b, v) => { const t = clamp((v - a) / (b - a), 0, 1); return t * t * (3 - 2 * t); };
  const now = () => performance.now();

  // ---- the simulation (d3-force model) ------------------------------------------------------
  // Barnes-Hut quadtree over the nodes: each cell knows its total strength and centre.
  function buildTree(nodes) {
    let x0 = Infinity, y0 = Infinity, x1 = -Infinity, y1 = -Infinity;
    for (const n of nodes) { if (n.x < x0) x0 = n.x; if (n.y < y0) y0 = n.y; if (n.x > x1) x1 = n.x; if (n.y > y1) y1 = n.y; }
    const size = Math.max(x1 - x0, y1 - y0, 1) * 1.0001;
    const root = { x0, y0, s: size, kids: null, pts: [], m: 0, cx: 0, cy: 0 };
    const insert = (q, n, depth) => {
      if (!q.kids) {
        if (q.pts.length < 1 || depth > 24) { q.pts.push(n); return; }
        q.kids = [null, null, null, null];
        const old = q.pts; q.pts = [];
        for (const o of old) put(q, o, depth);
      }
      put(q, n, depth);
    };
    const put = (q, n, depth) => {
      const h = q.s / 2, right = n.x >= q.x0 + h ? 1 : 0, below = n.y >= q.y0 + h ? 1 : 0, i = right + 2 * below;
      if (!q.kids[i]) q.kids[i] = { x0: q.x0 + right * h, y0: q.y0 + below * h, s: h, kids: null, pts: [], m: 0, cx: 0, cy: 0 };
      insert(q.kids[i], n, depth + 1);
    };
    for (const n of nodes) insert(root, n, 0);
    const accumulate = (q) => {
      let m = 0, cx = 0, cy = 0;
      if (q.kids) for (const k of q.kids) { if (k) { accumulate(k); m += k.m; cx += k.cx * k.m; cy += k.cy * k.m; } }
      for (const p of q.pts) { m += p.w; cx += p.x * p.w; cy += p.y * p.w; }
      q.m = m; q.cx = m ? cx / m : 0; q.cy = m ? cy / m : 0;
    };
    accumulate(root);
    return root;
  }

  // the same in 3D: an octree (8 children per cell) with each cell's strength and centre
  function buildTree3(nodes) {
    let x0 = Infinity, y0 = Infinity, z0 = Infinity, x1 = -Infinity, y1 = -Infinity, z1 = -Infinity;
    for (const n of nodes) {
      if (n.x < x0) x0 = n.x; if (n.y < y0) y0 = n.y; if (n.z < z0) z0 = n.z;
      if (n.x > x1) x1 = n.x; if (n.y > y1) y1 = n.y; if (n.z > z1) z1 = n.z;
    }
    const size = Math.max(x1 - x0, y1 - y0, z1 - z0, 1) * 1.0001;
    const cell = (x0, y0, z0, s) => ({ x0, y0, z0, s, kids: null, pts: [], m: 0, cx: 0, cy: 0, cz: 0 });
    const root = cell(x0, y0, z0, size);
    const put = (q, n, depth) => {
      const h = q.s / 2, ix = n.x >= q.x0 + h ? 1 : 0, iy = n.y >= q.y0 + h ? 1 : 0, iz = n.z >= q.z0 + h ? 1 : 0, i = ix + 2 * iy + 4 * iz;
      if (!q.kids[i]) q.kids[i] = cell(q.x0 + ix * h, q.y0 + iy * h, q.z0 + iz * h, h);
      insert(q.kids[i], n, depth + 1);
    };
    const insert = (q, n, depth) => {
      if (!q.kids) {
        if (q.pts.length < 1 || depth > 24) { q.pts.push(n); return; }
        q.kids = [null, null, null, null, null, null, null, null];
        const old = q.pts; q.pts = [];
        for (const o of old) put(q, o, depth);
      }
      put(q, n, depth);
    };
    for (const n of nodes) insert(root, n, 0);
    const accumulate = (q) => {
      let m = 0, cx = 0, cy = 0, cz = 0;
      if (q.kids) for (const k of q.kids) { if (k) { accumulate(k); m += k.m; cx += k.cx * k.m; cy += k.cy * k.m; cz += k.cz * k.m; } }
      for (const p of q.pts) { m += p.w; cx += p.x * p.w; cy += p.y * p.w; cz += p.z * p.w; }
      q.m = m; q.cx = m ? cx / m : 0; q.cy = m ? cy / m : 0; q.cz = m ? cz / m : 0;
    };
    accumulate(root);
    return root;
  }

  function createSim(nodes, links, P) {
    const three = !!P.three;
    const S = { alpha: 1, alphaMin: 0.001, alphaDecay: 1 - Math.pow(0.001, 1 / 300), alphaTarget: 0, velocityDecay: 0.4, ticks: 0 };
    const theta2 = 0.81, dmax2 = P.distanceMax * P.distanceMax, dmin2 = (P.distanceMin || 1) ** 2;
    const cnt = new Map();
    for (const l of links) { cnt.set(l.s, (cnt.get(l.s) || 0) + 1); cnt.set(l.t, (cnt.get(l.t) || 0) + 1); }
    for (const l of links) {
      const a = cnt.get(l.s), b = cnt.get(l.t);
      l.strength = P.linkForce / Math.min(a, b);      // d3: hubs are not torn apart
      l.bias = a / (a + b);
    }
    const repel = (alpha) => {
      const tree = buildTree(nodes);
      for (const n of nodes) {
        const stack = [tree];
        while (stack.length) {
          const q = stack.pop();
          if (!q.m) continue;
          let dx = q.cx - n.x, dy = q.cy - n.y, l = dx * dx + dy * dy;
          const w = q.s;
          if (q.kids && w * w / theta2 < l) {         // far cell: as one node
            if (l < dmax2) { if (l < dmin2) l = Math.sqrt(dmin2 * l) || 1; const f = -P.repel * q.m * alpha / l; n.vx += dx * f; n.vy += dy * f; }
            continue;
          }
          if (q.kids) { for (const k of q.kids) if (k) stack.push(k); continue; }
          for (const p of q.pts) {
            if (p === n) continue;
            dx = p.x - n.x; dy = p.y - n.y; l = dx * dx + dy * dy;
            if (l >= dmax2) continue;
            if (!l) { dx = (Math.random() - 0.5) * 1e-6; dy = (Math.random() - 0.5) * 1e-6; l = dx * dx + dy * dy; }
            if (l < dmin2) l = Math.sqrt(dmin2 * l);
            const f = -P.repel * p.w * alpha / l;
            n.vx += dx * f; n.vy += dy * f;
          }
        }
      }
    };
    const repel3 = (alpha) => {
      const tree = buildTree3(nodes);
      const stack = [];
      for (const n of nodes) {
        stack.length = 0; stack.push(tree);
        while (stack.length) {
          const q = stack.pop();
          if (!q.m) continue;
          let dx = q.cx - n.x, dy = q.cy - n.y, dz = q.cz - n.z, l = dx * dx + dy * dy + dz * dz;
          const w = q.s;
          if (q.kids && w * w / theta2 < l) {
            if (l < dmax2) { if (l < dmin2) l = Math.sqrt(dmin2 * l) || 1; const f = -P.repel * q.m * alpha / l; n.vx += dx * f; n.vy += dy * f; n.vz += dz * f; }
            continue;
          }
          if (q.kids) { for (const k of q.kids) if (k) stack.push(k); continue; }
          for (const p of q.pts) {
            if (p === n) continue;
            dx = p.x - n.x; dy = p.y - n.y; dz = p.z - n.z; l = dx * dx + dy * dy + dz * dz;
            if (l >= dmax2) continue;
            if (!l) { dx = (Math.random() - 0.5) * 1e-6; dy = (Math.random() - 0.5) * 1e-6; dz = (Math.random() - 0.5) * 1e-6; l = dx * dx + dy * dy + dz * dz; }
            if (l < dmin2) l = Math.sqrt(dmin2 * l);
            const f = -P.repel * p.w * alpha / l;
            n.vx += dx * f; n.vy += dy * f; n.vz += dz * f;
          }
        }
      }
    };
    const spring = (alpha) => {
      for (const l of links) {
        const s = l.s, t = l.t;
        let x = t.x + t.vx - s.x - s.vx || 1e-6, y = t.y + t.vy - s.y - s.vy || 1e-6, z = three ? t.z + t.vz - s.z - s.vz : 0;
        let d = Math.sqrt(x * x + y * y + z * z);
        d = (d - P.linkDistance) / d * alpha * l.strength;
        x *= d; y *= d; z *= d;
        t.vx -= x * l.bias; t.vy -= y * l.bias;
        s.vx += x * (1 - l.bias); s.vy += y * (1 - l.bias);
        if (three) { t.vz -= z * l.bias; s.vz += z * (1 - l.bias); }
      }
    };
    const pull = (alpha) => {
      for (const n of nodes) {
        // forceX/forceY: towards the middle, or (Pull notes of a subject together) towards the subject's anchor
        const tx = P.cluster && n.ax !== undefined ? n.ax : 0, ty = P.cluster && n.ay !== undefined ? n.ay : 0;
        n.vx += (tx - n.x) * P.center * alpha; n.vy += (ty - n.y) * P.center * alpha;
        if (three) n.vz -= n.z * P.center * alpha;
      }
    };
    // like d3.forceCollide(radius).strength(s): Obsidian uses a radius of 60 for every node, so notes
    // keep ~120 apart however small they are drawn (measured: 14 px at its zoom 0.12)
    const collide = () => {
      const R2 = (P.collideR || 0) * 2, cs = P.collideStrength ?? 0.7;
      const cell = Math.max(P.maxR * 2 + 6, R2), grid = new Map();
      // integer cell keys (x, y and in 3D z packed into one number; |cell index| < 2^10)
      const key = (gx, gy, gz) => ((gx + 1024) * 2048 + (gy + 1024)) * 2048 + (gz + 1024);
      for (const n of nodes) {
        const k = key(Math.floor(n.x / cell), Math.floor(n.y / cell), three ? Math.floor(n.z / cell) : 0);
        (grid.get(k) || grid.set(k, []).get(k)).push(n);
      }
      const zr = three ? 1 : 0;
      for (const n of nodes) {
        const gx = Math.floor(n.x / cell), gy = Math.floor(n.y / cell), gz = three ? Math.floor(n.z / cell) : 0;
        for (let i = -1; i <= 1; i++) for (let j = -1; j <= 1; j++) for (let m = -zr; m <= zr; m++) {
          const list = grid.get(key(gx + i, gy + j, gz + m));
          if (!list) continue;
          for (const o of list) {
            if (o.i <= n.i) continue;
            const dx = o.x - n.x, dy = o.y - n.y, dz = three ? o.z - n.z : 0, min = Math.max(n.r + o.r + 4, R2), d2 = dx * dx + dy * dy + dz * dz;
            if (d2 >= min * min) continue;
            const d = Math.sqrt(d2) || 0.01, push = (min - d) / d * cs * 0.5;
            n.vx -= dx * push; n.vy -= dy * push; o.vx += dx * push; o.vy += dy * push;
            if (three) { n.vz -= dz * push; o.vz += dz * push; }
          }
        }
      }
    };
    S.tick = () => {
      S.alpha += (S.alphaTarget - S.alpha) * S.alphaDecay;
      const a = S.alpha;
      if (nodes.length > 1) { (three ? repel3 : repel)(a); spring(a); }
      pull(a);
      collide();
      for (const n of nodes) {
        if (n.fx !== null) { n.x = n.fx; n.y = n.fy; n.vx = 0; n.vy = 0; if (three) { n.z = n.fz; n.vz = 0; } continue; }
        n.vx *= 1 - S.velocityDecay; n.vy *= 1 - S.velocityDecay;
        n.x += n.vx; n.y += n.vy;
        if (three) { n.vz *= 1 - S.velocityDecay; n.z += n.vz; }
      }
      S.ticks++;
    };
    S.running = () => S.alpha >= S.alphaMin || S.alphaTarget > 0;
    S.reheat = (a) => { S.alpha = Math.max(S.alpha, a); };
    S.relink = () => {          // after the link force slider changed
      for (const l of links) l.strength = P.linkForce / Math.min(cnt.get(l.s), cnt.get(l.t));
    };
    return S;
  }

  /**
   * mount(container, data, opts) -> {graph, layoutMs}
   * opts: group (pull notes of a subject / top folder together; names shown while zoomed out,
   *       groups in opts.groupOrder placed first), center (node id), small (side panel),
   *       dimOld (fade notes not in the current semester), since (YYYY-MM-DD: ring new notes),
   *       onOpen(id), rootLabel
   */
  function mount(container, data, opts = {}) {
    const small = !!opts.small;
    const D = Object.assign({}, DEFAULT_DISPLAY, opts.display || {});
    const three = !small && D.dim === "3d";
    container.innerHTML = "";
    container.classList.add("ngraph");
    const canvas = document.createElement("canvas");
    canvas.setAttribute("aria-label", "Graph of notes and their links");
    container.appendChild(canvas);
    if (!container.hasAttribute("tabindex")) container.tabIndex = 0;
    const ctx = canvas.getContext("2d");

    // ---- data ----
    const N = data.nodes.length;
    const nodes = data.nodes.map((x, i) => {
      const deg = x.deg || 0;
      const base = Math.max(8, Math.min(3 * Math.sqrt(deg + 1), 30));     // Obsidian's node size by links
      const r = x.kind === "unresolved" ? 8 : base;
      return {
        i, id: x.id, label: String(x.label || x.id), kind: x.kind || "note", deg, r, base: r, w: 1,
        color: x.kind === "unresolved" ? null : x.color || null,
        old: !!(opts.dimOld && x.cur === false), isNew: !!(opts.since && x.kind !== "unresolved" && nodeDate(x) >= opts.since),
        center: x.id === opts.center, subject: x.subject || "", folder: x.folder || "", group: x.group || "",
        x: 0, y: 0, z: 0, vx: 0, vy: 0, vz: 0, fx: null, fy: null, fz: null, px: 0, py: 0, pz: 0, pp: 1, nb: new Set(), lab: 0, labW: 0, labShown: false, ax: undefined, ay: undefined,
      };
    });
    const byId = new Map(nodes.map((n) => [n.id, n]));
    const links = [];
    const seen = new Set();
    for (const e of data.edges) {
      const s = byId.get(e.source), t = byId.get(e.target);
      if (!s || !t || s === t) continue;
      const k = s.i < t.i ? s.i + ":" + t.i : t.i + ":" + s.i;
      if (seen.has(k)) continue;
      seen.add(k);
      links.push({ s, t });
      s.nb.add(t); t.nb.add(s);
    }
    const maxR = Math.max(4, ...nodes.map((n) => n.r));
    // label priority: links, then name (stable)
    const order = [...nodes].sort((a, b) => (b.deg - a.deg) || (a.label < b.label ? -1 : 1));
    order.forEach((n, rank) => { n.rank = rank; });

    // ---- groups: per subject / top folder. Their names are always shown (dimmed, while zoomed
    // out); "Group notes by subject" (opts.group) also pulls each group to its own anchor.
    const clusters = new Map();
    if (!small) {
      for (const n of nodes) {
        const key = n.kind === "unresolved" ? "~unresolved" : n.subject ? "s:" + n.subject : n.folder ? "f:" + n.folder : "~root";
        if (!clusters.has(key)) {
          clusters.set(key, { key, label: n.kind === "unresolved" ? "not written yet" : n.subject || n.folder || opts.rootLabel || "vault root",
            color: n.subject ? n.color : null, group: n.group, members: [] });
        }
        clusters.get(key).members.push(n);
      }
      const go = opts.groupOrder || [];
      const rank = (c) => (c.key === "~unresolved" ? 1e9 : (go.indexOf(c.group) < 0 ? go.length : go.indexOf(c.group)) * 1e6 - c.members.length);
      const list = [...clusters.values()].sort((a, b) => rank(a) - rank(b));
      let acc = 0;
      if (opts.group) list.forEach((c, i) => {
        const rad = i === 0 ? 0 : 75 * Math.sqrt(acc + c.members.length / 2) + 300;
        const ang = i * Math.PI * (3 - Math.sqrt(5));
        c.ax = rad * Math.cos(ang); c.ay = rad * Math.sin(ang);
        acc += c.members.length;
        for (const n of c.members) { n.ax = c.ax; n.ay = c.ay; }
      });
      if (list.length < 2) for (const n of nodes) { n.ax = undefined; n.ay = undefined; }
    }

    // ---- seed (like Obsidian's): walk out from the biggest hubs; each note starts near the middle
    // of its already placed neighbours (a little off, deterministic), so linked notes start close
    // and the layout does not have to untangle a hairball. Notes without links start on a ring.
    // Same result on every load.
    const golden = Math.PI * (3 - Math.sqrt(5));
    const placed0 = new Set();
    let j = 0, comps = 0;
    // a deterministic direction per note: on a circle (2D) or spread over a sphere (3D)
    const jitter = (n, rad) => {
      const a = (n.i + 1) * golden;
      if (!three) return [rad * Math.cos(a), rad * Math.sin(a), 0];
      const h = 1 - 2 * (((n.i + 1) * 0.7548776662466927) % 1), q = Math.sqrt(1 - h * h);
      return [rad * q * Math.cos(a), rad * h, rad * q * Math.sin(a)];
    };
    for (const start of order) {
      if (placed0.has(start) || !start.nb.size) continue;
      const [ox, oy, oz] = comps ? jitter(start, 250 * Math.sqrt(comps)) : [0, 0, 0];
      comps++;
      start.x = (start.ax ?? 0) + ox; start.y = (start.ay ?? 0) + oy; start.z = oz;
      placed0.add(start);
      const queue = [start];
      while (queue.length) {
        const cur = queue.shift();
        const next = [...cur.nb].filter((m) => !placed0.has(m)).sort((a, b) => a.rank - b.rank);
        for (const m of next) {
          let sx = 0, sy = 0, sz = 0, c = 0;
          for (const o of m.nb) if (placed0.has(o)) { sx += o.x; sy += o.y; sz += o.z; c++; }
          const [dx, dy, dz] = jitter(m, 60 + 20 * Math.sqrt(j++ % 50));
          m.x = sx / c + dx; m.y = sy / c + dy; m.z = sz / c + dz;
          if (m.ax !== undefined) { m.x = (m.x + m.ax) / 2; m.y = (m.y + m.ay) / 2; }
          placed0.add(m);
          queue.push(m);
        }
      }
    }
    const lonely = nodes.filter((n) => !placed0.has(n));
    lonely.forEach((n, k) => {        // orphans: a ring outside (Obsidian: ~linkDistance; the forces settle it); 3D: a shell
      const a = k * golden, rad = 400 + 60 * Math.sqrt(nodes.length);
      if (!three) { n.x = rad * Math.cos(a); n.y = rad * Math.sin(a); return; }
      const h = 1 - 2 * (k + 0.5) / lonely.length, q = Math.sqrt(1 - h * h);
      n.x = rad * q * Math.cos(a); n.y = rad * h; n.z = rad * q * Math.sin(a);
    });

    // ---- forces: Obsidian's model and its 4 sliders; the defaults are
    // Obsidian's. center -> forceX/Y strength, repel -> charge -(repel^3) with
    // distanceMin 30, link force -> strength / min(degree), link distance as is; collide 60 / 0.5.
    const F = Object.assign({}, DEFAULT_FORCES, opts.forces || {});
    const P = { maxR, distanceMin: 30, distanceMax: Infinity, collideR: 60, collideStrength: 0.5, cluster: opts.group ? 0.1 : 0, three };
    const setP = () => Object.assign(P, { repel: Math.max(1, F.repel ** 3), linkDistance: F.linkDistance, linkForce: F.linkStrength, center: F.center });
    setP();
    const sim = createSim(nodes, links, P);

    // ---- display: names, colour strength, node size, link thickness (Options > Display) ----
    const applySize = () => { for (const n of nodes) n.r = n.base * D.nodeSize; P.maxR = Math.max(4, ...nodes.map((n) => n.r)); };
    applySize();

    // ---- colours (theme tokens; re-read when the theme changes) ----
    let C = {};
    const readColours = () => {
      C = {
        bg: css("--graph-bg", "#ffffff"), node: css("--graph-node", "#9aa0a8"), link: css("--graph-link", "#cfd3d8"),
        text: css("--graph-text", "#2e3338"), soft: css("--fg-soft", "#6b7280"), hl: css("--graph-hl", "#7c3aed"),
        warn: css("--unresolved", "#b45309"), ring: css("--graph-text", "#2e3338"),
      };
    };
    const muteColours = () => {        // subject colours mixed towards the background; full on hover
      for (const n of nodes) n.fill = n.color ? mix(n.color, C.bg, D.colour) : null;
    };
    readColours();
    muteColours();
    const mq = window.matchMedia ? window.matchMedia("(prefers-color-scheme: dark)") : null;
    const onTheme = () => { readColours(); muteColours(); draw(); };
    if (mq && mq.addEventListener) mq.addEventListener("change", onTheme);

    // ---- view ----
    const dpr = () => window.devicePixelRatio || 1;
    let W = 1, H = 1;
    const view = { k: 1, tx: 0, ty: 0, yaw: 0.5, pitch: -0.35 };   // yaw/pitch: the 3D camera's orbit
    // 3D camera: looks at (0, 0, 0) from distance cam.D (2.8 x the graph's radius cam.R): a node at
    // camera depth zr is drawn p = D / (D - zr) times as big (near ~1.6x, far ~0.7x) and fainter.
    const cam = { D: 1000, R: 360 };
    const updateCam = () => {
      let r2 = 0;
      for (const n of nodes) { const d = n.x * n.x + n.y * n.y + n.z * n.z; if (d > r2) r2 = d; }
      cam.R = Math.max(Math.sqrt(r2) + P.maxR, 60); cam.D = cam.R * 2.8;
    };
    // world -> camera (yaw around y, then pitch around x) -> screen; every node's px/py (screen),
    // pz (depth, + = towards the viewer) and pp (perspective scale)
    function project() {
      const cy = Math.cos(view.yaw), sy = Math.sin(view.yaw), cp = Math.cos(view.pitch), sp = Math.sin(view.pitch);
      const Dc = cam.D, minDen = Dc * 0.15, k = view.k;
      for (const n of nodes) {
        const x1 = n.x * cy + n.z * sy, z1 = -n.x * sy + n.z * cy;
        const y2 = n.y * cp - z1 * sp, z2 = n.y * sp + z1 * cp;
        const den = Dc - z2, pp = Dc / Math.max(den, minDen);
        // in front of the near plane (or behind the camera): not drawn, not hit
        n.behind = den < minDen;
        n.pz = z2; n.pp = pp; n.px = x1 * pp * k + view.tx; n.py = y2 * pp * k + view.ty;
      }
    }
    // screen point at camera depth zr -> world (dragging a node keeps its depth)
    const unproject = (sx, sy, zr) => {
      const cy = Math.cos(view.yaw), sy0 = Math.sin(view.yaw), cp = Math.cos(view.pitch), sp = Math.sin(view.pitch);
      const pp = cam.D / Math.max(cam.D - zr, cam.D * 0.15);
      const x1 = (sx - view.tx) / (view.k * pp), y2 = (sy - view.ty) / (view.k * pp);
      const y1 = y2 * cp + zr * sp, z1 = -y2 * sp + zr * cp;
      return { x: x1 * cy - z1 * sy0, y: y1, z: x1 * sy0 + z1 * cy };
    };
    const fog = (n) => 0.28 + 0.72 * clamp((n.pz + cam.R) / (2 * cam.R), 0, 1);
    let autoFit = true;                // follow the settling graph until the user zooms/pans
    let anim = null;                   // animated view change {from, to, t0, ms}
    const toScreen = three ? (n) => ({ x: n.px, y: n.py }) : (n) => ({ x: n.x * view.k + view.tx, y: n.y * view.k + view.ty });
    // drawn size: like Obsidian, a node is drawn sqrt(1/zoom) times its size, so zoomed out it
    // stays visible and zoomed in it does not get huge (screen radius = r * sqrt(zoom))
    const sr = three ? (n) => n.r * Math.sqrt(view.k) * n.pp : (n) => n.r * Math.sqrt(view.k);
    const toWorld = (sx, sy) => ({ x: (sx - view.tx) / view.k, y: (sy - view.ty) / view.k });
    const fitView = (list) => {
      const ns = (list && list.length ? list : nodes);
      if (!ns.length) return { k: 1, tx: W / 2, ty: H / 2 };
      if (three) {
        const pad = 40;
        if (ns === nodes) {        // the whole graph: its sphere's outline, the same at every rotation
          const u = cam.R * cam.D / Math.sqrt(cam.D * cam.D - cam.R * cam.R);
          const k = clamp(Math.min(W - 2 * pad, H - 2 * pad) / (2 * u), 0.03, 1.6);
          return { k, tx: W / 2, ty: H / 2 };
        }
        // some notes: their outline as seen now (screen = u * k + t, u does not depend on k/t)
        project();
        let x0 = Infinity, y0 = Infinity, x1 = -Infinity, y1 = -Infinity;
        for (const n of ns) {
          const ux = (n.px - view.tx) / view.k, uy = (n.py - view.ty) / view.k, r = n.r * n.pp;
          x0 = Math.min(x0, ux - r); y0 = Math.min(y0, uy - r); x1 = Math.max(x1, ux + r); y1 = Math.max(y1, uy + r + 14);
        }
        const k = clamp(Math.min((W - 2 * pad) / Math.max(x1 - x0, 1), (H - 2 * pad) / Math.max(y1 - y0, 1)), 0.03, 1.6);
        return { k, tx: W / 2 - (x0 + x1) / 2 * k, ty: H / 2 - (y0 + y1) / 2 * k };
      }
      let x0 = Infinity, y0 = Infinity, x1 = -Infinity, y1 = -Infinity;
      for (const n of ns) { x0 = Math.min(x0, n.x - n.r); y0 = Math.min(y0, n.y - n.r); x1 = Math.max(x1, n.x + n.r); y1 = Math.max(y1, n.y + n.r + 14); }
      const pad = small ? 14 : 40;
      const k = clamp(Math.min((W - 2 * pad) / Math.max(x1 - x0, 1), (H - 2 * pad) / Math.max(y1 - y0, 1)), 0.03, small ? 2 : 1.6);
      return { k, tx: W / 2 - (x0 + x1) / 2 * k, ty: H / 2 - (y0 + y1) / 2 * k };
    };
    const setView = (v, ms = 0) => {
      if (!ms) { Object.assign(view, v); anim = null; schedule(); return; }
      anim = { from: { ...view }, to: v, t0: now(), ms };
      schedule();
    };
    const resize = () => {
      const r = container.getBoundingClientRect();
      W = Math.max(1, r.width); H = Math.max(1, r.height);
      canvas.width = Math.round(W * dpr()); canvas.height = Math.round(H * dpr());
      canvas.style.width = W + "px"; canvas.style.height = H + "px";
      if (autoFit) Object.assign(view, fitView());
      draw();
    };

    // ---- highlight state ----
    let hover = null, hoverSet = null, hoverT = 0, hoverTarget = 0, lastHoverSet = null;
    let matches = null;                // Set of nodes matching the filter
    let dragging = null;

    // ---- labels: fade with zoom, never overlap ----
    const FONT = small ? 11 : 12, FONT_BIG = small ? 12 : 13;
    const family = getComputedStyle(document.body).fontFamily || "system-ui, sans-serif";
    const fontOf = (big) => `${big ? 600 : 400} ${big ? FONT_BIG : FONT}px ${family}`;
    const MAXCH = small ? 22 : 30;
    const textOf = (n, full) => (full || n.label.length <= MAXCH ? n.label : n.label.slice(0, MAXCH - 1) + "…");
    const widths = new Map();
    const measure = (s, big) => {
      const key = (big ? "b" : "n") + s;
      let w = widths.get(key);
      if (w === undefined) { ctx.font = fontOf(big); w = ctx.measureText(s).width; widths.set(key, w); }
      return w;
    };
    let placed = [];                   // label boxes drawn in the last frame (tests read them)
    let labelsMoving = false;

    function placeLabels() {
      const cell = 80, grid = new Map(), out = [];
      const hit = (b) => {
        const gx0 = Math.floor(b.x / cell), gx1 = Math.floor((b.x + b.w) / cell), gy0 = Math.floor(b.y / cell), gy1 = Math.floor((b.y + b.h) / cell);
        for (let gx = gx0; gx <= gx1; gx++) for (let gy = gy0; gy <= gy1; gy++) {
          const l = grid.get(gx * 100003 + gy);
          if (l) for (const o of l) if (b.x < o.x + o.w && o.x < b.x + b.w && b.y < o.y + o.h && o.y < b.y + b.h) return true;
        }
        return false;
      };
      const add = (b) => {
        const gx0 = Math.floor(b.x / cell), gx1 = Math.floor((b.x + b.w) / cell), gy0 = Math.floor(b.y / cell), gy1 = Math.floor((b.y + b.h) / cell);
        for (let gx = gx0; gx <= gx1; gx++) for (let gy = gy0; gy <= gy1; gy++) {
          const k = gx * 100003 + gy;
          (grid.get(k) || grid.set(k, []).get(k)).push(b);
        }
        out.push(b);
      };
      // subject names first (while zoomed out). Never on a node: each one goes just
      // outside its group, on the side away from the graph's centre, where its box touches no
      // node circle and no other name; tried in a few directions, further out step by step.
      // No free spot = left out (the legend lists every subject).
      const cl = [];
      if (clusters.size > 1) {
        const fade = 1 - smooth(1.4, 2.2, view.k / Math.max(baseK, 0.01));   // names of the groups while zoomed out
        if (fade > 0.02) {
          const ncell = 48, ngrid = new Map();
          let gx = 0, gy = 0, gn = 0;
          for (const n of nodes) {
            const sc = toScreen(n), r = Math.max(sr(n), 1.5) + 3;
            n.sx = sc.x; n.sy = sc.y;
            gx += sc.x; gy += sc.y; gn++;
            if (sc.x < -r || sc.x > W + r || sc.y < -r || sc.y > H + r) continue;
            for (let cx = Math.floor((sc.x - r) / ncell); cx <= Math.floor((sc.x + r) / ncell); cx++)
              for (let cy = Math.floor((sc.y - r) / ncell); cy <= Math.floor((sc.y + r) / ncell); cy++) {
                const k = cx * 100003 + cy;
                (ngrid.get(k) || ngrid.set(k, []).get(k)).push([sc.x, sc.y, r, n]);
              }
          }
          gx /= gn || 1; gy /= gn || 1;
          const onNode = (b) => {
            for (let cx = Math.floor(b.x / ncell); cx <= Math.floor((b.x + b.w) / ncell); cx++)
              for (let cy = Math.floor(b.y / ncell); cy <= Math.floor((b.y + b.h) / ncell); cy++) {
                const l = ngrid.get(cx * 100003 + cy);
                if (l) for (const [x, y, r] of l) {
                  const dx = x - clamp(x, b.x, b.x + b.w), dy = y - clamp(y, b.y, b.y + b.h);
                  if (dx * dx + dy * dy < r * r) return true;
                }
              }
            return false;
          };
          ctx.font = `600 15px ${family}`;
          const ANGLES = [0, 0.5, -0.5, 1, -1, 1.57, -1.57, 2.4, -2.4, 3.14];
          const groups = [...clusters.values()].filter((c) => c.members.length >= 3);
          for (const c of groups) {
            let sx = 0, sy = 0;
            for (const n of c.members) { sx += n.sx; sy += n.sy; }
            c.scx = sx / c.members.length; c.scy = sy / c.members.length;
          }
          // a name must read as its own group's: the note nearest to it is one of the group's, or
          // one of the group's notes is nearly as near (scattered notes of other subjects are everywhere)
          const grpOf = new Map();
          for (const c of groups) for (const n of c.members) grpOf.set(n, c);
          const own = (c, x, y) => {
            const gx0 = Math.floor(x / ncell), gy0 = Math.floor(y / ncell);
            let best = null, bd = Infinity;
            for (let ring = 0; ring <= 6; ring++) {
              for (let cx = gx0 - ring; cx <= gx0 + ring; cx++) for (let cy = gy0 - ring; cy <= gy0 + ring; cy++) {
                if (Math.max(Math.abs(cx - gx0), Math.abs(cy - gy0)) !== ring) continue;
                const l = ngrid.get(cx * 100003 + cy);
                if (l) for (const [nx, ny, , n] of l) { const d = (nx - x) ** 2 + (ny - y) ** 2; if (d < bd) { bd = d; best = n; } }
              }
              if (best && Math.sqrt(bd) <= ring * ncell) break;   // nothing in a further ring can be nearer
            }
            if (!best) return false;
            let dOwn = Infinity;                         // its nearest own note: close by (80 px), and
            for (const n of c.members) { const d = (n.sx - x) ** 2 + (n.sy - y) ** 2; if (d < dOwn) dOwn = d; }
            dOwn = Math.sqrt(dOwn);                      // about as near as any note
            return dOwn <= 80 && (grpOf.get(best) === c || dOwn <= Math.sqrt(bd) * 1.5 + 12);
          };
          for (const c of groups.sort((p, q) => q.members.length - p.members.length)) {
            const sx = c.scx, sy = c.scy;
            const text = `${c.label} (${c.members.length})`;
            const w = ctx.measureText(text).width + 6, h = 20;
            let dx = sx - gx, dy = sy - gy;
            const len = Math.hypot(dx, dy);
            if (len < 1) { dx = 0; dy = -1; } else { dx /= len; dy /= len; }
            const order = c.lastA !== undefined ? [c.lastA, ...ANGLES.filter((a) => a !== c.lastA)] : ANGLES;
            let got = null;
            for (const a of order) {
              const ux = dx * Math.cos(a) - dy * Math.sin(a), uy = dx * Math.sin(a) + dy * Math.cos(a);
              // how far the group reaches in this direction (90 % of its notes: a stray note does not count)
              const pr = c.members.map((n) => (n.sx - sx) * ux + (n.sy - sy) * uy).sort((p, q) => p - q);
              const reach = Math.max(0, pr[Math.floor(pr.length * 0.9)]);
              const half = Math.abs(ux) * w / 2 + Math.abs(uy) * h / 2;
              for (let step = 0; step < 22 && !got; step++) {
                const d = reach + half + 6 + step * 10;
                const b = { x: sx + ux * d - w / 2, y: sy + uy * d - h / 2, w, h, text, cluster: c, alpha: fade };
                if (b.x < 4 || b.y < 4 || b.x + w > W - 4 || b.y + h > H - 4) break;
                if (!onNode(b) && !hit(b) && own(c, b.x + w / 2, b.y + h / 2)) got = b;
              }
              if (got) { c.lastA = a; break; }
            }
            if (got) { add(got); cl.push(got); } else c.lastA = undefined;
          }
        }
      }
      const pri = (n) => (hoverSet && n === hover ? 0 : hoverSet && hoverSet.has(n) ? 1 : n.center ? 2 : matches && matches.has(n) ? 3 : 4);
      const cand = [];
      for (const n of nodes) {
        const s = toScreen(n);
        if (n.behind || s.x < -200 || s.x > W + 200 || s.y < -40 || s.y > H + 40) { n.labTarget = 0; continue; }
        const p = pri(n);
        // text fade threshold: a node's name fades in once its circle is big enough on screen
        const z = p < 4 ? 1 : smooth(small ? 2.2 : 2.8, small ? 3.6 : 4.6, sr(n) + 9 / (1 + n.rank / 8));
        if (z <= 0.01) { n.labTarget = 0; continue; }
        if (hoverSet && p > 1 && !n.center) { n.labTarget = 0; continue; }   // hover: only its neighbourhood
        if (!small && D.names !== "always" && p > 3) { n.labTarget = 0; continue; }   // names only on hover / search
        if (matches && p > 3) { n.labTarget = 0; continue; }
        cand.push({ n, p, z, s });
      }
      cand.sort((a, b) => (a.p - b.p) || (a.n.rank - b.n.rank));
      for (const c of cand) {
        const n = c.n, big = c.p < 3 || n.rank < 3;
        const text = textOf(n, c.p === 0);
        const w = measure(text, big), h = big ? FONT_BIG + 4 : FONT + 4;
        const y = c.s.y + sr(n) + 3;
        const b = { x: c.s.x - w / 2 - 2, y, w: w + 4, h, text, big, n, z: c.z };
        if (hit(b)) { n.labTarget = 0; continue; }
        add(b);
        n.labTarget = c.z;
      }
      placed = out;
      return { cl, boxes: out.filter((b) => b.n) };
    }

    // ---- drawing ----
    let frames = 0;
    let baseK = 1;
    function draw() {
      frames++;
      if (three) { draw3(); return; }
      const d = dpr();
      ctx.setTransform(d, 0, 0, d, 0, 0);
      ctx.fillStyle = C.bg;
      ctx.fillRect(0, 0, W, H);
      const k = view.k;
      ctx.setTransform(d * k, 0, 0, d * k, d * view.tx, d * view.ty);
      const t = hoverT;
      const set = hoverSet || lastHoverSet;
      const dimOf = (n) => {
        let a = n.old ? 0.3 : 1;
        if (matches && !matches.has(n)) a *= 0.15;
        if (set && t > 0 && !set.has(n)) a *= 1 - 0.88 * t;
        return a;
      };
      // links
      const lw = (small ? 0.8 : 1) * D.lineSize / k;
      ctx.lineWidth = lw;
      ctx.strokeStyle = C.link;
      // links stay visible at every zoom, like Obsidian's
      ctx.globalAlpha = (matches ? 0.35 : 1) * (set && t > 0 ? 1 - 0.85 * t : 1);
      ctx.beginPath();
      for (const l of links) { ctx.moveTo(l.s.x, l.s.y); ctx.lineTo(l.t.x, l.t.y); }
      ctx.stroke();
      if (set && t > 0 && hover) {
        ctx.globalAlpha = t;
        ctx.strokeStyle = C.hl;
        ctx.lineWidth = 1.6 / k;
        ctx.beginPath();
        for (const l of links) if (l.s === hover || l.t === hover) { ctx.moveTo(l.s.x, l.s.y); ctx.lineTo(l.t.x, l.t.y); }
        ctx.stroke();
      }
      // nodes (on screen only)
      const mr = P.maxR / Math.sqrt(k), x0 = -view.tx / k - mr, y0 = -view.ty / k - mr, x1 = (W - view.tx) / k + mr, y1 = (H - view.ty) / k + mr;
      for (const n of nodes) {
        if (n.x < x0 || n.x > x1 || n.y < y0 || n.y > y1) continue;
        ctx.globalAlpha = dimOf(n);
        const full = set && t > 0.5 && set.has(n);          // hover: the note and its neighbours in full colour
        const col = n === hover ? C.hl : ((full ? n.color : n.fill) || C.node);
        ctx.beginPath();
        const rw = sr(n) / k;                                  // drawn radius in world units
        if (n.kind === "drawing") ctx.rect(n.x - rw, n.y - rw, rw * 2, rw * 2);
        else ctx.arc(n.x, n.y, rw, 0, Math.PI * 2);
        if (n.kind === "unresolved") { ctx.lineWidth = 1.2 / k; ctx.strokeStyle = C.node; ctx.stroke(); }
        else { ctx.fillStyle = col; ctx.fill(); }
        if (n.center || n.isNew || (matches && matches.has(n))) {
          ctx.globalAlpha = 1;
          ctx.lineWidth = 2 / k;
          ctx.strokeStyle = n.center ? C.ring : C.warn;
          ctx.beginPath();
          ctx.arc(n.x, n.y, rw + 3 / k, 0, Math.PI * 2);
          ctx.stroke();
        }
      }
      // labels (screen space, fixed size)
      ctx.setTransform(d, 0, 0, d, 0, 0);
      drawLabels(dimOf);
      ctx.globalAlpha = 1;
    }
    function drawLabels(dimOf) {
      const { cl, boxes } = placeLabels();
      ctx.textAlign = "center";
      ctx.textBaseline = "top";
      ctx.lineJoin = "round";
      ctx.lineWidth = 3;
      ctx.strokeStyle = C.bg;
      for (const b of cl) {
        ctx.globalAlpha = b.alpha * 0.55;                  // dimmed
        ctx.font = `600 15px ${family}`;
        ctx.fillStyle = b.cluster.color || C.soft;
        ctx.strokeText(b.text, b.x + b.w / 2, b.y + 2);
        ctx.fillText(b.text, b.x + b.w / 2, b.y + 2);
      }
      labelsMoving = false;
      for (const n of nodes) {                     // ease each name towards shown / hidden
        const target = n.labTarget || 0;
        if (Math.abs(n.lab - target) > 0.01) { n.lab += (target - n.lab) * 0.25; labelsMoving = true; } else n.lab = target;
      }
      for (const b of boxes) {
        const n = b.n;
        const a = Math.max(n.lab, 0.001) * dimOf(n) * (n.old ? 2 : 1);
        if (a < 0.02) continue;
        ctx.globalAlpha = clamp(a, 0, 1);
        ctx.font = fontOf(b.big);
        ctx.fillStyle = n === hover ? C.hl : C.text;
        ctx.strokeText(b.text, b.x + b.w / 2, b.y + 2);
        ctx.fillText(b.text, b.x + b.w / 2, b.y + 2);
      }
    }

    // 3D: links in depth bands (further = fainter and thinner), nodes sorted back to front,
    // each drawn p times its size and faded by depth; names on top
    const zOrder = [...nodes];
    function draw3() {
      const d = dpr();
      project();
      ctx.setTransform(d, 0, 0, d, 0, 0);
      ctx.fillStyle = C.bg;
      ctx.fillRect(0, 0, W, H);
      const t = hoverT, set = hoverSet || lastHoverSet;
      const dimOf = (n) => {
        let a = n.old ? 0.3 : 1;
        if (matches && !matches.has(n)) a *= 0.15;
        if (set && t > 0 && !set.has(n)) a *= 1 - 0.88 * t;
        return a;
      };
      const BANDS = 6, R2 = 2 * cam.R;
      const bands = Array.from({ length: BANDS }, () => []);
      for (const l of links) if (!l.s.behind && !l.t.behind) bands[clamp(Math.floor(((l.s.pz + l.t.pz) / 2 + cam.R) / R2 * BANDS), 0, BANDS - 1)].push(l);
      const lw = D.lineSize * Math.max(0.6, Math.sqrt(view.k / Math.max(baseK, 0.01)) * 0.9);
      const la = (matches ? 0.35 : 1) * (set && t > 0 ? 1 - 0.85 * t : 1);
      ctx.strokeStyle = C.link;
      bands.forEach((band, b) => {
        if (!band.length) return;
        const f = (b + 0.5) / BANDS;
        ctx.globalAlpha = la * (0.3 + 0.7 * f);
        ctx.lineWidth = lw * (0.6 + 0.7 * f);
        ctx.beginPath();
        for (const l of band) { ctx.moveTo(l.s.px, l.s.py); ctx.lineTo(l.t.px, l.t.py); }
        ctx.stroke();
      });
      if (set && t > 0 && hover) {
        ctx.globalAlpha = t;
        ctx.strokeStyle = C.hl;
        ctx.lineWidth = 1.6;
        ctx.beginPath();
        for (const l of links) if ((l.s === hover || l.t === hover) && !l.s.behind && !l.t.behind) { ctx.moveTo(l.s.px, l.s.py); ctx.lineTo(l.t.px, l.t.py); }
        ctx.stroke();
      }
      zOrder.sort((a, b) => a.pz - b.pz);           // far first (nearly sorted from the last frame: cheap)
      for (const n of zOrder) {
        const r = sr(n);
        if (n.behind || n.px < -r || n.px > W + r || n.py < -r || n.py > H + r) continue;
        ctx.globalAlpha = dimOf(n) * fog(n);
        const full = set && t > 0.5 && set.has(n);
        ctx.beginPath();
        if (n.kind === "drawing") ctx.rect(n.px - r, n.py - r, r * 2, r * 2);
        else ctx.arc(n.px, n.py, r, 0, Math.PI * 2);
        if (n.kind === "unresolved") { ctx.lineWidth = 1.2; ctx.strokeStyle = C.node; ctx.stroke(); }
        else { ctx.fillStyle = n === hover ? C.hl : ((full ? n.color : n.fill) || C.node); ctx.fill(); }
        if (n.center || n.isNew || (matches && matches.has(n))) {
          ctx.globalAlpha = Math.max(0.5, fog(n));
          ctx.lineWidth = 2;
          ctx.strokeStyle = n.center ? C.ring : C.warn;
          ctx.beginPath();
          ctx.arc(n.px, n.py, r + 3, 0, Math.PI * 2);
          ctx.stroke();
        }
      }
      drawLabels((n) => dimOf(n) * Math.max(fog(n), 0.6));
      ctx.globalAlpha = 1;
    }

    // ---- the loop: runs while something moves, stops when settled ----
    let raf = 0, lastFrameT = 0, tickMs = 0;
    const frameMs = new Array(60).fill(0);      // the last 60 frames' cost (ms), for debug()
    // auto-rotate (3D): slowly while nobody touches the graph; any input stops it, it comes back
    // after IDLE_MS without input; never while a note is hovered or with "reduce motion"
    const SPIN = 0.09, IDLE_MS = 20000;          // rad/s (one turn in ~70 s)
    const reduceMotion = !!(window.matchMedia && window.matchMedia("(prefers-reduced-motion: reduce)").matches);
    let spinOn = three && !reduceMotion && opts.spin !== false, lastInput = -Infinity, idleTimer = 0;
    // held: the view was fitted to some notes or a filter is on: turning around the middle would
    // carry them off screen, so it stays still until the whole graph is fitted / the filter cleared
    let held = false;
    const spinning = () => spinOn && !held && !matches && !hover && !pointers.size && !anim && now() - lastInput > IDLE_MS;
    const input = () => {
      lastInput = now();
      clearTimeout(idleTimer);
      if (three && spinOn) idleTimer = setTimeout(schedule, IDLE_MS + 30);
    };
    let dead = false;
    function schedule() { if (!raf && !dead) raf = requestAnimationFrame(frame); }
    function frame() {
      raf = 0;
      const t0 = now();
      if (sim.running()) {
        let n = 0;
        if (three) {             // 3D ticks cost more: start another only if it still fits the frame (~10 ms)
          do { const a = now(); sim.tick(); n++; tickMs = tickMs ? tickMs * 0.8 + (now() - a) * 0.2 : now() - a; }
          while (sim.running() && now() - t0 + tickMs < 10 && n < 3);
        } else do { sim.tick(); n++; } while (sim.running() && now() - t0 < (N > 600 ? 9 : 5) && n < 3);
      }
      if (three) {
        // the camera follows the graph's size while the layout moves (also after zoom/pan, e.g. a
        // bigger Repel or Link distance), not while a node is held (it would slip from the pointer)
        if (sim.running() && !dragging) updateCam();
        const t = now(), dt = Math.min(t - (lastFrameT || t), 50);
        if (spinning()) view.yaw += SPIN * dt / 1000;
        lastFrameT = t;
      }
      if (anim) {
        const p = clamp((now() - anim.t0) / anim.ms, 0, 1), e = 1 - Math.pow(1 - p, 3);
        for (const k of ["k", "tx", "ty"]) view[k] = anim.from[k] + (anim.to[k] - anim.from[k]) * e;
        if (p >= 1) anim = null;
      } else if (autoFit) {
        const f = fitView();
        for (const k of ["k", "tx", "ty"]) view[k] += (f[k] - view[k]) * 0.12;
        baseK = f.k;
      }
      if (hoverT !== hoverTarget) {
        hoverT += (hoverTarget - hoverT) * 0.3;
        if (Math.abs(hoverT - hoverTarget) < 0.02) { hoverT = hoverTarget; if (!hoverTarget) lastHoverSet = null; }
      }
      draw();
      const ms = now() - t0;
      frameMs[frames % frameMs.length] = ms;
      if (three && spinning()) schedule();
      else lastFrameT = 0;
      if (sim.running() || anim || labelsMoving || hoverT !== hoverTarget || (autoFit && Math.abs(fitView().k - view.k) > 0.002)) schedule();
    }

    // ---- first layout: most of the cooling before the first frame ----
    // opts.restore = api.state() from before (Back to graph): the same positions,
    // zoom and pan, no new layout; notes that are new since then settle in around them.
    // (a state saved in the other mode, 2D <-> 3D, is not used: a new layout instead)
    const R = opts.restore && opts.restore.pos && !!opts.restore.cam === three ? opts.restore : null;
    let restored = 0;
    if (R) for (const n of nodes) {
      const q = R.pos[n.id];
      if (q) { n.x = q[0]; n.y = q[1]; if (three) n.z = q[2] || 0; restored++; }
    }
    const t0 = now();
    // A number of layout steps (alpha falls by the same factor each step), not of milliseconds, so a
    // slow or busy computer shows the same picture. The time is only a last stop, far above the
    // normal 0.4-0.9 s; what is left then runs in the animation frames.
    const until = small ? 0.05 : 0.12, lastStop = 10000;
    if (R && restored === nodes.length) sim.alpha = 0;
    else if (R && restored) sim.reheat(0.1);
    else while (sim.alpha > until && now() - t0 < lastStop) sim.tick();
    const layoutMs = Math.round(now() - t0);
    if (three) {
      if (R && R.view) Object.assign(cam, R.cam);
      else updateCam();
    }
    if (R && R.view && three) input();     // back to the graph as it was left: no turning until idle again
    if (R && R.view) { autoFit = false; resize(); Object.assign(view, R.view); baseK = R.baseK || fitView().k; }
    else { resize(); baseK = view.k; }
    schedule();
    const ro = window.ResizeObserver ? new ResizeObserver(() => resize()) : null;
    if (ro) ro.observe(container);

    // ---- pointer: drag nodes, pan, pinch, hover, click ----
    const pointers = new Map();
    let gesture = null;   // {kind: "node"|"pan"|"pinch", ...}
    const local = (e) => { const r = canvas.getBoundingClientRect(); return { x: e.clientX - r.left, y: e.clientY - r.top }; };
    const nodeAt = (p) => {
      let best = null, bd = Infinity;
      if (three) {
        // 3D: of the nodes whose drawn disc holds the pointer, the one in front; only if none does,
        // the nearest within a few px (a small front node beside the pointer must not win over the
        // big node under it)
        project();
        for (const n of nodes) {
          if (n.behind) continue;
          const dx = n.px - p.x, dy = n.py - p.y, d = dx * dx + dy * dy, r = sr(n);
          if (d <= r * r && (!best || n.pz > best.pz)) best = n;
        }
        if (best) return best;
        for (const n of nodes) {
          if (n.behind) continue;
          const dx = n.px - p.x, dy = n.py - p.y, d = dx * dx + dy * dy, rr = Math.max(sr(n), 4) + 5;
          if (d <= rr * rr && (d < bd || (d === bd && n.pz > best.pz))) { bd = d; best = n; }
        }
        return best;
      }
      for (const n of nodes) {
        const s = toScreen(n), dx = s.x - p.x, dy = s.y - p.y, d = dx * dx + dy * dy, rr = Math.max(sr(n), 4) + 5;
        if (d <= rr * rr && d < bd) { bd = d; best = n; }
      }
      return best;
    };
    const setHover = (n) => {
      if (n === hover) return;
      hover = n;
      if (n) { hoverSet = new Set([n, ...n.nb]); lastHoverSet = hoverSet; hoverTarget = 1; canvas.style.cursor = "pointer"; }
      else { hoverSet = null; hoverTarget = 0; canvas.style.cursor = ""; }
      schedule();
    };
    const userMoved = () => { autoFit = false; anim = null; };
    const zoomAt = (f, p) => {
      userMoved();
      const k = clamp(view.k * f, Math.max(0.02, baseK * 0.25), 8);
      const w = toWorld(p.x, p.y);
      view.k = k; view.tx = p.x - w.x * k; view.ty = p.y - w.y * k;
      schedule();
    };
    function onDown(e) {
      input();
      if (e.button !== undefined && e.button > 0) return;
      canvas.setPointerCapture(e.pointerId);
      const p = local(e);
      pointers.set(e.pointerId, p);
      if (pointers.size === 2) {
        if (gesture && gesture.kind === "node") release();
        const [a, b] = [...pointers.values()];
        gesture = { kind: "pinch", d: Math.hypot(a.x - b.x, a.y - b.y), m: { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 }, moved: true };
        return;
      }
      const n = nodeAt(p);
      if (n) {
        const w = toWorld(p.x, p.y);
        gesture = { kind: "node", n, start: p, moved: false, off: three ? { x: n.px - p.x, y: n.py - p.y } : { x: n.x - w.x, y: n.y - w.y }, zr: n.pz };
        dragging = n;
        n.fx = n.x; n.fy = n.y; n.fz = n.z;      // the layout wakes up once it is really dragged (a click moves nothing)
        setHover(n);
      } else if (three && !e.shiftKey) gesture = { kind: "orbit", start: p, last: p, moved: false };   // 3D: rotate (Shift: pan)
      else gesture = { kind: "pan", start: p, last: p, moved: false };
      schedule();
      e.preventDefault();
    }
    function onMove(e) {
      input();
      const p = local(e);
      if (!pointers.has(e.pointerId)) { if (e.pointerType === "mouse") setHover(nodeAt(p)); return; }
      pointers.set(e.pointerId, p);
      if (!gesture) return;
      if (gesture.kind === "pinch" && pointers.size >= 2) {
        const [a, b] = [...pointers.values()];
        const d = Math.hypot(a.x - b.x, a.y - b.y), m = { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 };
        userMoved();
        view.tx += m.x - gesture.m.x; view.ty += m.y - gesture.m.y;
        zoomAt(d / (gesture.d || d), m);
        gesture.d = d; gesture.m = m;
        return;
      }
      if (Math.hypot(p.x - gesture.start.x, p.y - gesture.start.y) > 4) gesture.moved = true;
      if (gesture.kind === "node") {
        if (!gesture.moved) return;
        if (!gesture.hot) { gesture.hot = true; sim.alphaTarget = 0.3; sim.reheat(0.3); }
        if (three) {               // 3D: the node moves at its depth, under the pointer
          const w = unproject(p.x + gesture.off.x, p.y + gesture.off.y, gesture.zr);
          gesture.n.fx = gesture.n.x = w.x; gesture.n.fy = gesture.n.y = w.y; gesture.n.fz = gesture.n.z = w.z;
          gesture.n.vx = gesture.n.vy = gesture.n.vz = 0;
          autoFit = false;
          schedule();
          return;
        }
        const w = toWorld(p.x, p.y);
        gesture.n.fx = w.x + gesture.off.x; gesture.n.fy = w.y + gesture.off.y;
        // the dragged node is where the finger is NOW, not one frame later (the tick would set the
        // same; until then hit-testing, labels and debug() saw the previous step: the 6 px of the
        // phone test that failed only under load,)
        gesture.n.x = gesture.n.fx; gesture.n.y = gesture.n.fy; gesture.n.vx = 0; gesture.n.vy = 0;
        autoFit = false;
        schedule();
      } else if (gesture.kind === "orbit" && gesture.moved) {
        view.yaw += (p.x - gesture.last.x) * 0.006;           // drag right: the front turns right
        view.pitch = clamp(view.pitch - (p.y - gesture.last.y) * 0.006, -1.5, 1.5);
        gesture.last = p;
        schedule();
      } else if (gesture.kind === "pan" && gesture.moved) {
        userMoved();
        view.tx += p.x - gesture.last.x; view.ty += p.y - gesture.last.y;
        gesture.last = p;
        schedule();
      }
    }
    function release() {
      if (dragging) { dragging.fx = null; dragging.fy = null; dragging.fz = null; dragging = null; }
      sim.alphaTarget = 0;
      schedule();
    }
    function onUp(e) {
      pointers.delete(e.pointerId);
      const g = gesture;
      if (pointers.size === 0) gesture = null;
      else if (g && g.kind === "pinch") { const p = [...pointers.values()][0]; gesture = { kind: three ? "orbit" : "pan", start: p, last: p, moved: true }; }
      if (!g) return;
      if (g.kind === "node") {
        release();
        if (!g.moved && e.type === "pointerup" && g.n.kind !== "unresolved" && opts.onOpen) opts.onOpen(g.n.id);
        if (e.pointerType !== "mouse") setHover(null);
      }
    }
    function onLeave() { if (!pointers.size) setHover(null); if (three) schedule(); }
    function onWheel(e) {
      e.preventDefault();
      input();
      const unit = e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? H : 1;
      zoomAt(Math.exp(-e.deltaY * unit * 0.0015), local(e));
    }
    function onKey(e) {
      if (e.ctrlKey || e.metaKey || e.altKey) return;
      input();
      const c = { x: W / 2, y: H / 2 }, step = e.shiftKey ? 120 : 40;
      if (e.key === "+" || e.key === "=") zoomAt(1.25, c);
      else if (e.key === "-" || e.key === "_") zoomAt(0.8, c);
      else if (e.key === "0") api.fit();
      else if (e.key.startsWith("Arrow")) {
        userMoved();
        view.tx += e.key === "ArrowLeft" ? step : e.key === "ArrowRight" ? -step : 0;
        view.ty += e.key === "ArrowUp" ? step : e.key === "ArrowDown" ? -step : 0;
        schedule();
      } else return;
      e.preventDefault();
      e.stopPropagation();
    }
    canvas.addEventListener("pointerdown", onDown);
    canvas.addEventListener("pointermove", onMove);
    canvas.addEventListener("pointerup", onUp);
    canvas.addEventListener("pointercancel", onUp);
    canvas.addEventListener("pointerleave", onLeave);
    canvas.addEventListener("wheel", onWheel, { passive: false });
    // right-click (or long press on a phone) on a note or a group's name: opts.onContext
    canvas.addEventListener("contextmenu", (e) => {
      if (!opts.onContext) return;
      const p = local(e), n = nodeAt(p);
      const c = n ? null : placed.find((b) => b.cluster && p.x >= b.x && p.x <= b.x + b.w && p.y >= b.y && p.y <= b.y + b.h);
      if (!n && !c) return;
      e.preventDefault();
      const m = n || c.cluster.members[0];
      if (gesture && gesture.kind === "node") release();
      gesture = null; pointers.clear();
      opts.onContext({ x: e.clientX, y: e.clientY, id: n ? n.id : null, label: n ? n.label : c.cluster.label,
                       subject: m.subject, folder: m.folder, group: !n });
    });
    container.addEventListener("keydown", onKey);

    const api = {
      resize,
      fit(ids, ms = 300) {
        input();                  // Fit / Enter in the filter / a subject in the legend stop the turning
        const list = ids ? ids.map((id) => byId.get(id)).filter(Boolean) : null;
        if (!ids) autoFit = false;
        held = !!(list && list.length);
        if (three) updateCam();   // the graph may have grown since (forces): fit the sphere it has now
        setView(fitView(list), ms);
      },
      highlight(q) {
        input();
        if (!q) { matches = null; schedule(); return 0; }
        const ql = q.normalize("NFC").toLocaleLowerCase();
        matches = new Set(nodes.filter((n) => n.label.normalize("NFC").toLocaleLowerCase().includes(ql)));
        schedule();
        return matches.size;
      },
      matchIds: () => (matches ? [...matches].map((n) => n.id) : []),
      // Options > Forces: live, like Obsidian's sliders (the layout wakes up and settles again)
      setForces(f) {
        input();
        Object.assign(F, f); setP(); sim.relink(); sim.reheat(0.3); schedule();
      },
      // Options > Display: redrawn at once
      setDisplay(d) {
        Object.assign(D, d);
        if ("nodeSize" in d) applySize();
        if ("colour" in d) muteColours();
        schedule();
      },
      forces: () => ({ ...F }),
      display: () => ({ ...D }),
      // positions + view, for mount(..., {restore}) when coming back (Back to graph)
      state: () => ({ pos: Object.fromEntries(nodes.map((n) => [n.id, three ? [n.x, n.y, n.z] : [n.x, n.y]])),
                      view: three ? { ...view } : { k: view.k, tx: view.tx, ty: view.ty }, baseK, cam: three ? { ...cam } : null }),
      // 3D: turn the auto-rotate on/off (false also stops it for this page; tests use it to hold the view)
      spin(on) { spinOn = three && !!on; lastInput = on ? -Infinity : lastInput; schedule(); },
      idsWhere: (f) => nodes.filter((n) => f(n)).map((n) => n.id),
      destroy() {
        dead = true; cancelAnimationFrame(raf); raf = 0; clearTimeout(idleTimer);
        if (ro) ro.disconnect();
        if (mq && mq.removeEventListener) mq.removeEventListener("change", onTheme);
        container.removeEventListener("keydown", onKey);
        canvas.remove();
      },
      // for tests and the status line: positions on screen, names drawn, simulation state
      debug() {
        if (three) project();
        const fm = frameMs.slice(0, Math.min(frames, frameMs.length)).sort((a, b) => a - b);
        return {
          three, tickMs, held, behind: three ? nodes.filter((n) => n.behind).length : 0, yaw: view.yaw, pitch: view.pitch, spinning: three && spinning(), cam: { ...cam },
          frameMs: fm.length ? { median: fm[fm.length >> 1], p95: fm[Math.floor(fm.length * 0.95)], max: fm[fm.length - 1] } : null,
          alpha: sim.alpha, ticks: sim.ticks, running: sim.running(), frames, k: view.k, baseK, autoFit, W, H,
          P: { repel: P.repel, center: P.center, linkDistance: P.linkDistance, linkForce: P.linkForce, cluster: P.cluster },
          colours: Object.fromEntries(nodes.slice(0, 2000).map((n) => [n.id, [n.color, n.fill]])), C: { ...C },
          hover: hover ? hover.id : null,
          nodes: nodes.map((n) => { const s = toScreen(n); return { id: n.id, x: n.x, y: n.y, z: n.z, sx: s.x, sy: s.y, depth: n.pz, pp: n.pp, behind: !!n.behind, r: n.r, sr: sr(n), fx: n.fx, deg: n.deg, alpha: n.old ? 0.3 : 1, fog: three ? fog(n) : 1 }; }),
          labels: placed.filter((b) => b.n && b.n.lab > 0.5).map((b) => ({ id: b.n.id, x: b.x, y: b.y, w: b.w, h: b.h, text: b.text, font: b.big ? FONT_BIG : FONT })),
          clusters: placed.filter((b) => b.cluster).map((b) => b.text),
          clusterBoxes: placed.filter((b) => b.cluster).map((b) => ({ x: b.x, y: b.y, w: b.w, h: b.h, text: b.text, alpha: b.alpha })),
          links: links.map((l) => [l.s.id, l.t.id]),
        };
      },
      dimmed(id) {             // the alpha a node is drawn with now (hover/filter/old)
        const n = byId.get(id);
        if (!n) return null;
        let a = n.old ? 0.3 : 1;
        if (matches && !matches.has(n)) a *= 0.15;
        const set = hoverSet || lastHoverSet;
        if (set && hoverT > 0 && !set.has(n)) a *= 1 - 0.88 * hoverT;
        return a;
      },
    };
    container.ngraph = api;           // tests and the side panel reach the instance here
    return { graph: api, layoutMs };
  }

  // highlight nodes whose label contains q; returns match count
  function highlight(graph, q) { return graph.highlight(q); }

  return { mount, filterData, highlight, GREY, DEFAULT_FORCES, DEFAULT_DISPLAY };
})();
