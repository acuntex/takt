#!/usr/bin/env bash
# Release notes from the Conventional Commits between two tags: `main` takes squash merges, so each
# commit subject is a pull request title. Usage: release-notes.sh <previous-tag> <tag>
# Groups by type, leaves the `chore(release)` commit out and marks a `!` as breaking.
set -euo pipefail

[ $# -eq 2 ] || { echo "usage: release-notes.sh <previous-tag> <tag>" >&2; exit 2; }
prev=$1
tag=$2
git rev-parse -q --verify "refs/tags/$prev" >/dev/null || { echo "no tag $prev" >&2; exit 1; }
git rev-parse -q --verify "refs/tags/$tag" >/dev/null || { echo "no tag $tag" >&2; exit 1; }

subjects=$(git log --first-parent --format=%s "refs/tags/$prev..refs/tags/$tag" | grep -v '^chore(release)' || true)
re='^([a-z]+)(\(([^()]+)\))?(!)?: (.+)$'

# One section: heading, then the lines whose type is in the pattern.
section() {
  local heading=$1 types=$2 body="" line
  while IFS= read -r line; do
    [ -n "$line" ] || continue
    if [[ $line =~ $re ]]; then
      local type=${BASH_REMATCH[1]} scope=${BASH_REMATCH[3]} bang=${BASH_REMATCH[4]} text=${BASH_REMATCH[5]}
      [[ "|$types|" == *"|$type|"* ]] || continue
      body+="- ${scope:+$scope: }$text${bang:+ **breaking**}"$'\n'
    fi
  done <<<"$subjects"
  [ -z "$body" ] || printf '### %s\n\n%s\n' "$heading" "$body"
}

section "Features" "feat"
section "Fixes" "fix"
section "Performance" "perf"
section "Documentation" "docs"
# Everything else: the remaining types and subjects that are not Conventional Commits.
other=""
while IFS= read -r line; do
  [ -n "$line" ] || continue
  if [[ $line =~ $re ]]; then
    case "${BASH_REMATCH[1]}" in feat | fix | perf | docs) continue ;; esac
    other+="- ${BASH_REMATCH[3]:+${BASH_REMATCH[3]}: }${BASH_REMATCH[5]}${BASH_REMATCH[4]:+ **breaking**}"$'\n'
  else
    other+="- $line"$'\n'
  fi
done <<<"$subjects"
[ -z "$other" ] || printf '### Other changes\n\n%s\n' "$other"
printf '**Full changelog**: https://github.com/%s/compare/%s...%s\n' "${GITHUB_REPOSITORY:-acuntex/takt}" "$prev" "$tag"
