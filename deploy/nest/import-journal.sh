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
# "started" file. Every name is validated before anything is written, and an existing journal is never merged into.
set -euo pipefail
src=${1:?folder downloaded from the bucket}
dest=/var/lib/tandem/journal
check=/opt/tandem/bin/tandem-journal-check

if [ -e "$dest" ] && [ "$(find "$dest" -mindepth 1 -maxdepth 1 -print -quit)" ]; then
  echo "$dest already holds a journal; refusing to merge downloaded records into it" >&2
  exit 1
fi

# Validate the downloaded layout as the storage it came from. A bucket has a started marker; a bare folder does not.
if find "$src" -mindepth 2 -maxdepth 2 -name started -type f -print -quit | grep -q .; then
  if ! id=$("$check" bucket "$src"); then
    echo "the downloaded journal is incomplete or malformed" >&2
    exit 1
  fi
else
  if ! id=$("$check" folder "$src"); then
    echo "the downloaded journal is incomplete or malformed" >&2
    exit 1
  fi
fi

stage=$(mktemp -d /var/lib/tandem/journal.import.XXXXXX)
trap 'rm -rf "$stage"' EXIT
install -d -o tandem -g tandem -m 750 "$stage/$id"
for f in "$src/$id"/*; do
  [ -e "$f" ] || continue
  [ "$(basename "$f")" = started ] && continue
  install -o tandem -g tandem -m 640 /dev/null "$stage/$id/$(basename "$f")"
done
"$check" expect "$id" "$stage" >/dev/null
sync -f "$stage/$id"

rm -rf "$dest"
chown tandem:tandem "$stage"; chmod 750 "$stage"
mv "$stage" "$dest"
trap - EXIT
sync -f /var/lib/tandem
echo "imported journal $id with $(find "$dest/$id" -type f | wc -l) deleted accounts into $dest"
