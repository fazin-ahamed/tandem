#!/bin/bash
# SPDX-License-Identifier: AGPL-3.0-only
#
# Reads the PRODUCTION database (read only) and prints what the move needs to know: server version, extensions, size per
# table and index, row counts, and the accounting fingerprint. Run it from any machine with psql; it asks for the
# connection string with hidden input and never prints it. Run the same fingerprint (verify.sql) on Nest after a restore.
#   sh deploy/nest/inspect-source.sh > source-report.txt
set -eu
here=$(cd "$(dirname "$0")" && pwd)
. "$here/conn.sh"
read_url DATABASE_URL "Production DIRECT connection string"
use_service "$DATABASE_URL"
unset DATABASE_URL
q() { psql "service=src" -X -q -v ON_ERROR_STOP=1 -At "$@"; }
echo "== server"
q -c "select version()"
q -c "show server_encoding" -c "select datcollate from pg_database where datname=current_database()" -c "show timezone"
echo "== extensions"
q -c "select extname || ' ' || extversion from pg_extension order by 1"
echo "== schemas"
q -c "select nspname from pg_namespace where nspname !~ '^pg_' and nspname <> 'information_schema' order by 1"
echo "== size"
q -c "select 'database ' || pg_size_pretty(pg_database_size(current_database())) || ' (' || pg_database_size(current_database()) || ' bytes)'"
echo "== largest relations (table and indexes)"
q -c "select format('%-48s %10s total %10s table %10s indexes', n.nspname||'.'||c.relname, pg_size_pretty(pg_total_relation_size(c.oid)), pg_size_pretty(pg_table_size(c.oid)), pg_size_pretty(pg_indexes_size(c.oid))) from pg_class c join pg_namespace n on n.oid=c.relnamespace where c.relkind='r' and n.nspname not in ('pg_catalog','information_schema') order by pg_total_relation_size(c.oid) desc limit 15"
echo "== roles that own objects"
q -c "select distinct pg_get_userbyid(relowner) from pg_class c join pg_namespace n on n.oid=c.relnamespace where n.nspname not in ('pg_catalog','information_schema','pg_toast')"
echo "== settings that affect a restore"
q -c "show max_connections" -c "show wal_level"
echo "== fingerprint"
q -f "$here/verify.sql"
