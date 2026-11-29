#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-only
# Run an account command on the Cloud Run deployment.
#   ./deploy/cloudrun/admin.sh PROJECT_ID REGION invite NAME      print a one-time sign-in code
#   ./deploy/cloudrun/admin.sh PROJECT_ID REGION reviewer NAME    let a member review claims
#   ./deploy/cloudrun/admin.sh PROJECT_ID REGION prepare-restore  after restoring a database backup
set -eu
usage() {
  sed -n '3,6s/^# \{0,1\}//p' "$0" >&2
  exit 1
}
[ $# -ge 3 ] || usage
project=$1
region=$2
case $3 in
  invite | reviewer) [ $# -eq 4 ] || usage; arguments="$3,$4" ;;
  prepare-restore) [ $# -eq 3 ] || usage; arguments=$3 ;;
  *) usage ;;
esac
case ${4:-} in *[!a-z0-9-]*) echo "Names use lowercase letters, digits and hyphens." >&2; exit 1 ;; esac

execution=$(gcloud --project="$project" run jobs execute tandem-admin --region="$region" --args="$arguments" \
  --wait --format='value(metadata.name)')

if [ "$3" = invite ]; then
  filter="resource.type=\"cloud_run_job\" AND resource.labels.job_name=\"tandem-admin\" AND labels.\"run.googleapis.com/execution_name\"=\"$execution\" AND log_id(\"run.googleapis.com/stdout\")"
  for _ in 1 2 3 4 5 6 7 8; do
    code=$(gcloud --project="$project" logging read "$filter" --freshness=15m --format='value(textPayload)')
    [ -n "$code" ] && break
    sleep 5
  done
  if [ -z "$code" ]; then
    echo "The code hasn't reached the logs yet. Run this again to make a new one." >&2
    exit 1
  fi
  echo "Sign-in code for $4, valid once for 15 minutes:"
  echo "$code"
else
  echo "Done."
fi
