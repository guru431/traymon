#!/bin/sh
# Regressions for the secret-guard hooks, in throwaway repositories.
#
# Every case here is a way the guard reported "clean" for something it had not
# actually looked at:
#
#   1. `commit-msg` branched on `$2`, which git only passes to
#      `prepare-commit-msg`. The branch that strips `#` lines therefore always
#      ran, while `git commit -m` keeps them — so a secret typed after a `#`
#      passed every local check. Only a real `git commit -m` shows this, which is
#      why this is a shell script and not an xunit test.
#   2. `pre-push` hid the exit codes of rev-list, cat-file and git log behind
#      `|| true`, so "git cannot enumerate these objects" produced an empty list
#      and a clean verdict.
#   3. `pre-push` excluded all of `.githooks/*` from the detailed pass, while
#      `pre-commit` excludes only `_scan.sh` — a token pasted into a hook was
#      published without a word. Case 8 is the one that catches it coming back.
#
# Run (Git Bash on Windows, or any POSIX sh):
#     sh tools/Test-GitHooks.sh
set -eu

hooks=$(cd "$(dirname "$0")/../.githooks" && pwd)
# A fake that matches the generic AWS key shape in _scan.sh. Assembled at run
# time so this file does not itself contain something that looks like a key.
token="AKIA$(printf 'Q7ZK3M2XT9WPLD8F')"
passed=0
failed=0

check() {
  what=$1
  want=$2
  got=$3
  if [ "$want" = "$got" ]; then
    passed=$((passed + 1))
    echo "  ok   $what"
  else
    failed=$((failed + 1))
    echo "  FAIL $what (expected rc=$want, got rc=$got)"
  fi
}

# Called directly, not as $(new_repo): the trap has to be set in this shell, not in a subshell.
# Called once: every case below shares that one repository, so the one trap covers all there is.
new_repo() {
  repo=$(mktemp -d)
  # Removed on any exit, not only at the end: under `set -eu` an unguarded failure part-way
  # through — a `git rev-parse` in case 6 — ended the script and left the directory behind.
  trap 'rm -rf "$repo"' EXIT
  git -C "$repo" init -q
  git -C "$repo" config user.email traymon@example.invalid
  git -C "$repo" config user.name TrayMon
  git -C "$repo" config core.hooksPath "$hooks"
  git -C "$repo" config commit.gpgsign false
}

# 1) A token after a '#' in a `-m` message. The whole class the hook missed.
new_repo
echo one > "$repo/a.txt"
git -C "$repo" add a.txt
rc=0
( cd "$repo" && git commit -q -m "fix thing
# note: key $token" ) >/dev/null 2>&1 || rc=$?
check "commit -m: token on a # line is refused" 1 "$rc"

# 2) An ordinary message still goes through.
rc=0
( cd "$repo" && git commit -q -m "fix thing" ) >/dev/null 2>&1 || rc=$?
check "commit -m: clean message is accepted" 0 "$rc"

# 3) A token in the staged content is refused by pre-commit.
echo "key = $token" > "$repo/b.txt"
git -C "$repo" add b.txt
rc=0
( cd "$repo" && git commit -q -m "add b" ) >/dev/null 2>&1 || rc=$?
check "pre-commit: token in staged content is refused" 1 "$rc"
mkdir -p "$repo/nested"
rc=0
git -C "$repo/nested" commit -q -m "add b from nested" >/dev/null 2>&1 || rc=$?
check "pre-commit: commit from a subdirectory scans the whole index" 1 "$rc"
rc=0
( cd "$repo/nested" && sh "$hooks/pre-commit" ) >/dev/null 2>&1 || rc=$?
check "pre-commit: direct invocation from a subdirectory also scans the whole index" 1 "$rc"
git -C "$repo" reset -q
rm -f "$repo/b.txt"

printf 'sensitive\n' > "$repo/nested/с пробелом.key"
printf '\000binary' > "$repo/nested/с пробелом.bin"
git -C "$repo" add -f -- "nested/с пробелом.key" "nested/с пробелом.bin"
rc=0
output=$(git -C "$repo" -c core.quotePath=true commit -q -m 'add files with spaces' 2>&1) || rc=$?
check "pre-commit: sensitive and binary files with spaces are refused" 1 "$rc"
for ext in key bin; do
  rc=0
  printf '%s\n' "$output" | grep -Fxq "  nested/с пробелом.$ext" || rc=$?
  check "pre-commit: a .$ext path with spaces stays on one line" 0 "$rc"
done
git -C "$repo" reset -q
rm -f "$repo/nested/с пробелом.key" "$repo/nested/с пробелом.bin"

# 4) A token in a hook file other than _scan.sh is refused too.
mkdir -p "$repo/.githooks"
echo "example: $token" > "$repo/.githooks/notes.txt"
git -C "$repo" add .githooks/notes.txt
rc=0
( cd "$repo" && git commit -q -m "add hook notes" ) >/dev/null 2>&1 || rc=$?
check "pre-commit: token in .githooks/<other file> is refused" 1 "$rc"
git -C "$repo" reset -q
rm -rf "$repo/.githooks"

# 5) pre-push with an object id that does not exist must fail CLOSED.
missing=ffffffffffffffffffffffffffffffffffffffff
rc=0
printf 'refs/heads/main %s refs/heads/main %s\n' "$missing" "$missing" \
  | ( cd "$repo" && sh "$hooks/pre-push" origin https://example.invalid/x.git ) >/dev/null 2>&1 || rc=$?
check "pre-push: unknown object id refuses the push" 1 "$rc"

# 6) pre-push on the real commit, with nothing excluded, accepts a clean tree.
head=$(git -C "$repo" rev-parse HEAD)
zero=0000000000000000000000000000000000000000
rc=0
printf 'refs/heads/main %s refs/heads/main %s\n' "$head" "$zero" \
  | ( cd "$repo" && sh "$hooks/pre-push" origin https://example.invalid/x.git ) >/dev/null 2>&1 || rc=$?
check "pre-push: clean objects are accepted" 0 "$rc"

# A failed temporary-directory allocation must refuse the scan, without touching a
# directory left by an earlier invocation. Successful concurrent scans need their
# own directories inside the repository, even when TMPDIR names a different parent.
real_mktemp=$(command -v mktemp)
mkdir -p "$repo/tempbin" "$repo/.pre-push.tmp"
echo retained > "$repo/.pre-push.tmp/marker"
cat > "$repo/tempbin/mktemp" <<'SHIM'
#!/bin/sh
if [ "${FAIL_MKTEMP:-0}" = 1 ]; then exit 1; fi
allocated=$("$REAL_MKTEMP" "$@") || exit 1
printf '%s\n' "$allocated" >> "$TMP_AUDIT"
printf '%s\n' "$allocated"
SHIM
chmod +x "$repo/tempbin/mktemp"
rc=0
output=$(printf 'refs/heads/main %s refs/heads/main %s\n' "$head" "$zero" \
  | ( cd "$repo" && PATH="$repo/tempbin:$PATH" FAIL_MKTEMP=1 \
      sh "$hooks/pre-push" origin https://example.invalid/x.git ) 2>&1) || rc=$?
check "pre-push: failed temporary allocation refuses publication" 1 "$rc"
rc=0
printf '%s' "$output" | grep -q 'cannot create a temporary directory' || rc=$?
check "pre-push: temporary allocation failure has a specific diagnostic" 0 "$rc"
rc=0
test -f "$repo/.pre-push.tmp/marker" || rc=1
check "pre-push: failed allocation preserves a pre-existing fallback directory" 0 "$rc"

for scan in 1 2; do
  ( printf 'refs/heads/main %s refs/heads/main %s\n' "$head" "$zero" \
    | ( cd "$repo" && PATH="$repo/tempbin:$PATH" REAL_MKTEMP="$real_mktemp" \
        TMP_AUDIT="$repo/temp-audit" sh "$hooks/pre-push" origin https://example.invalid/x.git ) \
      > "$repo/scan-$scan.log" 2>&1 ) &
  if [ "$scan" -eq 1 ]; then first_scan=$!; else second_scan=$!; fi
done
rc=0
wait "$first_scan" || rc=$?
check "pre-push: first concurrent scan succeeds" 0 "$rc"
rc=0
wait "$second_scan" || rc=$?
check "pre-push: second concurrent scan succeeds" 0 "$rc"
unique=$(sort -u "$repo/temp-audit" | wc -l | tr -d ' ')
check "pre-push: concurrent scans allocate distinct directories" 2 "$unique"
local_and_removed=0
scan_root=$(git -C "$repo" rev-parse --show-toplevel)
while read -r allocated; do
  case "$allocated" in "$scan_root/.tmp/pre-push."*) ;; *) local_and_removed=1 ;; esac
  if [ -e "$allocated" ]; then local_and_removed=1; fi
done < "$repo/temp-audit"
check "pre-push: scan directories are repository-local and cleaned" 0 "$local_and_removed"

# 7) A token in an annotated tag message is refused — nothing looked at these.
git -C "$repo" tag -a v0.0.1-test -m "release $token" >/dev/null 2>&1
tag=$(git -C "$repo" rev-parse v0.0.1-test)
rc=0
printf 'refs/tags/v0.0.1-test %s refs/tags/v0.0.1-test %s\n' "$tag" "$zero" \
  | ( cd "$repo" && sh "$hooks/pre-push" origin https://example.invalid/x.git ) >/dev/null 2>&1 || rc=$?
check "pre-push: token in an annotated tag message is refused" 1 "$rc"

# 8) Regression 3 itself: a token in a blob under .githooks/ other than _scan.sh, refused by
#    pre-push. Case 4 only shows pre-commit refusing it, so with pre-push back on `.githooks/*)
#    continue` everything here stayed green. --no-verify is how such a commit gets past the
#    local hooks in the first place. Dropped again afterwards, so nothing below sees it.
mkdir -p "$repo/.githooks"
echo "example: $token" > "$repo/.githooks/notes.txt"
git -C "$repo" add .githooks/notes.txt
git -C "$repo" commit -q --no-verify -m "add hook notes" >/dev/null 2>&1
head=$(git -C "$repo" rev-parse HEAD)
rc=0
printf 'refs/heads/main %s refs/heads/main %s\n' "$head" "$zero" \
  | ( cd "$repo" && sh "$hooks/pre-push" origin https://example.invalid/x.git ) >/dev/null 2>&1 || rc=$?
check "pre-push: token in .githooks/<other file> is refused" 1 "$rc"
git -C "$repo" reset -q --hard HEAD~1
rm -rf "$repo/.githooks"

# Text converted in place can become binary, or contain bytes outside UTF-8.
for encoding in utf16 cp1251 plus; do
  case $encoding in
    utf16) printf '\377\376' > "$repo/a.txt"
           printf '%s\n' "$token" | iconv -f UTF-8 -t UTF-16LE >> "$repo/a.txt" ;;
    cp1251) printf '\301 %s\n' "$token" > "$repo/a.txt" ;;
    plus) printf '++%s\n' "$token" > "$repo/a.txt" ;;
  esac
  git -C "$repo" add a.txt
  rc=0
  ( cd "$repo" && sh "$hooks/pre-commit" ) >/dev/null 2>&1 || rc=$?
  check "pre-commit: modified $encoding file is refused" 1 "$rc"
  git -C "$repo" commit -qm encoding --no-verify
  head=$(git -C "$repo" rev-parse HEAD)
  rc=0
  printf 'refs/heads/main %s refs/heads/main %s\n' "$head" "$zero" \
    | ( cd "$repo" && sh "$hooks/pre-push" origin https://example.invalid/x.git ) >/dev/null 2>&1 || rc=$?
  check "pre-push: $encoding file is refused" 1 "$rc"
  git -C "$repo" reset -q --hard HEAD~1
done

# 9) Every LINE of .sanitize-patterns is its own pattern. `grep -Ef` reads the file that way,
#    and the hook pipes it through `tr` first — one character away from deleting the newlines
#    instead of the CRs and leaving a single pattern, the concatenation of all of them, that
#    matches nothing. The hook would still report a completed check, which is how this was read
#    as a live hole in review. CRLF on purpose: that is what the `tr` is there for.
printf 'zaphod\\.example\\.invalid\r\nvogon-[0-9]{4}-serial\r\n' > "$repo/.sanitize-patterns"
for marker in zaphod.example.invalid vogon-4242-serial; do
  echo "host = $marker" > "$repo/c.txt"
  git -C "$repo" add c.txt
  rc=0
  ( cd "$repo" && git commit -q -m "add c" ) >/dev/null 2>&1 || rc=$?
  check "pre-commit: denylist line '$marker' matches on its own" 1 "$rc"
  git -C "$repo" reset -q
done

# And a value that matches neither line still goes through, so the case above is the denylist
# working rather than the hook refusing everything.
echo "host = example.invalid" > "$repo/c.txt"
git -C "$repo" add c.txt
rc=0
( cd "$repo" && git commit -q -m "add c" ) >/dev/null 2>&1 || rc=$?
check "pre-commit: content matching no denylist line is accepted" 0 "$rc"
git -C "$repo" reset -q

# 10) A denylist that exists but cannot be read refuses the commit. Preparing the list hid the read
#    error behind `2>/dev/null ... || true`: the unreadable file became an empty list, the personal
#    check was skipped without a word, and the very value it lists went in. A deny ACE on Windows
#    (chmod does not take read away from the owner on NTFS), mode 000 elsewhere; an account that
#    reads the file anyway — root — cannot show this, and is told so rather than counted.
#    MSYS_NO_PATHCONV: Git Bash otherwise rewrites `/deny` into a path under its install folder.
printf 'zaphod\\.example\\.invalid\n' > "$repo/.sanitize-patterns"
unreadable_reason="this account reads it anyway, e.g. root or an ACL override"
if command -v icacls >/dev/null 2>&1; then
  MSYS_NO_PATHCONV=1 icacls "$(cygpath -w "$repo/.sanitize-patterns")" /deny "$USERDOMAIN\\$USERNAME:(RD)" >/dev/null 2>&1 || true
else
  chmod 000 "$repo/.sanitize-patterns"
  case "$(uname -s)" in
    MINGW*|MSYS*|CYGWIN*) unreadable_reason="Windows without icacls: chmod cannot remove NTFS read access; case 10 was not checked" ;;
  esac
fi
if cat "$repo/.sanitize-patterns" >/dev/null 2>&1; then
  echo "  skip pre-commit: unreadable denylist ($unreadable_reason)"
else
  echo "host = zaphod.example.invalid" > "$repo/c.txt"
  git -C "$repo" add c.txt
  rc=0
  ( cd "$repo" && git commit -q -m "add c" ) >/dev/null 2>&1 || rc=$?
  check "pre-commit: a denylist that cannot be read refuses the commit" 1 "$rc"
  git -C "$repo" reset -q
fi
rm -f "$repo/.sanitize-patterns"

echo ""
# A failed root lookup must refuse the scan, not invent /.sanitize-patterns and
# report a clean result after skipping the personal-data check.
rc=0
output=$(sh -c '. "$1/_scan.sh"; git() { return 1; }; scan_text test clean' sh "$hooks" 2>&1) || rc=$?
check "scanner: an unresolved repository root refuses the scan" 1 "$rc"
rc=0
printf '%s' "$output" | grep -q 'cannot determine the repository root' || rc=$?
check "scanner: an unresolved repository root has a specific diagnostic" 0 "$rc"

# The installer must also finish with a clear failure when Git cannot locate the denylist.
mkdir -p "$repo/scripts" "$repo/.githooks"
cp "$hooks/../scripts/enable-guard.sh" "$repo/scripts/"
cp "$hooks/commit-msg" "$hooks/pre-commit" "$hooks/pre-push" "$hooks/_scan.sh" "$repo/.githooks/"
printf '%s\n' '.sanitize-patterns*' > "$repo/.gitignore"
rc=0
output=$(bash -c '
  git() { if [ "$1" = rev-parse ]; then return 1; fi; command git "$@"; }
  export -f git
  bash "$1"
' bash "$repo/scripts/enable-guard.sh" 2>&1) || rc=$?
check "installer: an unresolved repository root prevents success" 1 "$rc"
rc=0
printf '%s' "$output" | grep -q 'NOT done' || rc=$?
check "installer: an unresolved repository root reaches the final diagnostic" 0 "$rc"
git -C "$repo" config core.hooksPath "$hooks"

# A successful enumeration says nothing about whether blob contents can be read.
# The shim fails only the content operation, leaving rev-list and batch-check real.
real_git=$(command -v git)
mkdir -p "$repo/fakebin"
cat > "$repo/fakebin/git" <<'SHIM'
#!/bin/sh
if [ "$1" = cat-file ] && [ "$2" = "$FAIL_CONTENT" ]; then
  printf '%s\n' 'incomplete content'
  exit 70
fi
exec "$REAL_GIT" "$@"
SHIM
chmod +x "$repo/fakebin/git"
for operation in --batch blob; do
  # Force the precise pass for the second case; do not rely on the final verdict
  # (a real secret would also refuse). Check the content-read diagnostic as well.
  if [ "$operation" = blob ]; then
    echo "$token" > "$repo/content.txt"
    git -C "$repo" add content.txt
    git -C "$repo" -c core.hooksPath= commit -qm 'content fixture'
    head=$(git -C "$repo" rev-parse HEAD)
  fi
  rc=0
  output=$(printf 'refs/heads/main %s refs/heads/main %s\n' "$head" "$zero" \
    | ( cd "$repo" && PATH="$repo/fakebin:$PATH" REAL_GIT="$real_git" FAIL_CONTENT="$operation" \
        sh "$hooks/pre-push" origin https://example.invalid/x.git ) 2>&1) || rc=$?
  check "pre-push: failed cat-file $operation refuses publication" 1 "$rc"
  rc=0
  printf '%s' "$output" | grep -q 'could not read blob content' || rc=$?
  check "pre-push: failed cat-file $operation reports the read failure" 0 "$rc"
done

# The ignore rules cover ordinary staging and the hook covers forced staging.
# Include a nested path that Git quotes when reporting names in the index.
cp "$hooks/../.gitignore" "$repo/.gitignore"
mkdir -p "$repo/settings" "$repo/журнал" "$repo/TrayMonR/target" "$repo/output" "$repo/.tmp" "$repo/tests/TrayMon.Tests/TestResults"
set -- TrayMonR/target/cache output/build .tmp/sample tests/TrayMon.Tests/TestResults/results \
  ChooseSensorsOnFirstRun FINDINGS.md IDEAS-archive.pdf TrayMon.json.0123456789abcdef0123456789abcdef.tmp \
  settings/TrayMon.json.123.456.conflict \
  settings/TrayMon.json.123.456.rollback \
  TrayMon.csv.1 'журнал/TrayMon.csv.old' 'журнал/TrayMon.csv.old.2'
for runtime do
  printf 'local state\n' > "$repo/$runtime"
  rc=0
  git -C "$repo" add -- "$runtime" >/dev/null 2>&1 || rc=$?
  check "git add: $runtime is ignored" 1 "$rc"
done
git -C "$repo" add -f -- "$@"
rc=0
output=$(git -C "$repo" -c core.quotePath=true commit -q -m 'add runtime copies' 2>&1) || rc=$?
check 'pre-commit: forced runtime copies block the commit' 1 "$rc"
reported=$(printf '%s\n' "$output" | awk -F/ '/^  / { sub(/^  /, "", $NF); sub(/"$/, "", $NF); print $NF }')
for runtime do
  rc=0
  printf '%s\n' "$reported" | grep -Fxq -- "${runtime##*/}" || rc=$?
  check "pre-commit: $runtime is reported" 0 "$rc"
done
git -C "$repo" reset -q

printf '{}\n' > "$repo/TrayMon.json.example"
printf 'sample\n' > "$repo/TrayMon.csv.example"
git -C "$repo" add -- TrayMon.json.example TrayMon.csv.example
rc=0
git -C "$repo" commit -q -m 'add example files' >/dev/null 2>&1 || rc=$?
check 'pre-commit: example files are accepted' 0 "$rc"

echo "passed $passed, failed $failed"
[ "$failed" -eq 0 ]
