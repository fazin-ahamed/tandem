#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# The separate, explicit step that moves app.DOMAIN from the Go service to Tandem v3. Nothing else runs it.
#   ./deploy/cloudrun-v3/cutover.sh PROJECT_ID REGION DOMAIN move       app.DOMAIN -> tandem-v3 (asks you to type a phrase)
#   ./deploy/cloudrun-v3/cutover.sh PROJECT_ID REGION DOMAIN rollback   app.DOMAIN -> the Go service again
#   ./deploy/cloudrun-v3/cutover.sh PROJECT_ID REGION DOMAIN hackclub CLIENT_ID
#                                                                        turn on Hack Club sign-in (after move)
# DOMAIN is the base domain, for example tandem.fazin.surf. The app then lives at app.tandem.fazin.surf.
# Read the "Moving the domain" section of README.md first. Old accounts and data are NOT moved.
set -euo pipefail
cd "$(dirname "$0")/../.."

usage() {
  sed -n '3,7s/^# \{0,1\}//p' "$0" >&2
  exit 1
}
[ $# -ge 4 ] || usage
project=$1
region=$2
domain=$3
command=$4
g() { gcloud --project="$project" --quiet "$@"; }
found() { "$@" >/dev/null 2>&1; }
fail() { echo "$*" >&2; exit 1; }

case $domain in *[!a-z0-9.-]* | *..* | .* | *. | "") fail "DOMAIN must be a bare lowercase host name, such as tandem.fazin.surf" ;; esac
host=app.$domain
service=tandem-v3
secret=tandem-v3-hackclub-client-secret
account=tandem-v3-run@$project.iam.gserviceaccount.com
# The Go service keeps app.DOMAIN until you move it. Rollback sends it back here.
rollback_service=${ROLLBACK_SERVICE:-tandem}

confirm() {
  # Anything other than the exact phrase stops the step before any change.
  echo "$1"
  printf 'Type "%s" to go ahead: ' "$2"
  read -r answer
  [ "$answer" = "$2" ] || { echo "Nothing changed."; exit 1; }
}

service_url() {
  g run services describe "$service" --region="$region" --format='value(status.url)'
}

mapped_to() {
  # The service that app.DOMAIN currently routes to, or nothing when it has no mapping.
  g beta run domain-mappings describe --domain="$host" --region="$region" --format='value(spec.routeName)' 2>/dev/null || true
}

case $command in
  move)
    [ $# -eq 4 ] || usage
    # Google lists verified domains once the Cloud Run API is on, so the check happens here, not before.
    verified=
    for owned in $(g domains list-user-verified --format='value(id)'); do
      case $host in "$owned" | *".$owned") verified=1 ;; esac
    done
    [ -n "$verified" ] || fail "Google hasn't verified $domain in this project. Run: gcloud domains verify $domain"
    current=$(mapped_to)
    [ "$current" != "$service" ] || { echo "$host already routes to $service. Nothing to do."; exit 0; }
    url=$(service_url)
    status=$(curl -s -o /dev/null -w '%{http_code}' --max-time 10 "$url/health" || true)
    [ "$status" = 200 ] || fail "$service does not answer /health at $url (HTTP $status). Fix that before moving."
    confirm "Moving $host from ${current:-no service} to $service. The site is unavailable for several minutes while Google issues a certificate for the new mapping." \
      "move $host to v3"
    g run services update "$service" --region="$region" --update-env-vars="TANDEM_ORIGIN=https://$host" >/dev/null
    if [ -n "$current" ]; then
      g beta run domain-mappings delete --domain="$host" --region="$region"
    fi
    g beta run domain-mappings create --service="$service" --domain="$host" --region="$region"
    echo "Mapped $host to $service. Google issues the certificate once it sees these records at your DNS provider:"
    g beta run domain-mappings describe --domain="$host" --region="$region" \
      --format='value(status.resourceRecords[].type, status.resourceRecords[].rrdata)' || true
    echo "When the mapping is ready, check: curl -s https://$host/health   (expect: ok)"
    echo "Rollback, if needed: ./deploy/cloudrun-v3/cutover.sh $project $region $domain rollback"
    ;;
  rollback)
    [ $# -eq 4 ] || usage
    current=$(mapped_to)
    confirm "Moving $host from ${current:-no service} back to $rollback_service." "roll back $host to $rollback_service"
    if [ -n "$current" ]; then
      g beta run domain-mappings delete --domain="$host" --region="$region"
    fi
    g beta run domain-mappings create --service="$rollback_service" --domain="$host" --region="$region"
    echo "Mapped $host to $rollback_service again. Its certificate may take several minutes."
    ;;
  hackclub)
    [ $# -eq 5 ] || usage
    client_id=$5
    [ -n "$client_id" ] || fail "Pass the Hack Club client ID. It is not secret."
    origin=$(g run services describe "$service" --region="$region" --format=json |
      grep -A1 '"name": "TANDEM_ORIGIN"' | sed -n 's/.*"value": "\(https:[^"]*\)".*/\1/p' || true)
    [ "$origin" = "https://$host" ] || fail "$service's origin is ${origin:-unset}, not https://$host. Move the domain first."
    if ! found g secrets describe "$secret"; then
      echo "Paste the Hack Club client secret. It's hidden and goes straight into Secret Manager."
      read -rsp "Client secret (hidden): " secret_value
      echo
      [ -n "$secret_value" ] || fail "The secret is empty."
      printf '%s' "$secret_value" | g secrets create "$secret" --replication-policy=automatic --data-file=-
      unset secret_value
    fi
    g secrets add-iam-policy-binding "$secret" --member="serviceAccount:$account" \
      --role=roles/secretmanager.secretAccessor >/dev/null
    g run services update "$service" --region="$region" \
      --update-env-vars="TANDEM_HACKCLUB_CLIENT_ID=$client_id" \
      --update-secrets="TANDEM_HACKCLUB_CLIENT_SECRET=$secret:latest" >/dev/null
    echo "Sign in with Hack Club is on. Its app must list this exact redirect URI:"
    echo "  https://$host/api/v1/auth/hackclub/callback"
    ;;
  *) usage ;;
esac
