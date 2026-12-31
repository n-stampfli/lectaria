// Markdown editor (milestone 2): CodeMirror 6 from static/vendor/cm (plain ES modules,
// no bundler). Loaded on demand by app.js: import("/static/editor.js").
import { EditorState, StateEffect, StateField } from "./vendor/cm/state.js";
import { EditorView, Decoration, keymap, drawSelection, highlightActiveLine, placeholder } from "./vendor/cm/view.js";
import { defaultKeymap, history, historyKeymap, indentWithTab } from "./vendor/cm/commands.js";
import { Language, defineLanguageFacet, syntaxHighlighting, defaultHighlightStyle, HighlightStyle } from "./vendor/cm/language.js";
import { tags } from "./vendor/cm/lezer-highlight.js";
import { parser as mdParser, GFM } from "./vendor/cm/lezer-markdown.js";
import { autocompletion, completionKeymap, closeBrackets, closeBracketsKeymap } from "./vendor/cm/autocomplete.js";
import { searchKeymap, highlightSelectionMatches } from "./vendor/cm/search.js";

// Markdown (CommonMark + GFM tables/strikethrough/task lists) without @codemirror/lang-markdown,
// which would pull in the HTML/CSS/JS languages.
const mdData = defineLanguageFacet({ commentTokens: { block: { open: "<!--", close: "-->" } } });
const markdown = new Language(mdData, mdParser.configure([GFM]), [], "markdown");

const headings = HighlightStyle.define([
  { tag: tags.heading1, fontSize: "1.45em", fontWeight: "700" },
  { tag: tags.heading2, fontSize: "1.25em", fontWeight: "700" },
  { tag: tags.heading3, fontSize: "1.1em", fontWeight: "700" },
  { tag: [tags.heading4, tags.heading5, tags.heading6], fontWeight: "700" },
  { tag: tags.strong, fontWeight: "700" },
  { tag: tags.emphasis, fontStyle: "italic" },
  { tag: tags.strikethrough, textDecoration: "line-through" },
  { tag: tags.monospace, fontFamily: "ui-monospace, monospace", fontSize: "0.92em" },
  { tag: [tags.processingInstruction, tags.meta], color: "var(--fg-soft)" },
  { tag: tags.link, color: "var(--accent)" },
  { tag: tags.url, color: "var(--fg-soft)" },
]);

const theme = EditorView.theme({
  "&": { fontSize: "16px", backgroundColor: "var(--bg)", color: "var(--fg)", height: "100%" },
  ".cm-scroller": { fontFamily: "inherit", lineHeight: "1.6" },
  ".cm-content": { padding: "12px 0 40vh", caretColor: "var(--fg)" },
  ".cm-line": { padding: "0 2px" },
  "&.cm-focused": { outline: "none" },
  ".cm-activeLine": { backgroundColor: "var(--bg-soft)" },
  "&.cm-focused .cm-selectionBackground, .cm-selectionBackground, ::selection": { backgroundColor: "var(--accent-soft)" },
  ".cm-cursor": { borderLeftColor: "var(--fg)" },
  ".cm-tooltip": { backgroundColor: "var(--bg)", border: "1px solid var(--border)", borderRadius: "8px" },
  ".cm-tooltip-autocomplete ul li[aria-selected]": { backgroundColor: "var(--accent-soft)", color: "var(--fg)" },
  ".cm-completionDetail": { color: "var(--fg-soft)", fontStyle: "normal", marginLeft: "1em" },
  ".cm-panels": { backgroundColor: "var(--bg-soft)", color: "var(--fg)" },
});

// [[ wikilink completion over the vault's note names. Ambiguous names get the folder path,
// the way Obsidian writes them; "]]" is added unless already there.
function wikilinkSource(getNotes) {
  return (context) => {
    const m = context.matchBefore(/!?\[\[[^\]\[\n|#]*$/);
    if (!m) return null;
    const start = m.from + m.text.indexOf("[[") + 2;
    const notes = getNotes();
    const byName = new Map();
    for (const p of notes) {
      const name = p.split("/").pop().replace(/\.excalidraw\.md$/i, ".excalidraw").replace(/\.md$/i, "");
      byName.set(name.toLowerCase(), (byName.get(name.toLowerCase()) || 0) + 1);
    }
    const options = notes.map((p) => {
      const name = p.split("/").pop().replace(/\.excalidraw\.md$/i, ".excalidraw").replace(/\.md$/i, "");
      const target = byName.get(name.toLowerCase()) > 1 ? p.replace(/\.md$/i, "") : name;
      const folder = p.includes("/") ? p.slice(0, p.lastIndexOf("/")) : "";
      return {
        label: name, detail: folder, type: "text",
        apply: (view, _c, from, to) => {
          const close = view.state.sliceDoc(to, to + 2) === "]]" ? "" : "]]";
          view.dispatch({ changes: { from, to, insert: target + close }, selection: { anchor: from + target.length + close.length } });
        },
      };
    });
    return { from: start, options, validFor: /^[^\]\[\n|#]*$/ };
  };
}

// Diagram errors (M3): whole-line marks with the message as tooltip.
const setErrorsEffect = StateEffect.define();
const errorField = StateField.define({
  create: () => Decoration.none,
  update(deco, tr) {
    deco = deco.map(tr.changes);
    for (const e of tr.effects) if (e.is(setErrorsEffect)) deco = e.value;
    return deco;
  },
  provide: (f) => EditorView.decorations.from(f),
});

/**
 * createEditor(parent, {text, getNotes, onSave, onExit, onChange, onCursor, onFiles, keys}) -> handle
 * handle: getText(), setText(t), replaceText(t), format(kind), isDirty(), markClean(), focus(), destroy(), view,
 *         setErrors([{line, message}]) (0-based doc lines), insertBlock(text), gotoLine(line0)
 * keys: extra [{key, run}] bindings (e.g. preview toggle, template menu)
 */
// ---- writing fast in a lecture: lists continue on Enter, Ctrl+B / Ctrl+I, and
// format(kind) for the format bar (headings, bold, italic, list, task, link). Own code: no
// @codemirror/lang-markdown (it would pull in HTML/CSS/JS languages).
const LIST = /^(\s*)(?:([-*+])|(\d+)([.)]))(\s+)(\[[ xX]\]\s+)?/;
const QUOTE = /^(\s*>\s?)/;
function continueList(view) {
  const st = view.state, sel = st.selection.main;
  if (!sel.empty) return false;
  const line = st.doc.lineAt(sel.head);
  const m = LIST.exec(line.text) || QUOTE.exec(line.text);
  if (!m || sel.head < line.from + m[0].length) return false;
  if (line.text.slice(m[0].length).trim() === "" && sel.head === line.to) {
    // an empty item: the list ends here (marker removed)
    view.dispatch({ changes: { from: line.from, to: line.to, insert: "" }, selection: { anchor: line.from } });
    return true;
  }
  let marker;
  if (m[0].trimStart().startsWith(">")) marker = m[1];
  else marker = m[1] + (m[2] ? m[2] : (+m[3] + 1) + m[4]) + m[5] + (m[6] ? "[ ] " : "");
  view.dispatch({ changes: { from: sel.head, insert: "\n" + marker }, selection: { anchor: sel.head + 1 + marker.length }, scrollIntoView: true });
  return true;
}
function wrap(view, mark) {
  const st = view.state, sel = st.selection.main, n = mark.length;
  const before = st.sliceDoc(sel.from - n, sel.from), after = st.sliceDoc(sel.to, sel.to + n);
  if (before === mark && after === mark && !(mark === "*" && (st.sliceDoc(sel.from - 2, sel.from) === "**"))) {
    view.dispatch({ changes: [{ from: sel.from - n, to: sel.from, insert: "" }, { from: sel.to, to: sel.to + n, insert: "" }],
      selection: { anchor: sel.from - n, head: sel.to - n } });
  } else {
    view.dispatch({ changes: [{ from: sel.from, insert: mark }, { from: sel.to, insert: mark }],
      selection: { anchor: sel.from + n, head: sel.to + n } });
  }
  view.focus();
  return true;
}
function linePrefix(view, make) {
  const st = view.state, line = st.doc.lineAt(st.selection.main.head);
  const next = make(line.text);
  if (next === line.text) return true;
  const delta = next.length - line.text.length;
  view.dispatch({ changes: { from: line.from, to: line.to, insert: next },
    selection: { anchor: Math.max(line.from, st.selection.main.head + delta) } });
  view.focus();
  return true;
}
function format(view, kind) {
  const strip = (t) => t.replace(/^(\s*)(#{1,6}\s+|[-*+]\s+\[[ xX]\]\s+|[-*+]\s+|\d+[.)]\s+)/, "$1");
  if (kind === "bold") return wrap(view, "**");
  if (kind === "italic") return wrap(view, "*");
  if (/^h[1-6]$/.test(kind)) {
    const h = "#".repeat(+kind[1]) + " ";
    return linePrefix(view, (t) => (t.startsWith(h) ? t.slice(h.length) : h + strip(t).trimStart()));
  }
  if (kind === "list") return linePrefix(view, (t) => (/^\s*[-*+]\s+(?!\[)/.test(t) ? strip(t) : t.replace(/^(\s*)/, "$1- ").replace(/^(\s*)- (#{1,6}\s+|[-*+]\s+\[[ xX]\]\s+|\d+[.)]\s+)/, "$1- ")));
  if (kind === "task") return linePrefix(view, (t) => (/^\s*[-*+]\s+\[[ xX]\]\s+/.test(t) ? strip(t) : t.replace(/^(\s*)(?:[-*+]\s+|\d+[.)]\s+|#{1,6}\s+)?/, "$1- [ ] ")));
  if (kind === "link") {
    const sel = view.state.selection.main, text = view.state.sliceDoc(sel.from, sel.to);
    view.dispatch({ changes: { from: sel.from, to: sel.to, insert: "[[" + text + "]]" }, selection: { anchor: sel.from + 2 + text.length } });
    view.focus();
    return true;
  }
  return false;
}

export function createEditor(parent, opts) {
  let clean = opts.text;
  const saveKey = { key: "Mod-s", preventDefault: true, run: () => { opts.onSave && opts.onSave(); return true; } };
  const exitKey = { key: "Escape", run: () => { opts.onExit && opts.onExit(); return true; } };
  const writeKeys = [{ key: "Enter", run: continueList }, { key: "Mod-b", preventDefault: true, run: (v) => wrap(v, "**") },
    { key: "Mod-i", preventDefault: true, run: (v) => wrap(v, "*") }];
  const view = new EditorView({
    parent,
    state: EditorState.create({
      doc: opts.text,
      extensions: [
        history(), drawSelection(), highlightActiveLine(), highlightSelectionMatches(), closeBrackets(),
        EditorView.lineWrapping, theme, markdown,
        syntaxHighlighting(headings), syntaxHighlighting(defaultHighlightStyle, { fallback: true }),
        autocompletion({ override: [wikilinkSource(opts.getNotes || (() => []))], icons: false }),
        placeholder("Write…  [[ links a note, Ctrl+B bold, Esc closes (it saves by itself)"),
        errorField,
        EditorView.theme({ ".cm-diagram-error": { backgroundColor: "rgba(220, 38, 38, .14)", textDecoration: "underline wavy #dc2626" } }),
        keymap.of([saveKey, ...(opts.keys || []), ...closeBracketsKeymap, ...completionKeymap, ...writeKeys, exitKey, ...searchKeymap,
          ...historyKeymap, indentWithTab, ...defaultKeymap]),
        // M4: pasted/dropped files (PDF, images) go to opts.onFiles; text paste stays normal
        EditorView.domEventHandlers({
          paste(e) {
            const files = [...((e.clipboardData && e.clipboardData.files) || [])];
            if (!files.length || !opts.onFiles) return false;
            e.preventDefault();
            opts.onFiles(files);
            return true;
          },
          drop(e, v) {
            const files = [...((e.dataTransfer && e.dataTransfer.files) || [])];
            if (!files.length || !opts.onFiles) return false;
            e.preventDefault();
            const pos = v.posAtCoords({ x: e.clientX, y: e.clientY });
            if (pos !== null) v.dispatch({ selection: { anchor: pos } });
            opts.onFiles(files);
            return true;
          },
        }),
        EditorView.updateListener.of((u) => {
          if (u.docChanged && opts.onChange) opts.onChange();
          if ((u.selectionSet || u.docChanged) && opts.onCursor) opts.onCursor(u.state.doc.lineAt(u.state.selection.main.head).number - 1);
        }),
      ],
    }),
  });
  return {
    view,
    getText: () => view.state.doc.toString(),
    setText: (t) => { view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: t } }); },
    // only the part that differs (common start and end kept), so the cursor and scroll stay where
    // they are when the other device's text comes in
    format: (kind) => format(view, kind),
    replaceText: (t) => {
      const cur = view.state.doc.toString();
      if (cur === t) return;
      let a = 0;
      const max = Math.min(cur.length, t.length);
      while (a < max && cur.charCodeAt(a) === t.charCodeAt(a)) a++;
      let b = 0;
      while (b < max - a && cur.charCodeAt(cur.length - 1 - b) === t.charCodeAt(t.length - 1 - b)) b++;
      view.dispatch({ changes: { from: a, to: cur.length - b, insert: t.slice(a, t.length - b) } });
    },
    isDirty: () => view.state.doc.toString() !== clean,
    markClean: () => { clean = view.state.doc.toString(); },
    focus: () => view.focus(),
    destroy: () => view.destroy(),
    setErrors(errors) {
      const doc = view.state.doc;
      const marks = errors.filter((e) => e.line >= 0 && e.line < doc.lines)
        .sort((a, b) => a.line - b.line)
        .map((e) => Decoration.line({ class: "cm-diagram-error", attributes: { title: e.message } }).range(doc.line(e.line + 1).from));
      view.dispatch({ effects: setErrorsEffect.of(Decoration.set(marks, true)) });
    },
    // insert a block on its own lines at the cursor; cursor goes to the block's first content line
    insertBlock(text) {
      const { state } = view;
      const pos = state.selection.main.head;
      const line = state.doc.lineAt(pos);
      const atEmpty = line.text.trim() === "";
      const from = atEmpty ? line.from : line.to;
      const before = atEmpty ? (line.number > 1 && state.doc.line(line.number - 1).text.trim() !== "" ? "\n" : "")
        : "\n\n";
      const insert = before + text + "\n";
      view.dispatch({ changes: { from, to: atEmpty ? line.to : from, insert },
        selection: { anchor: from + before.length + text.indexOf("\n") + 1 }, scrollIntoView: true });
      view.focus();
    },
    gotoLine(line0) {
      const l = view.state.doc.line(Math.min(Math.max(line0 + 1, 1), view.state.doc.lines));
      view.dispatch({ selection: { anchor: l.from }, scrollIntoView: true });
      view.focus();
    },
  };
}
