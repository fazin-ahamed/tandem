#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-only
# Cargo never deletes old build output, so keep target/ under a limit: the incremental caches go first, and the
# whole folder only if that was not enough. Everything removed here is rebuilt when next needed.
# To run it after every commit: ln -s ../../scripts/trim-target.sh .git/hooks/post-commit
limit_gb=${TANDEM_TARGET_LIMIT_GB:-15}
cd "$(git rev-parse --show-toplevel)" || exit 0
over() { [ -d target ] && [ "$(du -sk target | cut -f1)" -gt $((limit_gb * 1024 * 1024)) ]; }
over || exit 0
# Never under a running build.
! pgrep -x cargo >/dev/null || exit 0
echo "target/ is over ${limit_gb} GB, trimming"
rm -rf target/*/incremental
over && rm -rf target
exit 0
