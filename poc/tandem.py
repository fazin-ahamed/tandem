# SPDX-License-Identifier: AGPL-3.0-only
"""Tandem recorder entry point. A small launcher, so Python can cache the compiled recorder module."""

from tandem_core import main

if __name__ == "__main__":
    raise SystemExit(main())
