#!/bin/bash
# SPDX-License-Identifier: AGPL-3.0-only
#
# One-time, and safe to run again: prepares a Nest container (Debian or Ubuntu, systemd, root inside) to run Tandem. It
# installs PostgreSQL and the tools, creates the service users, the database and the units, and starts nothing that is
# not ready. It never touches an existing database's data and never prints a secret.
#   sudo PG_MAJOR=17 bash bootstrap.sh          (run from a checkout of this folder, or copy the folder over)
# Set PG_MAJOR to the production PostgreSQL major version (inspect-source.sh prints it): a dump restores only into the
# same or a newer major version, and pg_dump must be at least as new as the server it reads.
set -euo pipefail
[ "$(id -u)" = 0 ] || { echo "run as root" >&2; exit 1; }
here=$(cd "$(dirname "$0")" && pwd)
PG_MAJOR=${PG_MAJOR:-17}
export DEBIAN_FRONTEND=noninteractive
say() { printf '== %s\n' "$*"; }

say "packages"
install -d -m 755 /usr/share/keyrings
curl -fsSL https://cli.github.com/packages/githubcli-archive-keyring.gpg -o /usr/share/keyrings/githubcli-archive-keyring.gpg
chmod 644 /usr/share/keyrings/githubcli-archive-keyring.gpg
arch=$(dpkg --print-architecture)
printf 'deb [arch=%s signed-by=/usr/share/keyrings/githubcli-archive-keyring.gpg] https://cli.github.com/packages stable main\n' "$arch" >/etc/apt/sources.list.d/github-cli.list
apt-get update -qq
packages=(ca-certificates curl gnupg age logrotate util-linux jq python3 gh restic)
command -v caddy >/dev/null 2>&1 || packages+=(caddy)
apt-get install -y -qq "${packages[@]}" >/dev/null
gh attestation verify --help 2>&1 | grep -q -- '--source-digest' || { echo "GitHub CLI lacks artifact provenance verification support" >&2; exit 1; }
# Keep the system caddy.service and /etc/caddy/Caddyfile untouched; Tandem runs a separate Caddy on :8081. A missing
# Caddy is installed; an existing one (serving the co-hosted site) is left exactly as it is.
candidate=$(apt-cache policy "postgresql-$PG_MAJOR" 2>/dev/null | sed -n 's/^ *Candidate: *//p')
if [ -z "$candidate" ] || [ "$candidate" = "(none)" ]; then
  say "adding the PostgreSQL project's apt repository (postgresql-$PG_MAJOR is not in this distribution)"
  install -d /usr/share/keyrings
  curl -fsSL https://www.postgresql.org/media/keys/ACCC4CF8.asc | gpg --dearmor --yes -o /usr/share/keyrings/pgdg.gpg
  . /etc/os-release
  echo "deb [signed-by=/usr/share/keyrings/pgdg.gpg] https://apt.postgresql.org/pub/repos/apt ${VERSION_CODENAME}-pgdg main" >/etc/apt/sources.list.d/pgdg.list
  apt-get update -qq
fi
apt-get install -y -qq "postgresql-$PG_MAJOR" >/dev/null

say "users and folders"
id tandem >/dev/null 2>&1 || useradd --system --home-dir /var/lib/tandem --create-home --shell /usr/sbin/nologin tandem
install -d -o tandem -g tandem -m 750 /var/lib/tandem /var/lib/tandem/journal /var/lib/tandem/caddy
install -d -m 700 /var/backups/tandem
install -d -m 755 /opt/tandem /opt/tandem/bin /opt/tandem/releases
install -d -o root -g tandem -m 750 /etc/tandem
install -m 755 "$here"/bin/* /opt/tandem/bin/

say "PostgreSQL $PG_MAJOR"
conf=/etc/postgresql/$PG_MAJOR/main/conf.d
pg_restart_needed=0
install -d "$conf"
if ! cmp -s "$here/postgresql-tandem.conf" "$conf/90-tandem.conf"; then
  install -m 644 "$here/postgresql-tandem.conf" "$conf/90-tandem.conf"
  pg_restart_needed=1
fi
pg_environment=/etc/postgresql/$PG_MAJOR/main/environment
if ! cmp -s "$here/postgresql-tandem.environment" "$pg_environment"; then
  install -m 644 "$here/postgresql-tandem.environment" "$pg_environment"
  pg_restart_needed=1
fi
slice=/etc/systemd/system/system-tandem.slice
if ! cmp -s "$here/systemd/system-tandem.slice" "$slice"; then
  install -m 644 "$here/systemd/system-tandem.slice" "$slice"
  pg_restart_needed=1
fi
pg_dropin_dir="/etc/systemd/system/postgresql@${PG_MAJOR}-main.service.d"
install -d "$pg_dropin_dir"
if ! cmp -s "$here/systemd/postgresql-tandem.conf" "$pg_dropin_dir/90-tandem.conf"; then
  install -m 644 "$here/systemd/postgresql-tandem.conf" "$pg_dropin_dir/90-tandem.conf"
  pg_restart_needed=1
fi
systemctl daemon-reload
# Restart only Tandem's cluster, and only when its configuration changed.
systemctl enable postgresql >/dev/null 2>&1
if [ "$pg_restart_needed" -eq 1 ]; then
  systemctl restart "postgresql@${PG_MAJOR}-main.service"
else
  systemctl start "postgresql@${PG_MAJOR}-main.service"
fi
runuser -u postgres -- psql -X -At -c "select 1 from pg_roles where rolname='tandem'" | grep -q 1 ||
  runuser -u postgres -- psql -X -q -c "create role tandem login"
runuser -u postgres -- psql -X -At -c "select 1 from pg_database where datname='tandem'" | grep -q 1 ||
  runuser -u postgres -- createdb --owner=tandem tandem
runuser -u postgres -- psql -X -q -d tandem -c "create extension if not exists pg_stat_statements"
# Peer authentication over the socket is the default for local connections; make sure nothing else is open.
if grep -Eq '^\s*host\s' "/etc/postgresql/$PG_MAJOR/main/pg_hba.conf"; then
  echo "note: pg_hba.conf has host (network) entries; listen_addresses is empty so they are unused" >&2
fi

say "configuration"
[ -f /etc/tandem/tandem.env ] || { install -m 640 -o root -g tandem "$here/tandem.env.example" /etc/tandem/tandem.env; echo "wrote /etc/tandem/tandem.env: fill in the Hack Club values"; }
install -d /etc/systemd/journald.conf.d
install -m 644 "$here/journald-tandem.conf" /etc/systemd/journald.conf.d/90-tandem.conf
systemctl restart systemd-journald || true
install -m 644 "$here"/systemd/*.service "$here"/systemd/*.timer /etc/systemd/system/
systemctl daemon-reload
systemctl enable tandem-server.service tandem-site.service tandem-backup.timer tandem-diskwatch.timer tandem-pull.timer >/dev/null 2>&1
systemctl start tandem-backup.timer tandem-diskwatch.timer
# The off-site timers run only when offsite.env exists; enabling them now means a filled-in file starts them.
systemctl enable tandem-offsite.timer tandem-offsite-journal.timer tandem-offsite-check.timer >/dev/null 2>&1
[ -e /etc/tandem/offsite.env ] && systemctl start tandem-offsite.timer tandem-offsite-journal.timer tandem-offsite-check.timer
true

say "what is left"
[ -r /etc/tandem/backup.pub ] || echo "  - put your age PUBLIC key in /etc/tandem/backup.pub (age-keygen on your own computer; keep the private key off this machine)"
[ -e /etc/tandem/offsite.env ] || echo "  - fill in /etc/tandem/offsite.env from offsite.env.example and run: /opt/tandem/bin/tandem-offsite init"
[ -e /opt/tandem/current ] || echo "  - deploy a release: ./deploy/nest/deploy.sh (the services start when there is one)"
grep -q '^TANDEM_HACKCLUB_CLIENT_ID=.' /etc/tandem/tandem.env || echo "  - fill in TANDEM_HACKCLUB_* in /etc/tandem/tandem.env"
echo "  - the pull timer is enabled but paused until you remove /etc/tandem/deploy-paused (see README.md)"
touch /etc/tandem/deploy-paused
echo "done"
