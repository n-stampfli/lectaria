// Lectaria extras: Review (spaced repetition cards from the
// Begriff notes) and the course index (Begriffe + law articles -> the lectures that mention them).
// Server: src/study.rs. No AI is used anywhere here.
//   #/review[?subject=<name>]   review cards: front = term, back = the note's text; Space shows the
//                               answer, 1-4 = Again / Hard / Good / Easy (SM-2, stored next to the settings)
//   #/courses                   every course (subject) with its Begriff notes
//   #/course/<name>             one course: Begriffe, law articles, lectures with their highlights
"use strict";

let ctx = null, R = null;      // R: the review session while #/review is shown

export function leave() {
  document.removeEventListener("keydown", onKey);
  R = null;
}

const GRADES = [["again", "Again", "1"], ["hard", "Hard", "2"], ["good", "Good", "3"], ["easy", "Easy", "4"]];
const Q = { again: 1, hard: 3, good: 4, easy: 5 };
// the next interval in days (same SM-2 as study.rs sm2, only to label the buttons)
function nextDays(state, grade) {
  const q = Q[grade], s = state || {};
  let n = s.n || 0, iv = s.iv || 0;
  const ef = s.ef || 2.5;
  if (q < 3) return 0;
  n += 1;
  return n === 1 ? 1 : n === 2 ? 6 : Math.max(1, Math.round(iv * ef));
}
const days = (d) => (d === 0 ? "today" : d === 1 ? "1 day" : d < 30 ? d + " days" : d < 365 ? Math.round(d / 30) + " mo" : (d / 365).toFixed(1) + " y");
const courseHref = (name) => "#/course/" + encodeURIComponent(name);
const reviewHref = (name) => "#/review" + (name ? "?subject=" + encodeURIComponent(name) : "");

// ---- review -------------------------------------------------------------------------------
export async function showReview(context, subject) {
  ctx = context;
  leave();
  const { view, esc } = ctx;
  ctx.pageStart("Review");
  view.innerHTML = '<h1>Review</h1><p class="empty-state">Loading…</p>';
  let r, cs;
  try {
    [r, cs] = await Promise.all([ctx.api("/api/review" + (subject ? "?subject=" + encodeURIComponent(subject) : "")), ctx.api("/api/courses")]);
  } catch (e) { view.querySelector(".empty-state").textContent = e.message; return; }
  R = { subject, cards: r.cards, i: 0, shown: false, done: 0, writable: r.writable, info: r };
  const opts = cs.courses.filter((c) => c.terms || c.name === subject);
  view.innerHTML = `<div class="rv-head"><h1>Review</h1>
      <label class="rv-course">Course <select id="rv-subject"><option value="">All courses</option>${opts.map((c) =>
        `<option value="${esc(c.name)}"${c.name === subject ? " selected" : ""}>${esc(c.name)} (${c.terms})</option>`).join("")}</select></label>
      ${subject ? `<a class="rv-index" href="${courseHref(subject)}">Course index</a>` : ""}</div>
    <p class="soft rv-counts"></p>
    <div class="rv-card" aria-live="polite"></div>
    <p class="soft rv-help">Cards are your Begriff notes (folders named ${cs.term_folders.map((f) => `<code>${esc(f)}…</code>`).join(", ")}; Settings &gt; Review cards): the name on the front, the note's text on the back.
      <kbd>Space</kbd> shows the answer, <kbd>1</kbd>–<kbd>4</kbd> grade it. The schedule is kept outside your notes; your notes are never changed.</p>`;
  view.querySelector("#rv-subject").onchange = (e) => { location.hash = reviewHref(e.target.value); };
  document.addEventListener("keydown", onKey);
  renderCard();
  view.dataset.ready = "review";
}

function renderCard() {
  const { view, esc } = ctx;
  const box = view.querySelector(".rv-card"), counts = view.querySelector(".rv-counts");
  const left = R.cards.length - R.i, info = R.info;
  counts.textContent = left > 0
    ? `${left} card${left === 1 ? "" : "s"} left today · ${info.due} due, ${info.new_today} new${info.new > info.new_today ? ` (${info.new - info.new_today} more new tomorrow)` : ""}`
    + (info.empty ? ` · ${info.empty} Begriff note${info.empty === 1 ? "" : "s"} without text left out` : "")
    : "";
  view.dataset.left = String(left);
  if (left <= 0) {
    box.innerHTML = `<div class="rv-done"><h2>${R.done ? "Done for today" : info.total ? "Nothing to review now" : "No Begriff notes here yet"}</h2>
      <p class="soft">${R.done ? `${R.done} answer${R.done === 1 ? "" : "s"}. ` : ""}${info.next_due ? "Next card due on " + esc(info.next_due) + "." : ""}
      ${info.total ? "" : "Put a note in a folder named like Begriffe (Settings &gt; Review cards): its name is the front, its text the back."}</p></div>`;
    return;
  }
  const c = R.cards[R.i];
  const isNew = !c.state;
  box.innerHTML = `<div class="rv-meta"><span class="subject" style="--c:${esc(c.color || "#94a3b8")}"><i></i>${esc(c.subject || "No course")}</span>
      ${isNew ? '<span class="chip rv-new">new</span>' : `<span class="soft">seen ${c.state.reviews}×</span>`}</div>
    <div class="rv-front"><h2 class="rv-term">${esc(c.term)}</h2>${c.aliases.length ? `<p class="soft">also: ${c.aliases.map(esc).join(", ")}</p>` : ""}</div>
    <div class="rv-back note" ${R.shown ? "" : "hidden"}>${c.html}<p class="soft rv-src"><a href="${ctx.noteHref(c.path)}">Open the note</a></p></div>
    <div class="rv-actions">${R.shown
      ? (R.writable ? GRADES.map(([g, label, k]) => `<button type="button" class="rv-grade ${g}" data-grade="${g}" title="${label} (${k})">${label}<small>${days(nextDays(c.state, g))}</small></button>`).join("")
        : '<span class="soft">Read-only server: answers are not saved (start with NOTES_APP_WRITE=1).</span> <button type="button" data-next="1">Next</button>')
      : '<button type="button" class="primary rv-show">Show answer <kbd>Space</kbd></button>'}</div>`;
  box.querySelector(".rv-actions").onclick = (e) => {
    const b = e.target.closest("button");
    if (!b) return;
    if (b.classList.contains("rv-show")) show();
    else if (b.dataset.grade) grade(b.dataset.grade);
    else if (b.dataset.next) { R.i++; R.shown = false; renderCard(); }
  };
  view.dataset.shown = R.shown ? "1" : "";
}
function show() { if (R && !R.shown && R.i < R.cards.length) { R.shown = true; renderCard(); } }
async function grade(g) {
  if (!R || !R.shown || R.busy || !R.writable) return;
  const c = R.cards[R.i], me = R;
  R.busy = true;
  const r = await ctx.post("/api/review/grade", { path: c.path, grade: g }).catch(() => ({ status: 0, data: {} }));
  if (R !== me) return;
  R.busy = false;
  if (r.status !== 200) { ctx.toast(r.data.error || "not saved (offline?)", "error"); return; }
  R.done++;
  c.state = r.data.state;
  if (g === "again") R.cards.push(c);         // due again today: once more at the end of this session
  R.i++; R.shown = false;
  ctx.view.dataset.graded = String(R.done);
  renderCard();
}
function onKey(e) {
  if (!R || e.ctrlKey || e.metaKey || e.altKey) return;
  if (/^(INPUT|TEXTAREA|SELECT)$/.test(e.target.tagName) || e.target.isContentEditable) return;
  if ((e.key === " " || e.key === "Enter") && !R.shown) { e.preventDefault(); show(); return; }
  const g = GRADES.find((x) => x[2] === e.key);
  if (g && R.shown) { e.preventDefault(); grade(g[0]); }
}

// ---- courses ----------------------------------------------------------------------------
export async function showCourses(context) {
  ctx = context;
  leave();
  const { view, esc } = ctx;
  ctx.pageStart("Courses");
  view.innerHTML = '<h1>Courses</h1><p class="empty-state">Loading…</p>';
  let r;
  try { r = await ctx.api("/api/courses"); } catch (e) { view.querySelector(".empty-state").textContent = e.message; return; }
  view.innerHTML = `<h1>Courses</h1><p class="soft">Each course (Settings &gt; Subjects) with its Begriffe, the law articles its lectures cite and the lectures that mention them.</p>`
    + (r.courses.length ? `<table class="list courses"><thead><tr><th>Course</th><th>Semester</th><th>Begriffe</th><th></th></tr></thead><tbody>${r.courses.map((c) =>
      `<tr class="${c.current ? "cur" : "old"}"><td><a href="${courseHref(c.name)}"><span class="subject" style="--c:${esc(c.color || "#94a3b8")}"><i></i>${esc(c.name)}</span></a></td>
        <td>${esc(c.semester || "")}</td><td>${c.terms}</td><td>${c.terms ? `<a href="${reviewHref(c.name)}">Review</a>` : ""}</td></tr>`).join("")}</tbody></table>`
      : '<p class="empty-state">No subjects yet: add them in <a href="#/settings">Settings</a>.</p>');
  view.dataset.ready = "courses";
}

export async function showCourse(context, name) {
  ctx = context;
  leave();
  const { view, esc } = ctx;
  ctx.pageStart(name);
  view.innerHTML = `<h1>${esc(name)}</h1><p class="empty-state">Loading…</p>`;
  let r;
  try { r = await ctx.api("/api/course?subject=" + encodeURIComponent(name)); } catch (e) { view.querySelector(".empty-state").textContent = e.message; return; }
  const lecLink = (l) => `<a href="${ctx.noteHref(l.open)}" title="${esc(l.open)} · found in: ${esc(l.where.join(", "))}">${esc(l.label)}</a>`
    + `<small class="where">${esc(l.where.map((w) => (w === "link" ? "linked" : w)).join(", "))}</small>`;
  const lecs = (ls) => (ls.length ? `<ul class="ci-lecs">${ls.map((l) => `<li>${lecLink(l)}</li>`).join("")}</ul>` : '<span class="soft">not mentioned in a lecture yet</span>');
  const byLaw = new Map();
  for (const a of r.laws) { if (!byLaw.has(a.law)) byLaw.set(a.law, []); byLaw.get(a.law).push(a); }
  const hlCount = r.lectures.reduce((n, l) => n + l.highlights.length, 0);
  view.innerHTML = `<div class="ci-head"><h1><span class="subject big" style="--c:${esc(r.color || "#94a3b8")}"><i></i></span>${esc(r.subject)}</h1>
      <p class="soft">${r.semester ? esc(r.semester) + " · " : ""}${r.terms.length} Begriffe · ${r.laws.length} law articles · ${r.lectures.length} lectures${hlCount ? ` · ${hlCount} highlights` : ""}
        · <a href="#/courses">All courses</a></p>
      ${r.terms.length ? `<p><a class="btn primary" href="${reviewHref(r.subject)}">Review this course</a></p>` : ""}</div>
    <nav class="ci-toc"><a href="#ci-terms" data-jump="ci-terms">Begriffe</a> <a href="#ci-laws" data-jump="ci-laws">Law articles</a> <a href="#ci-lectures" data-jump="ci-lectures">Lectures</a></nav>
    <h2 id="ci-terms">Begriffe</h2>
    ${r.terms.length ? `<table class="list ci-terms"><thead><tr><th>Begriff</th><th>Mentioned in</th></tr></thead><tbody>${r.terms.map((t) =>
      `<tr><td><a href="${ctx.noteHref(t.path)}" title="${esc(t.path)}">${esc(t.term)}</a>${t.aliases.length ? `<small class="soft"> (${t.aliases.map(esc).join(", ")})</small>` : ""}</td><td>${lecs(t.lectures)}</td></tr>`).join("")}</tbody></table>`
      : `<p class="empty-state">No Begriff notes in this course yet: notes in a folder whose name starts with ${r.term_folders.map((f) => `<code>${esc(f)}</code>`).join(" or ")} (Settings &gt; Review cards).</p>`}
    <h2 id="ci-laws">Law articles</h2>
    ${r.laws.length ? [...byLaw].map(([law, arts]) => `<h3 class="ci-law">${esc(law)}</h3><table class="list ci-arts"><tbody>${arts.map((a) =>
      `<tr><td>${esc(a.ref)}</td><td>${lecs(a.lectures)}</td></tr>`).join("")}</tbody></table>`).join("")
      : '<p class="empty-state">No law articles (like <code>Art. 41 OR</code>) in this course\'s lectures, boxes or slides yet.</p>'}
    <h2 id="ci-lectures">Lectures</h2>
    ${r.lectures.length ? `<ul class="ci-lectures">${r.lectures.map((l) => `<li><a href="${ctx.noteHref(l.open)}" title="${esc(l.open)}">${esc(l.label)}</a>
        <small class="soft">${l.terms} Begriffe · ${l.laws} articles${l.highlights.length ? ` · ${l.highlights.length} highlights` : ""}</small>
        ${l.highlights.length ? `<ul class="ci-hl">${l.highlights.map((h) => `<li><a href="${ctx.noteHref(l.open)}?box=${encodeURIComponent(h.slide)}"><span class="cv-tag">Slide ${h.page}</span></a> <mark>${esc(h.t || "(no text known for this slide)")}</mark></li>`).join("")}</ul>` : ""}</li>`).join("")}</ul>`
      : '<p class="empty-state">No lectures in this course yet.</p>'}`;
  view.onclick = (e) => {
    const a = e.target.closest("a[data-jump]");
    if (!a) return;
    e.preventDefault();
    const t = document.getElementById(a.dataset.jump);
    if (t) t.scrollIntoView({ block: "start" });
  };
  view.dataset.ready = "course";
}
