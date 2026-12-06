# Tandem v3 on Google Cloud Run

> **Status.** The move from the old Go service is done: `app.tandem.fazin.surf` points at `tandem-v3` since 5 December 2026, and the Go code is removed from the repository. Parts of this guide describe that migration and the Go service it left running. Check the Google Cloud console for the old `tandem` resources and delete them when you no longer need the rollback.

[Back to the Cloud Run guide for the current service](../README.md)

This puts the new Tandem (the Rust server in `crates/server` with its dashboard) on Google Cloud Run next to the live Go service, without touching it. It has three stages:

1. **Deploy** (`deploy.sh`): creates new resources under new names. The site at `app.tandem.fazin.surf` still belongs to the Go service. The new service answers only at its own `run.app` address, which you use for checks.
2. **Check** (the steps below): sign in, rate limits, the worker and the deletion journal.
3. **Move the domain** (`cutover.sh move`): a separate step you run on purpose, with a typed confirmation. `cutover.sh rollback` undoes it.

Old accounts and data are not moved. The Go service's accounts, events and projects stay in its own database. Users of the new Tandem sign up again with a new invite code (or Hack Club, once it's enabled). This is deliberate: v3 is a new database with a new schema, and the old data was not migrated.

**The old recorder stops syncing when you move the domain.** The Python recorder and the old VS Code connection talk to the old service's API, which v3 doesn't serve. Each person has to run the old recorder's `uninstall`, install the new recorder and pair it with v3. New installers aren't published yet, so for now that means building from source. Don't move the domain until people can do this.

Nothing here has been deployed. The scripts were checked for syntax and the server was tested locally (see the end).

## What it costs

Google's free trial credit covers this while it lasts. The services sleep when idle, so with no visitors the Google bill is close to zero. The figures below come from Google's and Neon's pages as read in November 2026. Check the live pricing pages before you rely on them.

| Part | Price (us-central1, as found) | Expected use | Expected monthly cost |
| --- | --- | --- | --- |
| Web service `tandem-v3`, request-based billing | USD 0.000024 per vCPU-second and 0.0000025 per GiB-second while handling requests. Free: 180,000 vCPU-seconds, 360,000 GiB-seconds and 2 million requests a month | Only while someone uses it | USD 0 for a small pilot |
| Worker job `tandem-v3-worker` (every 15 minutes, runs 50 seconds) | Jobs are billed on instance-based rates: USD 0.000018 per vCPU-second and 0.000002 per GiB-second | About 144,000 vCPU-seconds a month | About USD 2.70 if it's billed in full. It may fall inside the free allowance (240,000 vCPU-seconds for instance-based billing, per the same source). |
| Retention job (hourly) | Same rates | About 4,000 vCPU-seconds a month | Under USD 0.10 |
| Cloud Scheduler (2 jobs) | USD 0.10 per job a month, 3 jobs free per billing account | 2 jobs | USD 0 if the 3 free jobs aren't used elsewhere |
| Journal bucket (Cloud Storage) | Standard storage is cents per GB a month. Not checked here | One small object per deleted account | Under USD 0.05 |
| Artifact Registry, Secret Manager, Cloud Build | Small. Cloud Build has a free build-minute allowance. Not checked here | One image, about 100 MB, a few builds | Usually under USD 1 |
| Neon PostgreSQL, Free plan | 100 CU-hours a project a month, then compute is suspended until the next month. Permanent, not a trial | The worker job wakes the database every 15 minutes, so compute runs roughly 40% of the time, about 70 CU-hours a month at 0.25 CU | USD 0 while it stays inside 100 CU-hours |
| Neon PostgreSQL, Launch plan (if the Free allowance runs out) | USD 0.106 per CU-hour, USD 0.35 per GB-month storage | About 70 CU-hours a month from the worker alone | About USD 7 a month, plus your visitors' use |

**Expected total:** about USD 0 to 5 a month with light use, on the free trial or on Neon's Free plan.

**Worst case, and why the settings cap it.** The web service allows at most 2 instances (`--max-instances=2`). If both were busy around the clock, request-based billing would come to about USD 133 a month (2 × 730 hours × 3,600 seconds × 1 vCPU × USD 0.000024, plus memory). That's under the USD 500 cap, but it would use up trial credit quickly. An open dashboard tab keeps a connection open. I read Cloud Run's billing docs as counting that as a request in progress, which would bill the instance while the tab stays open. That reading is my inference, not a stated rule, so check the bill (see "What can go wrong"). Set a budget alert in the Billing console before you start. It costs nothing and emails you at a threshold you choose.

**What's not verified:** the exact rates and free-tier allowances above come from search snippets and Google's pricing pages as cached. The pricing pages themselves returned only their titles when read, so confirm the numbers at [Cloud Run pricing](https://cloud.google.com/run/pricing), [Cloud Scheduler pricing](https://cloud.google.com/scheduler/pricing) and [Neon plans](https://neon.com/docs/introduction/plans) before you rely on them.

## What gets created

Every name starts with `tandem-v3`, so nothing collides with the Go service. Its resources are `tandem`, `tandem-site`, `tandem-admin`, `tandem-retention`, `tandem-db`, `tandem-database-url`, `tandem-run` and `tandem-deletions-NUMBER`. `deploy.sh` never creates, changes or deletes those.

| Resource | Name | Job |
| --- | --- | --- |
| Cloud Run service | `tandem-v3` | The web service and API, with the dashboard. Runs with `serve --no-worker` |
| Cloud Run job | `tandem-v3-worker` | Recomputes ledgers and sends webhooks for 50 seconds, then stops |
| Cloud Run job | `tandem-v3-admin` | Operator commands: `invite`, `migrate` |
| Cloud Run job | `tandem-v3-retention` | Deletes expired data |
| Cloud Scheduler jobs | `tandem-v3-worker-schedule` (every 15 minutes), `tandem-v3-retention-schedule` (hourly) | Start the two jobs over HTTPS with OAuth. No endpoint is exposed |
| Secret | `tandem-v3-database-url` | The database connection string |
| Secret | `tandem-v3-hackclub-client-secret` | Only after `cutover.sh hackclub` |
| Bucket | `tandem-v3-journal-NUMBER` | The account deletion journal. The service can add and list objects but not delete them |
| Service account | `tandem-v3-run@PROJECT.iam.gserviceaccount.com` | Runs everything above, and starts the jobs from Scheduler |
| Artifact Registry repository | `tandem-v3` | The image |
| Log exclusion | `tandem-v3-request-logs` (added to the `_Default` sink) | Stops request logs for the v3 service, as Tandem's data policy requires. The Go service's exclusion isn't changed |

Nothing in this guide creates a Cloud SQL instance. The database is Neon, which keeps its cost at zero on the Free plan.

## Before you start

1. **Billing.** Open the [Billing console](https://console.cloud.google.com/billing), confirm which billing account the project uses, and check whether it's the free trial. Add a budget alert at USD 10 if you like.
2. **A new Neon database.** In the [Neon console](https://console.neon.tech), create a new project (not a new branch of the Go service's project). Open its connection details and **turn the pooled option off**, so the string has no `-pooler` in the host name. It should look like `postgres://USER:PASSWORD@ep-NAME.REGION.aws.neon.tech/neondb?sslmode=require`. Keep it ready. You'll paste it when `deploy.sh` asks, and it won't be shown on screen or in your shell history.
3. **Tools.** The [gcloud CLI](https://cloud.google.com/sdk/docs/install) signed in with `gcloud auth login` (Cloud Shell also works), `bash`, `curl` and `git`. Run everything from the repository root. Commit the code you want deployed first, so the version is on record: Cloud Build uploads the working folder as it is now, minus what `deploy/cloudrun-v3/source.gcloudignore` leaves out.
4. **Check the repository's ignore rules.** `.env` files must stay out of the upload. `source.gcloudignore` excludes `**/.env` and `**/.env.*`, and `.gitignore` already lists `.env`.

## 1. Deploy (staging, no public domain yet)

```sh
cd /path/to/Tangle
./deploy/cloudrun-v3/deploy.sh YOUR-PROJECT-ID us-central1
```

The script:

- asks you to type `free trial` (or accept the charges) before it creates anything,
- turns on the Google APIs it needs (they're already on for the Go service, so this changes nothing there),
- asks for the Neon connection string with hidden input, refuses a `-pooler` address or one without `sslmode`, and stores it in Secret Manager,
- creates the repository, the journal bucket and the service account if they're missing,
- builds the image with Cloud Build (about 15 to 30 minutes the first time),
- deploys `tandem-v3` with `--no-worker`, the three jobs and the two schedules,
- checks `/health` at the service's `run.app` address.

It's safe to run again. It keeps the origin that `cutover.sh` sets, and it rebuilds and redeploys the rest.

Expected last lines: `Tandem v3 is up at https://tandem-v3-....run.app`, then the next step. If it says `did not answer /health`, read the logs first (see "What can go wrong").

## 2. Checks before you move anything

Set the address first. Use the one the deploy printed:

```sh
URL=https://tandem-v3-XXXX.us-central1.run.app   # from the deploy output
```

**a. Health and the API document.** Both should answer 200.

```sh
curl -s -o /dev/null -w '%{http_code}\n' "$URL/health"
curl -s -o /dev/null -w '%{http_code}\n' "$URL/api/v1/openapi.json"
```

**b. A sign-in code.** Make a one-time code for yourself. It's printed to the job's log, and it expires after 15 minutes and works once.

```sh
./deploy/cloudrun-v3/admin.sh YOUR-PROJECT-ID us-central1 invite your-handle
```

Open `$URL` in a browser, sign in with that code, and check the dashboard loads.

**c. Rate limits behind Cloud Run.** The server counts requests per client address. Behind Cloud Run it reads the last `X-Forwarded-For` entry, which Google's front end adds. That's the only thing that stops a client choosing its own address. Google's docs I could read don't state this for Cloud Run, so check it yourself. The sign-in endpoint allows a burst of 20 requests, then one every 3 seconds per address. Each request below sends a different forged address:

```sh
for i in $(seq 1 30); do
  curl -s -o /dev/null -w '%{http_code}\n' -X POST -H 'Content-Type: application/json' \
    -H "X-Forwarded-For: 10.20.30.$i" --data '{}' "$URL/api/v1/auth/login"
done | sort | uniq -c
```

**Expected:** some `429` responses among the 30 (the bursts run out after about 20). **If you see no `429` at all, stop.** That means the forged addresses are being trusted: the rate limit can be bypassed, so don't move the domain until it's understood.

**d. The worker job.** Run it once by hand and check it exits cleanly after about 50 seconds:

```sh
gcloud run jobs execute tandem-v3-worker --region=us-central1 --project=YOUR-PROJECT-ID --wait
```

**e. The schedules.** `gcloud scheduler jobs list --location=us-central1 --project=YOUR-PROJECT-ID` should list `tandem-v3-worker-schedule` and `tandem-v3-retention-schedule`, both ENABLED.

**f. Deletion journal.** Sign in with a throwaway test account and delete it with the account deletion option in Settings (it asks you to type your handle). Then check the bucket has an entry for it under `journal/`:

```sh
gcloud storage ls --recursive "gs://tandem-v3-journal-NUMBER/journal/" --project=YOUR-PROJECT-ID
```

It should list one `journal/JOURNAL-ID/started` object and one per deleted account.

**g. Log check.** Read the service's logs for errors, and check that request logs aren't written:

```sh
gcloud logging read 'resource.type="cloud_run_revision" AND resource.labels.service_name="tandem-v3" AND severity>=ERROR' --freshness=1h --project=YOUR-PROJECT-ID --limit=20
```

Repeat the rate-limit check (c) on the domain once it's moved (step 3).

## 3. Moving the domain (separate, on purpose)

This is the only step that changes what visitors reach. It is not part of `deploy.sh`.

Before you start:

- The domain must be verified in this project. `gcloud domains list-user-verified` should list `tandem.fazin.surf` (or its parent). If not, run `gcloud domains verify tandem.fazin.surf` and follow the page it opens.
- Note the current state of `app.tandem.fazin.surf`:
  `gcloud beta run domain-mappings describe --domain=app.tandem.fazin.surf --region=us-central1 --project=YOUR-PROJECT-ID --format='value(spec.routeName)'` should print `tandem` (the Go service). Rollback sends it back there.
- Visitors see the site go down for several minutes (Google has to issue a new certificate). Pick a quiet time.
- Old accounts stay on the Go service. Tell users in advance.

Move it:

```sh
./deploy/cloudrun-v3/cutover.sh YOUR-PROJECT-ID us-central1 tandem.fazin.surf move
```

You type `move app.tandem.fazin.surf to v3` to continue. The script checks `tandem-v3` answers `/health`, sets its origin to `https://app.tandem.fazin.surf`, deletes the mapping on `tandem`, creates the mapping on `tandem-v3`, and prints the DNS records. If the records it prints match the ones the Go service uses, DNS needs no change. If they differ, update your DNS provider to match, then wait for the certificate. Check with:

```sh
curl -s https://app.tandem.fazin.surf/health    # expect: ok
```

Then repeat check (c) against `https://app.tandem.fazin.surf`.

**Rollback** if something's wrong:

```sh
./deploy/cloudrun-v3/cutover.sh YOUR-PROJECT-ID us-central1 tandem.fazin.surf rollback
```

It deletes the `tandem-v3` mapping and maps `app.tandem.fazin.surf` to `tandem` again. The Go service was never changed, so its accounts and data are where they were. Expect several minutes of downtime again while its certificate is reissued.

**Hack Club sign-in** (optional, after the move). The app's server origin is `https://app.tandem.fazin.surf`. The public site is `https://tandem.fazin.surf`. Register `https://app.tandem.fazin.surf/api/v1/auth/hackclub/callback` in the Hack Club Auth app settings, then run:

```sh
./deploy/cloudrun-v3/cutover.sh YOUR-PROJECT-ID us-central1 tandem.fazin.surf hackclub YOUR-CLIENT-ID
```

The client ID isn't secret. The client secret is asked for with hidden input and goes straight into Secret Manager. It never appears in arguments, the build log or the output. The script refuses to run until the origin is `https://app.tandem.fazin.surf`.

## Admin commands

```sh
./deploy/cloudrun-v3/admin.sh PROJECT REGION invite HANDLE            # new member: one-time code, valid 15 minutes
./deploy/cloudrun-v3/admin.sh PROJECT REGION invite-existing HANDLE   # someone with an account: check who they are first
./deploy/cloudrun-v3/admin.sh PROJECT REGION migrate         # create or update the database tables
./deploy/cloudrun-v3/admin.sh PROJECT REGION database        # point Tandem at another database (hidden input)
```

Sign-in codes are printed to the job's log, as the Go service's were. Anyone who can read the project's logs can see an unused code for 15 minutes, so keep the project's log access tight.

## Backups and restore

Three things hold data, and each needs its own backup:

- **The database (Neon).** Neon keeps its own point-in-time history, but the Free plan's window is short, so take a dump for anything you need longer: `pg_dump --format=custom --no-owner "$DATABASE_URL" > tandem-v3.dump` on a computer you trust, kept off the machine that runs the service. Never paste the connection string into a shared log.
- **The deletion journal (`gs://tandem-v3-journal-NUMBER/journal`).** It must not be part of any database backup. It's the record that makes a restored old backup delete accounts again. Keep it in its own bucket. Don't delete it while the database is in use.
- **The image.** Rebuild from a commit, or keep the Artifact Registry repository.

**Restoring a database backup:** restore the database into a new Neon project, then point Tandem at it with `admin.sh ... database`. On start, the service reads the journal and deletes again every account in it (it logs `deleted accounts again from the deletion journal`). The service refuses to start if the journal is missing, belongs to another database, or is older than the database (the exact cases the code checks). That's a feature: it means a restore can't quietly bring deleted accounts back.

## Background work and scale to zero

- The web service has no minimum instances, so it scales to zero and bills only while it handles requests. With request-based billing, Cloud Run gives a container CPU only while a request is in progress. So background loops in the web service would stall between visits. That's why the web service runs with `--no-worker`.
- Reads of current hours process pending uploads for that member. Recorder uploads and WakaTime heartbeats also tell open dashboards to refresh. A concurrent read can briefly show the previous figures while another request recalculates them. Saved measurements keep their pinned revision.
- The worker job runs every 15 minutes for up to 50 seconds. It processes remaining queued ledgers and sends queued webhooks. The leaderboard uses committed ledgers, and webhook delivery follows the worker schedule. A shorter `WORKER_SCHEDULE` can raise Neon usage. See the cost table.
- The job's 50-second window is a timeout, not a queue. Cancelling a step rolls its database transaction back, so it runs again next time. A webhook that is cancelled mid-send is retried later, so a receiver can get the same webhook twice. Receivers should ignore repeats.
- Live updates use PostgreSQL LISTEN/NOTIFY. Neon's pooled connections don't support LISTEN or NOTIFY (its docs list both as unsupported on pooled connections), which is why `deploy.sh` refuses a `-pooler` address. Use the direct address. Neon's docs say compute suspends after 5 minutes with no active queries. They don't say whether an idle LISTEN connection counts as activity. The design assumes it doesn't. That is not tested here, and if it's wrong, Neon's compute will stay awake while dashboards are open.
- Request limits are kept per instance in memory. With `--max-instances=2`, each instance counts on its own, so the real limit is up to twice the number shown in the code.

## Deleting everything this guide created

Run these in order. Each command removes one kind of resource, and nothing else. Deleting the journal bucket removes the record of deletions, so only do that after the database is gone too.

```sh
P=YOUR-PROJECT-ID; R=us-central1; N=PROJECT-NUMBER
gcloud scheduler jobs delete tandem-v3-worker-schedule --location=$R --project=$P --quiet
gcloud scheduler jobs delete tandem-v3-retention-schedule --location=$R --project=$P --quiet
gcloud run services delete tandem-v3 --region=$R --project=$P --quiet
gcloud run jobs delete tandem-v3-worker --region=$R --project=$P --quiet
gcloud run jobs delete tandem-v3-admin --region=$R --project=$P --quiet
gcloud run jobs delete tandem-v3-retention --region=$R --project=$P --quiet
gcloud beta run domain-mappings delete --domain=app.tandem.fazin.surf --region=$R --project=$P --quiet   # ONLY if the mapping points at tandem-v3
gcloud secrets delete tandem-v3-database-url --project=$P --quiet
gcloud secrets delete tandem-v3-hackclub-client-secret --project=$P --quiet
gcloud artifacts repositories delete tandem-v3 --location=$R --project=$P --quiet
gcloud storage rm -r gs://tandem-v3-journal-$N --project=$P    # the deletion journal: only once the database is gone
gcloud iam service-accounts delete tandem-v3-run@$P.iam.gserviceaccount.com --project=$P --quiet
```

Then remove the log exclusion, which is the one change made to a shared sink. Read the current exclusions first, then remove only `tandem-v3-request-logs`:

```sh
gcloud logging sinks describe _Default --project=$P --format=json   # find tandem-v3-request-logs
gcloud logging sinks update _Default --remove-exclusions=tandem-v3-request-logs --project=$P
```

Finally delete the Neon project in the Neon console, and check the Billing console the next day.

## What can go wrong

| What you see | Likely cause | What to do |
| --- | --- | --- |
| `deploy.sh` says it's a pooled address | The string has `-pooler` in the host | Copy the direct connection string from Neon with pooling turned off |
| `/health` returns 503 or the service restarts | The database isn't reachable, or the migrations failed | `gcloud logging read 'resource.type="cloud_run_revision" AND resource.labels.service_name="tandem-v3"' --freshness=1h --limit=50 --project=YOUR-PROJECT-ID`. Check the `DATABASE_URL` secret points at the new Neon project and that Neon's compute isn't suspended by its plan limit |
| The service refuses to start, saying the deletion journal is foreign or older | The journal bucket holds another database's journal, or the database is an old backup | Don't force it. Find the right bucket and folder, or start a new journal in a new folder |
| Rate-limit check (2c) never returns `429` | Forged addresses are trusted (the last `X-Forwarded-For` entry isn't the one Google adds) | Stop. Don't move the domain. Read Google's current documentation on request headers for Cloud Run and fix the address handling first |
| Dashboard stays stale after a recorder upload | The upload is still queued on the device or the live connection dropped | Check `tandem status` and reload My week. The next read processes uploads already received by the server |
| Cloud Build times out | The Rust release build is long on the default machine | Rerun `deploy.sh`. The build cache usually makes the second run quick |
| Bill is higher than expected | An open dashboard tab keeps an instance busy (see the cost section), or Neon's Launch compute is in use | Check Cloud Run's request count and instance hours in Cloud Monitoring. Lower `--max-instances`, or close the tab |
| The sign-in code doesn't appear | The job's log took longer to arrive | Run `admin.sh invite` again. Each run makes a new code |
| Secret access denied | The service account lost its role on the secret | `gcloud secrets add-iam-policy-binding tandem-v3-database-url --member=serviceAccount:tandem-v3-run@PROJECT.iam.gserviceaccount.com --role=roles/secretmanager.secretAccessor` |
| The domain shows a certificate error after the move | Google is still issuing it | Wait up to an hour, then check `gcloud beta run domain-mappings describe` for `Ready` |

## Not verified here

These could not be checked from this computer. A real project is needed:

- **The deletion journal against a real bucket.** The code talks to the Cloud Storage JSON API, and a stand-in in the tests stands in for it. The tests check the request shapes, the 412 handling for a repeated name, retries and paging. They do not prove that Google's bucket answers the same way. The first real check is step 2f. Also check that the service account, which has only the create and list roles, gets a 412 (not a 403) if the same entry is written twice. The code treats 412 as success and 403 as an error.
- **Cloud Run's X-Forwarded-For behaviour** for run.app and for domain mappings. Google's docs I could read don't state it. A developer's forum test suggests Google appends the caller's address as the last entry. Check 2c decides it.
- **The metadata server's token path.** The journal reads its credentials from the default service account's token path on the metadata server, and sends the `Metadata-Flavor: Google` header that Google's examples show. I didn't confirm that path verbatim in the docs.
- **Prices and free-tier allowances** above, and the Neon compute behaviour under the worker schedule.
- **Cloud Run's behaviour with an open SSE stream** for billing (it's counted as in progress by my reading of the docs, not confirmed).
- **The worker job's timing** in production (50 seconds of wait per run).
- **The Hack Club flow** on the new origin, with a real app.

## Checks run on this computer

These were run on the `v3` branch before this guide was written.

- `cargo test -p tandem-server` against the throwaway PostgreSQL: all tests pass, including new tests for the Cloud Storage journal (a stand-in server enforces `ifGenerationMatch=0`, returns pages and sends a 503 once to test the retry), and for the client address (a client's own `X-Forwarded-For` entry is ignored).
- `bash -n` and ShellCheck on all three scripts.
- `gcloud` flag names checked against `--help` output from an empty temporary configuration. No command ran against any project.
