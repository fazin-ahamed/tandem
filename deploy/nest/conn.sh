# SPDX-License-Identifier: AGPL-3.0-only
# Sourced by the scripts that read production. use_service URL turns a postgres:// connection string into a private
# libpq service file and sets PGSERVICEFILE, so psql and pg_dump are started with `service=src` and the password never
# appears in a process list, a shell history or a log. The file lives on a memory filesystem and is removed on exit.
use_service() {
  local url=$1 re='^postgres(ql)?://([^:@/]+)(:([^@]*))?@([^:/?]+)(:([0-9]+))?/([^?]+)(\?(.*))?$'
  [[ $url =~ $re ]] || { echo "that does not look like a postgres:// connection string" >&2; return 1; }
  local dir=${XDG_RUNTIME_DIR:-/dev/shm}
  PGSERVICEFILE=$(mktemp "$dir/tandem-src.XXXXXX")
  chmod 600 "$PGSERVICEFILE"
  trap 'rm -f "$PGSERVICEFILE"' EXIT
  local pass=${BASH_REMATCH[4]} q=${BASH_REMATCH[10]} opt
  {
    echo "[src]"
    echo "host=${BASH_REMATCH[5]}"
    echo "port=${BASH_REMATCH[7]:-5432}"
    echo "user=${BASH_REMATCH[2]}"
    printf 'password=%b\n' "${pass//%/\\x}"
    echo "dbname=${BASH_REMATCH[8]}"
    for opt in ${q//&/ }; do case $opt in sslmode=*) echo "$opt" ;; esac; done
  } >"$PGSERVICEFILE"
  export PGSERVICEFILE
}
read_url() { # variable name, prompt: hidden input, never echoed
  local var=$1
  if [ -z "${!var:-}" ]; then
    printf '%s (hidden): ' "$2" >&2
    stty -echo 2>/dev/null || true
    read -r "$var"
    stty echo 2>/dev/null || true
    echo >&2
  fi
  export "${var?}"
}
