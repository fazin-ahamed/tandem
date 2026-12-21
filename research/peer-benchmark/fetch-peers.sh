#!/bin/sh
# Fetches the two peers at the revisions the results name. Their source is used as it is. Only their exact dependency
# pins are loosened, because the two of them pin versions of serde_json that cannot be built together.
set -eu
cd "$(dirname "$0")"
fetch() {
  [ -d "peers/$1/.git" ] || git clone --quiet --filter=blob:none "$2" "peers/$1"
  git -C "peers/$1" checkout --quiet --force "$3"
  find "peers/$1" -name Cargo.toml -exec sed -i.orig -E 's/"=([0-9])/"\1/g' {} +
  find "peers/$1" -name Cargo.toml.orig -delete
}
fetch kairos https://github.com/hackclub/kairos d61f8e5
fetch hindsight https://github.com/hackclub/Hindsight 1163692
