#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-only
#
# Installation to first tracked session, on a clean Linux machine, with a stopwatch on every step. It uses the
# published release exactly as a new member would: the release's own installer, `tandem setup`, then a first
# agent session reported through the same hook an agent runs. It never touches a server.
#
#   docker run --rm -v "$PWD/packaging:/p:ro" ubuntu:24.04 sh /p/smoke-linux.sh
#   Pass -e TANDEM_VERSION=... to test a different release.
#
# As root (a container) it first installs the two things the installer asks for, as a plain user would have to, then
# runs the member steps as a new user without sudo. As a plain user it runs the member steps in a throwaway HOME.
# Exit status is 0 only if the first session was recorded. The timings are printed, one line per step.

set -eu

now() { date +%s%N; }
VERSION=${TANDEM_VERSION:-v3.0.0-beta.26}

step_done() { # name start
  end=$(now)
  printf 'STEP %-34s %6d ms\n' "$1" $(((end - $2) / 1000000))
}

# Drop inherited recorder, editor, credential-store and git settings. Never
# fall back to an existing recorder if installation did not produce a binary.
run_smoke_member() {
  env -i HOME="$home" PATH="$home/.local/bin:/usr/bin:/bin" "$@"
}

smoke_recorder() {
  run_smoke_member "$home/.local/bin/tandem" "$@"
}

member_steps() {
  home=$1
  mkdir -p "$home/proj" "$home/.claude"
  cd "$home/proj"
  run_smoke_member git init -q . 2>/dev/null || true
  echo 'print(1)' >a.py

  begin=$(now)
  t=$(now)
  run_smoke_member TANDEM_VERSION="$VERSION" sh -c 'curl --proto =https --tlsv1.2 -fsSL "https://github.com/fazin-ahamed/tandem/releases/download/$TANDEM_VERSION/install.sh" | sh' >"$home/install.log" 2>&1 ||
    { cat "$home/install.log"; echo "FAIL install"; exit 1; }
  step_done "install the release" "$t"

  t=$(now)
  version=$(smoke_recorder --version)
  printf '%s\n' "$version"
  [ "$version" = "tandem $VERSION" ] || { echo "FAIL expected tandem $VERSION"; exit 1; }
  step_done "first run of tandem" "$t"

  t=$(now)
  smoke_recorder setup --yes --offline --only claude >"$home/setup.log" 2>&1 || { cat "$home/setup.log"; echo "FAIL setup"; exit 1; }
  step_done "tandem setup (offline)" "$t"

  t=$(now)
  for ev in UserPromptSubmit PostToolUse Stop; do
    printf '{"hook_event_name":"%s","session_id":"s1","cwd":"%s","tool_name":"Edit","tool_input":{"file_path":"%s/a.py"}}' \
      "$ev" "$PWD" "$PWD" | smoke_recorder hook claude
  done
  step_done "first agent session reported" "$t"

  t=$(now)
  status=$(smoke_recorder status 2>&1)
  step_done "tandem status" "$t"
  printf '%s\n' "$status"
  total=$(($(now) - begin))
  printf 'TOTAL install to first tracked session: %d ms\n' $((total / 1000000))
  printf '%s\n' "$status" | grep -Eq 'projects +1 tracked' || { echo "FAIL the project was not tracked"; exit 1; }
  printf '%s\n' "$status" | grep -Eq 'waiting +[1-9][0-9]* events' || { echo "FAIL no events were recorded"; exit 1; }
  smoke_recorder doctor 2>&1 | grep -q 'Claude Code.*connected' || { echo "FAIL Claude Code is not connected"; exit 1; }
  smoke_recorder uninstall --yes >/dev/null 2>&1 || true
  echo "OK first session recorded"
}

if [ "$(id -u)" = 0 ]; then
  t=$(now)
  if command -v apt-get >/dev/null 2>&1; then
    export DEBIAN_FRONTEND=noninteractive
    apt-get update -qq >/dev/null && apt-get install -y -qq curl ca-certificates git >/dev/null
  else
    echo "this smoke test needs apt-get in a container, or run it as a plain user"; exit 2
  fi
  step_done "prerequisites (curl, certs, git)" "$t"
  useradd -m dev
  cp "$0" /home/dev/smoke.sh
  chown dev /home/dev/smoke.sh
  exec env TANDEM_VERSION="$VERSION" su dev -c 'sh /home/dev/smoke.sh'
fi

home=$(mktemp -d /tmp/tandem-smoke.XXXXXXXX)
trap 'rm -rf -- "$home"' EXIT
member_steps "$home"
