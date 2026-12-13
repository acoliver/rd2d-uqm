#!/usr/bin/env bash
# Offline checks for the --binary/--sha256 pinning in rd2d-melee-fleet-proof.sh.
# Extracts the argument block from the proof script so no proof run is needed.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PROOF="$ROOT/scripts/rd2d-melee-fleet-proof.sh"
TMP="$ROOT/tmp/rd2d"
mkdir -p "$TMP"
BLOCK="$TMP/fleet-proof-args-block.$$"
WORK="$TMP/fleet-proof-args-test.$$"
mkdir -p "$WORK"
cleanup() { rm -rf "$BLOCK" "$WORK"; }
trap cleanup EXIT

# Keep every argument-validation statement between the marker and the run setup.
sed -n '/^# Optional --binary\/--sha256 pair/,/^mkdir -p "\$BASE"/p' "$PROOF" | sed '$d' >"$BLOCK"
if ! grep -q 'must be given together' "$BLOCK"; then
    echo "argument block extraction failed; the proof script changed shape" >&2
    exit 1
fi

expect_fail() {
    local expected=$1 message=$2
    shift 2
    local output status
    set +e
    output=$( { set -euo pipefail; source "$BLOCK" "$@"; } 2>&1 )
    status=$?
    set -e
    [[ "$status" != 0 ]] || { echo "expected failure for $message but it succeeded" >&2; exit 1; }
    [[ "$output" == *"$expected"* ]] || { echo "expected '$expected' for $message, got: $output" >&2; exit 1; }
    printf 'ok: %s\n' "$message"
}

CANDIDATE="$WORK/uqm"
printf 'candidate' >"$CANDIDATE"
chmod +x "$CANDIDATE"
ACTUAL=$(shasum -a 256 "$CANDIDATE" | awk '{print $1}')
PLAIN="$WORK/plain"
printf 'candidate' >"$PLAIN"

# Each case runs the sourced block in a subshell with positional arguments, so
# BIN/DIGEST stay scoped exactly as they are inside the proof script. An
# optional marker echoes the resolved pair so acceptance can be verified.
run_block() {
    local marker=$1
    shift
    ( set -euo pipefail
      source "$BLOCK" "$@"
      if [[ -n "$marker" ]]; then
          printf '%s\n%s\n' "$BIN" "$DIGEST"
      fi )
}

# No arguments: the CLI stays as it was, with no pinned binary.
output=$(run_block '')
[[ -z "$output" ]] || { echo "empty arguments should leave the pair unset: $output" >&2; exit 1; }
printf 'ok: omitted pair preserves the default binary\n'

# A valid pair resolves and matches; also uppercase digests.
IFS=$'\n' read -r -d '' binary_out digest_out < <(
    run_block yes --binary "$WORK/uqm" --sha256 "$ACTUAL"; printf '\0')
[[ "$binary_out" == "$WORK/uqm" && "$digest_out" == "$ACTUAL" ]] \
    || { echo "valid pair mismatch: $binary_out / $digest_out" >&2; exit 1; }
# The block keeps the digest as supplied and passes it through unchanged; the
# shasum comparison inside the block is case-insensitive.
UPPER=$(printf '%s' "$ACTUAL" | tr 'a-f' 'A-F')
IFS=$'\n' read -r -d '' binary_out digest_out < <(
    run_block yes --binary "$CANDIDATE" --sha256 "$UPPER"; printf '\0')
[[ "$binary_out" == "$CANDIDATE" && "$digest_out" == "$UPPER" ]] \
    || { echo "uppercase digest mismatch: $binary_out / $digest_out" >&2; exit 1; }
printf 'ok: valid pair accepted (absolute, uppercase digest)\n'

expect_fail "must be given together" "--binary alone" --binary "$CANDIDATE"
expect_fail "must be given together" "--sha256 alone" --sha256 "$ACTUAL"
expect_fail "--sha256 mismatch" "wrong digest" --binary "$CANDIDATE" --sha256 "$(printf '0%.0s' {1..64})"
expect_fail "executable regular file" "missing binary" --binary "$WORK/absent" --sha256 "$ACTUAL"
expect_fail "executable regular file" "non-executable binary" --binary "$PLAIN" --sha256 "$ACTUAL"
expect_fail "64-character hex digest" "short digest" --binary "$CANDIDATE" --sha256 "deadbeef"
expect_fail "may only be given once" "duplicate --binary" --binary "$CANDIDATE" --binary "$CANDIDATE" --sha256 "$ACTUAL"
expect_fail "may only be given once" "duplicate --sha256" --binary "$CANDIDATE" --sha256 "$ACTUAL" --sha256 "$ACTUAL"
expect_fail "Unknown argument" "unknown argument" --nope

printf 'Fleet-proof argument checks passed.\n'