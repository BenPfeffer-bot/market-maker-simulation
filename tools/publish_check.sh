#!/usr/bin/env bash
# Builds the public tree in a fresh directory, and fails if anything in it must not be public.
#
#   PUBLIC_DENYLIST=<file> tools/publish_check.sh <new directory>
#   tools/publish_check.sh --public-rules-only <new directory>
#   PUBLIC_DENYLIST=<file> tools/publish_check.sh --rules-only <directory>
#
# --rules-only checks a tree that is already built (scripts/publish.sh) where it is: every file in
# it is a candidate, every rule applies but the allowlist, and nothing is copied or removed.
#
# PUBLIC_DENYLIST: words that must not be public, one extended regular expression per line, case
# ignored, `#` for a comment. It is private, so it is never part of the tree, and no word of it is
# ever printed. Without it the check is refused, except with --public-rules-only (the CI, which
# cannot have it).
#
#   --files <list>   the candidate files, one path per line, instead of what git tracks or would
#                    add (for the tests)
#
# A candidate is a file that git tracks or would add. What is wrong is printed as
# `FAIL <rule> <file>[:<line>]`, never with the text itself, and the tree is then removed.
set -euo pipefail
export LC_ALL=C

root="$(cd "$(dirname "$0")/.." && pwd -P)"
public_only=0
rules_only=0
files=""
out=""
while [ $# -gt 0 ]; do
  case "$1" in
    --public-rules-only) public_only=1 ;;
    --rules-only) rules_only=1 ;;
    --files) files="$2"; shift ;;
    -*) echo "unknown option $1" >&2; exit 2 ;;
    *) [ -z "$out" ] || { echo "one directory only" >&2; exit 2; }; out="$1" ;;
  esac
  shift
done
[ -n "$out" ] || { echo "usage: $0 [--public-rules-only] [--files <list> | --rules-only] <directory>" >&2; exit 2; }
work="$(mktemp -d)"
pass=0
if [ "$rules_only" = 1 ]; then
  [ -z "$files" ] || { echo "--files and --rules-only do not go together" >&2; exit 2; }
  [ -d "$out" ] || { echo "$out is not a directory" >&2; exit 2; }
  out="$(cd "$out" && pwd -P)"
  src="$out"
  trap 'rm -rf "$work"' EXIT
else
  if [ -e "$out" ]; then echo "$out already exists: a fresh directory is needed" >&2; exit 2; fi
  mkdir -p "$out"
  out="$(cd "$out" && pwd -P)"
  src="$root"
  cleanup() { rm -rf "$work"; [ "$pass" = 1 ] || rm -rf "$out"; }
  trap cleanup EXIT
  case "$out/" in "$root"/*) echo "$out is inside the repository: never in place" >&2; exit 2 ;; esac
fi

# The private words.
if [ "$public_only" = 1 ]; then
  echo "NOTE the private denylist is NOT applied (--public-rules-only): only the public rules are"
  echo "NOTE this run does not say that the tree can be published"
else
  if [ -z "${PUBLIC_DENYLIST:-}" ] || [ ! -r "${PUBLIC_DENYLIST:-}" ]; then
    echo "REFUSED: no private denylist. Set PUBLIC_DENYLIST to the file of the private words." >&2
    exit 2
  fi
  grep -vE '^[[:space:]]*(#|$)' "$PUBLIC_DENYLIST" | tr -d '\r' >"$work/denylist" || true
  if [ ! -s "$work/denylist" ]; then
    echo "REFUSED: the private denylist is empty." >&2
    exit 2
  fi
  rc=0; grep -qiE -f "$work/denylist" /dev/null 2>/dev/null || rc=$?
  if [ "$rc" -gt 1 ]; then echo "REFUSED: an entry of the private denylist is not a valid expression." >&2; exit 2; fi
fi

# The candidates, and what their names allow.
cd "$src"
if [ "$rules_only" = 1 ]; then
  find . \( -type f -o -type l \) -print0 | perl -0pe 's|\A\./||' | sort -z >"$work/candidates"
elif [ -n "$files" ]; then
  tr '\n' '\0' <"$files" >"$work/candidates"
else
  # A file that is tracked but gone from the disk is not part of the tree.
  git ls-files -z -co --exclude-standard | sort -zu |
    perl -0ne 'chomp; print "$_\0" if -e $_ || -l $_' >"$work/candidates"
fi
perl - "$root" "$work" "$src" "$rules_only" <<'P'
use strict; use warnings;
my ($root, $work, $src, $rules_only) = @ARGV;
my (@allow, %binary, @kept);
sub lines { my ($f) = @_; open(my $h, "<", $f) or die "$f: $!"; return grep { !/^\s*(#|$)/ } map { s/\s+$//r } <$h> }
for my $pattern (lines("$root/tools/public_files.txt")) {
  my $re = join "", map { $_ eq "**" ? ".*" : $_ eq "*" ? "[^/]*" : quotemeta } split /(\*\*|\*)/, $pattern;
  push @allow, qr/\A$re\z/;
}
$binary{$_} = 1 for lines("$root/tools/public_binaries.txt");
open(my $c, "<:raw", "$work/candidates") or die $!;
open(my $bad, ">:raw", "$work/failures") or die $!;
open(my $ok, ">:raw", "$work/kept") or die $!;
local $/ = "\0";
while (my $f = <$c>) {
  chomp $f;
  my $fail = sub { (my $n = $f) =~ s/\n/?/g; print $bad "FAIL $_[0] $n\n" };
  my @part = split m{/}, $f;
  my $name = $part[-1];
  if (grep { /\A\./ && !/\A\.(github|cargo)\z/ } @part[0 .. $#part - 1]) { $fail->("private-folder"); next }
  if (grep { /\Adocs\z/i } @part[0 .. $#part - 1]) { $fail->("docs-folder"); next }
  if ($name =~ /\A([C]LAUDE|[A]GENTS|[P]LAN_PROMPT)\.md\z/i || $name =~ /\A(REPORT|REVIEW)[^\/]*\.md\z/i) { $fail->("private-document"); next }
  if (($name =~ /\A\.env/i && $f ne ".env.example") || $name =~ /\.(pem|key|p8|p12|pfx|jks|keystore)\z/i || $name =~ /\Aid_(rsa|ed25519|ecdsa)/) { $fail->("secret-file"); next }
  if (-l "$src/$f") { $fail->("symlink"); next }
  if (!-f "$src/$f") { $fail->("not-a-file"); next }
  if (!$rules_only && !grep { $f =~ $_ } @allow) { $fail->("outside-the-allowlist"); next }
  open(my $h, "<:raw", "$src/$f") or die "$f: $!";
  my $text = do { local $/; <$h> };
  my $utf8 = $text;
  my $is_binary = $text =~ /\0/ || !utf8::decode($utf8);
  if (!$binary{$f}) {
    if ($is_binary) { $fail->("binary"); next }
    if (length($text) > 1_048_576) { $fail->("over-1-MB"); next }
  }
  print $ok "$f\0";
}
P
count="$(tr -cd '\0' <"$work/kept" | wc -c | tr -d ' ')"
[ "$count" -gt 0 ] || { echo "FAIL empty-tree no file is public" >&2; cat "$work/failures" >&2; exit 1; }
if [ "$rules_only" = 0 ]; then
  while IFS= read -r -d '' f; do
    mkdir -p "$out/$(dirname "$f")"
    cp -p "$f" "$out/$f"
  done <"$work/kept"
fi

# What the files say. Every file is read as text, the listed binaries too.
cd "$out"
# rule <name> <options of grep> <pattern> [<pattern of the lines to leave>]
rule() {
  local name="$1" opts="$2" pattern="$3" leave="${4:-}" rc=0
  xargs -0 grep -naH "$opts" -e "$pattern" -- <"$work/kept" >"$work/hits" 2>"$work/errors" || rc=$?
  if [ -s "$work/errors" ]; then echo "FAIL $name cannot be checked" >>"$work/failures"; return; fi
  if [ -n "$leave" ]; then
    # What is left once the exceptions are taken out of the line.
    perl -ne 'BEGIN { $l = shift } ($f, $n, $t) = /^(.*?):(\d+):(.*)$/s or next; $t =~ s/$l//g; print "$f:$n:$t"' "$leave" "$work/hits" |
      grep -aE"${opts#-E}" -e "^[^:]*:[0-9]+:.*($pattern)" >"$work/hits2" || true
    mv "$work/hits2" "$work/hits"
  fi
  sed -E 's/^([^:]*:[0-9]+):.*/\1/' "$work/hits" | sort -u | sed "s/^/FAIL $name /" >>"$work/failures"
}

# Secrets: the usual formats of keys, private keys, passwords in links, assignments.
rule secret-key -E 'A(KIA|SIA)[0-9A-Z]{16}'
rule secret-key -E 'gh[pousr]_[A-Za-z0-9]{30,}|github_pat_[A-Za-z0-9_]{22,}|glpat-[A-Za-z0-9_-]{20,}'
rule secret-key -E '(^|[^A-Za-z0-9])(sk|pk|rk)[-_][A-Za-z0-9_-]{20,}'
rule secret-key -E 'xox[abeoprs]-[A-Za-z0-9-]{10,}|AIza[0-9A-Za-z_-]{35}|ya29\.[0-9A-Za-z_-]{20,}'
rule secret-key -E '(^|[^A-Za-z0-9])(hf|npm|pypi|dop_v1|shpat|whsec)[_-][A-Za-z0-9_-]{24,}|SG\.[A-Za-z0-9_-]{16,}\.[A-Za-z0-9_-]{16,}'
rule secret-key -E 'eyJ[A-Za-z0-9_-]{8,}\.eyJ[A-Za-z0-9_-]{8,}\.'
rule secret-key -E '-----BEGIN [A-Z0-9 ]*PRIVATE KEY|PuTTY-User-Key-File-[0-9]'
rule secret-key -E '[a-z]://[^/@ :"]+:[^/@ "]+@' '[a-z]+://[^/@ ]+@example\.(org|com|net)'
rule secret-assignment -E '(_API_KEY|_TOKEN|_SECRET|PASSWORD|PASSWD)["'"'"']?[[:space:]]*(=|:|:=)[[:space:]]*(\\?["'"'"'])?[A-Za-z0-9/+_-]'
rule secret-assignment -Ei '(api_?key|_token|_secret|password|passwd|client_secret)["'"'"']?[[:space:]]*(=|:|:=)[[:space:]]*\\?["'"'"'][^"'"'"'$ ]{6,}'

# People and places.
rule e-mail -E '[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(\.[A-Za-z0-9-]+)*\.[A-Za-z]{2,}' '[A-Za-z0-9._%+-]+@example\.(org|com|net)'
rule home-path -Ei '/[U]sers/|/[h]ome/|/private/[t]mp|[A-Z]:\\+[U]sers'
# On the machine of the owner, the names that git and the system know; in the CI there is none.
if [ -z "${CI:-}" ]; then
  mail="$(git -C "$root" config user.email 2>/dev/null || true)"
  {
    git -C "$root" config user.name 2>/dev/null || true
    git -C "$root" config user.name 2>/dev/null | tr ' ' '\n' || true
    printf '%s\n%s\n' "$mail" "${mail%%@*}"
    id -un
  } | perl -ne 'chomp; print quotemeta, "\n" if length >= 4 && !/^(root|user|admin|runner|ubuntu|git)$/i' | sort -u >"$work/names"
  if [ -s "$work/names" ]; then
    rc=0
    xargs -0 grep -naHi -E -f "$work/names" -- <"$work/kept" >"$work/hits" 2>/dev/null || rc=$?
    sed -E 's/^([^:]*:[0-9]+):.*/\1/' "$work/hits" | sort -u | sed 's/^/FAIL personal-name /' >>"$work/failures"
    tr '\0' '\n' <"$work/kept" | grep -iE -f "$work/names" | sed 's/^/FAIL personal-name /' >>"$work/failures" || true
  fi
else
  echo "NOTE CI: the names of the owner are not known here, so they are not looked for"
fi

# Who wrote it, and what is not public and is mentioned.
rule attribution -Ei '[c]o-authored-by|[g]enerated (with|by|using) \[?([c]laude|[c]opilot|[c]hatgpt|[g]pt|[g]emini|[c]odex|[c]ursor|an? (ai|llm))|noreply@[a]nthropic'
rule assistant-name -Ei '[c]laude|[a]nthropic|[c]opilot|[c]hatgpt|[o]penai|[c]odex'
rule private-mention -E '(^|[^A-Za-z0-9_./-])[d]ocs/[a-z]|\.\./[d]ocs/|[.]scratch/|[.]team/|[s]uperpowers/|[Cc]ouncil [s]eat|[Oo]rchestrator, 20'
# Named pointers to the private notes: the brief, sections of a spec or a design, the specs by
# their topic, their file names; review labels (not Q<n>, the open questions of PLAN.md), and a
# comment that starts with a bare section (`§ 2(3)` of a public text has its space).
rule private-mention -Ei '[p]lan_prompt|(^|[^a-z])([s]pec|[d]esign),? §|([s]pec|[d]esign) (doc|of m[0-9])([^a-z]|$)|(^|[^a-z])(iotas|bonds|nominal[- ]book|trader[- ]policies|macro|m[0-9]+[a-z-]*) ([s]pec|[d]esign)([^a-z]|$)|[a-z0-9]-([d]esign|[s]pec)\.md'
rule private-mention -E '(^|[^A-Za-z])[Rr]eview(ed in|,)? [A-PR-Z][0-9]|(^|[^A-Za-z0-9])[A-PR-Z][0-9]+ of the [r]eview|(^|//[/!]?|#)[[:space:]]*§[0-9]'

# The private words, in the texts and in the names of the files, in the bytes and as text.
if [ "$public_only" = 0 ]; then
  utf8="$(locale -a 2>/dev/null | grep -iE '^(C|en_US)\.utf-?8$' | head -1 || true)"
  for loc in C ${utf8:+"$utf8"}; do
    LC_ALL="$loc" xargs -0 grep -naHi -E -f "$work/denylist" -- <"$work/kept" 2>/dev/null |
      sed -E 's/^([^:]*:[0-9]+):.*/\1/' >>"$work/denied" || true
    tr '\0' '\n' <"$work/kept" | LC_ALL="$loc" grep -niE -f "$work/denylist" | sed -E 's/^([0-9]+):.*/(name of file \1 of the tree)/' >>"$work/denied" || true
  done
  sort -u "$work/denied" | sed 's/^/FAIL denylist /' >>"$work/failures"
  while IFS= read -r -d '' f; do
    [ "$src/$f" -ef "$PUBLIC_DENYLIST" ] && echo "FAIL denylist the denylist itself is a candidate" >>"$work/failures"
  done <"$work/candidates"
fi

if command -v gitleaks >/dev/null 2>&1; then
  gitleaks detect --no-git --no-banner --redact --source "$out" >"$work/gitleaks" 2>&1 ||
    { echo "FAIL gitleaks see: gitleaks detect --no-git --redact --source <tree>" >>"$work/failures"; }
else
  echo "NOTE gitleaks is not installed: not run"
fi

if [ -s "$work/failures" ]; then
  sort -u "$work/failures"
  echo "REFUSED: $(sort -u "$work/failures" | wc -l | tr -d ' ') problem(s); $([ "$rules_only" = 1 ] && echo "in $out" || echo "no tree is left in $out")"
  exit 1
fi
pass=1
echo "OK $count files in $out"
