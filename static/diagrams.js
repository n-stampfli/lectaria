// Diagram templates and Mermaid error helpers (milestone 3). Plain script: window.NotesDiagrams.
// Templates are plain Mermaid (Obsidian renders the same ```mermaid blocks), with
// German example content (law examples; change them to your subject).
"use strict";
window.NotesDiagrams = (() => {
  const templates = [
    { id: "flowchart", name: "Flowchart", hint: "steps and decisions, left to right",
      code: "flowchart LR\n  A[Sachverhalt] --> B{Anspruch?}\n  B -->|ja| C[Rechtsfolge]\n  B -->|nein| D[Kein Anspruch]" },
    { id: "schema", name: "Prüfungsschema", hint: "top-down checklist",
      // no "1. …" labels: Mermaid reads them as Markdown lists ("Unsupported markdown: list")
      code: "flowchart TD\n  T[Tatbestand] --> R[Rechtswidrigkeit]\n  R --> S[Schuld]\n  S --> E([Strafbar])\n" +
            "  T -.->|nicht erfüllt| X([Nicht strafbar])\n  R -.->|Rechtfertigung| X\n  S -.->|Schuldausschluss| X" },
    { id: "decision", name: "Decision tree", hint: "yes/no questions",
      code: "flowchart TD\n  Q1{Vertrag geschlossen?} -->|ja| Q2{Form eingehalten?}\n  Q1 -->|nein| N1([kein Anspruch])\n" +
            "  Q2 -->|ja| Y([Anspruch entstanden])\n  Q2 -->|nein| N2([nichtig, Art. 11 OR])" },
    { id: "sequence", name: "Sequence", hint: "who does what, in order",
      code: "sequenceDiagram\n  participant K as Käufer\n  participant V as Verkäufer\n  K->>V: Angebot\n  V-->>K: Annahme\n  Note over K,V: Vertrag geschlossen" },
    { id: "mindmap", name: "Mindmap", hint: "a topic and its parts",
      code: "mindmap\n  root((Notwehr))\n    Notwehrlage\n      Angriff\n      gegenwärtig\n      rechtswidrig\n    Notwehrhandlung\n      erforderlich\n      angemessen\n    Abwehrwille" },
    { id: "timeline", name: "Timeline", hint: "events over time",
      code: "timeline\n  title Verfahren\n  Januar : Klage eingereicht\n  März : Verhandlung\n  Juni : Urteil" },
    { id: "state", name: "States", hint: "stages something goes through",
      code: "stateDiagram-v2\n  [*] --> Entwurf\n  Entwurf --> Vernehmlassung\n  Vernehmlassung --> Parlament\n  Parlament --> Referendum\n  Referendum --> [*]" },
  ];

  // 1-based line inside the diagram, or null if Mermaid does not say
  function errorLine(e) {
    if (e && e.hash && e.hash.loc && e.hash.loc.first_line) return e.hash.loc.first_line;
    const m = /line[: ]+(\d+)/i.exec(String((e && e.message) || e));
    return m ? +m[1] : null;
  }
  // short readable message (Mermaid adds a source excerpt and a caret line)
  function errorText(e) {
    // Mermaid's "Parse error on line 3:" counts inside the diagram; we show the note's line instead
    const lines = String((e && e.message) || e).replace(/^Parse error on line \d+:\s*/i, "").split("\n").map((l) => l.trim())
      .filter((l) => l && !/^-*\^$/.test(l) && !l.startsWith("..."));
    return lines.slice(0, 2).join(" — ").slice(0, 300);
  }
  return { templates, errorLine, errorText };
})();
