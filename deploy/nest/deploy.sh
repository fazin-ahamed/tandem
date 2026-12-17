#!/bin/bash
# SPDX-License-Identifier: AGPL-3.0-only
#
# The manual release command. From your own computer:
#   deploy/nest/deploy.sh RUN_ID            deploy the bundle that a "Nest bundle" workflow run built
#   deploy/nest/deploy.sh --file BUNDLE     deploy a bundle you have (and its .sha256 beside it)
#   deploy/nest/deploy.sh status | rollback
# It uploads the bundle over SSH and runs tandem-gate on it: the checksum and every file in it are verified, a database
# backup is taken, the release is switched, health is checked, and it goes back by itself if it is not healthy.
# Nest's SSH gateway gives every key registered in the Dashboard root in the container, so this key is as strong as the
# account: keep it on your own computer only. Automated releases use tandem-pull instead and need no key at all.
# Configure once in the environment or deploy/nest/.deploy.env (git-ignored): NEST_SSH (fazin@hackclub.app, your Nest
# username) and NEST_KEY (path to its private key). Nothing here prints a key.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
[ -f "$here/.deploy.env" ] && . "$here/.deploy.env"
: "${NEST_SSH:?set NEST_SSH=user@host}" "${NEST_KEY:?set NEST_KEY=path to the deployment private key}"
ssh_=(ssh -i "$NEST_KEY" -o IdentitiesOnly=yes -o BatchMode=yes -o StrictHostKeyChecking=yes ${NEST_KNOWN_HOSTS:+-o UserKnownHostsFile="$NEST_KNOWN_HOSTS"} -o ConnectTimeout=15 "$NEST_SSH")
case "${1:-}" in
  status | rollback) exec "${ssh_[@]}" "SSH_ORIGINAL_COMMAND=$1 /opt/tandem/bin/tandem-gate" ;;
  --file) bundle=${2:?bundle path} ;;
  "") echo "usage: $0 RUN_ID | --file BUNDLE | status | rollback" >&2; exit 2 ;;
  *)
    tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
    gh run download "$1" --name tandem-nest-bundle --dir "$tmp"
    bundle=$(ls "$tmp"/tandem-nest-*.tar.gz)
    ;;
esac
sum=$(cat "$bundle.sha256" 2>/dev/null || sha256sum "$bundle" | cut -d' ' -f1)
[ "$(sha256sum "$bundle" | cut -d' ' -f1)" = "$sum" ] || { echo "the bundle does not match its checksum file" >&2; exit 1; }
size=$(stat -c %s "$bundle")
echo "uploading $(basename "$bundle") ($size bytes, sha256 ${sum:0:12}...)"
"${ssh_[@]}" "SSH_ORIGINAL_COMMAND='install $sum $size' /opt/tandem/bin/tandem-gate" <"$bundle"
