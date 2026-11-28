#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-only
# One command: connects your editors and coding agents to Tandem. Pass --dry-run to preview, --help for options.
set -eu
here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
for python in python3 python; do
  if command -v "$python" >/dev/null 2>&1 && "$python" -c 'import sys; raise SystemExit(sys.version_info < (3, 10))'; then
    exec "$python" "$here/poc/tandem.py" setup "$@"
  fi
done
echo "Tandem needs Python 3.10 or later." >&2
exit 1
