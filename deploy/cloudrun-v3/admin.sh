#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# Operator commands for Tandem v3 on Cloud Run. They run the same image as the service, as a job.
#   ./deploy/cloudrun-v3/admin.sh PROJECT_ID REGION invite HANDLE   one-time sign-in code for a NEW member
#   ./deploy/cloudrun-v3/admin.sh PROJECT_ID REGION invite-existing HANDLE   the same for someone who has an account
#   ./deploy/cloudrun-v3/admin.sh PROJECT_ID REGION migrate         create or update the database tables
#   ./deploy/cloudrun-v3/admin.sh PROJECT_ID REGION database        point Tandem at a new database (hidden input)
# Sign-in codes are printed to the job's log, as the Go service's were; read them within 15 minutes, then they expire.
set -euo pipefail
cd "$(dirname "$0")/../.."

usage() {
  sed -n '3,8s/^# \{0,1\}//p' "$0" >&2
  exit 1
}
[ $# -ge 3 ] || usage
project=$1
region=$2
command=$3
g() { gcloud --project="$project" --quiet "$@"; }
fail() { echo "$*" >&2; exit 1; }

service=tandem-v3
admin=tandem-v3-admin
secret=tandem-v3-database-url

run_admin() {
  # Runs the admin job with the given arguments and prints the execution name.
  g run jobs execute "$admin" --region="$region" --args="$1" --wait --format='value(metadata.name)'
}

case $command in
  invite | invite-existing)
    [ $# -eq 4 ] || usage
    handle=$4
    case $handle in *[!a-z0-9-]* | "") fail "Handles use lowercase letters, digits and hyphens." ;; esac
    # Members choose their own handles, so signing in an existing one is asked for by name. Check who it is first.
    arguments="invite,$handle"
    [ "$command" = invite ] || arguments="invite,--existing,$handle"
    execution=$(run_admin "$arguments")
    filter="resource.type=\"cloud_run_job\" AND resource.labels.job_name=\"$admin\" AND labels.\"run.googleapis.com/execution_name\"=\"$execution\" AND log_id(\"run.googleapis.com/stdout\")"
    code=
    for _ in 1 2 3 4 5 6 7 8; do
      # Read the whole answer first: cutting the pipe early would make gcloud fail under pipefail.
      code=$(g logging read "$filter" --freshness=15m --format='value(textPayload)' || true)
      code=${code%%$'\n'*}
      [ -n "$code" ] && break
      sleep 5
    done
    [ -n "$code" ] || fail "The code hasn't reached the logs yet. Run this again to make a new one."
    echo "Sign-in code for $handle, valid once for 15 minutes:"
    echo "$code"
    ;;
  migrate)
    [ $# -eq 3 ] || usage
    run_admin migrate >/dev/null
    echo "Done. The tables are up to date."
    ;;
  database)
    [ $# -eq 3 ] || usage
    echo "Paste the DIRECT connection string of the new database. It's hidden. Use the address without -pooler."
    read -rsp "Connection string (hidden): " url
    echo
    case $url in postgres://* | postgresql://*) ;; *) fail "It must start with postgres://" ;; esac
    host=${url#*@}
    host=${host%%[/?]*}
    case $host in *-pooler.*) fail "That is a pooled address. Use the direct one." ;; esac
    case $url in *sslmode=require* | *sslmode=verify-*) ;; *) fail "Add sslmode=require to the end of the string." ;; esac
    printf '%s' "$url" | g secrets versions add "$secret" --data-file=-
    unset url host
    # A new revision makes the service and the jobs read the new version.
    g run services update "$service" --region="$region" --update-env-vars="DATABASE_CHANGED=$(date -u +%Y%m%d%H%M%S)" >/dev/null
    echo "Saved. Run admin.sh migrate next if the new database is empty, then check /healthz."
    ;;
  *) usage ;;
esac
