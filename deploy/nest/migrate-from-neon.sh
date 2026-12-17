#!/bin/bash
# SPDX-License-Identifier: AGPL-3.0-only
#
# Copies the production database from Neon onto this machine, run ON Nest as root. Two modes:
#   migrate-from-neon.sh rehearse   copies into the scratch database tandem_trial (production on Nest is untouched, the
#                                   Cloud Run service keeps running) and prints the fingerprint of both sides
#   migrate-from-neon.sh final      the cutover copy: the Nest API is stopped, the live database is replaced, and the
#                                   fingerprints are compared before the API starts. Only run it with the Cloud Run
#                                   service already frozen (README.md, step 7), or events written meanwhile are lost.
# Neon's DIRECT connection string is read with hidden input and turned into a private service file (conn.sh), never an
# argument, so it does not show in the process list or this machine's logs. An encrypted copy of what was read is kept
# too, as the backup of the moment of the move.
set -euo pipefail
umask 077
mode=${1:?rehearse or final}
pg=$(ls -d /usr/lib/postgresql/*/bin 2>/dev/null | sort -V | tail -1)
[ -r /etc/tandem/backup.pub ] || { echo "put your age public key in /etc/tandem/backup.pub first" >&2; exit 1; }
. "$(dirname "$0")/conn.sh"
read_url SOURCE_DATABASE_URL "Neon DIRECT connection string"
case $SOURCE_DATABASE_URL in *-pooler.*) echo "that is the pooled address; use the direct one" >&2; exit 1 ;; esac
use_service "$SOURCE_DATABASE_URL"
unset SOURCE_DATABASE_URL
src() { PGCONNECT_TIMEOUT=15 "$@" "service=src"; }
as() { runuser -u tandem -- "$@"; }
admin() { runuser -u postgres -- "$@"; }
verify=/opt/tandem/current/deploy/verify.sql
[ -r "$verify" ] || verify=$(dirname "$0")/verify.sql
stamp=$(date -u +%Y%m%dT%H%M%SZ)
keep=/var/backups/tandem/neon-$stamp-$mode.dump.age

echo "== source version"; src "$pg/psql" -X -At -c "select version()" 2>&1 | sed -n 1p
case $mode in
  rehearse) db=tandem_trial; admin "$pg/dropdb" --if-exists tandem_trial ;;
  final)
    db=tandem
    echo "This stops the Nest API and REPLACES its database with Neon's. The Cloud Run service must be frozen. Type CUTOVER: " >&2
    read -r a; [ "$a" = CUTOVER ] || exit 1
    systemctl stop tandem-server || true
    admin "$pg/dropdb" --if-exists tandem_before_cutover
    admin "$pg/psql" -X -q -c "ALTER DATABASE tandem RENAME TO tandem_before_cutover"
    ;;
  *) exit 2 ;;
esac
admin "$pg/createdb" --owner=tandem "$db"

echo "== copying (one consistent snapshot; the stream is also kept encrypted as $keep)"
# --serializable-deferrable gives a snapshot that cannot see half of a transaction. No readable copy touches the disk.
src "$pg/pg_dump" --format=custom --compress=6 --no-owner --no-acl --serializable-deferrable |
  tee >(age --recipients-file /etc/tandem/backup.pub >"$keep") |
  as "$pg/pg_restore" --dbname="$db" --no-owner --exit-on-error --single-transaction
PGOPTIONS='-c client_min_messages=error' as "$pg/psql" -X -q -d "$db" -c 'ANALYZE'

if [ "$mode" = final ]; then
  # The database remembers its deletion journal and will not start without it. Check before the API is allowed to try.
  bound=$(as "$pg/psql" -X -At -d "$db" -c "select id from deletion_journal")
  if [ -n "$bound" ] && [ ! -d "/var/lib/tandem/journal/$bound" ]; then
    echo "STOP: this database belongs to deletion journal $bound, which is not in /var/lib/tandem/journal." >&2
    echo "Run import-journal.sh with the folder downloaded from the bucket, then: systemctl start tandem-server" >&2
    exit 1
  fi
  if [ -z "$bound" ] && [ -n "$(ls -A /var/lib/tandem/journal 2>/dev/null)" ]; then
    echo "STOP: the database has no journal but /var/lib/tandem/journal is not empty. Empty it only if you are sure it" >&2
    echo "holds nothing but a test journal, then start the API." >&2
    exit 1
  fi
fi
echo "== fingerprints"
src "$pg/psql" -X -At -f "$verify" >"/var/lib/tandem/fingerprint-source-$stamp.txt"
as "$pg/psql" -X -At -d "$db" -f "$verify" >"/var/lib/tandem/fingerprint-$db-$stamp.txt"
if diff -u "/var/lib/tandem/fingerprint-source-$stamp.txt" "/var/lib/tandem/fingerprint-$db-$stamp.txt"; then
  echo "IDENTICAL: every table count, the official totals and every identity digest match"
  [ "$mode" = final ] && { systemctl start tandem-server; echo "API started on the new database"; }
  echo "database size: $(as "$pg/psql" -X -At -d "$db" -c "select pg_size_pretty(pg_database_size('$db'))")"
else
  echo "MISMATCH: the API stays stopped. The previous Nest database is tandem_before_cutover. Nothing on Cloud Run changed." >&2
  exit 1
fi
