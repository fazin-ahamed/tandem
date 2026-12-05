#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# Deploys Tandem v3 to Google Cloud Run as NEW resources, with their own service, jobs, secrets, bucket, service
# account, schedules and image repository. It never changes the live Go service (tandem, tandem-site, tandem-admin,
# tandem-retention, tandem-db, tandem-database-url, tandem-run, tandem-deletions-NUMBER), its database or
# app.tandem.fazin.surf. Moving the domain is a separate step: see cutover.sh and README.md.
#   ./deploy/cloudrun-v3/deploy.sh PROJECT_ID [REGION]
# Before the first run, create a NEW PostgreSQL database (Neon) and have its DIRECT connection string ready. The script
# asks for it with hidden input, so it never appears in your shell history, the process list or the build logs.
set -euo pipefail
cd "$(dirname "$0")/../.."

if [ $# -lt 1 ] || [ $# -gt 2 ]; then
  echo "Usage: $0 PROJECT_ID [REGION]   (for example: $0 my-project us-central1)" >&2
  exit 1
fi
project=$1
region=${2:-us-central1}
command -v gcloud >/dev/null 2>&1 || { echo "Install the gcloud CLI, or use Cloud Shell. See README.md." >&2; exit 1; }

g() { gcloud --project="$project" --quiet "$@"; }
found() { "$@" >/dev/null 2>&1; }
fail() { echo "$*" >&2; exit 1; }

service=tandem-v3
worker=tandem-v3-worker
admin=tandem-v3-admin
retention=tandem-v3-retention
secret=tandem-v3-database-url
repo=tandem-v3
exclusion=tandem-v3-request-logs
placeholder=https://tandem-v3.invalid
number=$(g projects describe "$project" --format='value(projectNumber)')
bucket=tandem-v3-journal-$number
account=tandem-v3-run@$project.iam.gserviceaccount.com
# How often the worker job drains the ledger queue and sends webhooks. Every 15 minutes keeps the Neon Free plan's
# compute hours within its allowance; see the cost table in README.md before changing it.
worker_schedule=${WORKER_SCHEDULE:-*/15 * * * *}

# Google's tools can't say whether a billing account is on the free trial, so you confirm before anything is made.
if ! found g run services describe "$service" --region="$region" || ! found g secrets describe "$secret"; then
  echo "This creates Cloud Run services and jobs, Secret Manager secrets, a Cloud Storage bucket for the deletion journal,"
  echo "an Artifact Registry repository, Cloud Scheduler jobs and a Cloud Build run. The expected cost is close to zero"
  echo "(see the cost table in README.md, which lists what isn't verified). Read README.md first."
  echo "  - If this billing account is a free trial, its credit runs out after 90 days or USD 300, whichever comes first."
  echo "  - A paid account charges your card for anything its credits don't cover."
  printf 'Type "free trial" if this billing account is on the free trial (or you accept the charges): '
  read -r answer
  [ "$answer" = "free trial" ] || { echo "Nothing created."; exit 1; }
fi

echo "Turning on the Google Cloud services Tandem v3 uses..."
g services enable run.googleapis.com secretmanager.googleapis.com artifactregistry.googleapis.com \
  cloudbuild.googleapis.com storage.googleapis.com logging.googleapis.com cloudscheduler.googleapis.com iam.googleapis.com

if ! found g secrets describe "$secret"; then
  cat <<'EOF'
Paste the DIRECT connection string of the NEW database, which looks like
  postgres://USER:PASSWORD@ep-NAME.REGION.aws.neon.tech/DATABASE?sslmode=require
Neon's pooled address (the one with "-pooler" in the host name) can't be used: the server needs LISTEN/NOTIFY.
EOF
  read -rsp "Connection string (hidden): " url
  echo
  case $url in postgres://* | postgresql://*) ;; *) fail "It must start with postgres://" ;; esac
  host=${url#*@}
  host=${host%%[/?]*}
  case $host in *-pooler.*) fail "That is a pooled address. Use the direct one, without -pooler." ;; esac
  case $url in *sslmode=require* | *sslmode=verify-*) ;; *) fail "Add sslmode=require to the end of the string." ;; esac
  printf '%s' "$url" | g secrets create "$secret" --replication-policy=automatic --labels=tandem-database=neon --data-file=-
  unset url host
else
  echo "Using the database saved on the first run. To change it, see admin.sh (database)."
fi

found g artifacts repositories describe "$repo" --location="$region" ||
  g artifacts repositories create "$repo" --repository-format=docker --location="$region"

# The deletion journal bucket. The service can add and list objects but never delete them (see README.md).
found g storage buckets describe "gs://$bucket" ||
  g storage buckets create "gs://$bucket" --location="$region" --uniform-bucket-level-access --public-access-prevention

if ! found g iam service-accounts describe "$account"; then
  g iam service-accounts create tandem-v3-run --display-name="Tandem v3 service"
  sleep 15 # a new account takes a moment to be usable
fi
g secrets add-iam-policy-binding "$secret" --member="serviceAccount:$account" \
  --role=roles/secretmanager.secretAccessor >/dev/null
for role in roles/storage.objectCreator roles/storage.objectViewer; do
  g storage buckets add-iam-policy-binding "gs://$bucket" --member="serviceAccount:$account" --role="$role" >/dev/null
done

# Tandem's data policy rules out request logs, which Cloud Run writes by default. This adds one exclusion for v3 and
# leaves the Go service's exclusion as it is.
if ! g logging sinks describe _Default --format=json | grep -q "\"$exclusion\""; then
  g logging sinks update _Default --add-exclusion="name=$exclusion,filter=resource.type=\"cloud_run_revision\" AND resource.labels.service_name=\"$service\" AND log_id(\"run.googleapis.com/requests\")"
fi

tag=$(date -u +%Y%m%d-%H%M%S)
echo "Building the image. This takes a while the first time: it compiles the Rust server."
g builds submit --config=deploy/cloudrun-v3/cloudbuild.yaml --ignore-file=deploy/cloudrun-v3/source.gcloudignore \
  --timeout=3600s --substitutions="_IMAGE=$region-docker.pkg.dev/$project/$repo/app:$tag" .
image=$region-docker.pkg.dev/$project/$repo/app:$tag

# The service's origin is its own address until cutover.sh moves it to app.DOMAIN. Read it back, so a later run keeps
# whatever cutover set.
origin=$(g run services describe "$service" --region="$region" --format=json 2>/dev/null |
  grep -A1 '"name": "TANDEM_ORIGIN"' | sed -n 's/.*"value": "\(https:[^"]*\)".*/\1/p' || true)
[ -n "$origin" ] || origin=$placeholder

env="TANDEM_ORIGIN=$origin,TANDEM_LISTEN=0.0.0.0:8080,TANDEM_CLIENT_ADDRESS=forwarded,TANDEM_DELETION_JOURNAL=gs://$bucket/journal"
# The web service never runs the worker: a queue drained by the worker job keeps the database idle between visits, so
# an open dashboard (which holds a LISTEN connection) doesn't keep the Neon compute awake.
g run deploy "$service" --region="$region" --image="$image" --service-account="$account" \
  --allow-unauthenticated --port=8080 --cpu=1 --memory=512Mi --min-instances=0 --max-instances=2 \
  --concurrency=80 --timeout=300 --args=serve,--no-worker \
  --update-secrets="DATABASE_URL=$secret:latest" --update-env-vars="$env"

url=$(g run services describe "$service" --region="$region" --format='value(status.url)')
if [ "$origin" = "$placeholder" ]; then
  # The first run doesn't know its address yet. Cloud Run assigns it, so set the origin to it and redeploy.
  g run services update "$service" --region="$region" --update-env-vars="TANDEM_ORIGIN=$url"
  origin=$url
fi

jobs_env="TANDEM_ORIGIN=$origin,TANDEM_DELETION_JOURNAL=gs://$bucket/journal"
deploy_job() {
  local job=$1 args=$2 timeout=$3
  g run jobs deploy "$job" --region="$region" --image="$image" --service-account="$account" \
    --tasks=1 --max-retries=0 --task-timeout="$timeout" --args="$args" \
    --update-secrets="DATABASE_URL=$secret:latest" --update-env-vars="$jobs_env"
}
# The worker: recomputes ledgers and sends webhooks for 50 seconds, then stops. Cloud Scheduler starts it.
deploy_job "$worker" worker,--for,50 120s
# Operator commands (sign-in codes, migrations): started by admin.sh with their own arguments.
deploy_job "$admin" --help 300s
# Data retention, once an hour.
deploy_job "$retention" retention 300s

for job in "$worker" "$admin" "$retention"; do
  g run jobs add-iam-policy-binding "$job" --region="$region" --member="serviceAccount:$account" \
    --role=roles/run.invoker >/dev/null
done

schedule() {
  local name=$1 job=$2 cron=$3
  local uri="https://run.googleapis.com/v2/projects/$project/locations/$region/jobs/$job:run"
  local verb=create
  found g scheduler jobs describe "$name" --location="$region" && verb=update
  g scheduler jobs "$verb" http "$name" --location="$region" --schedule="$cron" --uri="$uri" \
    --http-method=POST --oauth-service-account-email="$account"
}
schedule tandem-v3-worker-schedule "$worker" "$worker_schedule"
schedule tandem-v3-retention-schedule "$retention" "17 * * * *"

# The web service answers its own address; /health checks the database without any host restriction. (Not /healthz:
# Cloud Run's front end answers that path itself on run.app addresses.)
status=000
for _ in 1 2 3 4 5 6 7 8 9 10; do
  status=$(curl -s -o /dev/null -w '%{http_code}' --max-time 10 "$url/health" || true)
  [ "$status" = 200 ] && break
  sleep 3
done
echo
if [ "$status" = 200 ]; then
  echo "Tandem v3 is up at $url (staging: not the public address yet)."
else
  echo "Tandem v3 did not answer /health at $url (HTTP $status). Check its logs in the Cloud Console before going on."
fi
echo "Next: create a one-time sign-in code with  ./deploy/cloudrun-v3/admin.sh $project $region invite YOUR-HANDLE"
echo "Then run the checks in deploy/cloudrun-v3/README.md before moving the domain."
[ "$status" = 200 ]
