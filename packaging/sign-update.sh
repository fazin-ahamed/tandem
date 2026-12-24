#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-only
# Run from the repo root after verifying a release. Never check the private key into git.
set -eu
tag=${1:?expected a v3 release tag}
key=${TANDEM_SIGNING_KEY:-"$HOME/.local/share/tandem-release/desktop.pem"}
repo=fazin-ahamed/tandem
printf '%s\n' "$tag" | grep -Exq 'v3\.[0-9]+\.[0-9]+(-beta\.[0-9]+)?'
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
gh release download "$tag" --repo "$repo" --pattern SHA256SUMS --dir "$tmp"
gh attestation verify "$tmp/SHA256SUMS" --repo "$repo" --source-ref "refs/tags/$tag" \
  --signer-workflow "$repo/.github/workflows/release.yml" --deny-self-hosted-runners
openssl pkey -in "$key" -pubout -outform DER -out "$tmp/key.der"
public=$(tail -c 32 "$tmp/key.der" | openssl base64 -A)
grep -Fq "const KEY: &str = \"$public\";" crates/daemon/src/update.rs || {
  echo 'The signing key does not match the recorder.' >&2
  exit 1
}
{ printf '%s\n' "$tag"; cat "$tmp/SHA256SUMS"; } > "$tmp/body"
openssl pkeyutl -sign -inkey "$key" -rawin -in "$tmp/body" -out "$tmp/signature"
openssl pkeyutl -verify -pubin -keyform DER -inkey "$tmp/key.der" -rawin -in "$tmp/body" -sigfile "$tmp/signature"
{ openssl base64 -A -in "$tmp/signature"; printf '\n'; cat "$tmp/body"; } > apps/dashboard/static/recorder-update.txt
