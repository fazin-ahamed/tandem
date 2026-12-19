#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-only
#
# Run this FIRST, inside the Nest container (ssh USER@hackclub.app, then `sh probe.sh`). It changes nothing and prints
# no secret. It answers: what did Nest actually give this container, and can the deployment in this folder run on it?
# Paste the output back, so the plan can be fitted to the real allocation instead of the documented default.
set -u
say() { printf '%-26s %s\n' "$1" "$2"; }
say "date (UTC)" "$(date -u +%FT%TZ)"
say "os" "$(. /etc/os-release 2>/dev/null && echo "$PRETTY_NAME")"
say "kernel" "$(uname -sr)"
say "arch" "$(uname -m)"
say "glibc" "$(ldd --version 2>/dev/null | sed -n 1p)"
say "user" "$(id -un) (uid $(id -u))"
say "cpus (nproc)" "$(nproc)"
# cgroup v2 limits are what is enforced; /proc/meminfo may show the host.
if [ -r /sys/fs/cgroup/cpu.max ]; then say "cgroup cpu.max" "$(cat /sys/fs/cgroup/cpu.max)"; fi
if [ -r /sys/fs/cgroup/memory.max ]; then say "cgroup memory.max" "$(cat /sys/fs/cgroup/memory.max)"; fi
say "memory (free -m)" "$(free -m | awk '/^Mem:/ {print "total " $2 " MB, available " $7 " MB"}')"
say "swap" "$(free -m | awk '/^Swap:/ {print $2 " MB"}')"
say "disk /" "$(df -h / | awk 'NR==2 {print $2 " total, " $4 " free, " $5 " used"}')"
say "disk /var" "$(df -h /var | awk 'NR==2 {print $2 " total, " $4 " free"}')"
say "inodes /" "$(df -i / | awk 'NR==2 {print $4 " free"}')"
say "systemd (pid 1)" "$(ps -p 1 -o comm= 2>/dev/null)"
say "systemctl works" "$(systemctl is-system-running 2>&1 | head -1)"
say "linger / user units" "$(command -v loginctl >/dev/null && loginctl show-user "$(id -un)" -p Linger 2>/dev/null || echo n/a)"
# Sandboxing options in unit files only work if the container allows namespaces.
for opt in PrivateTmp=yes ProtectSystem=full NoNewPrivileges=yes MemoryMax=300M CPUQuota=100% CPUWeight=50 IOWeight=50; do
  if systemd-run --quiet --wait --collect -p "$opt" true >/dev/null 2>&1; then r=ok; else r="NOT SUPPORTED"; fi
  say "unit option $opt" "$r"
done
say "postgresql installed" "$(command -v psql >/dev/null && psql --version || echo no)"
say "apt candidates" "$(apt-cache policy postgresql 2>/dev/null | sed -n 3p | tr -s ' ')"
say "can reach github.com" "$(curl -sS -o /dev/null -m 8 -w '%{http_code}' https://github.com 2>&1 | tail -1)"
say "can reach apt.postgresql.org" "$(curl -sS -o /dev/null -m 8 -w '%{http_code}' https://apt.postgresql.org 2>&1 | tail -1)"
say "listening (tcp)" "$(ss -ltnH 2>/dev/null | awk '{print $4}' | tr '\n' ' ')"
say "ipv6 address" "$(ip -6 -o addr show scope global 2>/dev/null | awk '{print $4}' | head -1)"
say "outbound ipv4" "$(curl -4 -sS -o /dev/null -m 6 -w '%{http_code}' https://github.com 2>&1 | tail -1)"
echo
echo "Not checked here, ask in the Nest Dashboard: (1) is the allocation raised above 2 cores, 2 GB, 16 GB;"
echo "(2) the restore point time of the daily backup; (3) whether your Domains tab accepts tandem.fazin.surf and"
echo "app.tandem.fazin.surf as custom domains."
