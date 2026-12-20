#!/bin/bash
# The rd2d-uqm hub gate (.hn/pipelines/gate.json), run on the build Mac by the
# rd2d runner. It mirrors the rust job in .github/workflows/ci.yaml. It lives
# outside .hn/, so it changes through ordinary proposals.
#
# The one difference from ci.yaml: the replay_smoke target is left out. Its
# tests replay whole scenarios against a wall clock, so on a loaded Mac they
# time out (4 of 8 at load 30-50, 64 minutes for the target) and would fail
# or outlast the gate. GitHub CI still runs them on each publish of main.
set -euo pipefail
# The hub runner gives each gate step a scratch HOME with no toolchain in it,
# so the account's real home has to replace it before PATH is built.
real_home=$(eval echo "~$(id -un)")
export HOME=$real_home RUSTUP_HOME=$real_home/.rustup CARGO_HOME=$real_home/.cargo
export PATH=$CARGO_HOME/bin:/opt/homebrew/bin:/usr/bin:/bin
cd "$(dirname "$0")/../rust"
FEATURES=audio_heart,debug-process,native
step() { printf '== %s %s\n' "$(date -u +%H:%M:%SZ)" "$*"; "$@"; }
step cargo +1.98.0 fmt --all --check
step cargo +1.98.0 xtask clippy
RUSTFLAGS=-Dwarnings step cargo +1.98.0 check --release --locked --bin uqm
step cargo +1.98.0 test --locked --no-run
# Skip replay_smoke by its exact test names, listed from the target itself so
# a test added to it later is skipped too. `native` belongs to uqm-xtask, so
# the listing names only the uqm package's features.
skips=()
while IFS= read -r name; do
    skips+=(--skip "$name")
done < <(cargo +1.98.0 test --locked --no-default-features --features audio_heart,debug-process \
    -p uqm --test replay_smoke -- --list --format terse | sed -n 's/: test$//p')
if [[ ${#skips[@]} -eq 0 ]]; then
    echo "replay_smoke listed no tests; refusing to guess what to skip" >&2
    exit 1
fi
echo "skipping $((${#skips[@]} / 2)) replay_smoke tests"
# One test thread: the setupmenu native tests each start a real graphics
# session and take 7 s alone, so with the default thread count they pile up
# under load and the step timeout kills them (gate run 279d9d0c2c45).
step cargo +1.98.0 test --workspace --locked --no-default-features --features "$FEATURES" \
    -- --exact --test-threads=1 "${skips[@]}"
echo "== $(date -u +%H:%M:%SZ) rd2d gate passed"
