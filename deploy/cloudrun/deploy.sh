#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-only
# Deploy or update Tandem on Google Cloud Run. Safe to run again: it creates only what is missing.
#   ./deploy/cloudrun/deploy.sh PROJECT_ID [REGION]
# Set DOMAIN=tandem.example.com to serve the landing page there and accounts at app.tandem.example.com. The base
# domain must be verified with Google first. It only needs to be set until the domain is mapped.
# Set DATABASE_URL=postgres://... to use a PostgreSQL database elsewhere, so no Cloud SQL database is created.
# It only needs to be set on the first run.
set -eu
cd "$(dirname "$0")/../.."

if [ $# -lt 1 ] || [ $# -gt 2 ]; then
  echo "Usage: $0 PROJECT_ID [REGION]   (for example: $0 my-project us-central1)" >&2
  exit 1
fi
project=$1
region=${2:-us-central1}
if ! command -v gcloud >/dev/null 2>&1; then
  echo "Install the gcloud CLI, or run this in Google Cloud Shell. See deploy/README.md." >&2
  exit 1
fi

g() { gcloud --project="$project" --quiet "$@"; }
found() { "$@" >/dev/null 2>&1; }

instance=tandem-db
secret=tandem-database-url
number=$(g projects describe "$project" --format='value(projectNumber)')
bucket=tandem-deletions-$number
repo=$region-docker.pkg.dev/$project/tandem
account=tandem-run@$project.iam.gserviceaccount.com
connection=$project:$region:$instance
if [ -n "${DOMAIN:-}" ]; then
  case $DOMAIN in *[!a-z0-9.-]* | *..* | .* | *.) echo "DOMAIN must be a bare lowercase hostname: $DOMAIN" >&2; exit 1 ;; esac
fi

external=
[ -n "${DATABASE_URL:-}" ] && external=1
if found g secrets describe "$secret"; then
  # a later run: keep the database the first run set up
  [ "$(g secrets describe "$secret" --format='value(labels.tandem-database)')" = external ] && external=1
fi
new_database=
if [ -z "$external" ]; then
  found g sql instances describe "$instance" || new_database=1
fi
first_run=
found g run services describe tandem --region="$region" || first_run=1

# Google's tools can't say whether a billing account is on the free trial, so you check before anything is made.
if [ -n "$first_run$new_database" ] && [ "${TANDEM_FREE_TRIAL_CONFIRMED:-}" != 1 ]; then
  billing=$(g billing projects describe "$project" --format='value(billingAccountName)' 2>/dev/null || true)
  printf '%s\n' "" "Before creating anything, open https://console.cloud.google.com/billing${billing:+/${billing#billingAccounts/}}" \
    "  - A free trial account is never charged unless you upgrade it. When the \$300 credit or 90 days run out," \
    "    Google stops the resources." \
    "  - A paid account charges your card for anything its credits don't cover."
  if [ -n "$new_database" ]; then
    echo "  This creates the smallest Cloud SQL database, about \$10 a month while it exists."
  fi
  echo "  The service sleeps when idle, which keeps a small pilot within Cloud Run's free tier."
  printf 'Type "free trial" if this billing account is on the free trial (or you accept the charges): '
  read -r answer
  [ "$answer" = "free trial" ] || { echo "Nothing created."; exit 1; }
fi

echo "Turning on the Google Cloud services Tandem uses..."
g services enable run.googleapis.com sqladmin.googleapis.com secretmanager.googleapis.com \
  artifactregistry.googleapis.com cloudbuild.googleapis.com storage.googleapis.com logging.googleapis.com \
  cloudscheduler.googleapis.com

domain=${DOMAIN:-}
if [ -n "$domain" ]; then
  # Google only lists verified domains once the Cloud Run API is on, so this comes after turning services on.
  domains=$(g domains list-user-verified --format='value(id)')
  verified=
  for owned in $domains; do
    case $domain in "$owned" | *".$owned") verified=1 ;; esac
  done
  if [ -z "$verified" ]; then
    base=$(printf '%s' "$domain" | awk -F. '{print $(NF-1)"."$NF}')
    echo "Google hasn't verified that you own $base yet. Run:  gcloud domains verify $base" >&2
    echo "Follow the page it opens, add the TXT record it gives you at your DNS provider, then run this again." >&2
    exit 1
  fi
fi
# The service only answers to one address. A new custom domain wins, then the address it already uses, then
# Cloud Run's own address, which is known before the first deploy.
previous=$(g run services describe tandem --region="$region" --format=json 2>/dev/null |
  grep -A1 '"name": "TANDEM_ORIGIN"' | sed -n 's/.*"value": "\(https:[^"]*\)".*/\1/p')
if [ -n "$domain" ]; then
  app_url=https://app.$domain
else
  app_url=${previous:-https://tandem-$number.$region.run.app}
fi

if [ -n "$new_database" ]; then
  echo "Creating the database. This usually takes several minutes..."
  g sql instances create "$instance" --database-version=POSTGRES_17 --edition=enterprise --tier=db-f1-micro \
    --region="$region" --storage-size=10GB --backup-start-time=03:00
fi
if [ -z "$external" ]; then
  found g sql databases describe tandem --instance="$instance" || g sql databases create tandem --instance="$instance"
fi

if ! found g secrets describe "$secret"; then
  if [ -n "$external" ]; then
    printf '%s' "$DATABASE_URL" |
      g secrets create "$secret" --replication-policy=automatic --labels=tandem-database=external --data-file=-
  else
    password=$(od -An -N24 -tx1 /dev/urandom | tr -d ' \n')
    if g sql users list --instance="$instance" --format='value(name)' | grep -qx tandem; then
      g sql users set-password tandem --instance="$instance" --password="$password"
    else
      g sql users create tandem --instance="$instance" --password="$password"
    fi
    printf 'postgres://tandem:%s@/tandem?host=/cloudsql/%s' "$password" "$connection" |
      g secrets create "$secret" --replication-policy=automatic --data-file=-
  fi
elif [ -n "${DATABASE_URL:-}" ]; then
  echo "Using the database saved on the first run. To change it, add a new version of the $secret secret."
fi

found g artifacts repositories describe tandem --location="$region" ||
  g artifacts repositories create tandem --repository-format=docker --location="$region"

# The deletion journal. The service may add and read records, but cannot delete them.
found g storage buckets describe "gs://$bucket" ||
  g storage buckets create "gs://$bucket" --location="$region" --uniform-bucket-level-access --public-access-prevention
if ! found g iam service-accounts describe "$account"; then
  g iam service-accounts create tandem-run --display-name="Tandem service"
  sleep 15 # a new account takes a moment to be usable
fi
if [ -z "$external" ]; then
  g projects add-iam-policy-binding "$project" --member="serviceAccount:$account" \
    --role=roles/cloudsql.client --condition=None >/dev/null
fi
g secrets add-iam-policy-binding "$secret" --member="serviceAccount:$account" \
  --role=roles/secretmanager.secretAccessor >/dev/null
for role in roles/storage.objectCreator roles/storage.objectViewer; do
  g storage buckets add-iam-policy-binding "gs://$bucket" --member="serviceAccount:$account" --role="$role" >/dev/null
done

# Tandem's data policy rules out request logs, which Cloud Run writes by default.
if ! g logging sinks describe _Default --format=json | grep -q '"tandem-request-logs"'; then
  g logging sinks update _Default --add-exclusion="name=tandem-request-logs,filter=resource.type=\"cloud_run_revision\" AND resource.labels.service_name=~\"^tandem(-site)?\$\" AND log_id(\"run.googleapis.com/requests\")"
fi

tag=$(date -u +%Y%m%d-%H%M%S)
echo "Building the images..."
g builds submit --config=deploy/cloudrun/cloudbuild.yaml --substitutions="_REPO=$repo,_TAG=$tag" .

database="DATABASE_URL=$secret:latest"
journal="TANDEM_DELETION_DIR=gs://$bucket/journal"
# Only a Cloud SQL database needs attaching. An outside database is reached over its own address.
sql=
[ -z "$external" ] && sql=--set-cloudsql-instances="$connection"
# It sleeps between visits (billed only while handling requests). A scheduled job runs data retention instead.
g run deploy tandem --region="$region" --image="$repo/app:$tag" --service-account="$account" \
  --allow-unauthenticated --port=8080 --cpu=1 --memory=512Mi --min-instances=0 --max-instances=1 \
  --cpu-throttling --concurrency=80 --timeout=30 ${sql:+"$sql"} \
  --set-secrets="$database" --set-env-vars="TANDEM_ORIGIN=$app_url,$journal,TANDEM_RATE_LIMIT=forwarded"
g run deploy tandem-site --region="$region" --image="$repo/site:$tag" --allow-unauthenticated --port=8080 \
  --min-instances=0 --max-instances=2 --cpu-throttling
# The same image, run on demand for sign-in codes, reviewers and restores, and every hour for data retention.
for job in tandem-admin:help tandem-retention:expire; do
  g run jobs deploy "${job%:*}" --region="$region" --image="$repo/app:$tag" --service-account="$account" \
    --max-retries=0 --task-timeout=300 ${sql:+"$sql"} \
    --set-secrets="$database" --set-env-vars="$journal" --args="${job#*:}"
done
g run jobs add-iam-policy-binding tandem-retention --region="$region" --member="serviceAccount:$account" \
  --role=roles/run.invoker >/dev/null
schedule=create
found g scheduler jobs describe tandem-retention --location="$region" && schedule=update
g scheduler jobs "$schedule" http tandem-retention --location="$region" --schedule="17 * * * *" \
  --uri="https://run.googleapis.com/v2/projects/$project/locations/$region/jobs/tandem-retention:run" \
  --http-method=POST --oauth-service-account-email="$account"

if [ -n "$domain" ]; then
  for pair in "tandem-site $domain" "tandem app.$domain"; do
    found g beta run domain-mappings describe --domain="${pair#* }" --region="$region" ||
      g beta run domain-mappings create --service="${pair% *}" --domain="${pair#* }" --region="$region"
  done
fi

# With your own domain, DNS and the certificate can take a while, so the check goes to Cloud Run's address,
# which a running service turns away because it only answers to your domain.
case $app_url in
  *.run.app) probe=$app_url want=200 ;;
  *) probe=$(g run services describe tandem --region="$region" --format='value(status.url)') want=400 ;;
esac
status=000
for _ in 1 2 3 4 5 6 7 8 9 10; do
  status=$(curl -s -o /dev/null -w '%{http_code}' --max-time 10 "$probe/login" || true)
  [ "$status" = "$want" ] && break
  sleep 3
done
site=$(g run services describe tandem-site --region="$region" --format='value(status.url)')
echo
if [ "$status" = "$want" ]; then
  echo "Tandem is up."
else
  echo "The account service did not answer as expected at $probe (HTTP $status, expected $want)."
  echo "It only answers to $app_url. Check the logs in the Cloud Console."
fi
if [ -n "$domain" ]; then
  echo "  Landing page:    https://$domain"
  echo "  Account service: $app_url"
  echo
  echo "Add these records at your DNS provider. Google issues HTTPS certificates once it sees them, which can"
  echo "take from a few minutes to a day."
  for host in "$domain" "app.$domain"; do
    echo "  $host  $(g beta run domain-mappings describe --domain="$host" --region="$region" \
      --format='value(status.resourceRecords[].type, status.resourceRecords[].rrdata)')"
  done
else
  # a later run without DOMAIN keeps the custom domain, so show it
  case $app_url in https://app.*) site=https://${app_url#https://app.} ;; esac
  echo "  Landing page:    $site"
  echo "  Account service: $app_url"
fi
echo
echo "Make a one-time sign-in code (valid for 15 minutes):"
echo "  ./deploy/cloudrun/admin.sh $project $region invite YOUR-NAME"
[ "$status" = "$want" ]
