# Moving Tandem's production runtime from Google Cloud to Hack Club Nest

Status: **prepared and rehearsed, not cut over.** Nothing on Google Cloud has been changed, stopped or deleted, and
nothing in this plan deletes it. Production traffic still goes to Cloud Run until the cutover in step 8 is approved.

## 1. What runs in production today

Read from the repository and the Cloud Run deploy scripts (`deploy/cloudrun-v3/`, kept locally, git-ignored). The Cloud
Run console itself was not readable from this machine: gcloud credentials are hidden from the sandbox and were not
bypassed. Anything below marked *unverified* needs a look in the console or the output of `inspect-source.sh`.

| Part | Today | On Nest |
| --- | --- | --- |
| API, dashboard | Cloud Run service `tandem-v3`, 1 vCPU, 2 GiB, 0 to 2 instances, `serve --no-worker`, image built by Cloud Build | `tandem-server serve` under systemd, worker included, binary built in GitHub Actions |
| Accounting worker, webhooks | Cloud Run job `tandem-v3-worker` every 15 minutes (50 s), kept short so Neon's compute could sleep | In the same process, continuously (3 s debounce). No schedule |
| Retention | Cloud Run job hourly | The worker already does it hourly |
| Operator commands | Cloud Run job `tandem-v3-admin` | `tandem-server invite` / `migrate` on the box |
| Database | Neon PostgreSQL, direct (non-pooled) connection, version *unverified* | PostgreSQL 17 on the box, unix socket only, peer authentication, no password |
| Extensions | `btree_gist` (migration 0001). No others in any migration | `btree_gist` ships with PostgreSQL; `pg_stat_statements` added for measurement |
| Schemas | `public`, `validator`, `research_shadow` (26 migrations) | Same, restored whole by `pg_dump`/`pg_restore` |
| Deletion journal | Cloud Storage bucket `tandem-v3-journal-NUMBER`, `gs://BUCKET/journal` | A folder, `/var/lib/tandem/journal`. The server already supports folders; `gcs.rs` stays in the code, unused |
| Secrets | Secret Manager: database URL, Hack Club client secret | `/etc/tandem/tandem.env` (root:tandem, 0640). The database URL needs no secret |
| Authentication | Sessions and Hack Club OAuth in the server, state in the database | Unchanged. Same client ID and secret, same redirect URL |
| Landing page | *Unverified*: `tandem.fazin.surf`, hosted separately from Cloud Run (its deploy is not in the repository) | `caddy` serving `site/` from the release, port 8081 |
| Scheduler, Artifact Registry, Cloud Build | Used | Not needed |
| CI and releases | GitHub Actions, GitHub Releases | Unchanged. A new `nest.yml` workflow builds the server bundle |
| Request logs | Excluded from Cloud Logging by a log sink exclusion (data policy) | The server writes no request log; journald keeps service logs 14 days, 200 MB |
| Public names | `app.tandem.fazin.surf` (API, dashboard, installers) and `tandem.fazin.surf` (landing page) | Same two names. Recorders, the SDK, install links and OAuth redirects keep working untouched |

Official accounting is unchanged: `strict-v1`, and `TANDEM_OFFICIAL_MODEL=false`. The signed synthetic model keeps serving
owner-only experiments exactly as on Cloud Run; delete its three lines in `tandem.env` to turn that off.

## 2. What Nest actually is (checked on the real container)

Measured by `probe.sh` over SSH on 17 December 2026:

| | Documented default | This container |
| --- | --- | --- |
| CPU | 2 cores | **2** (`nproc` 2, no cgroup quota shown) |
| Memory | 2 GB | **2048 MB**, 512 MB swap |
| Disk | 16 GB | **16 GB**, 3% used |
| OS | Ubuntu, Debian or NixOS | **Debian 13 (trixie)**, glibc 2.41, x86_64, kernel 7.0 (Proxmox container) |
| Init | systemd | systemd as pid 1; system units, `PrivateTmp`, `ProtectSystem`, `MemoryMax` all work |
| Login | | root inside the container, through a gateway (`ssh USER@hackclub.app`) |
| Network | no public IPv4 | IPv6 address plus NAT'd IPv4 out. GitHub, the Hack Club auth server and Debian's mirrors are all reachable |

Things the Nest guides say that shape the design:

- The reverse proxy is Hack Club's own (it answers `via: 1.1 Caddy`), configured only in the **Dashboard, Domains tab**: a
  CNAME to `USERNAME.hackclub.app`, then a target port per domain. There is no Caddyfile to edit, and the app must listen
  on all addresses, not localhost. This container's `tandem-server` listens on `0.0.0.0:8080`, the landing page on `:8081`.
- The SSH gateway authenticates with keys registered in the Dashboard and gives **root** in the container. It cannot
  restrict a key to one command, so a "restricted deployment key" is not possible through it. Releases are therefore
  **pulled** by the box from GitHub (no inbound credential exists anywhere). `deploy/nest/deploy.sh` remains for manual
  pushes with a key kept on your own computer.
- **No SLA**: "Nest cannot guarantee an SLA". Nest snapshots the container daily at 21:00 UTC, and restoring a snapshot
  reverts everything, including the database and the deletion journal. Our encrypted backups run at 03:30 UTC and must
  also be copied off the machine (the one thing this plan cannot decide for you: where).
- The acceptable-use policy forbids "interfering with, disrupting" servers and evading resource limits. It does not name
  load testing, so heavy load tests wait for an administrator's word (section 7).

## 3. Design

```
GitHub Actions (nest.yml)                         Nest container (Debian 13, 2 vCPU, 2 GB, 16 GB)
  build server + dashboard                          systemd
  bundle + SHA256SUMS + attestation                   tandem-server  :8080  (API, dashboard, worker)  <- Domains: app.tandem.fazin.surf
  [approval: nest-production environment]             tandem-site    :8081  (Caddy, static landing)   <- Domains: tandem.fazin.surf
  publish release nest-NAME  ------------ pull -->    tandem-pull.timer  (every 5 min, verifies, switches, rolls back)
                                                       postgresql@17  (unix socket only)
                                                       tandem-backup.timer 03:30 UTC (age-encrypted, + journal, + off-box copy)
                                                       tandem-diskwatch.timer (disk, services, backup age, alerts)
```

- **Layout.** `/opt/tandem/releases/NAME-SHA8/` (bundle: binary, dashboard, site, model, deploy helpers, `SHA256SUMS`),
  `/opt/tandem/current` and `previous` symlinks, `/etc/tandem/tandem.env`, `/var/lib/tandem/journal`,
  `/var/backups/tandem`.
- **Release safety.** `tandem-install` checks the bundle checksum, every file's checksum and that the binary runs, takes a
  `pre-deploy` encrypted backup (stops if it cannot), switches, waits up to 90 s for `/health`, and **goes back to the
  previous release by itself** if it does not come up. A failed release is recorded and not retried. Tested: good, bad,
  tampered, short upload, disallowed commands, rollback and rollback again.
- **Portable.** Nothing in the bundle or the scripts names Nest except `probe.sh` text. Any Debian or Ubuntu host with
  systemd runs `bootstrap.sh` and the same bundle: that is the move to Orchard. Only the proxy step (the Domains tab on
  Nest) changes.
- **Resource fit** (2 vCPU, 2 GB): PostgreSQL about 1 GB (256 MB shared buffers, 30 connections, 4 MB `work_mem`, WAL capped
  at 1 GB), API `MemoryHigh=700M` / `MemoryMax=900M`, Caddy under 128 MB, 12 pooled connections, 2 recount workers, 300
  requests per second admission limit. The API idles near 20 MB.

## 4. Database migration plan

Everything below is scripted and was rehearsed against a local PostgreSQL holding 32,527 events and 46 members, in a
systemd container limited to 2 CPUs and 2 GB.

1. `inspect-source.sh` (needs your Neon direct connection string, hidden prompt): PostgreSQL major version, extensions,
   size per table and index, role names, and the **fingerprint** (`verify.sql`). The Nest PostgreSQL major version must be
   equal to or newer than Neon's; bootstrap takes `PG_MAJOR`. Debian 13 ships 17 natively.
2. `migrate-from-neon.sh rehearse` on Nest: one consistent snapshot (`pg_dump --serializable-deferrable`) streamed into
   `pg_restore` into the scratch database `tandem_trial`, an `age`-encrypted copy of the same stream kept as the backup of
   that moment, then the fingerprint of both sides compared. It prints `IDENTICAL` or a diff and exits non-zero.
3. The fingerprint covers: every table's row count in every schema; applied migrations; official credited milliseconds and
   member count per policy from the current ledger; a digest of credited time per member, policy and project; a digest of
   every ledger revision, every event (identity), every pinned submission (`measurements`, with the answer given), device
   and token digests (so **SDK keys and device identities** are checked without printing them), apps, users, attribution
   corrections, policy epochs and release pointers.
4. `tandem-restore trial` restores any encrypted backup into a scratch database and prints the same fingerprint: the
   restore drill, repeatable with your private key.
5. **Deletion journal.** The database is bound to its journal and refuses to start without it. `import-journal.sh` brings
   the bucket's records onto Nest before the first start on the migrated database, and the cutover script stops before
   starting the API if the journal the database names is missing. Every backup also carries an encrypted copy of the
   journal. Restoring an older database is only safe beside the newest journal, so deleted accounts are deleted again.
6. **Split brain.** The cutover freezes Cloud Run first (ingress off or zero instances, your step, section 8). Recorders
   treat an unreachable server as offline: they keep events and retry (tested in `scripts/compat_matrix.py`, "server down
   while recording"). So a few minutes of downtime loses nothing and no event can be accepted by two databases.
7. **Duplicate accounting.** Events are idempotent on `(device_id, event_id, digest)`, so a recorder that resends after the
   move changes nothing. The final copy runs after Cloud Run is frozen, so no event exists on one side only.
8. **Rollback.** Before Nest has accepted anything new: repoint DNS to Cloud Run and unfreeze it; the Neon database was
   never touched. After Nest accepted writes: dump Nest back into a **new** Neon database
   (`pg_dump | pg_restore`), run `verify.sql` on both, then repoint. The previous Nest database is kept as
   `tandem_before_cutover`. Neon and Cloud Run are not deleted until you say so, and not before a full week of clean running
   plus a successful restore drill from an off-box backup.

## 5. Findings from rehearsal

Bugs found and fixed before they could reach production: `pipefail` aborted the backup script when no old backups existed;
an empty `TANDEM_HACKCLUB_CLIENT_ID=` crashes the server (the lines are now commented); a failed deploy overwrote
`previous`, which made a later rollback a no-op; the deletion journal binds to the database (above); `sudo` is not installed
on Nest.

## 6. Differences from the brief

- **Restricted SSH deploy identity**: not possible through Nest's gateway (every Dashboard key is root). Replaced by a pull
  model with an approval gate, which needs no key in GitHub.
- **Nest's own proxy, not Caddy** for the API. The local Caddy only serves the static landing page.
- **Orchard**: nothing here is Nest-specific except the Domains tab.

## 7. Capacity

See `docs/nest-capacity.md`. Measured in a container capped at 2 CPUs and 2 GB on a development machine, not on Nest. The
real Nest container has not been load tested: that needs an administrator's permission, and the figures there are what
decide the capacity statement.

## 8. What needs you

| Step | Why only you |
| --- | --- |
| Domains tab: add `app.tandem.fazin.surf` to port 8080 and `tandem.fazin.surf` to port 8081 (after the CNAME change) | Dashboard only |
| `inspect-source.sh` and the `rehearse` run with the Neon direct string | Your Neon credentials |
| Download the journal: `gcloud storage cp --recursive gs://tandem-v3-journal-NUMBER/journal ./journal-download` | Google credentials |
| Copy the Hack Club client ID and secret into `/etc/tandem/tandem.env`; check the Hack Club app's redirect URL still names `app.tandem.fazin.surf` | Secrets |
| Freeze Cloud Run (`gcloud run services update tandem-v3 --ingress=internal` or max instances 0) and later repoint DNS | Google credentials, DNS |
| Choose the off-box backup target and set `TANDEM_BACKUP_UPLOAD`; hold the age private key | Your storage, your key |
| Approve `nest-production` and publish | GitHub environment reviewer |
| Ask a Nest administrator before any load test on the real container | Hack Club |
| Approve deleting Cloud Run and Neon, later | Your decision |
