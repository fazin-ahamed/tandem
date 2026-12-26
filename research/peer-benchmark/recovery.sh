#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# Stage pinned peer sources separately so historical runs keep their original versions.
set -euo pipefail
cd "$(dirname "$0")/../.."
source_dir=research/peer-benchmark
mkdir -p target
stage=$(mktemp -d target/recovery.XXXXXXXX)
trap 'rm -rf "$stage"' EXIT
mkdir -p "$stage"/{src,peers}
cp "$source_dir"/{Cargo.toml,Cargo.lock} "$stage"
cp "$source_dir"/src/*.rs "$stage/src"
cp "$source_dir/recovery.rs" "$stage/src/main.rs"
peer() {
  local name=$1 rev=$2 core=$3 repo=$4
  local dest="$stage/peers/${name,,}"
  if [[ -z "$repo" ]]; then
    repo="$stage/$name-source"
    git init --quiet "$repo"
    git -C "$repo" fetch --quiet --depth=1 "https://github.com/hackclub/$name" "$rev"
  fi
  mkdir "$dest"
  git -C "$repo" archive "$rev" | tar -xf - -C "$dest"
  # Same dependency compatibility adjustment as fetch-peers.sh.
  find "$dest" -name Cargo.toml -exec sed -i.orig -E 's/"=([0-9])/"\1/g' {} +
  sed -i.orig '/^\[package\]/a workspace = "../.."' "$dest/crates/$core/Cargo.toml"
}
peer kairos 23885fcaf2eb11beaecab5599232aa737d82f6ad core "${1:-}"
peer Hindsight 2d26fd6e646dbabccdb99f4c7d3fcae64dd69824 hindsight-core "${2:-}"
sed -i.orig -e 's/credit_v16/credit_v18/g' -e 's/credit_v18(events)/credit_v18(events, \&[])/' \
  -e 's/testing: None }/testing: None, editor: None }/' -e 's/sent: None,/sent: None, sent_from: None,/' "$stage/src/kairos.rs"
sed -i.orig 's/unwrap_or(0);/unwrap_or(255);/' "$stage/src/"{kairos,hindsight}.rs
sed -i.orig '/^name = "hindsight-core"$/ {n;s/^version = "0.1.5"$/version = "0.2.0"/;}
/^name = "kairos-core"$/ {n;s/^version = "0.1.59"$/version = "0.1.66"/;}' "$stage/Cargo.lock"
cargo run --quiet --locked --release --target-dir target/recovery-build --manifest-path "$stage/Cargo.toml"
