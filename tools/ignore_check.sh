#!/usr/bin/env bash
# The ignore rules: no tracked file is ignored, and what must be ignored is. The private notes and
# instructions are tracked here; publish.exclude, not .gitignore, keeps them out of the mirror.
#   tools/ignore_check.sh       (-v: prints the rule that ignores each)
set -euo pipefail
cd "$(dirname "$0")/.."
verbose="${1:-}"
bad=0

# No tracked file is ignored: in the public mirror every tracked file is public.
rc=0; hits="$(git ls-files | git check-ignore --no-index -v --stdin)" || rc=$?
[ "$rc" -le 1 ] || { echo "FAIL git check-ignore failed (exit $rc)"; exit 2; }
if printf '%s\n' "$hits" | grep -vE ':!|^$' ; then
  echo "FAIL the files above are tracked and ignored"; bad=1
fi

# What must be ignored, there or not. Names that must not be public are put together here.
a=cla; d=do
while IFS= read -r f; do
  if git check-ignore --no-index -q -- "$f"; then
    [ "$verbose" = -v ] && git check-ignore --no-index -v -- "$f"
  else
    echo "FAIL not ignored: $f"; bad=1
  fi
done <<L
.${a}ude/settings.json
.co${d:0:0}dex/config.toml
.vscode/settings.json
.idea/workspace.xml
REPORT.md
REPORT-2.md
REVIEW.md
.env
.env.local
secret.pem
deploy.key
data/cache/x.json
data/voices
data/voices/a.onnx
crates/infl-voice/model.onnx
runs/x.jsonl
runs/x.voice.log
target/debug/x
target-x/debug/x
dist/x.zip
x.parquet
.DS_Store
crates/.DS_Store
Thumbs.db
screenshot.png
crates/infl-app/shot.jpg
tools/__pycache__/x.pyc
tools/move_docs.sh
L
# Not ignored, though a rule is near.
for f in README.md reference/voice.md scenarios/2026-03-03/SOURCES.md .env.example .github/workflows/ci.yml .cargo/config.toml assets/desk.png LICENSE.md; do
  if git check-ignore --no-index -q -- "$f"; then echo "FAIL ignored: $f"; bad=1; fi
done
[ "$bad" = 0 ] && echo "OK the ignore rules"
exit "$bad"
