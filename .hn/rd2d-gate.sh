#!/bin/bash
# The rd2d-uqm hub gate (.hn/pipelines/gate.json), run on the build Mac by the
# rd2d runner. It mirrors the rust job in .github/workflows/ci.yaml. It lives
# under .hn/, so changing it needs protected review.
#
# The one difference from ci.yaml: the replay_smoke target is left out. Its
# tests replay whole scenarios against a wall clock, so on a loaded Mac they
# time out (4 of 8 at load 30-50, 64 minutes for the target) and would fail
# or outlast the gate. GitHub CI does not cover them either: its rust job has
# been failing at xtask quality, before its test step. Run them by hand.
set -euo pipefail
# Each runner step has its own timeout. With no arguments run both locally.
if [[ $# -gt 1 || ( $# -eq 1 && $1 != checks && $1 != workspace ) ]]; then
    echo "usage: $0 [checks|workspace]" >&2
    exit 2
fi
phase=${1:-all}
# The hub runner gives each gate step a scratch HOME with no toolchain in it,
# so the account's real home has to replace it before PATH is built.
real_home=$(eval echo "~$(id -un)")
export HOME=$real_home RUSTUP_HOME=$real_home/.rustup CARGO_HOME=$real_home/.cargo
export PATH=$CARGO_HOME/bin:/opt/homebrew/bin:/usr/bin:/bin
# The runner extracts each commit into a fresh directory with no target
# directory, so a gate that does not share one rebuilds everything and can
# exceed the 3600 s step timeout. Only the runner sets HN_COMMIT; when it is
# set, reuse the runner's persistent target directory. Locally this is unset
# and the gate uses the checkout's own target directory.
if [[ -n ${HN_COMMIT:-} ]]; then
    export CARGO_TARGET_DIR=/Users/acoliver/rd2d-runner/target
    export CARGO_HOME=/Users/acoliver/.cargo RUSTUP_HOME=/Users/acoliver/.rustup
fi
cd "$(dirname "$0")/../rust"
# Clippy reads the clippy.toml nearest each crate, so one inside a crate would
# replace the protected limits in rust/clippy.toml.
export CLIPPY_CONF_DIR=$PWD
FEATURES=audio_heart,debug-process,native
step() { printf '== %s %s\n' "$(date -u +%H:%M:%SZ)" "$*"; "$@"; }
if [[ $phase != workspace ]]; then
    step cargo +1.98.0 fmt --all --check
    step cargo +1.98.0 xtask clippy
    RUSTFLAGS=-Dwarnings step cargo +1.98.0 check --release --locked --bin uqm
    step cargo +1.98.0 test --locked --no-run
    if [[ $phase == checks ]]; then exit 0; fi
fi
# Skip replay_smoke by its exact test names, listed from the target itself so
# a test added to it later is skipped too. `native` belongs to uqm-xtask, so
# the listing names only the uqm package's features.
# Capture the pipeline status before consuming any partial listing.
names=$(cargo +1.98.0 test --locked --no-default-features --features audio_heart,debug-process \
    -p uqm --test replay_smoke -- --list --format terse | sed -n 's/: test$//p')
if [[ -z $names ]]; then
    echo "replay_smoke listed no tests; refusing to guess what to skip" >&2
    exit 1
fi
skips=()
while IFS= read -r name; do
    skips+=(--skip "$name")
done <<< "$names"
echo "skipping $((${#skips[@]} / 2)) replay_smoke tests"
step cargo +1.98.0 test --workspace --locked --no-default-features --features "$FEATURES" \
    -- --exact "${skips[@]}"
echo "== $(date -u +%H:%M:%SZ) rd2d workspace tests passed"
