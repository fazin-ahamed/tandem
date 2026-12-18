#!/bin/bash
# SPDX-License-Identifier: AGPL-3.0-only
#
# Run ON Nest, before the cutover, to check that Nest's reverse proxy is the only way to reach Tandem and that it
# really appends the client address. Tandem trusts the LAST X-Forwarded-For entry, so that is only safe when a client
# cannot connect to the API or landing page directly. Read-only: it starts nothing and changes nothing.
#   proxy-check.sh TEST-DOMAIN [PORT]
# TEST-DOMAIN is a spare domain from the Domains tab mapped to PORT (default 8099). It prints what the proxy sent,
# checks the last X-Forwarded-For entry against the public address this machine reaches the internet from, and fails
# if any Tandem port answers on the container's own IPv6 address. Exit 0 means the forwarded-header setup can be
# trusted; anything else must be fixed (a firewall rule allowing only the proxy) before the cutover.
set -euo pipefail
domain=${1:?a spare domain from the Domains tab}
port=${2:-8099}
public=$(curl -4 -fsS -m 8 https://api.ipify.org || true)
[ -n "$public" ] || { echo "could not learn this machine's public address" >&2; exit 1; }
v6=$(ip -6 -o addr show scope global 2>/dev/null | awk 'NR==1 {split($4,a,"/"); print a[1]}')
fail=0

echo "== the proxy appends the client address (spoofed 1.2.3.4 must not be last)"
python3 proxy-echo.py "$port" &
echo_pid=$!
trap 'kill $echo_pid 2>/dev/null || true' EXIT
sleep 1
for answer in "$(curl -fsS -m 10 -H 'X-Forwarded-For: 1.2.3.4' "https://$domain/")" "$(curl -fsS -m 10 "https://$domain/")"; do
  printf '%s\n' "$answer"
  last=$(printf '%s\n' "$answer" | sed -n 's/^[Xx]-[Ff]orwarded-[Ff]or: //p' | tail -1 | awk -F, '{gsub(/ /,"",$NF); print $NF}')
  if [ "$last" != "$public" ]; then
    echo "FAIL: last X-Forwarded-For entry is '${last:-missing}', expected your public address $public" >&2
    fail=1
  fi
done
kill $echo_pid 2>/dev/null || true
trap - EXIT

echo "== no direct access to the Tandem ports on the container's own IPv6 address ${v6:-none}"
for p in "$port" 8080 8081; do
  if [ -n "$v6" ] && curl -sS -m 3 -o /dev/null "http://[$v6]:$p/"; then
    echo "FAIL: port $p answers directly on [$v6]: the proxy can be bypassed and rate limits forged" >&2
    fail=1
  else
    echo "port $p: no direct answer"
  fi
done
[ "$fail" = 0 ] && echo "PASS: forwarded headers can be trusted behind the proxy" || exit 1
