#!/bin/sh
# Refresh the vendored upstream skill text; review the resulting diff in a pull request.
set -eu

REPO=mattpocock/skills
DIR=skills/grill

die() {
  echo "update-vendored-skills: error: $*" >&2
  exit 1
}

fetch() {
  gh api -H "Accept: application/vnd.github.raw" "repos/$REPO/contents/$1?ref=$sha" >"$2" || die "cannot fetch $1 from $REPO@$sha"
}

CDPATH='' cd -- "$(dirname -- "$0")/.."
command -v gh >/dev/null 2>&1 || die "gh is required"
sha="$(gh api "repos/$REPO/commits/main" --jq .sha)" || die "cannot resolve main of $REPO"
case $sha in '' | *[!0-9a-f]*) die "unexpected commit for main of $REPO: $sha" ;; esac
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
# Without this, dash skips the EXIT trap when a signal kills the script.
trap 'exit 1' HUP INT TERM

fetch skills/productivity/grilling/SKILL.md "$tmp/grilling.md"
fetch LICENSE "$tmp/LICENSE"
{
  echo "<!-- Vendored from $REPO@$sha (MIT License, see upstream-LICENSE), path: skills/productivity/grilling/SKILL.md. Do not edit: run scripts/update-vendored-skills.sh in shokkunrf/wd and review the diff. -->"
  cat "$tmp/grilling.md"
} >"$tmp/upstream-grilling.md"

# Replaced only after every fetch succeeded so that a failed fetch leaves the vendored files intact.
mv "$tmp/upstream-grilling.md" "$DIR/upstream-grilling.md"
mv "$tmp/LICENSE" "$DIR/upstream-LICENSE"
echo "updated: $DIR from $REPO@$sha"
