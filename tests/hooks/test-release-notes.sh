#!/usr/bin/env bash
# Tests for scripts/release-notes.sh. Run: bash tests/hooks/test-release-notes.sh
set -u
root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
script="$root/scripts/release-notes.sh"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
fail=0

git init -q -b main "$tmp/repo"
cd "$tmp/repo" || exit 1
git config user.email t@example.invalid
git config user.name t
commit() { git commit -q --allow-empty -m "$1"; }
commit "chore: start"
git tag v0.1.0
commit "feat(app): the cover nods on the beat (#10)"
commit "fix(daemon): keep the identity on a typo (#11)"
commit "perf(app): fewer uploads (#12)"
commit "docs: describe the settings (#13)"
commit "test(app): pin the fit (#14)"
commit "build(packaging): ship the app (#15)"
commit "feat(daemon)!: rename a field (#16)"
commit "chore(release): v0.2.0"
commit "not conventional at all"
git tag v0.2.0

out=$(bash "$script" v0.1.0 v0.2.0 2>&1); code=$?
check() { # description, pattern that must match the output
  if printf '%s\n' "$out" | grep -Eq -- "$2"; then echo "ok   $1"; else echo "FAIL $1"; fail=1; fi
}
absent() { # description, pattern that must not match
  if printf '%s\n' "$out" | grep -Eq -- "$2"; then echo "FAIL $1"; fail=1; else echo "ok   $1"; fi
}
[ "$code" -eq 0 ] && echo "ok   exits 0" || { echo "FAIL exit $code: $out"; fail=1; }
check "a features heading" '^### Features$'
check "a feature line" '^- app: the cover nods on the beat \(#10\)$'
check "a breaking change is marked" '^- daemon: rename a field \(#16\) \*\*breaking\*\*$'
check "a fixes heading" '^### Fixes$'
check "a fix line" '^- daemon: keep the identity on a typo \(#11\)$'
check "a performance heading" '^### Performance$'
check "a documentation heading" '^### Documentation$'
check "an other heading" '^### Other changes$'
check "tests and build go under other" '^- app: pin the fit \(#14\)$'
check "build goes under other" '^- packaging: ship the app \(#15\)$'
check "a non-conventional subject is kept" '^- not conventional at all$'
absent "the release commit itself is left out" 'chore\(release\)|release: v0.2.0'
absent "the commit before the range is left out" 'start'
check "the compare link" 'compare/v0.1.0\.\.\.v0.2.0'
first=$(printf '%s\n' "$out" | grep -n '^### ' | head -1 | cut -d: -f2)
[ "$first" = "### Features" ] && echo "ok   features come first" || { echo "FAIL order: $first"; fail=1; }

bash "$script" v0.1.0 >/dev/null 2>&1; [ $? -eq 2 ] && echo "ok   needs two arguments" || { echo "FAIL arguments"; fail=1; }
bash "$script" v0.1.0 v9.9.9 >/dev/null 2>&1; [ $? -ne 0 ] && echo "ok   unknown tag fails" || { echo "FAIL unknown tag"; fail=1; }

exit $fail
