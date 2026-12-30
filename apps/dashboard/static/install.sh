#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-only
#
#   curl -fsSL https://tandem.fazin.surf/install.sh | sh
#
# Installs the Tandem beta recorder for your user and pairs this computer. The release's own installer does the
# download and checks its SHA-256. TANDEM_SERVER, if set, names another server to pair with.
# Check the release installer before running it, including after a truncated transfer.

main() (
  set -eu
  version=v3.0.0-beta.25
  expected=6d8ee0de0f3369435cc7a11cfbf7a3e7d12c00cd25179017b65955199d0c0d2d
  umask 077
  tmp=$(mktemp -d)
  trap 'rm -rf "$tmp"' EXIT
  curl --proto '=https' --tlsv1.2 -fsSL -o "$tmp/install.sh" \
    "https://github.com/fazin-ahamed/tandem/releases/download/$version/install.sh"
  if command -v sha256sum >/dev/null; then
    hash=$(sha256sum "$tmp/install.sh")
  else
    hash=$(shasum -a 256 "$tmp/install.sh")
  fi
  if [ "${hash%% *}" != "$expected" ]; then
    echo "Installer checksum mismatch. Nothing was installed." >&2
    exit 1
  fi
  TANDEM_VERSION=$version sh "$tmp/install.sh" </dev/null
  # This script arrives on stdin, so setup's questions are read from the terminal.
  if (: </dev/tty) 2>/dev/null; then
    "$HOME/.local/bin/tandem" setup </dev/tty
  else
    "$HOME/.local/bin/tandem" setup
  fi
)

main
