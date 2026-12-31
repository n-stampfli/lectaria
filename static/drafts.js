// Unsent work kept in this browser (localStorage), shared by the note editor and the canvas.
// All tabs see the same storage, so every draft says which tab wrote it ("by"): a tab only
// overwrites or deletes a draft it wrote or restored itself. Where another tab's draft is in the
// place, it writes beside it (key + SEP + tab) and both are kept and listed.
"use strict";
window.NotesDrafts = (() => {
  const TAB = Date.now().toString(36) + "-" + Math.random().toString(36).slice(2, 8);
  const SEP = "\u0001";
  const parse = (raw) => { try { const d = JSON.parse(raw); return d && typeof d === "object" ? d : null; } catch { return null; } };
  // every draft of one file ("draft:<space>:<path>"), newest first
  function all(base) {
    try {
      return Object.keys(localStorage).filter((k) => k === base || k.startsWith(base + SEP))
        .map((key) => ({ key, d: parse(localStorage.getItem(key)) })).filter((e) => e.d)
        .sort((a, b) => (b.d.t || 0) - (a.d.t || 0));
    } catch { return []; }          // private mode
  }
  const own = (base) => all(base).filter((e) => e.d.by === TAB);
  const put = (key, d) => localStorage.setItem(key, JSON.stringify({ ...d, by: TAB }));
  return {
    // a save is confirmed by the new hash in the answer; a bare 200 can be a login page
    saved: (status, data) => status === 200 && !!data && typeof data.hash === "string",
    // an upload is stored only when the answer names the file and its hash or size
    stored: (status, data) => status === 200 && !!data && typeof data.path === "string" && !!data.path
      && (typeof data.sha === "string" || typeof data.size === "number"),
    mine: (base) => (own(base)[0] || {}).d || null,
    // throws when the browser cannot keep it (full, private mode)
    write(base, d) {
      const mine = own(base)[0];
      put(mine ? mine.key : localStorage.getItem(base) === null ? base : base + SEP + TAB, d);
    },
    drop(base) { try { for (const e of own(base)) localStorage.removeItem(e.key); } catch { /* */ } },
    // on opening a file: this tab's draft, else the newest one, which is then this tab's
    restore(base) {
      const e = own(base)[0] || all(base)[0];
      if (!e) return null;
      try { put(e.key, e.d); } catch { /* stays as it was */ }
      return e.d;
    },
    // [{key, base, path}] of one kind and space
    list(prefix) {
      try {
        return Object.keys(localStorage).filter((k) => k.startsWith(prefix))
          .map((key) => ({ key, base: key.split(SEP)[0], path: key.split(SEP)[0].slice(prefix.length) }));
      } catch { return []; }
    },
  };
})();
