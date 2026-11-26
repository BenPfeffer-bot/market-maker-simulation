#!/usr/bin/env bash
# The allowlist against the ignore rules: no public file is ignored, and what must be ignored is.
#   tools/ignore_check.sh       (-v: prints the rule that ignores each)
set -euo pipefail
cd "$(dirname "$0")/.."
verbose="${1:-}"
bad=0

# Each file on disk that the allowlist names must not be ignored, whether git tracks it or not.
public="$(mktemp)"; trap 'rm -f "$public"' EXIT
find . \( -name .git -o -name target -o -path ./data/cache -o -path ./data/voices -o -path ./runs \) -prune -o -type f -print |
  sed 's|^\./||' | perl -e '
    open(my $h, "<", "tools/public_files.txt") or die;
    my @re = map { my $p = $_; my $r = join "", map { $_ eq "**" ? ".*" : $_ eq "*" ? "[^/]*" : quotemeta } split /(\*\*|\*)/, $p; qr/\A$r\z/ }
      grep { !/^\s*(#|$)/ } map { s/\s+$//r } <$h>;
    while (my $f = <STDIN>) { chomp $f; print "$f\n" if grep { $f =~ $_ } @re }' >"$public"
echo "public files on disk: $(wc -l <"$public" | tr -d ' ')"
if git check-ignore --no-index -v --stdin <"$public" | grep -vE ':!' ; then
  echo "FAIL the files above are public and ignored"; bad=1
fi
# And each line of the allowlist names something.
while IFS= read -r pattern; do
  case "$pattern" in ''|'#'*) continue ;; esac
  re="$(printf '%s' "$pattern" | perl -pe 's/([^\w*\/])/\\$1/g; s/\*\*/\x01/g; s/\*/[^\/]*/g; s/\x01/.*/g')"
  grep -qE "^$re\$" "$public" || { echo "NOTE nothing on disk for $pattern"; }
done <tools/public_files.txt

# What must be ignored, there or not. Names that must not be public are put together here.
a=cla; A=CLA; s=.scr; d=do
while IFS= read -r f; do
  if git check-ignore --no-index -q -- "$f"; then
    [ "$verbose" = -v ] && git check-ignore --no-index -v -- "$f"
  else
    echo "FAIL not ignored: $f"; bad=1
  fi
done <<L
.${a}ude/settings.json
.co${d:0:0}dex/config.toml
${s}atch/x/spec.md
.vscode/settings.json
.idea/workspace.xml
${d}cs/specs/x.md
${d}cs/agents/a.md
${A}UDE.md
crates/infl-core/${A}UDE.md
AGENTS.md
PLAN_PROMPT.md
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
[ "$bad" = 0 ] && echo "OK the allowlist and the ignore rules agree"
exit "$bad"
