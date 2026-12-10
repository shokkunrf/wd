#!/bin/sh
# Usage: curl -fsSL https://github.com/shokkunrf/wd/releases/download/v<version>/install.sh | sh
#        curl -fsSL https://github.com/shokkunrf/wd/releases/download/v<version>/install.sh | sh -s -- --container
set -eu

VERSION=""
INSTALL_DIR="${WD_INSTALL_DIR:-/usr/local/bin}"
DEST=/usr/local/wd
ARCHIVE=wd-linux-x86_64

tmp=""
new=""
old=""

die() {
  echo "install: error: $*" >&2
  exit 1
}

cleanup() {
  # An interrupt between moving the previous install aside and moving the new one in must not lose it.
  if [ -n "$old" ] && [ ! -e "$DEST" ] && [ ! -L "$DEST" ] && mv "$old" "$DEST"; then
    old=""
  fi
  [ -z "$tmp" ] || rm -rf "$tmp"
  [ -z "$new" ] || rm -rf "$new"
  [ -z "$old" ] || rm -rf "$old"
}

need() {
  for cmd in "$@"; do
    command -v "$cmd" >/dev/null 2>&1 || die "$cmd is required"
  done
}

regular() {
  [ -f "$1" ] && [ ! -L "$1" ]
}

fetch() {
  if command -v curl >/dev/null 2>&1; then
    curl -fsSL -o "$2" "$1" || die "cannot download $1"
  elif command -v wget >/dev/null 2>&1; then
    wget -qO "$2" "$1" || die "cannot download $1"
  else
    die "curl or wget is required"
  fi
}

# Leaves the archive extracted in $tmp/$ARCHIVE once its checksum matches the one in SHA256SUMS.
download() {
  url="https://github.com/shokkunrf/wd/releases/download/v$VERSION"
  tmp="$(mktemp -d)" || die "cannot make a temporary directory"
  fetch "$url/$ARCHIVE.tar.gz" "$tmp/$ARCHIVE.tar.gz"
  fetch "$url/SHA256SUMS" "$tmp/SHA256SUMS"

  expected=""
  entries=0
  while read -r sum file || [ -n "$sum" ]; do
    case $file in
    "$ARCHIVE.tar.gz" | "*$ARCHIVE.tar.gz")
      expected="$sum"
      entries=$((entries + 1))
      ;;
    esac
  done <"$tmp/SHA256SUMS"
  [ "$entries" = 1 ] || die "SHA256SUMS must have exactly one entry for $ARCHIVE.tar.gz"
  actual="$(sha256sum <"$tmp/$ARCHIVE.tar.gz")" || die "cannot compute the checksum of $ARCHIVE.tar.gz"
  [ "${actual%% *}" = "$expected" ] || die "checksum mismatch for $ARCHIVE.tar.gz"

  tar -xzf "$tmp/$ARCHIVE.tar.gz" -C "$tmp" || die "cannot extract $ARCHIVE.tar.gz"
}

install_host() {
  need sha256sum tar mktemp install
  [ -d "$INSTALL_DIR" ] || die "install directory does not exist: $INSTALL_DIR"
  download
  regular "$tmp/$ARCHIVE/wd" || die "$ARCHIVE.tar.gz has no regular file $ARCHIVE/wd"
  if [ -w "$INSTALL_DIR" ]; then
    install -m 0755 "$tmp/$ARCHIVE/wd" "$INSTALL_DIR/wd"
  elif command -v sudo >/dev/null 2>&1; then
    sudo install -m 0755 "$tmp/$ARCHIVE/wd" "$INSTALL_DIR/wd"
  else
    die "cannot write to $INSTALL_DIR and sudo is not available"
  fi
  "$INSTALL_DIR/wd" --version
}

# The new directory is made beside $DEST so that the final move is a rename.
install_container() {
  need sha256sum tar mktemp install mv rm
  download
  for name in wd LICENSE THIRD-PARTY-NOTICES.txt COPYRIGHT-rust-library.html; do
    regular "$tmp/$ARCHIVE/$name" || die "$ARCHIVE.tar.gz has no regular file $ARCHIVE/$name"
  done

  umask 022
  new="$(mktemp -d "$DEST.XXXXXX")" || die "cannot make a directory in $(dirname "$DEST")"
  chmod 0755 "$new"
  install -d -m 0755 "$new/hooks" "$new/licenses"
  install -m 0755 "$tmp/$ARCHIVE/wd" "$new/wd"
  for name in LICENSE THIRD-PARTY-NOTICES.txt COPYRIGHT-rust-library.html; do
    install -m 0644 "$tmp/$ARCHIVE/$name" "$new/licenses/$name"
  done
  cat >"$new/gh" <<'EOF'
#!/bin/sh
# PATH finds this file before the real gh and wd decides, so it only hands over.
exec /usr/local/wd/wd internal gh "$@"
EOF
  cat >"$new/hooks/pre-push" <<'EOF'
#!/bin/sh
# Git runs this file by name and wd decides, so it only hands over.
exec /usr/local/wd/wd internal pre-push "$@"
EOF
  chmod 0755 "$new/gh" "$new/hooks/pre-push"

  found="$("$new/wd" --version)" || die "cannot run the wd of $ARCHIVE.tar.gz"
  [ "$found" = "$VERSION" ] || die "the wd of $ARCHIVE.tar.gz is $found, not $VERSION"

  [ ! -L "$DEST" ] || die "$DEST is a symlink"
  if [ -e "$DEST" ]; then
    old="$new.old"
    mv "$DEST" "$old" || die "cannot move $DEST aside"
  fi
  if ! mv "$new" "$DEST"; then
    if [ -z "$old" ] || mv "$old" "$DEST"; then
      die "cannot move the new directory to $DEST"
    fi
    kept="$old"
    old=""
    die "cannot move the new directory to $DEST, and the previous one is left at $kept"
  fi
  "$DEST/wd" --version
}

# Everything runs from main so that a truncated download runs nothing.
main() {
  [ -n "$VERSION" ] || die "use the install.sh attached to a release"
  container=no
  case $# in
  0) ;;
  1)
    [ "$1" = --container ] || die "usage: install.sh [--container]"
    container=yes
    ;;
  *) die "usage: install.sh [--container]" ;;
  esac
  need id uname
  if [ "$container" = yes ] && [ "$(id -u)" != 0 ]; then
    die "--container must run as root"
  fi
  platform="$(uname -s)-$(uname -m)"
  [ "$platform" = Linux-x86_64 ] || die "only Linux x86_64 is supported: $platform"

  trap cleanup EXIT
  trap 'exit 1' HUP INT TERM
  if [ "$container" = yes ]; then
    install_container
  else
    install_host
  fi
}

main "$@"
