#!/bin/sh
# test_unit.sh — unit tests for wd
set -eu

cd "$(dirname "$0")/.."
. tests/test_helpers.sh

WD_TESTING=1
export WD_TESTING
. src/wd.sh

# ============================================================
describe "parse_repo_url"
# ============================================================

it "parses git@ SSH URL"
_result=$(parse_repo_url "git@github.com:owner/repo.git")
assert_eq "github.com/owner/repo" "$_result"

it "parses git@ SSH URL without .git"
_result=$(parse_repo_url "git@github.com:owner/repo")
assert_eq "github.com/owner/repo" "$_result"

it "parses custom host SSH URL"
_result=$(parse_repo_url "git@gitlab.com:owner/repo.git")
assert_eq "gitlab.com/owner/repo" "$_result"

it "rejects non-SSH URL"
assert_exit_code 1 parse_repo_url "https://github.com/owner/repo"

it "rejects invalid input"
assert_exit_code 1 parse_repo_url "invalid"

# ============================================================
describe "main dispatch"
# ============================================================

it "shows version with --version"
_result=$(main --version)
assert_contains "$_result" "wd version"

it "shows help with --help"
_result=$(main --help)
assert_contains "$_result" "Usage:"

it "shows help with no arguments"
_result=$(main "")
assert_contains "$_result" "Usage:"

it "exits with error for unknown command"
assert_exit_code 1 main "nonexistent"

# ============================================================
describe "release selection"
# ============================================================

_releases='[
  {
    "tag_name": "v2.0.0",
    "draft": false,
    "prerelease": false
  },
  {
    "tag_name": "v2.1.0-rc.1",
    "draft": false,
    "prerelease": true
  },
  {
    "tag_name": "v1.11.0",
    "draft": false,
    "prerelease": true
  },
  {
    "tag_name": "v1.10.10",
    "draft": false,
    "prerelease": false
  },
  {
    "tag_name": "v1.10.2",
    "draft": false,
    "prerelease": false
  },
  {
    "tag_name": "v1.9.3",
    "draft": false,
    "prerelease": false
  },
  {
    "tag_name": "v10.0.0",
    "draft": false,
    "prerelease": false
  }
]'
_only_v1='[
  {
    "tag_name": "v1.2.0",
    "prerelease": false
  }
]'

it "picks the newest release of wd 1 by version, not by order, and skips pre-releases"
_result=$(printf '%s\n' "$_releases" | latest_v1_release)
assert_eq "v1.10.10" "$_result"

it "picks the newest later major version by version"
_result=$(printf '%s\n' "$_releases" | latest_later_major_release)
assert_eq "v10.0.0" "$_result"

it "prints nothing when there is no later major version"
_result=$(printf '%s\n' "$_only_v1" | latest_later_major_release)
assert_eq "" "$_result"

it "prints nothing when there is no release of wd 1"
_result=$(printf '%s\n' '"tag_name": "v2.0.0",' '"prerelease": false' | latest_v1_release)
assert_eq "" "$_result"

it "runs install.sh of the newest release of wd 1 and tells of the later major version"
_result=$(
  fetch() {
    case "$1" in
    https://api.github.com/*) printf '%s\n' "$_releases" ;;
    *) printf 'echo "ran %s"\n' "$1" ;;
    esac
  }
  cmd_update 2>&1
)
assert_contains "$_result" "ran https://github.com/shokkunrf/wd/releases/download/v1.10.10/install.sh"
assert_contains "$_result" "v10.0.0 is a later major version"

it "stops when there is no release of wd 1"
_result=$(
  fetch() {
    printf '%s\n' '"tag_name": "v2.0.0",' '"prerelease": false'
  }
  cmd_update 2>&1
) || true
assert_contains "$_result" "Failed to find a release of wd 1"
assert_not_contains "$_result" "ran"

test_summary
