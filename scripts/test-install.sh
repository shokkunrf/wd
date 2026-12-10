#!/bin/sh
# Usage: test-install.sh root|nonroot; runs in a container without network, with the output of package-release.sh in $RELEASES/release, release-ci and release-wrong.
set -eu

RELEASES="${RELEASES:-/releases}"
VERSION="${VERSION:?}"
CI_VERSION="${CI_VERSION:?}"
FAKE_DIR=/tmp/test-install-fake
WORK=/tmp/test-install-work
INSTALL_TMP=/tmp/test-install-tmp
DEST=/usr/local/wd

fail() {
  echo "::error::$*"
  exit 1
}

# A curl and a wget that copy the file named by the last part of the URL from $FAKE_RELEASE, and take only the arguments that install.sh passes.
make_fakes() {
  mkdir -p "$FAKE_DIR/curl" "$FAKE_DIR/wget"
  cat >"$FAKE_DIR/curl/curl" <<'EOF'
#!/bin/sh
[ $# = 4 ] && [ "$1 $2" = "-fsSL -o" ] || { echo "fake curl: unexpected arguments: $*" >&2; exit 2; }
case $4 in
"https://github.com/shokkunrf/wd/releases/download/v$FAKE_VERSION/"*) ;;
*) echo "fake curl: unexpected URL: $4" >&2; exit 22 ;;
esac
cp "$FAKE_RELEASE/${4##*/}" "$3"
EOF
  cat >"$FAKE_DIR/wget/wget" <<'EOF'
#!/bin/sh
[ $# = 3 ] && [ "$1" = -qO ] || { echo "fake wget: unexpected arguments: $*" >&2; exit 2; }
case $3 in
"https://github.com/shokkunrf/wd/releases/download/v$FAKE_VERSION/"*) ;;
*) echo "fake wget: unexpected URL: $3" >&2; exit 8 ;;
esac
cp "$FAKE_RELEASE/${3##*/}" "$2"
EOF
  chmod 0755 "$FAKE_DIR/curl/curl" "$FAKE_DIR/wget/wget"
}

# install_from <release dir> <version the fake serves> <curl|wget> [install.sh arguments]; runs the install.sh of the release dir
install_from() {
  release="$1"
  version="$2"
  tool="$3"
  shift 3
  FAKE_RELEASE="$release" FAKE_VERSION="$version" PATH="$FAKE_DIR/$tool:$PATH" TMPDIR="$INSTALL_TMP" sh "$release/install.sh" "$@"
}

# An mv that sends TERM to the shell that runs install.sh once it has moved $DEST aside, which is how an interrupt arrives between the two moves. The shell handles the signal when mv returns.
make_interrupting_mv() {
  mkdir -p "$FAKE_DIR/mv"
  cat >"$FAKE_DIR/mv/mv" <<'EOF'
#!/bin/sh
"$REAL_MV" "$@" || exit
[ "$1" != "$FAKE_DEST" ] || kill -TERM "$PPID"
EOF
  chmod 0755 "$FAKE_DIR/mv/mv"
}

# refuses <message> <command...>
refuses() {
  message="$1"
  shift
  if output="$("$@" 2>&1)"; then
    fail "$* succeeded but must stop with: $message"
  fi
  case $output in
  *"$message"*) ;;
  *) fail "$* did not stop with \"$message\": $output" ;;
  esac
}

check_mode() {
  [ "$(stat -c "%a %U:%G" "$DEST/$2")" = "$1 root:root" ] || fail "$DEST/$2 is not $1 root:root"
}

check_layout() {
  expected="$DEST
$DEST/gh
$DEST/hooks
$DEST/hooks/pre-push
$DEST/licenses
$DEST/licenses/COPYRIGHT-rust-library.html
$DEST/licenses/LICENSE
$DEST/licenses/THIRD-PARTY-NOTICES.txt
$DEST/wd"
  [ "$(find "$DEST" | LC_ALL=C sort)" = "$expected" ] || fail "$DEST has other files than the wd, the shims and the licenses"
  for path in wd gh hooks/pre-push; do
    check_mode 755 "$path"
  done
  for path in hooks licenses; do
    check_mode 755 "$path"
  done
  for path in licenses/LICENSE licenses/THIRD-PARTY-NOTICES.txt licenses/COPYRIGHT-rust-library.html; do
    check_mode 644 "$path"
  done
  [ "$(stat -c "%a %U:%G" "$DEST")" = "755 root:root" ] || fail "$DEST is not 755 root:root"
}

# Nothing is left of an install that stopped or finished.
check_clean() {
  left="$(find /usr/local -maxdepth 1 -name 'wd.*')"
  [ -z "$left" ] || fail "an install left $left"
  [ -z "$(ls -A "$INSTALL_TMP")" ] || fail "an install left files in its temporary directory"
}

# shim_hands_over <shim> <verb>
shim_hands_over() {
  for code in 0 1 9; do
    output="$(printf 'in\n' | WD_PROBE=probe WD_EXIT="$code" "$1" get '' 'a b' --help "\$HOME")" && status=0 || status=$?
    [ "$status" = "$code" ] || fail "$1 returned $status, not $code"
    [ "$output" = "args: [internal] [$2] [get] [] [a b] [--help] [\$HOME]
env:probe
stdin:in" ] || fail "$1 did not hand over to wd internal $2: $output"
  done
}

run_root() {
  [ ! -e "$DEST" ] || fail "$DEST exists before the test"
  mkdir -p /tmp/test-install-bin

  refuses "usage: install.sh [--container]" install_from "$RELEASES/release" "$VERSION" curl --bogus
  refuses "usage: install.sh [--container]" install_from "$RELEASES/release" "$VERSION" curl --container extra
  refuses "install directory does not exist" env WD_INSTALL_DIR=/tmp/test-install-missing FAKE_RELEASE="$RELEASES/release" FAKE_VERSION="$VERSION" PATH="$FAKE_DIR/curl:$PATH" sh "$RELEASES/release/install.sh"
  if ! command -v curl >/dev/null 2>&1 && ! command -v wget >/dev/null 2>&1; then
    refuses "curl or wget is required" sh "$RELEASES/release/install.sh" --container
  fi

  WD_INSTALL_DIR=/tmp/test-install-bin install_from "$RELEASES/release" "$VERSION" curl >/dev/null
  [ "$(ls /tmp/test-install-bin)" = wd ] || fail "the host install put other files than wd in the install directory"
  [ "$(stat -c %a /tmp/test-install-bin/wd)" = 755 ] || fail "the host install did not make wd 755"
  [ "$(/tmp/test-install-bin/wd --version)" = "$VERSION" ] || fail "the host install is not $VERSION"
  [ ! -e "$DEST" ] || fail "the host install made $DEST"
  check_clean

  install_from "$RELEASES/release" "$VERSION" curl --container >/dev/null
  install_from "$RELEASES/release" "$VERSION" curl --container >/dev/null
  [ "$("$DEST/wd" --version)" = "$VERSION" ] || fail "the installed wd is not $VERSION"
  check_layout
  check_clean

  touch "$DEST/stale"
  install_from "$RELEASES/release-ci" "$CI_VERSION" wget --container >/dev/null
  [ ! -e "$DEST/stale" ] || fail "an install kept a file of the previous one"
  [ "$("$DEST/wd" --version)" = "$CI_VERSION" ] || fail "the installed wd is not $CI_VERSION"
  check_layout
  check_clean
  shim_hands_over "$DEST/gh" gh
  shim_hands_over "$DEST/hooks/pre-push" pre-push

  touch "$DEST/marker"
  mkdir -p "$WORK/tampered" "$WORK/no-entry" "$WORK/empty"
  cp "$RELEASES/release-ci/install.sh" "$WORK/empty/"
  cp "$RELEASES"/release-ci/* "$WORK/tampered/"
  chmod u+w "$WORK"/tampered/*
  echo x >>"$WORK/tampered/wd-linux-x86_64.tar.gz"
  cp "$RELEASES"/release-ci/* "$WORK/no-entry/"
  chmod u+w "$WORK"/no-entry/*
  : >"$WORK/no-entry/SHA256SUMS"
  refuses "checksum mismatch" install_from "$WORK/tampered" "$CI_VERSION" curl --container
  refuses "exactly one entry" install_from "$WORK/no-entry" "$CI_VERSION" curl --container
  refuses "cannot download" install_from "$WORK/empty" "$CI_VERSION" wget --container
  refuses "cannot download" install_from "$RELEASES/release-ci" "$VERSION" curl --container
  refuses "is 0.0.0-ci.2, not $CI_VERSION" install_from "$RELEASES/release-wrong" "$CI_VERSION" curl --container
  [ -e "$DEST/marker" ] || fail "a refused install changed $DEST"
  [ "$("$DEST/wd" --version)" = "$CI_VERSION" ] || fail "a refused install changed $DEST"
  check_clean

  make_interrupting_mv
  REAL_MV="$(command -v mv)"
  if (
    export REAL_MV FAKE_DEST="$DEST" PATH="$FAKE_DIR/mv:$PATH"
    install_from "$RELEASES/release" "$VERSION" curl --container >"$WORK/interrupted.log" 2>&1
  ); then
    fail "an install that was interrupted between the two moves succeeded"
  fi
  [ ! -s "$WORK/interrupted.log" ] || fail "an install that was interrupted between the two moves printed: $(cat "$WORK/interrupted.log")"
  [ -e "$DEST/marker" ] || fail "an install interrupted between the two moves lost the previous $DEST"
  [ "$("$DEST/wd" --version)" = "$CI_VERSION" ] || fail "an install interrupted between the two moves changed $DEST"
  check_clean

  rm "$DEST/marker"
  mv "$DEST" /tmp/test-install-kept
  ln -s /tmp/test-install-kept "$DEST"
  refuses "is a symlink" install_from "$RELEASES/release-ci" "$CI_VERSION" curl --container
  [ "$(readlink "$DEST")" = /tmp/test-install-kept ] || fail "a refused install changed the symlink $DEST"
  [ "$(/tmp/test-install-kept/wd --version)" = "$CI_VERSION" ] || fail "a refused install changed the directory behind $DEST"
  check_clean
}

run_nonroot() {
  [ ! -e "$DEST" ] || fail "$DEST exists before the test"
  refuses "must run as root" install_from "$RELEASES/release" "$VERSION" curl --container
  [ ! -e "$DEST" ] || fail "an install that is not root made $DEST"
  check_clean
}

main() {
  [ $# = 1 ] || fail "usage: test-install.sh root|nonroot"
  rm -rf "$FAKE_DIR" "$WORK" "$INSTALL_TMP"
  mkdir -p "$WORK" "$INSTALL_TMP"
  make_fakes
  case $1 in
  root) run_root ;;
  nonroot) run_nonroot ;;
  *) fail "usage: test-install.sh root|nonroot" ;;
  esac
  echo "install.sh passed the $1 tests"
}

main "$@"
