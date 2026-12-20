#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-only
#
#   curl -fsSL https://app.tandem.fazin.surf/install.sh | sh
#
# Installs the Tandem beta recorder for your user and pairs this computer. The release's own installer does the
# download and checks its SHA-256. TANDEM_SERVER, if set, names another server to pair with.
# Everything is inside main, so a download cut short runs nothing.

main() {
  set -eu
  version=v3.0.0-beta.10
  installer=$(curl --proto '=https' --tlsv1.2 -fsSL \
    "https://raw.githubusercontent.com/fazin-ahamed/tandem/$version/packaging/install.sh")
  printf '%s\n' "$installer" | TANDEM_VERSION=$version sh
  # This script arrives on stdin, so setup's questions are read from the terminal.
  if (: </dev/tty) 2>/dev/null; then
    "$HOME/.local/bin/tandem" setup </dev/tty
  else
    "$HOME/.local/bin/tandem" setup
  fi
}

main
