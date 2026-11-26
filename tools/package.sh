#!/usr/bin/env bash
# Packages the two programs with what they read, for one platform.
#
#   tools/package.sh <name> <folder of the built programs> <output folder>
#
# <name> is the name of the package, e.g. infl-v0.1.0-x86_64-unknown-linux-gnu. It makes
# <output>/<name>.tar.gz (<name>.zip when the programs end in .exe). The programs find the
# scenarios, the fixings and the configuration in their own folder, wherever they are started.
set -euo pipefail
[ $# = 3 ] || { echo "usage: $0 <name> <folder of the built programs> <output folder>" >&2; exit 2; }
name="$1"; bin="$2"; out="$3"
root="$(cd "$(dirname "$0")/.." && pwd -P)"
mkdir -p "$out"
out="$(cd "$out" && pwd -P)"
stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT
dir="$stage/$name"
mkdir -p "$dir/data" "$dir/tools"

exe=""
[ -f "$bin/infl-cli.exe" ] && exe=".exe"
for p in infl-app infl-cli; do
  [ -f "$bin/$p$exe" ] || { echo "no $bin/$p$exe" >&2; exit 1; }
  cp "$bin/$p$exe" "$dir/"
done
cd "$root"
cp -R scenarios config reference "$dir/"
cp -R data/fixings data/samples "$dir/data/"
cp README.md "$dir/"
cp tools/fetch_voices.sh "$dir/tools/"
for f in LICENSE LICENSE.md LICENSE-MIT LICENSE-APACHE COPYING; do [ -f "$f" ] && cp "$f" "$dir/"; done
cat >"$dir/PACKAGE.txt" <<T
$name

infl-app     the desk (a window). Double-click it, or start it from a terminal.
infl-cli     the same day in a terminal: infl-cli play 2026-03-03 (help once started),
             or headless: infl-cli run 2026-03-03 --every-min 30.
scenarios/, data/, config/   what they read, found next to the programs.
runs/        the journals of the sessions, made in the folder the program is started from.
tools/fetch_voices.sh        the local voices, optional (reference/voice.md).

Not signed. macOS: see "First start" in README.md.
T
# Nothing private, whatever the folders hold.
if find "$dir" \( -name '.*' -o -name '*.png' -o -name 'REPORT*' -o -name 'REVIEW*' \) | grep -q .; then
  echo "unexpected files in the package:" >&2
  find "$dir" \( -name '.*' -o -name '*.png' -o -name 'REPORT*' -o -name 'REVIEW*' \) >&2
  exit 1
fi
cd "$stage"
if [ -n "$exe" ]; then
  rm -f "$out/$name.zip"
  if command -v 7z >/dev/null 2>&1; then 7z a -tzip -bd -bso0 "$out/$name.zip" "$name"; else zip -qr "$out/$name.zip" "$name"; fi
  echo "$out/$name.zip"
else
  tar -czf "$out/$name.tar.gz" "$name"
  echo "$out/$name.tar.gz"
fi
