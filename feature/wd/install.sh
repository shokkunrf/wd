#!/bin/sh
# The devcontainer CLI runs this as root after it sets every file here to 0755, so only payload/executables says which files are executable.
set -eu

VERSION=""
DEST=/usr/local/wd
NEW=/usr/local/wd.new
OLD=/usr/local/wd.old

die() {
  echo "wd feature: error: $*" >&2
  exit 1
}

# Everything runs from main so that a truncated file runs nothing.
main() {
  [ -n "$VERSION" ] || die "use the feature assembled by the release"
  [ "$(id -u)" = 0 ] || die "must run as root"
  [ "$(uname -m)" = x86_64 ] || die "the wd feature has only x86_64: $(uname -m)"
  for path in "$DEST" "$NEW" "$OLD"; do
    [ ! -L "$path" ] || die "$path is a symlink"
  done
  cd "$(dirname "$0")"
  [ -d payload ] || die "payload/ is missing"
  bad="$(find payload ! -type f ! -type d)"
  if [ -n "$bad" ]; then
    die "payload/ has a file that is neither a regular file nor a directory"
  fi

  umask 022
  rm -rf "$NEW" "$OLD"
  trap 'rm -rf "$NEW" "$OLD"' EXIT
  install -d -m 0755 "$NEW" "$NEW/hooks" "$NEW/licenses"
  install -m 0644 payload/wd payload/git-credential-wd payload/gh "$NEW/"
  install -m 0644 payload/hooks/pre-push "$NEW/hooks/pre-push"
  install -m 0644 payload/LICENSE payload/THIRD-PARTY-NOTICES.txt payload/COPYRIGHT-rust-library.html "$NEW/licenses/"
  for tree in skills templates; do
    [ -d "payload/$tree" ] || continue
    cp -RP "payload/$tree" "$NEW/$tree"
    find "$NEW/$tree" -type d -exec chmod 0755 {} +
    find "$NEW/$tree" -type f -exec chmod 0644 {} +
  done
  [ -d "$NEW/templates" ] || die "payload/templates is missing"

  [ -f payload/executables ] || die "payload/executables is missing"
  while IFS= read -r path || [ -n "$path" ]; do
    case $path in
    '' | /* | .. | ../* | */.. | */../*) die "payload/executables has an invalid path: $path" ;;
    esac
    { [ -f "payload/$path" ] && [ ! -L "payload/$path" ] && [ -f "$NEW/$path" ] && [ ! -L "$NEW/$path" ]; } || die "payload/executables lists $path, which is not a file of the payload"
    chmod 0755 "$NEW/$path"
  done <payload/executables
  for path in wd git-credential-wd gh hooks/pre-push; do
    [ -x "$NEW/$path" ] || die "payload/executables does not list $path"
  done

  found="$("$NEW/wd" --version)" || die "cannot run the wd in payload/"
  [ "$found" = "$VERSION" ] || die "the wd in payload/ is $found, not $VERSION"

  if [ -e "$DEST" ]; then
    mv "$DEST" "$OLD"
  fi
  mv "$NEW" "$DEST"
  rm -rf "$OLD"
}

main "$@"
