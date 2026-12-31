#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-only
#
# Installs the Tandem recorder, `tandem`, for the current user on Linux and macOS.
#
#   sh install.sh
#   TANDEM_VERSION=v3.1.0 sh install.sh      pin a release (default: the latest release)
#   TANDEM_RELEASE_BASE=URL sh install.sh    read the archive and SHA256SUMS from URL instead
#                                            (https, or http on localhost or 127.0.0.1 only; for tests)
#
# GitHub's "latest" skips a pre-release, so a tag with -beta in it must be named with
# TANDEM_VERSION. The installer says so when "latest" has nothing to offer.
#
# It downloads the archive for this system and SHA256SUMS, checks the archive's SHA-256
# against SHA256SUMS, and only then unpacks it and installs `tandem`, and the tray widget
# `tandem-tray` when the archive has it, into $HOME/.local/bin.
# It needs no sudo, edits no shell profile and does not run `tandem setup`.
# The binaries are not code-signed or notarized.
#
# Everything is inside main, which runs on the last line. A download cut short before that
# line runs nothing.

REPO="fazin-ahamed/tandem"

fail() {
  printf 'install.sh: %s\n' "$1" >&2
  exit 1
}

# Prints the SHA-256 of a file as lowercase hex.
sha256_of() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{ print $1 }'
  else
    shasum -a 256 "$1" | awk '{ print $1 }'
  fi
}

# fetch URL FILE: downloads with the scheme chosen by PROTO only. Redirects must keep it too.
fetch() {
  if ! curl --proto "=$PROTO" --proto-redir "=$PROTO" --tlsv1.2 -fsSL \
      --connect-timeout 20 --max-time 900 --retry 2 -o "$2" "$1"; then
    if [ "$version" = latest ] && [ -z "${TANDEM_RELEASE_BASE:-}" ]; then
      fail "could not download $1. GitHub's \"latest\" skips a pre-release, so the newest release may be one. Name it: TANDEM_VERSION=v3.0.0-beta.2 sh install.sh. If no release is published yet, see packaging/README.md."
    fi
    fail "could not download $1. If this release is not published yet, see packaging/README.md."
  fi
}

main() {
  set -eu

  if [ "$(id -u)" = 0 ]; then
    fail "run this as your own user, not as root. It needs no sudo."
  fi
  for tool in curl tar awk grep uname mkdir cp chmod mv rm mktemp; do
    command -v "$tool" >/dev/null 2>&1 || fail "needs $tool, which was not found"
  done
  if ! command -v sha256sum >/dev/null 2>&1 && ! command -v shasum >/dev/null 2>&1; then
    fail "needs sha256sum or shasum to check the download"
  fi
  case "${HOME:-}" in
    /*) ;;
    *) fail "HOME must be set to an absolute folder" ;;
  esac

  case "$(uname -s)" in
    Linux) os=unknown-linux-gnu ;;
    Darwin) os=apple-darwin ;;
    *) fail "unsupported system: $(uname -s). This installer covers Linux and macOS; on Windows use install.ps1." ;;
  esac
  case "$(uname -m)" in
    x86_64 | amd64) arch=x86_64 ;;
    aarch64 | arm64) arch=aarch64 ;;
    *) fail "unsupported CPU: $(uname -m). Supported: x86_64 and aarch64 (arm64)." ;;
  esac
  target="$arch-$os"
  asset="tandem-recorder-$target.tar.gz"

  version="${TANDEM_VERSION:-latest}"
  if [ "$version" != latest ] && ! printf '%s\n' "$version" | grep -Eq '^v3\.[0-9A-Za-z][0-9A-Za-z.-]*$'; then
    fail "TANDEM_VERSION must look like v3.1.0, or be left unset (got: $version)"
  fi

  if [ -n "${TANDEM_RELEASE_BASE:-}" ]; then
    base="${TANDEM_RELEASE_BASE%/}"
    case "$base" in
      *[[:space:]]* | *@* | *\"* | *\'*) fail "TANDEM_RELEASE_BASE contains characters that are not allowed" ;;
      https://?*) PROTO=https ;;
      http://localhost | http://localhost[:/]* | http://127.0.0.1 | http://127.0.0.1[:/]*) PROTO=http ;;
      *) fail "TANDEM_RELEASE_BASE must be https://, or http:// on localhost or 127.0.0.1" ;;
    esac
  else
    PROTO=https
    if [ "$version" = latest ]; then
      base="https://github.com/$REPO/releases/latest/download"
    else
      base="https://github.com/$REPO/releases/download/$version"
    fi
  fi

  work=$(mktemp -d "${TMPDIR:-/tmp}/tandem-install.XXXXXX")
  bin_dir="$HOME/.local/bin"
  doc_dir="$HOME/.local/share/doc/tandem-recorder"
  bin_stage=
  doc_stage=
  trap 'rm -rf "$work" "$bin_stage" "$doc_stage"' EXIT

  printf 'Downloading the Tandem recorder for %s from %s\n' "$target" "$base"
  fetch "$base/SHA256SUMS" "$work/SHA256SUMS"
  expected=$(awk -v name="$asset" '($2 == name || $2 == ("*" name)) { count++; sum = $1 } END { if (count == 1) print sum }' "$work/SHA256SUMS")
  if ! printf '%s\n' "$expected" | grep -Eq '^[0-9a-f]{64}$'; then
    fail "SHA256SUMS has no single entry for $asset. Nothing was installed."
  fi

  fetch "$base/$asset" "$work/$asset"
  actual=$(sha256_of "$work/$asset")
  if [ "$actual" != "$expected" ]; then
    fail "checksum mismatch for $asset: expected $expected, got ${actual:-nothing}. Nothing was installed."
  fi
  printf 'Checksum OK\n'

  tar -tzf "$work/$asset" >"$work/listing" || fail "the archive could not be read. Nothing was installed."
  while IFS= read -r entry; do
    case "$entry" in
      tandem | tandem-tray | LICENSE | THIRD_PARTY_NOTICES.md | README.md) ;;
      *) fail "the archive has an unexpected entry, $entry. Nothing was installed." ;;
    esac
  done <"$work/listing"
  grep -qx tandem "$work/listing" || fail "the archive has no tandem program. Nothing was installed."

  mkdir "$work/unpack"
  tar -xzf "$work/$asset" -C "$work/unpack"
  programs=tandem
  if grep -qx tandem-tray "$work/listing"; then
    programs="tandem tandem-tray"
  fi
  documents="LICENSE THIRD_PARTY_NOTICES.md README.md"
  for file in $programs $documents; do
    if [ ! -f "$work/unpack/$file" ] || [ -L "$work/unpack/$file" ]; then
      fail "incomplete release: expected a regular $file. Nothing was installed."
    fi
  done
  chmod 755 "$work/unpack/tandem"
  if ! version_line=$("$work/unpack/tandem" --version 2>/dev/null); then
    fail "the downloaded tandem does not run on this system. Nothing was installed."
  fi
  if [ "$version" != latest ] && [ "$version_line" != "tandem $version" ]; then
    fail "the downloaded recorder does not match $version. Nothing was installed."
  fi

  # Finish every copy on its destination filesystem before replacing any file.
  mkdir -p "$bin_dir" "$doc_dir"
  bin_stage=$(mktemp -d "$bin_dir/.tandem.XXXXXX")
  doc_stage=$(mktemp -d "$doc_dir/.tandem.XXXXXX")
  for file in $programs; do
    [ ! -d "$bin_dir/$file" ] || fail "cannot replace directory $bin_dir/$file"
    cp "$work/unpack/$file" "$bin_stage/$file"
    chmod 755 "$bin_stage/$file"
  done
  for file in $documents; do
    [ ! -d "$doc_dir/$file" ] || fail "cannot replace directory $doc_dir/$file"
    cp "$work/unpack/$file" "$doc_stage/$file"
  done
  if [ -e "$bin_dir/tandem" ]; then
    printf 'Replacing the existing %s\n' "$bin_dir/tandem"
  fi
  for file in $documents; do
    mv -f "$doc_stage/$file" "$doc_dir/$file"
  done
  for file in $programs; do
    mv -f "$bin_stage/$file" "$bin_dir/$file"
  done

  printf '\nInstalled %s to %s\n' "$version_line" "$bin_dir/tandem"
  printf 'Documents: %s\n' "$doc_dir"
  case ":$PATH:" in
    *":$bin_dir:"*) ;;
    *)
      printf '\n%s is not on your PATH. The installer does not edit shell profiles, so add this line to yours:\n' "$bin_dir"
      # The $PATH in the line printed for the user must stay literal.
      # shellcheck disable=SC2016
      printf '  export PATH="%s:$PATH"\n' "$bin_dir"
      printf 'fish: fish_add_path %s\n' "$bin_dir"
      ;;
  esac
  printf '\nNext, see what setup would change, then run it:\n'
  printf '  tandem setup --dry-run\n'
  printf '  tandem setup\n'
  printf 'Plain setup connects your tools, starts the recorder and pairs this computer with the hosted\n'
  printf 'Tandem service in your browser. Two ways to change that:\n'
  printf '  tandem setup --offline      no pairing, so nothing leaves this computer until you run tandem login\n'
  printf '  tandem setup --server URL   pair with another Tandem server instead\n'
  if [ "$os" = apple-darwin ]; then
    printf '\nThe release also has tandem-recorder-%s.dmg: open it and start Tandem.app for the same setup\n' "$target"
    printf 'without a terminal. It is unsigned, so on the first start open it anyway: System Settings,\n'
    printf 'Privacy & Security, Open Anyway.\n'
  fi
  printf 'The installer did not run setup. If the Python recorder is installed, run its uninstall first.\n'
  printf 'The binary is not code-signed or notarized. See packaging/README.md for how to verify it.\n'
}

main "$@"
