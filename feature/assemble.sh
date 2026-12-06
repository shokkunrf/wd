#!/bin/sh
# Writes the feature to <out dir>/wd for `devcontainer features publish <out dir>`.
set -eu

die() {
  echo "assemble: error: $*" >&2
  exit 1
}

regular() {
  [ -f "$1" ] && [ ! -L "$1" ]
}

replace_once() {
  [ "$(grep -c -x -e "$1" "$3")" = 1 ] || die "$3 must have exactly one line $1"
  sed "s/^$1\$/$2/" "$3" >"$3.tmp"
  mv "$3.tmp" "$3"
  grep -q -x -F -e "$2" "$3" || die "the version was not written to $3"
}

main() {
  [ $# = 4 ] || die "usage: feature/assemble.sh <wd binary> <notices dir> <version> <out dir>"
  binary="$1"
  notices="$2"
  version="$3"
  out="$4"
  repo="$(cd "$(dirname "$0")/.." && pwd)"

  case $version in
  '' | *[!0-9A-Za-z.-]*) die "not a version: $version" ;;
  esac
  identifier='(0|[1-9][0-9]*|[0-9]*[A-Za-z-][0-9A-Za-z-]*)'
  printf '%s\n' "$version" | grep -Eq "^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(-$identifier(\.$identifier)*)?\$" || die "not a version: $version"
  regular "$binary" || die "not a regular file: $binary"
  for name in LICENSE THIRD-PARTY-NOTICES.txt COPYRIGHT-rust-library.html; do
    regular "$notices/$name" || die "not a regular file: $notices/$name"
  done

  for source in feature/wd kit/git-credential-wd kit/gh kit/hooks/pre-push kit/templates skills; do
    if [ ! -e "$repo/$source" ] && [ ! -L "$repo/$source" ]; then
      [ "$source" = skills ] || die "$repo/$source is missing"
      continue
    fi
    bad="$(find "$repo/$source" ! -type f ! -type d)"
    [ -z "$bad" ] || die "$source has a file that is neither a regular file nor a directory"
  done

  [ ! -e "$out/wd" ] || die "$out/wd exists"
  mkdir -p "$out"
  mkdir "$out/wd"
  cp "$repo/feature/wd/devcontainer-feature.json" "$repo/feature/wd/install.sh" "$out/wd/"
  replace_once '  "version": "0.0.0",' "  \"version\": \"$version\"," "$out/wd/devcontainer-feature.json"
  replace_once 'VERSION=""' "VERSION=\"$version\"" "$out/wd/install.sh"
  chmod 0755 "$out/wd/install.sh"

  payload="$out/wd/payload"
  mkdir -p "$payload/hooks"
  install -m 0755 "$binary" "$payload/wd"
  install -m 0755 "$repo/kit/git-credential-wd" "$repo/kit/gh" "$payload/"
  install -m 0755 "$repo/kit/hooks/pre-push" "$payload/hooks/pre-push"
  cp -RP "$repo/kit/templates" "$payload/templates"
  [ ! -d "$repo/skills" ] || cp -RP "$repo/skills" "$payload/skills"
  for name in LICENSE THIRD-PARTY-NOTICES.txt COPYRIGHT-rust-library.html; do
    install -m 0644 "$notices/$name" "$payload/$name"
  done

  listed="$payload/executables.tmp"
  {
    printf '%s\n' wd git-credential-wd gh hooks/pre-push
    for tree in templates skills; do
      [ ! -d "$payload/$tree" ] || (cd "$payload" && find "$tree" -type f -perm -u+x)
    done
  } >"$listed"
  LC_ALL=C sort -o "$payload/executables" "$listed"
  rm "$listed"
}

main "$@"
