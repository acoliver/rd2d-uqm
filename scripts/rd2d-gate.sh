#!/bin/bash
# The rd2d-uqm hub gate (.hn/pipelines/gate.json), run on the build Mac by the
# rd2d runner. It mirrors the rust job in .github/workflows/ci.yaml. It lives
# outside .hn/, so it changes through ordinary proposals.
set -euo pipefail
export PATH=$HOME/.cargo/bin:/opt/homebrew/bin:/usr/bin:/bin
cd "$(dirname "$0")/../rust"
step() { printf '== %s %s\n' "$(date -u +%H:%M:%SZ)" "$*"; "$@"; }
step cargo +1.98.0 fmt --all --check
step cargo +1.98.0 xtask clippy
RUSTFLAGS=-Dwarnings step cargo +1.98.0 check --release --locked --bin uqm
step cargo +1.98.0 test --locked --no-run
step cargo +1.98.0 test --workspace --locked --no-default-features --features audio_heart,debug-process,native
echo "== $(date -u +%H:%M:%SZ) rd2d gate passed"
