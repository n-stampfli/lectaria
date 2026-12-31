"""Turn a verified upstream file into the file we serve (scripts/fetch-vendor.sh).

    python3 -I scripts/vendor_rewrite.py SERVED_PATH SRC OUT

cm/*.js: bare ES-module imports of CodeMirror ("@codemirror/state") become relative
         paths ("./state.js"); fails if a bare import is left.
excalidraw/excalidraw.production.min.js: the build embeds excalidraw.com's own
         Firebase web config (collaboration backend we never use; the CSP blocks
         it anyway). It is blanked so no key-shaped string is committed; fails if
         anything key-shaped is left.
"""
import re
import sys

NAMES = {"@codemirror/state": "state", "@codemirror/view": "view", "@codemirror/language": "language",
         "@codemirror/commands": "commands", "@codemirror/autocomplete": "autocomplete",
         "@codemirror/search": "search", "@lezer/common": "lezer-common", "@lezer/highlight": "lezer-highlight",
         "@lezer/markdown": "lezer-markdown", "style-mod": "style-mod", "w3c-keyname": "w3c-keyname", "crelt": "crelt"}
KEY_LIKE = re.compile(r"AIza[0-9A-Za-z_\-]{35}")


def rewrite_imports(src: str) -> str:
    out = re.sub(r"""(\bfrom\s*|\bimport\s*\(?\s*)(['"])([^'"]+)\2""",
                 lambda m: m.group(1) + m.group(2) + ("./" + NAMES[m.group(3)] + ".js" if m.group(3) in NAMES
                                                      else m.group(3)) + m.group(2), src)
    left = re.findall(r"""\bfrom\s*['"]([^./'"][^'"]*)['"]""", out)
    if left:
        raise SystemExit(f"unmapped bare imports: {sorted(set(left))}")
    return out


rewrite = rewrite_imports


def strip_backends(src: str) -> str:
    out, n = re.subn(r"VITE_APP_FIREBASE_CONFIG:'\{[^']*\}'", "VITE_APP_FIREBASE_CONFIG:'{}'", src)
    if not n:
        raise SystemExit("Firebase config not found: check the Excalidraw build by hand")
    if KEY_LIKE.search(out):
        raise SystemExit("a key-shaped string is left in the Excalidraw build")
    return out


def transform(served: str, src: str) -> str:
    if served.startswith("cm/"):
        return rewrite_imports(src)
    if served == "excalidraw/excalidraw.production.min.js":
        return strip_backends(src)
    return src


if __name__ == "__main__":
    served, src_path, out_path = sys.argv[1:4]
    src = open(src_path, encoding="utf-8").read()
    open(out_path, "w", encoding="utf-8").write(transform(served, src))
