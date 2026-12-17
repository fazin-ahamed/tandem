# Tandem on Hack Club Nest

Start with [docs/nest-migration.md](../../docs/nest-migration.md): what runs where, what was checked, what needs you. This
file is the operator's runbook. Every command here was run against a real Nest container (Debian 13, 2 vCPU, 2 GB) or a
systemd container built to match it, except the ones marked **not yet run**.

| File | Does |
| --- | --- |
| `probe.sh` | Read-only: the container's real CPU, memory, disk, OS, systemd and network |
| `bootstrap.sh` | One-time and re-runnable: PostgreSQL, users, folders, systemd units, timers, journald limits |
| `build-bundle.sh` | Packs a release from CI artifacts (`nest.yml` calls it) |
| `bin/tandem-install` | Verify, back up, switch, health check, roll back |
| `bin/tandem-pull` | Installs the newest `nest-*` GitHub release (timer, every 5 minutes) |
| `bin/tandem-gate`, `deploy.sh` | Manual push over SSH, for emergencies |
| `bin/tandem-backup`, `bin/tandem-restore` | Encrypted backups and the restore drill |
| `bin/tandem-diskwatch`, `bin/tandem-alert` | Disk, service and backup-age checks, optional webhook |
| `inspect-source.sh`, `migrate-from-neon.sh`, `import-journal.sh`, `verify.sql` | The database move and its proof |
| `proxy-echo.py` | Shows what Nest's proxy sends, for the rate-limit check |

## First setup of a container

```sh
tar -C deploy -czf - nest | ssh USER@hackclub.app 'tar -xzf - -C /root && cd /root/nest && PG_MAJOR=17 bash bootstrap.sh'
```

Then on the container: put your **age public key** in `/etc/tandem/backup.pub` (`age-keygen -o tandem-backup.key` on your
own computer; the private key never goes on Nest), edit `/etc/tandem/tandem.env` (Hack Club values, optional
`TANDEM_ALERT_URL` and `TANDEM_BACKUP_UPLOAD`, for example `rclone copyto "$1" remote:tandem/$(basename "$1")`), and
install the first release (below). The pull timer starts **paused**: `rm /etc/tandem/deploy-paused` when you want it live.

## Releasing

Automatic: Actions, **Nest bundle**, Run workflow with `publish` on. The build job always runs; the publish job waits for
the reviewer of the `nest-production` environment (create it in the repository settings and add yourself), then publishes the
pre-release `nest-NAME`. Within five minutes `tandem-pull` verifies and installs it. Watch: `journalctl -u tandem-pull -f`.

Manual, from your computer (a Dashboard key is root, keep it private):

```sh
printf 'NEST_SSH=USER@hackclub.app\nNEST_KEY=~/.ssh/nest\n' > deploy/nest/.deploy.env   # git-ignored
deploy/nest/deploy.sh RUN_ID            # a bundle an Actions run built
deploy/nest/deploy.sh --file BUNDLE     # or one you have
deploy/nest/deploy.sh status
deploy/nest/deploy.sh rollback
```

A release that fails its health check is rolled back automatically and listed in `/var/lib/tandem/pull/refused`; publish
a new one. Migrations run when the new server starts and only add; the pre-deploy backup is for the day one does not.

## Backups

`tandem-backup.timer` runs at 03:30 UTC, away from Nest's 21:00 UTC snapshot. Each run writes
`/var/backups/tandem/tandem-STAMP-daily.dump.age` (a custom-format `pg_dump` of every schema, encrypted while it streams,
so no readable copy touches the disk) and `...-journal.tar.age` (the deletion journal), keeps 14 daily, 5 pre-deploy and 5
manual, refuses to run if the disk could not hold two more, and calls `TANDEM_BACKUP_UPLOAD` for the off-machine copy. A
backup that exists only on this container does not survive losing the container.

**Restore drill** (do it once now and monthly): copy your private key to the box, then

```sh
/opt/tandem/bin/tandem-restore trial --identity /root/key.txt /var/backups/tandem/BACKUP.dump.age
# prints /var/lib/tandem/fingerprint-tandem_trial.txt; compare with: /opt/tandem/bin/tandem-verify tandem
runuser -u postgres -- dropdb tandem_trial; shred -u /root/key.txt
```

**Real restore** (`tandem-restore live`) stops the API, keeps the old database as `tandem_before_restore`, restores,
starts. Restore the journal first, from the **newest** `...-journal.tar.age`, even when the database is older:

```sh
age -d -i key.txt NEWEST-journal.tar.age | tar -xC /var/lib/tandem && chown -R tandem: /var/lib/tandem/journal
```

## After a Nest restart or restore

Everything is `enable`d, so nothing needs doing: PostgreSQL, `tandem-server`, `tandem-site` and the timers start by themselves;
missed timers run once (`Persistent=true`). Check: `deploy.sh status`, or on the box `systemctl --failed`,
`curl -s localhost:8080/health`, `tandem-verify | head`. If the container was **restored from Nest's snapshot**, the database
and journal went back in time together: restore the newest journal from an off-box backup (above) and only then start
`tandem-server`; it refuses to start without the journal its database names. Recorders resend whatever the restored database
lacks, so nothing the recorders still hold is lost.

Disk full: `tandem-diskwatch` prunes daily backups beyond the newest three at 90% and alerts. `journalctl --vacuum-size=100M`,
then find the cause with `du -xh /var | sort -h | tail`. Never delete under `/var/lib/postgresql`.

## Moving the domains (cutover)

Rehearse as often as you like: steps 1 to 4 change nothing in production.

1. **Allocation.** `sh probe.sh` on the container; confirm 2 cores, 2 GB, 16 GB (or what the Dashboard says you were granted).
2. **Source facts.** `sh deploy/nest/inspect-source.sh > source-report.txt` (hidden prompt for the Neon direct string). Make
   sure `PG_MAJOR` on Nest is at least the source major version.
3. **Rehearsal.** On Nest: `./migrate-from-neon.sh rehearse`. Expect `IDENTICAL`. Run `tandem-restore trial` from the backup it
   left. Time both and note the database size.
4. **Proxy check.** In the Dashboard Domains tab map a spare name (for example `fazin.hackclub.app`) to port 8099, run
   `python3 proxy-echo.py 8099` on the box, and `curl -H 'X-Forwarded-For: 1.2.3.4' https://THAT-NAME/`. The last
   `X-Forwarded-For` entry must be **your** address and not `1.2.3.4`. Also try `http://[CONTAINER-IPV6]:8099/` from outside:
   if it answers, the proxy can be bypassed and the rate limits can be forged. Close it with a firewall rule that allows only
   the proxy's address before the cutover. **Not yet run: needs the Domains tab.**
5. Lower the DNS TTL of `app.` and the apex record to 300 s a day ahead.
6. Install the release you will run (`deploy.sh` or the pull timer), with the journal folder **empty**
   (`rm -rf /var/lib/tandem/journal/*`; it only holds a test journal until the real one is imported).
7. **Freeze Cloud Run** (your credentials): `gcloud run services update tandem-v3 --ingress=internal --region=REGION --project=PROJECT`.
   Recorders start holding events.
8. Download the journal and import it: `gcloud storage cp --recursive gs://tandem-v3-journal-NUMBER/journal ./journal-download`,
   copy it over, `./import-journal.sh ./journal-download`.
9. `./migrate-from-neon.sh final` (type `CUTOVER`). It copies, checks the journal, compares fingerprints, and starts the API only
   if they are identical.
10. Domains tab: `app.tandem.fazin.surf` to port 8080, `tandem.fazin.surf` to port 8081; switch the CNAMEs to
    `USERNAME.hackclub.app`.
11. Verify (below). Run `tandem sync` from a recorder; its held events arrive.
12. Keep Cloud Run frozen, not deleted. Delete nothing until you decide.

**Rollback** before Nest took new events: unfreeze Cloud Run (`--ingress=all`) and point the CNAMEs back; Neon was never written.
After: see docs/nest-migration.md, section 4.8.

**Verify** after the move: `curl -fsS https://app.tandem.fazin.surf/health`; sign in with Hack Club; the same member sees the same
hours as before (`verify.sql` already proved the totals); an old recorder (v3.0.0-beta.5) runs `tandem sync` without errors; and
`python3 scripts/compat_matrix.py` against the new address shows every row OK.
