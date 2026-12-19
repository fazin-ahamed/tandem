-- SPDX-License-Identifier: AGPL-3.0-only
--
-- A fingerprint of a Tandem database: every table's row count, and the figures people are credited with. Run it on the
-- source before the move and on the target after a restore (psql -At -f verify.sql); the two outputs must be identical,
-- line for line. It reads nothing but counts, sums and digests, and prints no name, handle or event.
\pset footer off
\echo -- rows per table
select format('rows %s.%s %s', schemaname, tablename,
         (xpath('/row/c/text()', query_to_xml(format('select count(*) as c from %I.%I', schemaname, tablename), false, true, '')))[1]::text)
  from pg_tables where schemaname not in ('pg_catalog', 'information_schema') order by 1;
\echo -- applied migrations
select format('migration %s %s', version, success) from _sqlx_migrations order by version;
\echo -- official accounting, the current ledger of each policy: members and credited milliseconds
select format('official policy=%s members=%s credited_ms=%s', c.policy_id, count(distinct c.user_id),
         coalesce(sum(upper(s.span) - lower(s.span)), 0))
  from current_ledgers c left join credit_spans s using (user_id, policy_id, revision)
 group by c.policy_id order by c.policy_id;
\echo -- per member and project credited milliseconds, one digest
select format('official_digest %s rows=%s', md5(coalesce(string_agg(r, ',' order by r), '')), count(*))
  from (select format('%s/%s/%s/%s', c.user_id, c.policy_id, s.project_id, sum(upper(s.span) - lower(s.span))) as r
          from current_ledgers c join credit_spans s using (user_id, policy_id, revision)
         group by c.user_id, c.policy_id, s.project_id) t;
\echo -- every ledger revision ever published, one digest
select format('ledger_digest %s', md5(coalesce(string_agg(format('%s/%s/%s', user_id, policy_id, revision), ',' order by user_id, policy_id, revision), '')))
  from ledgers;
\echo -- events: identity of every stored event, one digest
select format('events_digest %s min_ms=%s max_ms=%s', md5(coalesce(string_agg(encode(digest, 'hex'), ',' order by device_id, event_id, digest), '')),
         coalesce(min(occurred_at_ms), 0), coalesce(max(occurred_at_ms), 0))
  from events;
\echo -- pinned submissions (measurements): identity and what was answered
select format('pins_digest %s', md5(coalesce(string_agg(format('%s/%s/%s', id, encode(request_digest, 'hex'), md5(response::text)), ',' order by id), '')))
  from measurements;
\echo -- devices, tokens and apps: identity only
select format('devices_digest %s', md5(coalesce(string_agg(format('%s/%s', id, encode(token_digest, 'hex')), ',' order by id), ''))) from devices;
select format('tokens_digest %s', md5(coalesce(string_agg(format('%s/%s/%s', encode(digest, 'hex'), kind, grant_id), ',' order by digest), ''))) from tokens;
select format('apps_digest %s', md5(coalesce(string_agg(id::text, ',' order by id), ''))) from oauth_apps;
select format('users_digest %s', md5(coalesce(string_agg(id::text, ',' order by id), ''))) from users;
\echo -- attribution corrections
select case when to_regclass('public.attribution_moves') is not null then $q$select format('moves_digest %s', md5(coalesce(string_agg(format('%s/%s/%s', id, moved_ms, coalesce(undone_at::text, '-')), ',' order by id), ''))) from attribution_moves$q$ else $q$select 'moves_digest absent'$q$ end \gexec
\echo -- policy and release pointers
select case when to_regclass('public.policy_epochs') is not null then $q$select format('policy_epochs %s', md5(coalesce(string_agg(t::text, ',' order by t::text), ''))) from policy_epochs t$q$ else $q$select 'policy_epochs absent'$q$ end \gexec
select case when to_regclass('public.release_pointers') is not null then $q$select format('release_pointers %s', md5(coalesce(string_agg(t::text, ',' order by t::text), ''))) from release_pointers t$q$ else $q$select 'release_pointers absent'$q$ end \gexec
