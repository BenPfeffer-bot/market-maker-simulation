#!/usr/bin/env bash
# Tests of tools/publish_check.sh: each rule sees what is planted for it in a temporary copy of the
# tree, and the clean copy passes. What is planted is put together here, so that this file holds
# none of it.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd -P)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
passed=0
failed=0
# The machine of the owner and the CI take the same path, but for one test below.
unset CI PUBLIC_DENYLIST
export GIT_CONFIG_GLOBAL="$tmp/gitconfig"
printf '[user]\n\tname = Zz%s Qu%s\n\temail = quux%s@example.org\n' yzx uxman login >"$GIT_CONFIG_GLOBAL"
printf '# a comment\n\nfrobnic[a]te\n' >"$tmp/denylist"
# A login of its own, the same everywhere (a runner's is not looked for).
mkdir "$tmp/bin"
printf '#!/bin/sh\necho xylo%s\n' gin >"$tmp/bin/id"
chmod +x "$tmp/bin/id"
export PATH="$tmp/bin:$PATH"

# A clean copy: what the check would publish, with its list.
cd "$root"
# Without what publish.exclude names, as scripts/publish.sh does (the mirror has no such file).
pats=()
if [ -f publish.exclude ]; then
  while IFS= read -r p; do case "$p" in '' | '#'*) ;; *) pats+=(":(exclude,glob)$p") ;; esac; done <publish.exclude
fi
git ls-files -z -co --exclude-standard -- . ${pats[@]+"${pats[@]}"} | perl -0ne 'chomp; print "$_\0" if -f $_ && !-l $_' >"$tmp/all"
mkdir "$tmp/clean"
while IFS= read -r -d '' f; do
  mkdir -p "$tmp/clean/$(dirname "$f")"
  cp -p "$f" "$tmp/clean/$f"
done <"$tmp/all"

# fresh: $c is a new copy to plant in: the whole tree for the first test, then the part of it that
# things are planted in, which is faster.
mkdir "$tmp/small"
for f in Cargo.toml check.sh .env.example .github/workflows/ci.yml config/voice.toml reference/voice.md crates/infl-core/src/lib.rs \
  tools/publish_check.sh tools/public_files.txt tools/public_binaries.txt; do
  mkdir -p "$tmp/small/$(dirname "$f")"
  cp -p "$tmp/clean/$f" "$tmp/small/$f"
done
fresh() {
  rm -rf "$tmp/copy"
  cp -R "${1:-$tmp/small}" "$tmp/copy"
  c="$tmp/copy"
}
check() { # check [options]: runs the check on the copy; its output in $tmp/log, its status in $rc
  (cd "$c" && find . \( -type f -o -type l \) | sed 's|^\./||' | LC_ALL=C sort) >"$tmp/files"
  rm -rf "$tmp/out"
  rc=0
  PUBLIC_DENYLIST="${deny-$tmp/denylist}" "$c/tools/publish_check.sh" --files "$tmp/files" "$@" "$tmp/out" >"$tmp/log" 2>&1 || rc=$?
}
verdict() { # verdict <name> <0|1: as expected>
  if [ "$2" = 1 ]; then passed=$((passed + 1)); else
    failed=$((failed + 1))
    echo "NOT SEEN: $1"
    sed 's/^/    /' "$tmp/log"
  fi
}
# sees <rule> <file> [<text>]: planted in a new file, or added to one, it is refused by that rule, at
# that file, the tree is removed and the text is not printed.
sees() {
  local rule="$1" file="$2" text="${3-}" good=0
  fresh
  mkdir -p "$c/$(dirname "$file")"
  printf '%s\n' "$text" >>"$c/$file"
  check
  if [ "$rc" = 1 ] && grep -q "^FAIL $rule .*$(basename "$file")" "$tmp/log" && [ ! -e "$tmp/out" ]; then good=1; fi
  if [ -n "$text" ] && grep -qF -- "$text" "$tmp/log"; then good=0; fi
  verdict "$rule: $file" "$good"
}
passes() { # passes <name> <file> <text>: looks like a fault and is none
  fresh
  printf '%s\n' "$3" >>"$c/$2"
  check
  verdict "$1" "$([ "$rc" = 0 ] && echo 1 || echo 0)"
}

# The clean tree passes every rule. Not against the allowlist, which no caller uses any more and
# which does not list every public file.
fresh "$tmp/clean"; rc=0
PUBLIC_DENYLIST="$tmp/denylist" "$c/tools/publish_check.sh" --rules-only "$c" >"$tmp/log" 2>&1 || rc=$?
verdict "clean tree" "$([ "$rc" = 0 ] && echo 1 || echo 0)"

fresh; check
verdict "clean part of the tree" "$([ "$rc" = 0 ] && echo 1 || echo 0)"

# Names.
sees outside-the-allowlist notes.txt hello
sees outside-the-allowlist crates/infl-core/notes.md hello
sees outside-the-allowlist crates/infl-core/src/table.csv hello
sees private-folder ".cl""aude/settings.json" '{}'
sees private-folder ".co""dex/config.toml" 'a = 1'
sees private-folder .vscode/settings.json '{}'
sees private-folder ".scr""atch/a/b.md" hello
sees private-folder crates/infl-core/src/.scr""atch/a.rs '// hello'
sees private-document "CLA""UDE.md" hello
sees private-document "crates/infl-core/src/cla""ude.md" hello
sees private-document "AGE""NTS.md" hello
sees private-document "PLAN_""PROMPT.md" hello
sees private-document REPORT-2.md hello
sees private-document REVIEW.md hello
sees docs-folder "do""cs/a.md" hello
sees docs-folder "crates/infl-core/do""cs/a.md" hello
sees docs-folder "crates/infl-core/src/do""cs/a.rs" '// hello'
sees secret-file .env X=1
sees secret-file config/prod.pem hello
sees secret-file .env.local X=1
# The names that are refused stay refused when the allowlist has them.
fresh; d=do; mkdir -p "$c/${d}cs"; echo x >"$c/${d}cs/a.md"; echo "${d}cs/*.md" >>"$c/tools/public_files.txt"; check
verdict "docs allowlisted" "$([ "$rc" = 1 ] && grep -q '^FAIL docs-folder' "$tmp/log" && echo 1 || echo 0)"

# Files.
fresh; ln -s ../Cargo.toml "$c/reference/link.md"; check
verdict symlink "$([ "$rc" = 1 ] && grep -q '^FAIL symlink reference/link.md' "$tmp/log" && echo 1 || echo 0)"
fresh; ln -s ../crates "$c/reference/folder.md"; check
verdict "symlink to a folder" "$([ "$rc" = 1 ] && grep -q '^FAIL symlink reference/folder.md' "$tmp/log" && echo 1 || echo 0)"
fresh; printf 'a\0b' >"$c/reference/b.md"; check
verdict binary "$([ "$rc" = 1 ] && grep -q '^FAIL binary reference/b.md' "$tmp/log" && echo 1 || echo 0)"
fresh; printf 'caf\351' >"$c/reference/b.md"; check
verdict "not UTF-8" "$([ "$rc" = 1 ] && grep -q '^FAIL binary reference/b.md' "$tmp/log" && echo 1 || echo 0)"
fresh; perl -e 'print "a line\n" x 200_000' >"$c/reference/b.md"; check
verdict "over 1 MB" "$([ "$rc" = 1 ] && grep -q '^FAIL over-1-MB reference/b.md' "$tmp/log" && echo 1 || echo 0)"
fresh; printf 'a\0b' >"$c/reference/b.md"; echo reference/b.md >>"$c/tools/public_binaries.txt"; check
verdict "listed binary passes" "$([ "$rc" = 0 ] && echo 1 || echo 0)"
fresh; printf 'a\0b AK%s' IAABCDEFGHIJKLMNOP >"$c/reference/b.md"; echo reference/b.md >>"$c/tools/public_binaries.txt"; check
verdict "secret in a listed binary" "$([ "$rc" = 1 ] && grep -q '^FAIL secret-key reference/b.md' "$tmp/log" && echo 1 || echo 0)"

# Secrets.
x=AbCdEfGhIjKlMnOpQrStUvWxYz0123456789
m=reference/voice.md
sees secret-key $m "AK""IAABCDEFGHIJKLMNOP"
sees secret-key $m "gh""p_$x"
sees secret-key $m "github""_pat_$x"
sees secret-key $m "glp""at-$x"
sees secret-key $m "key sk""_0123456789abcdef0123456789abcdef0123456789abcdef"
sees secret-key $m "sk""-ant-$x"
sees secret-key $m "xo""xb-1234567890-abc"
sees secret-key $m "AI""za${x:0:35}"
sees secret-key $m "hf""_$x"
sees secret-key $m "npm""_$x"
sees secret-key $m "SG"".$x.$x"
sees secret-key $m "ey""Jhbciabcdef.ey""Jzdwiabcdef.sig"
sees secret-key $m "-----BEGIN RSA PRIV""ATE KEY-----"
sees secret-key $m "-----BEGIN PRIV""ATE KEY-----"
sees secret-key $m "PuTTY-User-Key-""File-2: x"
sees secret-key $m "https://me:pa""ss""@host.example/x"
k="ELEVENLABS_API_""KEY"
sees secret-assignment .env.example "$k=abc"
sees secret-assignment config/voice.toml "$k = \"abc\""
sees secret-assignment .github/workflows/ci.yml "  MY_""TOKEN: abcdef"
sees secret-assignment $m "export APP_""SECRET='x1'"
sees secret-assignment $m "PASS""WORD=hunter"
sees secret-assignment crates/infl-core/src/lib.rs "const V: &str = \"$k=\\\"abc\\\"\";"
sees secret-assignment crates/infl-core/src/lib.rs "let pass""word = \"hunter22\";"
sees secret-assignment config/voice.toml "api_""key = \"abcdefgh\""
passes "an empty key" .env.example "OTHER_API_""KEY="
passes "a key of the CI" .github/workflows/ci.yml "  GH_""TOKEN: \${{ github.token }}"
passes "a key from the shell" reference/voice.md "export APP_""SECRET=\"\$OTHER\""

# People and places.
sees e-mail $m "write to some""one""@mail.net"
sees e-mail $m "someone+x""@a-b.co.uk"
passes "a reserved address" $m "someone@example.org"
sees home-path $m "in /Us""ers/someone/x"
sees home-path $m "in /ho""me/someone/x"
sees home-path $m "in /private/t""mp/x"
sees home-path $m 'in C:\Us''ers\someone'
sees home-path crates/infl-core/src/lib.rs '// "C:\\Us''ers\\someone"'
sees personal-name $m "by zz""yzx qu""uxman"
sees personal-name $m "Qu""uxman"
sees personal-name $m "github.com/Quux""Lo""gin"
sees personal-name $m "home of xylo""gin"

# Who wrote it.
sees attribution $m "Co-Auth""ored-By: A B"
sees attribution $m "Gener""ated with [Cla""ude Code]"
sees attribution $m "gener""ated by an AI"
sees assistant-name $m "thanks to Cla""ude"
sees assistant-name crates/infl-core/src/lib.rs "// Chat""GPT said so"
sees private-mention $m "see do""cs/plan.md"
sees private-mention crates/infl-core/src/lib.rs "const X: &str = include_str!(\"../../../do""cs/x.md\");"
sees private-mention $m "see .scr""atch/a"
sees private-mention $m "see .te""am/reports"
sees private-mention $m "Risk buckets (PLAN_""PROMPT)."
sees private-mention crates/infl-core/src/lib.rs "// No arbitrage (rev""iew B1)."
sees private-mention crates/infl-core/src/lib.rs "// Rev""iew L2: it used to panic."
sees private-mention crates/infl-core/src/lib.rs "/// The iota (D, iotas sp""ec §1)."
sees private-mention $m "Widths (bonds des""ign §4)."
sees private-mention $m "As in 2026-11-29-trader-policies-des""ign.md."
sees private-mention crates/infl-core/src/lib.rs "//! Same bounds (P5 of the trader-policies sp""ec)."
sees private-mention crates/infl-core/src/lib.rs "// No client trades a fly (des""ign of M7)."
sees private-mention crates/infl-core/src/lib.rs "/// Tolerance (des""ign doc), EUR."
passes "a public address with that folder" $m "https://example.org/do""cs/api"
sees private-mention $m "Sp""ec §2 says so."
sees private-mention $m "(see the iotas sp""ec)"
sees private-mention $m "as the bonds des""ign says"
sees private-mention $m "the nominal book des""ign note"
sees private-mention crates/infl-core/src/lib.rs "/// §""4.1: it buys the front end."
sees private-mention $m "as plan_""prompt.md says"
sees private-mention $m "B1 of the rev""iew"
sees private-mention $m "Rev""iewed in C2."
passes "design and spec in plain prose" $m "Single-threaded by design; a game design question, as the spec of PLAN.md §1 says; review the code."
passes "an open question, compound adjectives, a document" $m "Ask the desk to review Q1. A well-defined spec, an up-to-date spec. The design document."
passes "a section of a public text" crates/infl-core/src/lib.rs "//! Terms of issue, § 2(3); §§ 2-4."

# The private words.
sees denylist $m "to FROBNIC""ATE"
sees denylist Cargo.toml "# frobnic""ate"
fresh; echo hello >"$c/reference/frobnic""ate.md"; check
verdict "denylist: the name of a file" "$([ "$rc" = 1 ] && grep -q '^FAIL denylist' "$tmp/log" && ! grep -qi "frobnic""ate" "$tmp/log" && echo 1 || echo 0)"
fresh; deny="$tmp/none"; check
verdict "no denylist is refused, and said" "$([ "$rc" = 2 ] && grep -q 'REFUSED: no private denylist' "$tmp/log" && [ ! -e "$tmp/out" ] && echo 1 || echo 0)"
deny=""; check
verdict "an empty variable is refused" "$([ "$rc" = 2 ] && grep -q 'REFUSED: no private denylist' "$tmp/log" && echo 1 || echo 0)"
: >"$tmp/empty"; deny="$tmp/empty"; check
verdict "an empty denylist is refused" "$([ "$rc" = 2 ] && grep -q 'REFUSED: the private denylist is empty' "$tmp/log" && echo 1 || echo 0)"
printf 'a(b\n' >"$tmp/broken"; deny="$tmp/broken"; check
verdict "a broken denylist is refused" "$([ "$rc" = 2 ] && grep -q 'not a valid expression' "$tmp/log" && echo 1 || echo 0)"
deny="$tmp/none"; check --public-rules-only
verdict "the public rules alone say so" "$([ "$rc" = 0 ] && grep -q 'NOTE the private denylist is NOT applied' "$tmp/log" && echo 1 || echo 0)"
fresh; echo "Cla""ude" >>"$c/$m"; check --public-rules-only
verdict "the public rules alone still refuse" "$([ "$rc" = 1 ] && echo 1 || echo 0)"
unset deny
fresh; cp "$tmp/denylist" "$c/reference/words.md"; deny="$c/reference/words.md"; check
verdict "the denylist is in the tree" "$([ "$rc" = 1 ] && grep -q 'the denylist itself is a candidate' "$tmp/log" && echo 1 || echo 0)"
unset deny
fresh; echo "by zz""yzx qu""uxman" >>"$c/$m"; CI=true check
verdict "in the CI the names are not looked for, and it is said" "$([ "$rc" = 0 ] && grep -q 'NOTE CI: the names of the owner' "$tmp/log" && echo 1 || echo 0)"

# gitleaks, if there is one (a false one here).
printf '#!/bin/sh\nexit 1\n' >"$tmp/bin/gitleaks"; chmod +x "$tmp/bin/gitleaks"
fresh; check
rm "$tmp/bin/gitleaks"
verdict "what gitleaks finds is refused" "$([ "$rc" = 1 ] && grep -q '^FAIL gitleaks' "$tmp/log" && echo 1 || echo 0)"

# --rules-only: a tree already built is checked where it is, by every rule but the allowlist.
ronly() { rc=0; PUBLIC_DENYLIST="${deny-$tmp/denylist}" "$c/tools/publish_check.sh" --rules-only "$c" >"$tmp/log" 2>&1 || rc=$?; }
fresh; mkdir -p "$c/data/calibration"; echo "a,1" >"$c/data/calibration/x.csv"; ronly
verdict "rules only: outside the allowlist passes, the tree stays" "$([ "$rc" = 0 ] && [ -f "$c/data/calibration/x.csv" ] && echo 1 || echo 0)"
fresh; echo "in /Us""ers/someone/x" >>"$c/$m"; ronly
verdict "rules only: a home path is refused, the tree stays" "$([ "$rc" = 1 ] && grep -q "^FAIL home-path $m:" "$tmp/log" && grep -q '^REFUSED' "$tmp/log" && [ -f "$c/$m" ] && echo 1 || echo 0)"
fresh; mkdir -p "$c/.scr""atch"; echo hello >"$c/.scr""atch/a.md"; ronly
verdict "rules only: a private folder is refused" "$([ "$rc" = 1 ] && grep -q '^FAIL private-folder' "$tmp/log" && echo 1 || echo 0)"
fresh; echo "to FROBNIC""ATE" >>"$c/$m"; ronly
verdict "rules only: the private words are refused, not printed" "$([ "$rc" = 1 ] && grep -q "^FAIL denylist $m:" "$tmp/log" && ! grep -qi "frobnic""ate" "$tmp/log" && echo 1 || echo 0)"
fresh; deny="$tmp/none"; ronly; unset deny
verdict "rules only: no denylist is refused" "$([ "$rc" = 2 ] && grep -q 'REFUSED: no private denylist' "$tmp/log" && [ -d "$c" ] && echo 1 || echo 0)"
fresh; rc=0; PUBLIC_DENYLIST="$tmp/denylist" "$c/tools/publish_check.sh" --rules-only "$tmp/nowhere" >"$tmp/log" 2>&1 || rc=$?
verdict "rules only: no directory is refused" "$([ "$rc" = 2 ] && echo 1 || echo 0)"
# The CI: no denylist, the public rules alone, on a tree outside the allowlist.
fresh; mkdir -p "$c/data/calibration"; echo "a,1" >"$c/data/calibration/x.csv"
rc=0; "$c/tools/publish_check.sh" --public-rules-only --rules-only "$c" >"$tmp/log" 2>&1 || rc=$?
verdict "rules only, public rules alone: passes without a denylist" "$([ "$rc" = 0 ] && grep -q 'NOTE the private denylist is NOT applied' "$tmp/log" && echo 1 || echo 0)"
echo "see .scr""atch/x" >>"$c/$m"
rc=0; "$c/tools/publish_check.sh" --public-rules-only --rules-only "$c" >"$tmp/log" 2>&1 || rc=$?
verdict "rules only, public rules alone: a private mention is refused" "$([ "$rc" = 1 ] && grep -q "^FAIL private-mention $m:" "$tmp/log" && echo 1 || echo 0)"

# Where the tree goes.
fresh; check; rm -rf "$tmp/out"; mkdir "$tmp/out"; touch "$tmp/out/x"
rc=0; PUBLIC_DENYLIST="$tmp/denylist" "$c/tools/publish_check.sh" --files "$tmp/files" "$tmp/out" >"$tmp/log" 2>&1 || rc=$?
verdict "an existing directory is refused, and kept" "$([ "$rc" = 2 ] && [ -f "$tmp/out/x" ] && echo 1 || echo 0)"
rc=0; PUBLIC_DENYLIST="$tmp/denylist" "$c/tools/publish_check.sh" --files "$tmp/files" "$c/pub" >"$tmp/log" 2>&1 || rc=$?
verdict "never in place" "$([ "$rc" = 2 ] && [ ! -e "$c/pub" ] && echo 1 || echo 0)"

echo "$passed passed, $failed failed"
[ "$failed" = 0 ]
