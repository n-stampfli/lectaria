#!/usr/bin/env bash
# Fetch the pinned third-party browser files listed in scripts/vendor.lock into
# static/vendor/ and verify BOTH hashes every time, even when the files exist:
#   source file (vendor-src/, as downloaded)  == source sha256 in the lock
#   served file (static/vendor/)              == served sha256 in the lock
# cm/* (imports) and the Excalidraw build (excalidraw.com's Firebase config blanked) are
# rewritten from the source by scripts/vendor_rewrite.py; everything else is copied.
# The server refuses to start if a served file does not match (src/vendor.rs).
set -euo pipefail
cd "$(dirname "$0")/.."
ok() { echo "$1  $2" | sha256sum -c --status 2>/dev/null; }
status=0
while read -r served served_sha url src_sha; do
  [[ -z "$served" || "$served" == \#* ]] && continue
  src="vendor-src/$served" out="static/vendor/$served"
  mkdir -p "$(dirname "$src")" "$(dirname "$out")"
  if ! ok "$src_sha" "$src"; then
    curl -sSfL --max-time 120 -o "$src.tmp" "$url"
    if ! ok "$src_sha" "$src.tmp"; then
      rm -f "$src.tmp"; echo "sha256 mismatch for the download of $served ($url)" >&2; exit 1
    fi
    mv "$src.tmp" "$src"; echo "fetched $served"
  fi
  if ! ok "$served_sha" "$out"; then
    if [[ "$served" == cm/* || "$served" == excalidraw/excalidraw.production.min.js ]]; then
      python3 -I scripts/vendor_rewrite.py "$served" "$src" "$out.tmp"
    else
      cp "$src" "$out.tmp"
    fi
    if ! ok "$served_sha" "$out.tmp"; then
      echo "served file for $served does not match the lock: $(sha256sum "$out.tmp" | cut -c1-64)" >&2
      rm -f "$out.tmp"; status=1; continue
    fi
    mv "$out.tmp" "$out"; echo "installed $served"
  fi
done < scripts/vendor.lock
exit $status
