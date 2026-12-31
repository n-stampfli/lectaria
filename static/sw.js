// Lectaria (notes-app) service worker (M7): offline-tolerant reading.
// Network first, always: online you see exactly what is on disk (Obsidian/Syncthing
// changes included). Only when the server cannot be reached (offline, VPN down, login
// expired) the last copy this browser saw is used, marked with X-Offline so the page
// can say so. Nothing is ever written while offline: POST/PUT are not touched.
// Copies of notes and pictures expire 30 days after they were last fetched: an
// old one is not served, and is deleted when found and whenever the app is opened. Unsaved
// drafts are not in these caches (localStorage, drafts.js) and never expire.
"use strict";
const VERSION = "lectaria-2";
const SHELL_CACHE = "notes-shell-" + VERSION;
const DATA_CACHE = "notes-data-v1";    // API answers (JSON), last 400
const FILE_CACHE = "notes-files-v1";   // images of opened notes, last 300, each < 8 MB
const SHELL = ["/", "/static/app.css", "/static/app.js", "/static/drafts.js", "/static/graph.js", "/static/diagrams.js",
  "/static/vendor/mermaid.min.js?v=11.17.2", "/static/manifest.webmanifest",
  "/static/icon.svg", "/static/icon-dark.svg", "/static/favicon.svg", "/static/icon-32.png", "/static/icon-192.png"];
const API = new Set(["/api/tree", "/api/note", "/api/graph", "/api/settings", "/api/tags", "/api/tag",
  "/api/semesters", "/api/new", "/api/search", "/api/ai/log", "/api/drawing", "/api/annotation"]);
const LIMIT = { [DATA_CACHE]: 400, [FILE_CACHE]: 300 };
const MAX_FILE = 8 * 1024 * 1024;
const MAX_AGE = 30 * 86400000;
const expired = (res) => !(Date.now() - Date.parse(res.headers.get("X-Cached-At") || "") <= MAX_AGE);

async function sweep() {
  for (const name of [DATA_CACHE, FILE_CACHE]) {
    const cache = await caches.open(name);
    for (const k of await cache.keys()) {
      const hit = await cache.match(k);
      if (hit && expired(hit)) await cache.delete(k);
    }
  }
}

self.addEventListener("install", (event) => {
  event.waitUntil((async () => {
    // one by one: a missing optional file must not stop the rest
    await Promise.all(SHELL.map((u) => fetch(u, { cache: "no-cache" })
      .then((r) => (r.ok ? store(SHELL_CACHE, u, r) : null)).catch(() => null)));
    await self.skipWaiting();
  })());
});

self.addEventListener("activate", (event) => {
  event.waitUntil((async () => {
    const keep = new Set([SHELL_CACHE, DATA_CACHE, FILE_CACHE]);
    for (const k of await caches.keys()) if (!keep.has(k)) await caches.delete(k);
    await sweep();
    await self.clients.claim();
  })());
});

async function store(cacheName, key, res) {
  const cache = await caches.open(cacheName);
  // keep a decoded copy with the time it was saved (gzip headers no longer apply)
  const headers = new Headers(res.headers);
  headers.delete("Content-Encoding");
  headers.delete("Content-Length");
  headers.set("X-Cached-At", new Date().toISOString());
  const body = await res.arrayBuffer();
  await cache.delete(key);  // re-insert: the newest entries are kept when trimming
  await cache.put(key, new Response(body, { status: res.status, statusText: res.statusText, headers }));
  const limit = LIMIT[cacheName];
  if (limit) {
    const keys = await cache.keys();
    for (const k of keys.slice(0, Math.max(0, keys.length - limit))) await cache.delete(k);
  }
}
function offlineCopy(hit) {
  const headers = new Headers(hit.headers);
  headers.set("X-Offline", "1");
  return new Response(hit.body, { status: hit.status, statusText: hit.statusText, headers });
}

async function networkFirst(request, cacheName, key, keepIf) {
  try {
    const res = await fetch(request);
    if (res.ok && res.type === "basic" && keepIf(res)) {
      const copy = res.clone();
      store(cacheName, key, copy).catch(() => {});
    }
    return res;
  } catch (e) {
    const cache = await caches.open(cacheName);
    const hit = await cache.match(key);
    if (hit && cacheName !== SHELL_CACHE && expired(hit)) await cache.delete(key);   // the app itself stays
    else if (hit) return offlineCopy(hit);
    if (cacheName === DATA_CACHE) {
      return new Response(JSON.stringify({ error: "offline: not available without the server (not opened on this device in the last 30 days)" }),
        { status: 503, headers: { "Content-Type": "application/json", "X-Offline": "1" } });
    }
    return Response.error();
  }
}

self.addEventListener("fetch", (event) => {
  const req = event.request;
  if (req.method !== "GET") return;
  const url = new URL(req.url);
  if (url.origin !== self.location.origin) return;
  if (req.mode === "navigate") {
    event.waitUntil(sweep().catch(() => {}));
    event.respondWith(networkFirst(req, SHELL_CACHE, "/", () => url.pathname === "/" || url.pathname === "/index.html"));
  } else if (url.pathname.startsWith("/static/")) {
    event.respondWith(networkFirst(req, SHELL_CACHE, url.pathname + url.search, () => true));
  } else if (API.has(url.pathname)) {
    event.respondWith(networkFirst(req, DATA_CACHE, url.pathname + url.search,
      (r) => (r.headers.get("Content-Type") || "").startsWith("application/json")));
  } else if (url.pathname === "/api/file" && !req.headers.has("Range")) {
    event.respondWith(networkFirst(req, FILE_CACHE, url.pathname + url.search, (r) => {
      const t = r.headers.get("Content-Type") || "";
      return t.startsWith("image/") && Number(r.headers.get("Content-Length") || MAX_FILE) < MAX_FILE;
    }));
  }
});
