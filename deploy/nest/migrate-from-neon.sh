#!/bin/bash
# SPDX-License-Identifier: AGPL-3.0-only
#
# Copies the production database from Neon onto this machine, run ON Nest as root. Two modes:
#   migrate-from-neon.sh rehearse   copies into tandem_trial and compares it to the source from one exported snapshot
#   migrate-from-neon.sh final      stages a candidate, then swaps it in only after parity and journal checks
#                                   Cloud Run writers must be paused and no other Neon client sessions may remain
# Neon's direct connection string is read with hidden input into a private libpq service file and removed on exit.
set -euo pipefail
umask 077
mode=${1:?rehearse or final}
case $mode in rehearse|final) ;; *) echo "usage: $0 rehearse|final" >&2; exit 2 ;; esac
pg=${TANDEM_PG_BIN:-$(ls -d /usr/lib/postgresql/*/bin 2>/dev/null | sort -V | tail -1)}
[[ -x "$pg/pg_dump" && -x "$pg/pg_restore" && -x "$pg/psql" ]] || { echo "PostgreSQL client tools are missing" >&2; exit 1; }
[ -r /etc/tandem/backup.pub ] || { echo "put your age public key in /etc/tandem/backup.pub first" >&2; exit 1; }
. "$(dirname "$0")/conn.sh"
read_url SOURCE_DATABASE_URL "Neon DIRECT connection string"
case $SOURCE_DATABASE_URL in *-pooler.*) echo "that is the pooled address; use the direct one" >&2; exit 1 ;; esac
use_service "$SOURCE_DATABASE_URL"
unset SOURCE_DATABASE_URL
src() { PGCONNECT_TIMEOUT=15 PGAPPNAME=tandem-nest-migration "$@" "service=src"; }
as() { runuser -u tandem -- "$@"; }
admin() { runuser -u postgres -- "$@"; }
source_writers() { # fail closed while any other client session is attached to the source database
  local sessions
  sessions=$(src "$pg/psql" -X -qAt -v ON_ERROR_STOP=1 -c "select count(*) from pg_stat_activity where datname=current_database() and pid<>pg_backend_pid() and backend_type='client backend' and application_name is distinct from 'tandem-nest-migration'")
  [ "$sessions" = 0 ] || { echo "STOP: $sessions non-migration database sessions remain on Neon" >&2; return 1; }
}
verify=$(dirname "$0")/verify.sql
[ -r "$verify" ] || verify=/opt/tandem/current/deploy/verify.sql
stamp=$(date -u +%Y%m%dT%H%M%SZ)
keep=/var/backups/tandem/neon-$stamp-$mode.dump.age
[ ! -e "$keep" ] || { echo "refusing to overwrite existing migration backup $keep" >&2; exit 1; }
dump_partial=$(mktemp "$keep.partial.XXXXXX")
work=$(mktemp -d /var/tmp/tandem-migrate.XXXXXX)
snapshot_pid=
snapshot_wfd=
snapshot_rfd=
cleanup() {
  if [[ -n ${snapshot_wfd:-} ]]; then
    printf 'ROLLBACK;\n' >&"$snapshot_wfd" 2>/dev/null || true
    exec {snapshot_wfd}>&- 2>/dev/null || true
  fi
  if [[ -n ${snapshot_rfd:-} ]]; then exec {snapshot_rfd}<&- 2>/dev/null || true; fi
  if [[ -n ${snapshot_pid:-} ]]; then wait "$snapshot_pid" 2>/dev/null || true; fi
  rm -f "$dump_partial"
  [ -z "${PGSERVICEFILE:-}" ] || rm -f "$PGSERVICEFILE"
  rm -rf "$work"
}
trap cleanup EXIT
echo "== source version"; src "$pg/psql" -X -At -c "select version()" | sed -n 1p
case $mode in
  rehearse)
    db=tandem_trial
    admin "$pg/dropdb" --if-exists "$db"
    ;;
  final)
    db=tandem_candidate
    echo "Pause Cloud Run tandem-v3, both scheduled jobs, and any active worker, retention, or admin executions. Type WRITERS-PAUSED: " >&2
    read -r a; [ "$a" = WRITERS-PAUSED ] || exit 1
    echo "This stages Neon's database and swaps only after parity and journal checks. Type CUTOVER: " >&2
    read -r a; [ "$a" = CUTOVER ] || exit 1
    source_writers
    if admin "$pg/psql" -X -At -c "select 1 from pg_database where datname in ('tandem_candidate','tandem_before_cutover')" | grep -q 1; then
      echo "STOP: tandem_candidate or tandem_before_cutover already exists; inspect it before proceeding" >&2
      exit 1
    fi
    ;;
  *) exit 2 ;;
esac

echo "== opening one read-only exported snapshot"
coproc SNAPSHOT_EXPORTER { PGCONNECT_TIMEOUT=15 PGAPPNAME=tandem-nest-migration "$pg/psql" -X -qAt -v ON_ERROR_STOP=1 "service=src"; }
snapshot_pid=$SNAPSHOT_EXPORTER_PID
snapshot_rfd=${SNAPSHOT_EXPORTER[0]}
snapshot_wfd=${SNAPSHOT_EXPORTER[1]}
printf '%s\n' 'BEGIN TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY;' 'SELECT pg_export_snapshot();' >&"$snapshot_wfd"
IFS= read -r -u "$snapshot_rfd" snapshot
[[ $snapshot =~ ^[A-Za-z0-9-]+$ ]] || { echo "could not export a PostgreSQL snapshot" >&2; exit 1; }
if [ "$mode" = final ]; then source_writers; fi

echo "== encrypting a dump from the exported snapshot"
src "$pg/pg_dump" --snapshot="$snapshot" --format=custom --compress=6 --no-owner --no-acl |
  age --recipients-file /etc/tandem/backup.pub >"$dump_partial"
[ -s "$dump_partial" ] || { echo "the encrypted source dump is empty" >&2; exit 1; }
ln "$dump_partial" "$keep"
rm "$dump_partial"

{
  printf 'BEGIN TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY;\n'
  printf "SET TRANSACTION SNAPSHOT '%s';\n" "$snapshot"
  cat "$verify"
  printf '\nCOMMIT;\n'
} >"$work/verify-source.sql"
echo "== fingerprinting the source with the same snapshot"
src "$pg/psql" -X -qAt -v ON_ERROR_STOP=1 -f "$work/verify-source.sql" >"$work/fingerprint-source.txt"
printf 'COMMIT;\n' >&"$snapshot_wfd"
exec {snapshot_wfd}>&-
exec {snapshot_rfd}<&-
wait "$snapshot_pid"
snapshot_pid=
snapshot_wfd=
snapshot_rfd=

admin "$pg/createdb" --owner=tandem "$db"
echo "== restoring the completed encrypted snapshot into $db"
age --decrypt --identity "${TANDEM_AGE_IDENTITY:?set TANDEM_AGE_IDENTITY to the private key file, copied here only for this run}" "$keep" | as "$pg/pg_restore" --dbname="$db" --no-owner --exit-on-error --single-transaction
PGOPTIONS='-c client_min_messages=error' as "$pg/psql" -X -q -d "$db" -c 'ANALYZE'

if [ "$mode" = final ]; then
  bound=$(as "$pg/psql" -X -At -d "$db" -c "select id from deletion_journal")
  [ -n "$bound" ] || { echo "STOP: the production database has no deletion-journal binding" >&2; exit 1; }
  /opt/tandem/bin/tandem-journal-check expect "$bound" /var/lib/tandem/journal
fi

echo "== fingerprinting the restored database"
as "$pg/psql" -X -qAt -v ON_ERROR_STOP=1 -d "$db" <"$verify" >"$work/fingerprint-target.txt"
if ! diff -u "$work/fingerprint-source.txt" "$work/fingerprint-target.txt"; then
  echo "MISMATCH: the Nest API was not switched. The source Neon database was not changed." >&2
  exit 1
fi
echo "IDENTICAL: all table contents, accounting, identities, credentials, policies, and the journal binding match"
echo "encrypted source snapshot: $keep"
echo "database size: $(as "$pg/psql" -X -At -d "$db" -c "select pg_size_pretty(pg_database_size('$db'))")"

if [ "$mode" = final ]; then
  if ! systemctl stop tandem-server || systemctl is-active --quiet tandem-server; then
    echo "STOP: tandem-server did not stop; the existing database was left unchanged" >&2
    systemctl start tandem-server || true
    exit 1
  fi
  if ! admin "$pg/psql" -X -q -c 'ALTER DATABASE tandem RENAME TO tandem_before_cutover'; then
    systemctl start tandem-server || true
    echo "STOP: could not preserve the current Nest database; the API restart was attempted" >&2
    exit 1
  fi
  if ! admin "$pg/psql" -X -q -c 'ALTER DATABASE tandem_candidate RENAME TO tandem'; then
    admin "$pg/psql" -X -q -c 'ALTER DATABASE tandem_before_cutover RENAME TO tandem' || true
    systemctl start tandem-server || true
    echo "STOP: candidate database swap failed; the previous database was retained" >&2
    exit 1
  fi
  systemctl reset-failed tandem-server 2>/dev/null || true
  if ! systemctl start tandem-server || ! /opt/tandem/bin/tandem-healthcheck 90; then
    systemctl stop tandem-server || true
    failed_db="tandem_failed_$stamp"
    if admin "$pg/psql" -X -q -c "ALTER DATABASE tandem RENAME TO $failed_db" &&
       admin "$pg/psql" -X -q -c 'ALTER DATABASE tandem_before_cutover RENAME TO tandem'; then
      systemctl reset-failed tandem-server 2>/dev/null || true
      if systemctl start tandem-server && /opt/tandem/bin/tandem-healthcheck 60; then
        echo "API/site failed on the imported database; restored the prior Nest database. Candidate kept as $failed_db." >&2
      else
        echo "CRITICAL: the prior Nest database was restored but the service is still unhealthy; inspect systemd immediately" >&2
      fi
    else
      echo "CRITICAL: automatic database rollback failed; tandem_before_cutover is retained. Do not enable traffic." >&2
    fi
    exit 1
  fi
  echo "Nest database switched and API/site health checks passed. Keep Cloud Run and Neon available for rollback."
fi

