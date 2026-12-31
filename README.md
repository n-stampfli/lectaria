# Lectaria

Lectaria is a web app for lecture notes: your slides with your own text and drawings beside them, over a folder of Markdown files.

![A slide canvas with notes beside each slide](docs/screenshot.png)

The folder can be an [Obsidian](https://obsidian.md) vault. The Markdown files stay the source of truth, so Obsidian and file sync tools can keep working on the same folder. Lectaria is not affiliated with Obsidian.

It is a web app you start yourself and open in a browser. There is no desktop installer here.

## What it does

- Paste or drop a PDF of slides: every page becomes a picture in the note.
- Open a note with slides as a canvas (an Obsidian `.canvas` file): text and picture boxes beside and on the slides, pen drawing and highlighting.
- Markdown notes with `[[wikilinks]]`, backlinks, tags, callouts, task lists and Mermaid diagrams.
- A graph of all notes (2D and 3D), full-text search, subjects and semesters.
- Review cards with spaced repetition, built from notes you write about single terms.
- **Reads the text on your slides (OCR)**, so search finds words that are only in a picture. Slides with real text need poppler-utils; slides that are only pictures or scans are read with tesseract (German and English).
- Works without any AI. That is the default. If you want one, plug in your own on the Settings page: a local model server (Ollama, LM Studio) or any OpenAI-compatible API.
- A stdio MCP server (`lectaria mcp`) so an AI tool of your choice can read, and if you allow it write, your notes.

![A note with a callout, a Mermaid diagram, its local graph and backlinks](docs/note.png)

## Install and start

You need Linux, [Rust](https://rustup.rs) 1.100.1 or newer, a C compiler (for the `ring` crate), GNU coreutils and the time zone data (`tzdata`); an AI server reached over HTTPS also needs `ca-certificates`. The browser libraries are already in `static/vendor/`, so no Node or Python is needed to run it.

```sh
# Debian or Ubuntu: what it needs (curl is for installing Rust)
sudo apt install build-essential git curl coreutils tzdata ca-certificates

# optional: slide text, OCR and diagram detection
sudo apt install poppler-utils tesseract-ocr tesseract-ocr-eng tesseract-ocr-deu

git clone https://github.com/n-stampfli/lectaria.git
cd lectaria
cargo build --release
VAULT_DIR=example-vault ./target/release/lectaria
```

Open <http://127.0.0.1:8765/>. `example-vault/` holds a few invented notes. Start the program from the repository folder: it looks for `static/`, `config/` and `scripts/vendor.lock` there.

The program runs in the foreground; stop it with Ctrl+C. It starts read-only. To edit, stop it and start it again with `NOTES_APP_WRITE=1`:

```sh
cp -r example-vault /tmp/try-vault
VAULT_DIR=/tmp/try-vault NOTES_APP_WRITE=1 ./target/release/lectaria
```

**Before you point it at your own notes, make a backup**, especially with editing on.

**There is no login.** Lectaria listens on `127.0.0.1` only. If you make it reachable from other machines, put it behind a proxy that asks for a password, and add the proxy's host name to `NOTES_APP_ALLOWED_HOSTS`.

Lectaria keeps its own data under its older name `notes-app`: `~/.config/notes-app`, `~/.cache/notes-app` and `.notes-app` in your notes folder.

Settings are environment variables, all listed in [.env.example](.env.example). Subjects and semesters are edited on the Settings page; until the first save, `config/settings.example.json` is used.

A `Dockerfile` is included (`docker build -t lectaria .`). It has not been built in this form.

### Using it from an AI tool (optional)

`lectaria mcp` speaks MCP on stdin and stdout and uses the same environment variables. Start it from the repository folder. It reads only, unless `NOTES_APP_WRITE=1` is set; then it can create, append to and replace notes, but not delete or rename them. Changes are logged with a diff.

## Tests

```sh
cargo test
```

This runs a small set of unit tests and one test that starts the program on a copy of `example-vault/`. They cover only a small part of the program.

## Limits and what was not tested

- Linux only.
- Lectaria is a rewrite in Rust of an earlier program. Most of its testing was a comparison with that program on generated data; those tests are not part of this repository.
- Treat it as a beta: use it on your own notes only with a backup.
- The browser pages have no automated tests here. For this version, only opening a note and a slide canvas (made from the demo slides) was looked at in a browser; PDF paste, drawing, editing and the rest of the list above were not tried again.
- AI providers were tested with stand-in answers, not against live services.
- Phone screens: meant for reading; editing is built for a desktop.
- Some defaults are German: new lecture notes are named `Vorlesung <date>`, the diagram templates contain German law examples, and OCR reads German and English only.
- "Claude via claude-runner" in the AI settings only works if you run that separate service yourself.

## Licence and credits

MIT for Lectaria's own code, see [LICENSE](LICENSE). Bundled libraries and fonts (Mermaid, CodeMirror, PDF.js, React, Excalidraw and its fonts, Sora, Noto and others) and the Rust crates keep their own licences: see [THIRD-PARTY.md](THIRD-PARTY.md). The Markdown rules are ported from markdown-it-py and mdurl.
