#!/bin/sh
# Writes wd-linux-x86_64.tar.gz, SHA256SUMS and the install.sh that carries the version to <out dir>.
set -eu

die() {
  echo "package-release: error: $*" >&2
  exit 1
}

regular() {
  [ -f "$1" ] && [ ! -L "$1" ]
}

main() {
  [ $# = 4 ] || die "usage: scripts/package-release.sh <wd binary> <notices dir> <version> <out dir>"
  binary="$1"
  notices="$2"
  version="$3"
  out="$4"
  repo="$(cd "$(dirname "$0")/.." && pwd)"
  archive=wd-linux-x86_64

  identifier='(0|[1-9][0-9]*|[0-9]*[A-Za-z-][0-9A-Za-z-]*)'
  printf '%s\n' "$version" | grep -Eq "^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(-$identifier(\.$identifier)*)?\$" || die "not a version: $version"
  regular "$binary" || die "not a regular file: $binary"
  for name in LICENSE THIRD-PARTY-NOTICES.txt COPYRIGHT-rust-library.html; do
    regular "$notices/$name" || die "not a regular file: $notices/$name"
  done
  [ "$(grep -c -x 'VERSION=""' "$repo/install.sh")" = 1 ] || die "install.sh must have exactly one line VERSION=\"\""
  [ ! -e "$out" ] || die "$out exists"

  stage="$(mktemp -d)"
  trap 'rm -rf "$stage"' EXIT
  mkdir -p "$out" "$stage/$archive"
  install -m 0755 "$binary" "$stage/$archive/wd"
  for name in LICENSE THIRD-PARTY-NOTICES.txt COPYRIGHT-rust-library.html; do
    install -m 0644 "$notices/$name" "$stage/$archive/$name"
  done
  tar --sort=name --owner=0 --group=0 --numeric-owner -czf "$out/$archive.tar.gz" -C "$stage" "$archive"
  (cd "$out" && sha256sum "$archive.tar.gz" >SHA256SUMS)
  sed "s/^VERSION=\"\"\$/VERSION=\"$version\"/" "$repo/install.sh" >"$out/install.sh"
  grep -qx "VERSION=\"$version\"" "$out/install.sh" || die "the version was not written to install.sh"
  chmod 0755 "$out/install.sh"
}

main "$@"
