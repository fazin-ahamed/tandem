#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-only
#
# Tests packaging/install.sh against a real local HTTP server. It builds an archive from the
# release binary, serves it from 127.0.0.1, and runs the installer with a throwaway HOME for
# each case. It never touches the real home folder and never runs `tandem setup`.
#
#   cargo build --release --locked -p tandem-recorder
#   sh packaging/test-install.sh
#
# TANDEM_TEST_BINARY overrides the binary (default: target/release/tandem).

set -eu

here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/.." && pwd)
binary=${TANDEM_TEST_BINARY:-$repo/target/release/tandem}
[ -x "$binary" ] || { echo "test: no executable at $binary; build it first" >&2; exit 1; }

work=$(mktemp -d "${TMPDIR:-/tmp}/tandem-install-test.XXXXXX")
server_pid=
cleanup() {
  if [ -n "$server_pid" ]; then kill "$server_pid" 2>/dev/null || true; fi
  rm -rf "$work"
}
trap cleanup EXIT

sha256_of() {
  if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | awk '{ print $1 }'
  else shasum -a 256 "$1" | awk '{ print $1 }'
  fi
}

# The asset name this machine needs, mapped the same way install.sh maps it.
case "$(uname -s)-$(uname -m)" in
  Linux-x86_64 | Linux-amd64) target=x86_64-unknown-linux-gnu ;;
  Linux-aarch64 | Linux-arm64) target=aarch64-unknown-linux-gnu ;;
  Darwin-x86_64) target=x86_64-apple-darwin ;;
  Darwin-arm64) target=aarch64-apple-darwin ;;
  *) echo "test: this machine is not one the installer supports" >&2; exit 1 ;;
esac
asset="tandem-recorder-$target.tar.gz"

# One served folder per scenario.
serve="$work/serve"
mkdir -p "$serve/good" "$serve/withtray" "$serve/badsum" "$serve/noarchive" "$serve/nosums" "$serve/badentry" "$serve/badrun"

# Builds the release archive the same way the release workflow does: flat, four files.
pack() { # pack STAGE_DIR OUT_ARCHIVE
  COPYFILE_DISABLE=1 tar -C "$1" -czf "$2" tandem LICENSE THIRD_PARTY_NOTICES.md README.md
}
stage="$work/stage"
mkdir -p "$stage"
cp "$binary" "$stage/tandem"
cp "$repo/LICENSE" "$repo/THIRD_PARTY_NOTICES.md" "$stage/"
cp "$repo/crates/daemon/README.md" "$stage/README.md"
pack "$stage" "$serve/good/$asset"
good_hash=$(sha256_of "$serve/good/$asset")
printf '%s  %s\n' "$good_hash" "$asset" >"$serve/good/SHA256SUMS"

# The release archive with the tray widget beside the recorder, which is installed beside it.
mkdir -p "$work/tray"
cp "$stage/tandem" "$stage/LICENSE" "$stage/THIRD_PARTY_NOTICES.md" "$stage/README.md" "$work/tray/"
printf '#!/bin/sh\nexit 0\n' >"$work/tray/tandem-tray"
COPYFILE_DISABLE=1 tar -C "$work/tray" -czf "$serve/withtray/$asset" tandem tandem-tray LICENSE THIRD_PARTY_NOTICES.md README.md
printf '%s  %s\n' "$(sha256_of "$serve/withtray/$asset")" "$asset" >"$serve/withtray/SHA256SUMS"

cp "$serve/good/$asset" "$serve/badsum/$asset"
printf '%064d  %s\n' 0 "$asset" >"$serve/badsum/SHA256SUMS"

printf '%s  %s\n' "$good_hash" "$asset" >"$serve/noarchive/SHA256SUMS"
cp "$serve/good/$asset" "$serve/nosums/$asset"

# A correctly checksummed archive with an extra entry, which the installer must refuse.
mkdir -p "$work/extra"
cp "$stage/tandem" "$stage/LICENSE" "$stage/THIRD_PARTY_NOTICES.md" "$stage/README.md" "$work/extra/"
echo 'not part of the release' >"$work/extra/evil.sh"
COPYFILE_DISABLE=1 tar -C "$work/extra" -czf "$serve/badentry/$asset" tandem LICENSE THIRD_PARTY_NOTICES.md README.md evil.sh
printf '%s  %s\n' "$(sha256_of "$serve/badentry/$asset")" "$asset" >"$serve/badentry/SHA256SUMS"

# A correctly checksummed archive whose tandem fails to run; nothing may be installed.
mkdir -p "$work/broken"
printf '#!/bin/sh\nexit 3\n' >"$work/broken/tandem"
chmod 755 "$work/broken/tandem"
cp "$stage/LICENSE" "$stage/THIRD_PARTY_NOTICES.md" "$stage/README.md" "$work/broken/"
pack "$work/broken" "$serve/badrun/$asset"
printf '%s  %s\n' "$(sha256_of "$serve/badrun/$asset")" "$asset" >"$serve/badrun/SHA256SUMS"

# Both packages have the right checksum, but neither is safe to install.
mkdir "$serve/incomplete" "$serve/mismatch"
COPYFILE_DISABLE=1 tar -C "$stage" -czf "$serve/incomplete/$asset" tandem LICENSE THIRD_PARTY_NOTICES.md
printf '#!/bin/sh\necho "tandem v3.0.0-beta.1"\n' >"$work/broken/tandem"
pack "$work/broken" "$serve/mismatch/$asset"
for dir in incomplete mismatch; do
  printf '%s  %s\n' "$(sha256_of "$serve/$dir/$asset")" "$asset" >"$serve/$dir/SHA256SUMS"
done

# Fake uname for unsupported systems and CPUs, and a fake curl that only records its arguments.
mkdir -p "$work/fake-os" "$work/fake-cpu" "$work/fake-curl"
# The fake programs' $1 is their own argument, so it stays literal.
# shellcheck disable=SC2016
printf '#!/bin/sh\ncase "$1" in -s) echo FreeBSD ;; *) echo amd64 ;; esac\n' >"$work/fake-os/uname"
# shellcheck disable=SC2016
printf '#!/bin/sh\ncase "$1" in -s) echo Linux ;; *) echo riscv64 ;; esac\n' >"$work/fake-cpu/uname"
printf '#!/bin/sh\necho "$*" >>"%s/curl-args.log"\nexit 22\n' "$work" >"$work/fake-curl/curl"
chmod 755 "$work/fake-os/uname" "$work/fake-cpu/uname" "$work/fake-curl/curl"

port=$(python3 -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1]); s.close()')
python3 -m http.server "$port" --bind 127.0.0.1 --directory "$serve" >"$work/access.log" 2>&1 &
server_pid=$!
tries=0
until curl -fsS -o /dev/null "http://127.0.0.1:$port/good/SHA256SUMS" 2>/dev/null; do
  tries=$((tries + 1))
  if [ "$tries" -ge 50 ]; then echo "test: the local server did not start" >&2; exit 1; fi
  sleep 0.2
done
echo "Local server on 127.0.0.1:$port, asset $asset"

installer="$here/install.sh"
passed=0
failed=0
expected_profile='export KEEP=1'

# run_case NAME EXPECT [ENV=VALUE ...]: EXPECT is ok (exit 0, installed) or fail (exit non-zero, nothing installed).
# SCRIPT overrides the installer path. MSG is a text the output must contain. NOREQ=1 requires no server requests.
run_case() {
  name=$1
  expect=$2
  shift 2
  home="$work/home-$name"
  mkdir -p "$home"
  printf '%s\n' "$expected_profile" >"$home/.profile"
  before=$(wc -l <"$work/access.log" | tr -d ' ')
  set +e
  env -i HOME="$home" PATH="$PATH" TMPDIR="$work" "$@" sh "${SCRIPT:-$installer}" >"$work/out-$name.txt" 2>&1
  rc=$?
  set -e
  requests=$(( $(wc -l <"$work/access.log" | tr -d ' ') - before ))

  problems=""
  if [ "$expect" = ok ]; then
    [ "$rc" -eq 0 ] || problems="$problems exit=$rc;"
    "$home/.local/bin/tandem" --version >"$work/version-$name.txt" 2>&1 || problems="$problems tandem-not-runnable;"
    # The crate version, or the release tag when the build set TANDEM_RELEASE_VERSION.
    grep -Eq '^tandem (v3\.)?[0-9][0-9A-Za-z.+-]*$' "$work/version-$name.txt" || problems="$problems wrong-version;"
    cmp -s "$home/.local/bin/tandem" "$binary" || problems="$problems binary-differs;"
    [ -f "$home/.local/share/doc/tandem-recorder/LICENSE" ] || problems="$problems no-license;"
  else
    # fail: exit non-zero. noop: exit zero, because the script never reached its main call. Both install nothing.
    if [ "$expect" = fail ] && [ "$rc" -eq 0 ]; then problems="$problems exit-was-zero;"; fi
    if [ "$expect" = noop ] && [ "$rc" -ne 0 ]; then problems="$problems exit=$rc;"; fi
    if [ -e "$home/.local/bin/tandem" ] || [ -e "$home/.local/share/doc/tandem-recorder" ]; then
      problems="$problems something-installed;"
    fi
  fi
  if [ -n "${MSG:-}" ]; then
    grep -q "$MSG" "$work/out-$name.txt" || problems="$problems message-missing:[$MSG];"
  fi
  if [ "${NOREQ:-0}" = 1 ] && [ "$requests" -ne 0 ]; then problems="$problems requests=$requests;"; fi
  # Nothing may touch the profile or run setup, whatever the outcome.
  [ "$(cat "$home/.profile")" = "$expected_profile" ] || problems="$problems profile-changed;"
  [ ! -e "$home/.local/share/tandem" ] || problems="$problems setup-data-created;"

  if [ -z "$problems" ]; then
    passed=$((passed + 1))
    echo "PASS $name"
  else
    failed=$((failed + 1))
    echo "FAIL $name:$problems"
    sed 's/^/    /' "$work/out-$name.txt" | tail -n 12
  fi
  MSG=""
  NOREQ=0
  SCRIPT=""
}

base="http://127.0.0.1:$port"

run_case success ok "TANDEM_RELEASE_BASE=$base/good"
run_case with-tray ok "TANDEM_RELEASE_BASE=$base/withtray"
if [ -x "$work/home-with-tray/.local/bin/tandem-tray" ] && [ ! -e "$work/home-success/.local/bin/tandem-tray" ]; then
  passed=$((passed + 1))
  echo "PASS tray-installed-beside-tandem"
else
  failed=$((failed + 1))
  echo "FAIL tray-installed-beside-tandem"
fi

MSG='checksum mismatch' run_case wrong-checksum fail "TANDEM_RELEASE_BASE=$base/badsum"
MSG='could not download' run_case missing-archive fail "TANDEM_RELEASE_BASE=$base/noarchive"
MSG='could not download' run_case missing-checksums fail "TANDEM_RELEASE_BASE=$base/nosums"
MSG='unexpected entry' run_case unexpected-entry fail "TANDEM_RELEASE_BASE=$base/badentry"
MSG='does not run' run_case program-does-not-run fail "TANDEM_RELEASE_BASE=$base/badrun"
MSG='incomplete release' run_case missing-readme fail "TANDEM_RELEASE_BASE=$base/incomplete"
MSG='does not match' run_case wrong-pinned-version fail TANDEM_VERSION=v3.0.0-beta.2 "TANDEM_RELEASE_BASE=$base/mismatch"

MSG='unsupported system' NOREQ=1 run_case unknown-system fail "PATH=$work/fake-os:$PATH" "TANDEM_RELEASE_BASE=$base/good"
MSG='unsupported CPU' NOREQ=1 run_case unknown-cpu fail "PATH=$work/fake-cpu:$PATH" "TANDEM_RELEASE_BASE=$base/good"
MSG='TANDEM_VERSION must look like' NOREQ=1 run_case bad-version fail 'TANDEM_VERSION=../../x' "TANDEM_RELEASE_BASE=$base/good"
MSG='must be https' NOREQ=1 run_case plain-http-remote fail 'TANDEM_RELEASE_BASE=http://example.com/tandem'
MSG='must be https' NOREQ=1 run_case localhost-lookalike fail 'TANDEM_RELEASE_BASE=http://localhost.example.com/x'

# The newest published release may be a pre-release, which GitHub's "latest" skips. A failed
# "latest" download has to say so and name TANDEM_VERSION. The fake curl fails every download.
MSG='TANDEM_VERSION=' NOREQ=1 run_case latest-points-at-prerelease fail "PATH=$work/fake-curl:$PATH"

# Truncated copies of the installer. Cut in the middle, it must not parse, so nothing runs.
size=$(wc -c <"$installer")
head -c $((size / 2)) "$installer" >"$work/truncated-middle.sh"
sed '$d' "$installer" >"$work/truncated-before-main.sh"
SCRIPT="$work/truncated-middle.sh" NOREQ=1 run_case truncated-middle fail "TANDEM_RELEASE_BASE=$base/good"
SCRIPT="$work/truncated-before-main.sh" NOREQ=1 run_case truncated-before-main noop "TANDEM_RELEASE_BASE=$base/good"

# The default and pinned URLs. A fake curl records its arguments and fails, so nothing is downloaded.
url_check() { # url_check NAME PATTERN [ENV=VALUE ...]
  name=$1
  pattern=$2
  shift 2
  : >"$work/curl-args.log"
  env -i HOME="$work/home-$name" PATH="$work/fake-curl:$PATH" TMPDIR="$work" "$@" sh "$installer" >/dev/null 2>&1 || true
  if grep -q -- "$pattern" "$work/curl-args.log"; then
    passed=$((passed + 1))
    echo "PASS $name"
  else
    failed=$((failed + 1))
    echo "FAIL $name: curl was called with: $(cat "$work/curl-args.log")"
  fi
}
url_check default-url-is-latest-https 'proto =https .*https://github.com/fazin-ahamed/tandem/releases/latest/download/SHA256SUMS$'
url_check pinned-url 'https://github.com/fazin-ahamed/tandem/releases/download/v3.1.0-rc.1/SHA256SUMS$' TANDEM_VERSION=v3.1.0-rc.1

echo
echo "$passed passed, $failed failed"
[ "$failed" -eq 0 ]
