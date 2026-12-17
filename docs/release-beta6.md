# Releasing v3.0.0-beta.6

Server first, then the site, then the recorder. Nothing in this list deploys experimental accounting: the deploy
script pins `TANDEM_OFFICIAL_MODEL=false`, official hours stay on `strict-v1`, and the shadow ledgers stay
owner-only. Steps marked **YOU** need Google Cloud or Neon credentials that this machine's sandbox does not expose.
They are written out so they can be run as they stand.

## What is in the release

- Project attribution corrections (`docs/project-attribution.md`), migration `0026_attribution_moves.sql`.
- Recorder: revision links, `omitted_revisions`, journal v5 (touched per task) and v6 (held events). `tandem sync` now
  says when an older server could not read some events, and keeps them.
- `identity:read` scope for organizers (`docs/organizer-kit.md`).
- Landing page below the hero, with the reading-time claim corrected from 5 to 2 minutes (the strict policy's
  `reading_cap_ms` is 120000).

## Compatibility, as run (`scripts/compat_matrix.py`, real binaries, real PostgreSQL)

| Recorder | Server | Result |
| --- | --- | --- |
| old (v3.0.0-beta.5) | old | 15 of 15 events stored |
| old | new | 15 of 15 stored |
| new | new | 15 of 15 stored |
| new | old | 11 of 15 stored. The 4 events carrying revision fields are **held** on the recorder: `tandem sync` says so, `tandem status` shows `held 4`, nothing is lost. After the server is upgraded and `tandem sync` runs, all 15 are stored, no duplicates |
| new | server down | `tandem sync` exits 1 ("could not connect"), 15 events wait, `status` shows the problem. When the server returns, 15 of 15 are stored |

Before this release the "new recorder, old server" row stored 11 and the recorder reported "Sent 15 events": the four
it could not send were settled as rejected and never retried. That is fixed in this release, and it is why the order
below is server first. The recorder side hold protects anyone who ends up on the wrong side of the order anyway.

Migration 0026 only adds a table, so the old server image keeps working on the migrated database. A rolled back
server does not apply members' corrections, so any member who made one sees their figures as they were before it until
the new server is back. No data is lost.

## Before anything: checks on the commit to release

```sh
git fetch origin && git status           # clean, on main, equal to origin/main
git log -1 --format=%H                   # the exact commit; write it in the release notes
gh run list --branch main --limit 3      # the build for that commit is green, all jobs
DATABASE_URL=postgres://postgres:test@localhost:55437/postgres cargo test --workspace
cd apps/dashboard && pnpm check && pnpm test && pnpm build && pnpm exec playwright test
cd ../../sdk/typescript && pnpm test && TANDEM_TEST_DATABASE_URL=... pnpm test:contract
# Old binaries come from the v3.0.0-beta.5 source built in its own CARGO_TARGET_DIR (a shared target dir silently
# reuses newer artifacts and the "old" binaries stop being old). The new ones from the release commit.
docker run -d --name tandem-audit-db -e POSTGRES_PASSWORD=test -p 55437:5432 postgres:16
python3 -I scripts/compat_matrix.py --old-server OLD/tandem-server --old-recorder OLD/tandem \
  --new-server target/release/tandem-server --new-recorder target/release/tandem \
  --admin-url postgres://postgres:test@localhost:55437/postgres   # every row must read OK
```

## 1. Back up production (YOU)

```sh
# A dump of the live database, kept off the machine that runs the service. Never paste the URL into a shared log.
pg_dump --format=custom --no-owner "$DATABASE_URL" > tandem-v3-before-beta6-$(date -u +%Y%m%d-%H%M).dump
pg_restore --list tandem-v3-before-beta6-*.dump | head     # the dump is readable
```

Also note the current Cloud Run revision, which is the rollback target:

```sh
gcloud run revisions list --service=tandem-v3 --region=REGION --project=PROJECT --limit=3
gcloud run services describe tandem-v3 --region=REGION --project=PROJECT --format='value(status.latestReadyRevisionName)'
```

In Neon, also create a branch of the production database now (console, "Branches", from the current head). It is a
free point-in-time copy that restores in seconds. Do not touch the deletion journal bucket
(`gs://tandem-v3-journal-NUMBER`); it is deliberately outside any backup.

## 2. Deploy the server (YOU)

`deploy.sh` builds the image from the working tree and deploys the service and jobs. Run it from a clean checkout of
the release commit.

```sh
git checkout <the release commit>
./deploy/cloudrun-v3/deploy.sh PROJECT REGION
```

It asks for the database URL with hidden input only on a first run. The new image runs migrations when it starts
(`serve` calls the migrator), so 0026 is applied by the first instance. To apply it ahead of traffic instead:

```sh
./deploy/cloudrun-v3/admin.sh PROJECT REGION migrate
```

## 3. Verify the server (YOU, then read the output here)

```sh
URL=$(gcloud run services describe tandem-v3 --region=REGION --project=PROJECT --format='value(status.url)')
curl -fsS "$URL/health"
curl -sI "$URL/api/v1/auth/hackclub/start?next=%2Fsetup" | head -5   # a 3xx to hackclub.com means sign-in is on
gcloud logging read 'resource.type="cloud_run_revision" AND resource.labels.service_name="tandem-v3" AND severity>=ERROR' \
  --freshness=30m --project=PROJECT --limit=20
```

Then, with an existing paired recorder (beta.5 is fine, that is the point):

1. `tandem status` shows the server and no `held` line.
2. Work for two minutes in a project, `tandem sync`, and confirm `Sent N events.` with no error.
3. On the dashboard, the project's counted time for today is what it was a minute before, give or take the new two
   minutes. Compare against the dump if in doubt: `strict-v1` is the only published policy, and the figure for an
   unchanged day must not move.
4. Under Manage on a project: the new "Move time to another project" section loads. Do a dry check only ("Check what
   moves"), and do not move anything on a real account.

Stop here if any step fails and go to Rollback.

## 4. Deploy the landing page (YOU)

The landing page is static (`site/`). Deploy it the way the current one is deployed (see `deploy/README.md`). The page
has no new dependency on the server. It links to `releases/download/v3.0.0-beta.5` until step 5 changes it, and that
release exists, so deploying it before the recorder is safe.

## 5. Publish the recorder

1. Bump the install links (one commit, after the server is verified):

   ```sh
   sed -i 's/v3\.0\.0-beta\.5/v3.0.0-beta.6/g' site/index.html apps/dashboard/static/windows.txt \
     apps/dashboard/static/install.sh apps/dashboard/src/lib/setup.ts packaging/smoke-linux.sh
   git diff --stat      # exactly those five files
   ```

2. Tag and push (the release workflow builds, attests and creates a **draft**; nothing is public yet):

   ```sh
   git tag -a v3.0.0-beta.6 -m "v3.0.0-beta.6"
   git push origin main v3.0.0-beta.6
   ```

3. When the workflow is green, review the draft's files (`tandem-recorder-*`, `SHA256SUMS`, `install.sh`,
   `install.ps1`) and publish it as a **pre-release**. Add the exact commit to the notes.
4. Redeploy the dashboard and the site so their install links point at beta.6.

## 6. Verify the real public release

On a clean machine, from the public URLs only:

```sh
docker run --rm -i -e TANDEM_VERSION=v3.0.0-beta.6 ubuntu:24.04 sh -c 'cat > /smoke.sh && sh /smoke.sh' < packaging/smoke-linux.sh
```

After the version bump the script's own default is beta.6 as well. It prints a timing for every step and exits 0 only if the first session was recorded. Windows and macOS: follow
`docs/platform-smoke-tests.md` by hand.

## Rollback

| Problem | Do |
| --- | --- |
| The new server misbehaves | `gcloud run services update-traffic tandem-v3 --to-revisions=PREVIOUS=100 --region=REGION --project=PROJECT` using the revision noted in step 1. The database stays as migrated. Members' corrections are not applied until the new server is back. |
| The database is damaged | Restore the Neon branch from step 1, or restore the dump into a new Neon project and run `admin.sh PROJECT REGION database`. The service reads the deletion journal on start and deletes again every account in it. |
| The recorder release is bad | Unpublish or mark the release, set the install links back to `v3.0.0-beta.5` (the same `sed` the other way), redeploy the dashboard and the site. Recorders already installed keep working, and events they could not send stay on the computer. |
| The landing page is wrong | Redeploy the previous site commit. It does not touch the server. |

## What this machine could not do

- Reach Google Cloud or Neon: their credential folders are hidden from the sandbox, and nothing here works around that.
- Run Windows or macOS. The platform checklists are in `docs/platform-smoke-tests.md` for you to run.
- Verify that Hack Club sign-in is enabled on the production server. The landing page says "Continue with Hack Club, no
  invite code". Check the `hackclub/start` request in step 3 redirects to hackclub.com, or reword the page.
