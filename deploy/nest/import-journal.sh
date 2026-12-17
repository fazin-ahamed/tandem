#!/bin/bash
# SPDX-License-Identifier: AGPL-3.0-only
#
# Brings the production deletion journal from Google Cloud Storage onto this machine, run ON Nest as root BEFORE the
# server first starts on the migrated database. The database remembers which journal it belongs to and refuses to start
# without it (that is what stops a restored backup from bringing deleted accounts back), so the journal's records must
# arrive first and complete.
#
# On a computer with gcloud access (the step that needs your Google credentials), download the bucket's folder:
#   gcloud storage cp --recursive "gs://tandem-v3-journal-NUMBER/journal" ./journal-download
# copy ./journal-download to this machine, then:
#   import-journal.sh ./journal-download
# The folder layout is <journal id>/started and <journal id>/<user id> for each deleted account. A folder journal has no
# "started" file, so that one is skipped; every other name must be a user id or the import stops.
set -euo pipefail
src=${1:?folder downloaded from the bucket}
dest=/var/lib/tandem/journal
uuid='^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$'
n=0
while IFS= read -r dir; do
  id=$(basename "$dir")
  [[ $id =~ $uuid ]] || continue
  install -d -o tandem -g tandem -m 750 "$dest/$id"
  for f in "$dir"/*; do
    [ -e "$f" ] || continue
    name=$(basename "$f")
    [ "$name" = started ] && continue
    [[ $name =~ $uuid ]] || { echo "unexpected file in the journal: $name" >&2; exit 1; }
    install -o tandem -g tandem -m 640 /dev/null "$dest/$id/$name"
    n=$((n + 1))
  done
  echo "journal $id: $(ls "$dest/$id" | wc -l) deleted accounts"
done < <(find "$src" -mindepth 1 -maxdepth 2 -type d)
[ -n "${id:-}" ] || { echo "no journal folder found under $src" >&2; exit 1; }
sync
echo "imported $n records into $dest"
