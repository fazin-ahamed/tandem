#!/bin/bash
# SPDX-License-Identifier: AGPL-3.0-only
#
# Packs one release bundle from artifacts that are already built (CI builds them; nothing is compiled on Nest):
#   build-bundle.sh NAME SERVER_BINARY DASHBOARD_DIR OUT_DIR
# Writes OUT_DIR/tandem-nest-NAME.tar.gz and its .sha256. The bundle has the server, the built dashboard, the landing
# page, the signed synthetic model bundle, the licence files and the deploy helpers, plus SHA256SUMS over all of them
# (tandem-install checks it) and a MANIFEST saying which commit built it. The same bundle runs on Orchard or any other
# Linux host with systemd: nothing in it names Nest.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
name=${1:?release name}; bin=${2:?server binary}; dash=${3:?dashboard build dir}; out=${4:?output dir}
[[ $name =~ ^[A-Za-z0-9._-]+$ ]] || { echo "bad release name" >&2; exit 1; }
[ -x "$bin" ] && { [ -f "$dash/200.html" ] || [ -f "$dash/index.html" ]; } || { echo "missing binary or dashboard build" >&2; exit 1; }
stage=$(mktemp -d); trap 'rm -rf "$stage"' EXIT
d=$stage/tandem-$name
mkdir -p "$d/bin" "$d/deploy" "$out"
install -m 755 "$bin" "$d/bin/tandem-server"
cp -r "$dash" "$d/dashboard"
# Local design tools leave hidden files even inside asset directories.
tar -C "$repo" --exclude='.*' -cf - site | tar -C "$d" -xf -
mkdir -p "$d/models" && cp -r "$repo/models/synthetic-v1" "$d/models/synthetic-v1"
cp -r "$repo/models/agent-v1/bundle" "$d/models/synthetic-v1/agent-only"
jq -s 'add' "$repo/models/synthetic-v1/trust.json" "$repo/models/agent-v1/trust.json" >"$d/models/synthetic-v1/trust.json"
cp "$repo/LICENSE" "$repo/THIRD_PARTY_NOTICES.md" "$d/"
cp "$here/Caddyfile" "$here/verify.sql" "$d/deploy/"
cp -r "$here/bin" "$d/deploy/bin"
cp -r "$here/systemd" "$d/deploy/systemd"
cp "$here/bootstrap.sh" "$here/postgresql-tandem.conf" "$here/postgresql-tandem.environment" "$here/journald-tandem.conf" "$here/tandem.env.example" "$d/deploy/"
migration_max=$(find "$repo/migrations" -maxdepth 1 -type f -name '[0-9][0-9][0-9][0-9]_*.sql' -printf '%f\n' | sed 's/_.*//' | sort -V | tail -1)
[[ $migration_max =~ ^[0-9]{4}$ ]] || { echo "could not determine the maximum database migration" >&2; exit 1; }
commit=${GITHUB_SHA:-$(git -C "$repo" rev-parse HEAD 2>/dev/null || echo unknown)}
built=$(date -u +%FT%TZ)
{
  echo "release=$name"
  echo "commit=$commit"
  echo "built=$built"
  echo "arch=$(file -b "$bin" | sed -n 's/.*\(x86-64\|ARM aarch64\).*/\1/p')"
  echo "migration_max=$migration_max"
} >"$d/MANIFEST"
(cd "$d" && find . -type f ! -name SHA256SUMS -print0 | sort -z | xargs -0 sha256sum >SHA256SUMS)
# Caddy uses the extracted file times for Last-Modified and ETag.
tar --sort=name --owner=0 --group=0 --numeric-owner --mtime="$built" -C "$stage" -czf "$out/tandem-nest-$name.tar.gz" "tandem-$name"
(cd "$out" && sha256sum "tandem-nest-$name.tar.gz" | cut -d' ' -f1 >"tandem-nest-$name.tar.gz.sha256")
echo "$out/tandem-nest-$name.tar.gz $(cat "$out/tandem-nest-$name.tar.gz.sha256")"
