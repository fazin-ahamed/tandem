#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-only
# Start or update Tandem on this server.
#   First run:  sudo ./deploy/up.sh APP_HOSTNAME SITE_HOSTNAME
#   Later runs: sudo ./deploy/up.sh
set -eu
cd "$(dirname "$0")"

if ! docker compose version >/dev/null 2>&1; then
  echo "Docker with the Compose plugin is needed first, run with sudo if required. See deploy/README.md." >&2
  exit 1
fi

if [ ! -f .env ]; then
  if [ $# -ne 2 ]; then
    echo "First run: $0 APP_HOSTNAME SITE_HOSTNAME   (for example: $0 app.example.com example.com)" >&2
    exit 1
  fi
  for host in "$1" "$2"; do
    case $host in
      "" | *[!a-z0-9.-]*) echo "Give bare lowercase hostnames, without https:// or a path: $host" >&2; exit 1 ;;
    esac
  done
  if [ "$1" = "$2" ]; then
    echo "The account service and the landing page need different hostnames." >&2
    exit 1
  fi
  password=$(od -An -N24 -tx1 /dev/urandom | tr -d ' \n')
  (umask 077; printf 'APP_HOST=%s\nSITE_HOST=%s\nDB_PASSWORD=%s\n' "$1" "$2" "$password" >.env)
  echo "Wrote deploy/.env with a new database password. Keep it private and back it up."
elif [ $# -ne 0 ]; then
  echo "Using the settings already in deploy/.env. Edit that file to change hostnames."
fi

docker compose up -d --build --remove-orphans

app=$(sed -n 's/^APP_HOST=//p' .env)
site=$(sed -n 's/^SITE_HOST=//p' .env)
cat <<EOF

Tandem is starting.
  Landing page:    https://$site
  Account service: https://$app

Make a one-time sign-in code (valid for 15 minutes):
  sudo docker compose -f deploy/compose.yaml exec app /usr/local/bin/tandem-server invite YOUR-NAME
EOF
