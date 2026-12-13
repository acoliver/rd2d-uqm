#!/usr/bin/env bash
# Verify a named fleet export and reload it in a fresh process on each backend.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BASE="$ROOT/tmp/rd2d"
PROOF="$ROOT/scripts/rd2d-m1-proof.sh"
NAME='Balanced Team 2.mle'

# Optional --binary/--sha256 pair: both must be supplied together, validated once
# before any run, and forwarded to every visual proof and to the timing script.
BIN=""
DIGEST=""
while [[ $# -gt 0 ]]; do
    case "$1" in
        --binary)
            [[ "$BIN" == "" ]] || { echo "--binary may only be given once" >&2; exit 1; }
            [[ $# -ge 2 && -f "$2" && -x "$2" ]] || { echo "--binary requires an executable regular file" >&2; exit 1; }
            BIN="$2"
            [[ "$BIN" == /* ]] || BIN="$PWD/$2"
            shift 2
            ;;
        --sha256)
            [[ "$DIGEST" == "" ]] || { echo "--sha256 may only be given once" >&2; exit 1; }
            [[ $# -ge 2 && "$2" =~ ^[0-9a-fA-F]{64}$ ]] || { echo "--sha256 requires a 64-character hex digest" >&2; exit 1; }
            DIGEST="$2"
            shift 2
            ;;
        *)
            echo "Unknown argument: $1" >&2
            exit 1
            ;;
    esac
done
if [[ -n "$BIN" && -z "$DIGEST" || -z "$BIN" && -n "$DIGEST" ]]; then
    echo "--binary and --sha256 must be given together" >&2
    exit 1
fi
if [[ -n "$BIN" ]]; then
    ACTUAL=$(shasum -a 256 "$BIN" | awk '{print $1}')
    if [[ "$ACTUAL" != "$(printf '%s' "$DIGEST" | tr '[:upper:]' '[:lower:]')" ]]; then
        echo "--sha256 mismatch: $BIN is $ACTUAL, expected $DIGEST" >&2
        exit 1
    fi
fi

mkdir -p "$BASE"
RUN=$(mktemp -d "$BASE/fleet-proof-XXXXXX")
mkdir "$RUN/tmp"
export TMPDIR="$RUN/tmp" UQM_PROOF_TIMEOUT="${UQM_PROOF_TIMEOUT:-220}"
unset UQM_LOOP_TIMING UQM_MELEE_BATTLE_TRACE UQM_RD2D_TIMING
printf 'Fleet evidence and driver logs: %s\n' "$RUN"

proof() {
    local backend=$1 phase=$2 status=0 log
    shift 2
    log="$RUN/$backend-$phase.log"
    if [[ -n "$BIN" ]]; then
        set -- --binary "$BIN" "$@"
    fi
    if [[ "$backend" == sdl ]]; then
        set -- --sdl "$@"
    fi
    bash "$PROOF" --unfiltered "$@" "$ROOT/rust/scripts/super-melee-fleet-$phase-v1.json" >"$log" 2>&1 || status=$?
    if [[ "$status" != 0 ]]; then
        tail -25 "$log" >&2
        return "$status"
    fi
    sed -n 's/^.*Run directory: //p' "$log"
}

for backend in sdl rd2d; do
    saved=$(proof "$backend" save)
    team="$saved/config/teams/$NAME"
    python3 -B - "$team" <<'PY'
from pathlib import Path
import sys

team = Path(sys.argv[1])
# Legacy .mle: fourteen ship bytes, then a 55-byte NUL-padded name.
roster = bytes([1, 2] + [255] * 12)  # Arilou, Chenjesu, empty slots
expected = roster + b"Balanced Team 2".ljust(55, b"\0")
if team.read_bytes() != expected:
    sys.exit(f"{team}: wrong exported name or fleet slots")
PY
    printf '%s save: %s\n' "$backend" "$saved"
    reloaded=$(proof "$backend" reload --fleet-file "$team")
    python3 -B - "$team" "$reloaded/config" <<'PY'
from pathlib import Path
import sys

team, config = map(Path, sys.argv[1:])
saved = team.read_bytes()
if (config / "teams" / team.name).read_bytes() != saved:
    sys.exit("Reload modified the exported team file")
setup = (config / "melee.cfg").read_bytes()
# Each side is saved as its control byte followed by the fleet record.
if setup[len(saved) + 2:] != saved:
    sys.exit("Reloaded player fleet did not become the active setup")
PY
    printf '%s reload: %s\n' "$backend" "$reloaded"
    printf '%s\n' "$team" >"$RUN/$backend-export-path"
done

read -r sdl <"$RUN/sdl-export-path"
read -r rd2d <"$RUN/rd2d-export-path"
timing=(python3 -B "$ROOT/scripts/rd2d-melee-timing.py" --fleet-files "$sdl" "$rd2d")
if [[ -n "$BIN" ]]; then
    timing+=(--binary "$BIN" --sha256 "$DIGEST")
fi
"${timing[@]}" | tee "$RUN/pacing.log"
status=0
pgrep -lx 'uqm|picker-stream' || status=$?
[[ "$status" == 1 ]]
printf 'Proof checks passed. Review the retained OS captures before accepting the run.\n'
