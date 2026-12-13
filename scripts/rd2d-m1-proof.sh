#!/usr/bin/env bash
# RD2D M1 Proof Harness
# Verifies one playable Super Melee bout in a real OS window with automation and OS screenshots.
# Strict: no success unless inspectable gameplay evidence plus OS PNGs.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
RUST_DIR="${REPO_ROOT}/rust"
UQM_BIN="${RUST_DIR}/target/debug/uqm"
AUTOMATION_SCRIPT="${RUST_DIR}/scripts/super-melee-v1-held.json"
CONTENT_DIR="${REPO_ROOT}/sc2/content"
TIMEOUT_SECONDS=${UQM_PROOF_TIMEOUT:-200}

log() { echo "[$(date +%H:%M:%S)] $*" >&2; }
fail() { log "FAIL: $*"; exit 1; }

# Parse arguments
GUIDED_MODE=0
BACKEND="rd2d"
UNFILTERED=0
CAMPAIGN_ROUTE=0
SCENARIO_JSON=""
OPEN_PREVIEW=0
FLEET_FILE=""
SAVE_FILE=""
OVERRIDE_BINARY=0
INTRO_VARIANT=""

while [[ $# -gt 0 ]]; do
    case "$1" in
        --binary)
            [[ "$OVERRIDE_BINARY" -eq 0 ]] || fail "--binary may only be given once"
            [[ $# -ge 2 && -f "$2" && -x "$2" ]] || fail "--binary requires an executable regular file"
            UQM_BIN="$2"
            [[ "$UQM_BIN" == /* ]] || UQM_BIN="$PWD/$UQM_BIN"
            OVERRIDE_BINARY=1
            shift 2
            ;;
        --fleet-file)
            [[ $# -ge 2 && -f "$2" && "$2" == *.mle ]] || fail "--fleet-file requires a saved .mle file"
            FLEET_FILE="$2"
            shift 2
            ;;
        --save-file)
            [[ $# -ge 2 && -f "$2" && -s "$2" ]] || fail "--save-file requires a nonempty regular file (uqmsave.NN or *.sav)"
            SAVE_FILE="$2"
            shift 2
            ;;
        --preview)
            OPEN_PREVIEW=1
            shift
            ;;
        --3do-video|--pc-intro)
            [[ -z "$INTRO_VARIANT" ]] || fail "Conflicting intro flags: --3do-video and --pc-intro are mutually exclusive"
            case "$1" in
                --3do-video) INTRO_VARIANT="3do" ;;
                *) INTRO_VARIANT="pc" ;;
            esac
            shift
            ;;
        --guided)
            GUIDED_MODE=1
            shift
            ;;
        --sdl)
            BACKEND="sdl"
            shift
            ;;
        --unfiltered)
            UNFILTERED=1
            shift
            ;;
        --campaign-route)
            CAMPAIGN_ROUTE=1
            shift
            ;;
        *)
            if [[ -z "$SCENARIO_JSON" ]]; then
                SCENARIO_JSON="$1"
            else
                fail "Unknown argument: $1"
            fi
            shift
            ;;
    esac
done

if [[ "$CAMPAIGN_ROUTE" -eq 1 && "$GUIDED_MODE" -eq 1 ]]; then
    fail "--campaign-route requires automation mode"
fi

# Default scenario if not provided
SCENARIO_JSON="${SCENARIO_JSON:-${AUTOMATION_SCRIPT}}"

# PID-bound window discovery: compiled from scripts/rd2d-window-id.swift.
WINDOW_ID_BIN="${REPO_ROOT}/tmp/rd2d/window-id"
WINDOW_ID_SRC="${SCRIPT_DIR}/rd2d-window-id.swift"
if [[ ! -x "${WINDOW_ID_BIN}" ]]; then
	mkdir -p "${REPO_ROOT}/tmp/rd2d"
	TMPDIR="${REPO_ROOT}/tmp/rd2d" swiftc "${WINDOW_ID_SRC}" -o "${WINDOW_ID_BIN}"
fi

# Wall clock check
log "Wall clock: $(date '+%H:%M:%S %Z')"
START_EPOCH=$(date +%s)
HARD_STOP_EPOCH=$((START_EPOCH + TIMEOUT_SECONDS))

# Preflight checks
log "=== Preflight ==="

# Check binary exists
if [[ ! -x "${UQM_BIN}" ]]; then
    fail "UQM binary not found at ${UQM_BIN}. Build with: cargo +1.97.0 build -p uqm --bin uqm --features rd2d"
fi

# Check content
if [[ ! -f "${CONTENT_DIR}/version" ]] || [[ ! -f "${CONTENT_DIR}/packages/uqm-0.8.0-content.uqm" ]]; then
    fail "Content not found at ${CONTENT_DIR}"
fi

if [[ ! -f "$SCENARIO_JSON" ]]; then
    fail "Automation script not found at $SCENARIO_JSON"
fi
EXPECTED_MIN=3
if [[ "$GUIDED_MODE" -eq 0 ]]; then
    MIN_LABELS=3
    if [[ "$CAMPAIGN_ROUTE" -eq 1 ]]; then MIN_LABELS=1; fi
    IFS=$'\n' read -r -d '' -a CAPTURE_LABELS < <(python3 -c '
import json, re, sys
with open(sys.argv[1]) as source:
    labels = [s["label"] for s in json.load(source)["steps"] if s["action"] == "capture"]
minimum = int(sys.argv[2])
if (len(labels) < minimum or any(not isinstance(label, str) or not re.fullmatch(r"[a-zA-Z0-9_-]+", label) for label in labels)
        or len(set(labels)) != len(labels)):
    sys.exit(f"Expected at least {minimum} unique, filename-safe capture labels")
print("\n".join(labels), end="\0")
' "$SCENARIO_JSON" "$MIN_LABELS") || fail "Cannot read capture checkpoints from $SCENARIO_JSON"
    if [[ "$CAMPAIGN_ROUTE" -eq 1 ]]; then EXPECTED_MIN=${#CAPTURE_LABELS[@]}; fi
fi

# Create fresh run directory
mkdir -p "${REPO_ROOT}/tmp/rd2d/proof"
RUN_DIR=$(mktemp -d "${REPO_ROOT}/tmp/rd2d/proof/run-$(date +%Y%m%d-%H%M%S)-XXXXXX")
mkdir -p "${RUN_DIR}"/{config,logs,evidence}
log "Run directory: ${RUN_DIR}"
if [[ "$OVERRIDE_BINARY" -eq 1 ]]; then
    shasum -a 256 "$UQM_BIN" >"${RUN_DIR}/logs/binary.sha256" || fail "Cannot hash candidate binary at $UQM_BIN"
    log "Candidate binary: $UQM_BIN (recorded in ${RUN_DIR}/logs/binary.sha256)"
fi

# Check for existing UQM processes
if pgrep -x uqm >/dev/null; then
    fail "UQM process already running. Kill it before starting proof."
fi

# Content verification
log "Verifying content..."
if ! "${UQM_BIN}" --check-content --contentdir "${CONTENT_DIR}" >"${RUN_DIR}/logs/check-content.log" 2>&1; then
    fail "Content verification failed. See ${RUN_DIR}/logs/check-content.log"
fi

# Launch UQM
log "Launching UQM..."
CONFIG_DIR="${RUN_DIR}/config"
mkdir -p "${CONFIG_DIR}"
if [[ -n "$FLEET_FILE" ]]; then
    mkdir "${CONFIG_DIR}/teams"
    cp -- "$FLEET_FILE" "${CONFIG_DIR}/teams/"
fi
if [[ -n "$SAVE_FILE" ]]; then
    mkdir "${CONFIG_DIR}/save" || fail "mkdir failed for ${CONFIG_DIR}/save"
    SAVE_DEST="${CONFIG_DIR}/save/uqmsave.00"
    cp -- "$SAVE_FILE" "$SAVE_DEST" || fail "cp failed: $SAVE_FILE -> $SAVE_DEST"
    SAVE_HASH=$(shasum -a 256 "$SAVE_DEST" | awk '{print $1}') || fail "shasum failed for $SAVE_DEST"
    log "Save file: $SAVE_FILE -> $SAVE_DEST (SHA-256: $SAVE_HASH)"
fi
OUTPUT_DIR="${RUN_DIR}/evidence"

CMD=(
    "${UQM_BIN}"
    --contentdir "${CONTENT_DIR}"
    --configdir "${CONFIG_DIR}"
    --windowed
    --res=1280x960
)

# Opt-in unfiltered scaler (for stock SDL which times out with default CPU scaler)
if [[ "${UNFILTERED}" -eq 1 ]]; then
    CMD+=(--scale=none)
fi

if [[ -n "$INTRO_VARIANT" ]]; then
    CMD+=(--intro="${INTRO_VARIANT}")
fi

if [[ "${GUIDED_MODE}" -eq 0 ]]; then
    CMD+=(
        --automation-script="${SCENARIO_JSON}"
        --automation-output="${OUTPUT_DIR}"
    )
fi

# Set backend environment
if [[ "${BACKEND}" == "rd2d" ]]; then
    export UQM_RD2D=1
    export RUST_LOG="${RUST_LOG:-info},uqm_engine::logging=debug"
else
    unset UQM_RD2D
fi

log "Command: ${CMD[*]}"
"${CMD[@]}" >"${RUN_DIR}/logs/stdout.log" 2>&1 &
UQM_PID=$!
CHILD_PID=$UQM_PID
log "UQM PID: ${UQM_PID}"

# Reap-or-kill cleanup for the owned child once it has launched. Empty PID
# means the child is no longer owned, so a signal after that is a no-op.
# Uses CHILD_PID (separate from UQM_PID) so result.txt can preserve UQM_PID
# while cleanup only kills unwaited children.
cleanup_child() {
    local pid="$CHILD_PID"
    [[ -z "$pid" ]] && return 0
    kill "$pid" 2>/dev/null || true
    for _ in {1..20}; do
        kill -0 "$pid" 2>/dev/null || break
        sleep 0.25
    done
    if kill -0 "$pid" 2>/dev/null; then
        kill -KILL "$pid" 2>/dev/null || true
    fi
    wait "$pid" 2>/dev/null || true
}
trap cleanup_child EXIT
trap 'cleanup_child; exit 130' INT
trap 'cleanup_child; exit 143' TERM
trap 'cleanup_child; exit 129' HUP

# Wait for window
log "Waiting for window..."
WINDOW_ID=""
for i in {1..30}; do
    WINDOW_ID=$("${WINDOW_ID_BIN}" "${UQM_PID}" 2>/dev/null || echo "")
    if [[ -n "$WINDOW_ID" ]]; then
        log "Found window ID: $WINDOW_ID"
        break
    fi
    
    # Check if process still running
    if [[ -n "$CHILD_PID" ]] && ! kill -0 "$CHILD_PID" 2>/dev/null; then
        fail "UQM process exited before creating window. See ${RUN_DIR}/logs/stdout.log"
    fi
    
    sleep 1
done

if [[ -z "$WINDOW_ID" ]]; then
    fail "No window found for PID $UQM_PID"
fi

echo "$WINDOW_ID" >"${RUN_DIR}/window_id.txt"

# Guided mode: prompt for screenshots
if [[ "${GUIDED_MODE}" -eq 1 ]]; then
    log "=== Guided Mode ==="
    log "Window ID: $WINDOW_ID"
    log ""
    log "Play the bout manually. When ready to capture a checkpoint:"
    log "  1. Setup screen ready -> press Enter"
    log "  2. Active combat -> press Enter"
    log "  3. Result or return to setup -> press Enter"
    log ""
    
    CAPTURE_COUNT=0
    for LABEL in setup battle result-or-return; do
        read -p "Ready for '${LABEL}' capture? (Enter to continue, 's' to skip) " RESPONSE
        if [[ "$RESPONSE" != "s" ]]; then
            SCREENSHOT="${OUTPUT_DIR}/${LABEL}.os.png"
            log "Capturing ${LABEL}..."
            /usr/sbin/screencapture -x -o -l"$WINDOW_ID" "$SCREENSHOT"
            if [[ $? -eq 0 ]] && [[ -f "$SCREENSHOT" ]]; then
                log "Saved: $SCREENSHOT"
                CAPTURE_COUNT=$((CAPTURE_COUNT + 1))
            else
                log "Failed to capture ${LABEL}"
            fi
        fi
    done
    
    if [[ $CAPTURE_COUNT -lt 3 ]]; then
        fail "Only $CAPTURE_COUNT/3 checkpoints captured. Proof incomplete."
    fi
    
    log "Waiting for UQM to exit..."
    EXIT_CODE=0
    wait "$UQM_PID" || EXIT_CODE=$?
    CHILD_PID=''
    
else
    # Automation mode: run with timeout and capture at checkpoints
    log "=== Automation Mode ==="
    log "Running with ${TIMEOUT_SECONDS}s timeout..."
    
    # Monitor and capture at checkpoints
    CAPTURED=0
    CAPTURED_LABELS=""
    
    while kill -0 "$UQM_PID" 2>/dev/null; do
        # Check wall clock
        CURRENT_EPOCH=$(date +%s)
        if [[ $CURRENT_EPOCH -ge $HARD_STOP_EPOCH ]]; then
            log "Hard stop timeout reached"
            fail "Timeout reached. Proof incomplete."
        fi
        
        # Checkpoints are emitted as captures/<label>.png by the automation
        # runner, not as <label>.json. Capture the OS window once per label.
        for LABEL in "${CAPTURE_LABELS[@]}"; do
            CHECKPOINT="${OUTPUT_DIR}/captures/${LABEL}.png"
            if [[ -f "$CHECKPOINT" ]] && [[ " $CAPTURED_LABELS " != *" $LABEL "* ]]; then
                # Map automation labels to OS screenshot names
                case "$LABEL" in
                    melee-one-ship-each) OS_LABEL="setup" ;;
                    melee-battle-start) OS_LABEL="battle" ;;
                    melee-setup-after-match) OS_LABEL="result-or-return" ;;
                    melee-quit-confirm-no) OS_LABEL="quit-confirm-no" ;;
                    melee-quit-confirm-cancelled) OS_LABEL="quit-confirm-cancelled" ;;
                    *) OS_LABEL="$LABEL" ;;
                esac
                
                SCREENSHOT="${OUTPUT_DIR}/${OS_LABEL}.os.png"
                log "Checkpoint ${LABEL} detected, capturing OS screenshot (window ${WINDOW_ID})..."
                /usr/sbin/screencapture -x -o -l"$WINDOW_ID" "$SCREENSHOT"
                if [[ $? -eq 0 ]] && [[ -f "$SCREENSHOT" ]]; then
                    log "Saved: $SCREENSHOT"
                    CAPTURED=$((CAPTURED + 1))
                    CAPTURED_LABELS="$CAPTURED_LABELS $LABEL"
                else
                    log "Failed to capture ${OS_LABEL}"
                fi
            fi
        done
        
        sleep 0.1
    done
    
    EXIT_CODE=0
    wait "$UQM_PID" || EXIT_CODE=$?
    CHILD_PID=''
    
    
    if [[ $EXIT_CODE -ne 0 ]]; then
        fail "UQM exited with code $EXIT_CODE. See ${RUN_DIR}/logs/stdout.log"
    fi
    
    # Count OS screenshots
    OS_SCREENSHOTS=$(find "$OUTPUT_DIR" -name "*.os.png" -type f | wc -l | tr -d ' ')
    if [[ $OS_SCREENSHOTS -lt $EXPECTED_MIN ]]; then
        fail "Only $OS_SCREENSHOTS/$EXPECTED_MIN OS screenshots captured"
    fi
    
    for LABEL in "${CAPTURE_LABELS[@]}"; do
        [[ " $CAPTURED_LABELS " == *" $LABEL "* ]] || fail "Missing required OS checkpoint: $LABEL"
    done
fi

# Validate evidence
log "=== Evidence Validation ==="

# Check for automation output files
AUTOMATION_FILES=$(find "$OUTPUT_DIR" -name "*.json" -type f 2>/dev/null | wc -l | tr -d ' ')
if [[ $AUTOMATION_FILES -eq 0 ]]; then
    log "WARNING: No automation output files found"
fi

# Check for OS screenshots
OS_SCREENSHOTS=$(find "$OUTPUT_DIR" -name "*.os.png" -type f | wc -l | tr -d ' ')
if [[ $OS_SCREENSHOTS -lt $EXPECTED_MIN ]]; then
    fail "Missing OS screenshots. Expected at least $EXPECTED_MIN, found $OS_SCREENSHOTS"
fi

# Verify PNGs are valid
for PNG in "${OUTPUT_DIR}"/*.os.png; do
    if ! file "$PNG" | grep -q "PNG image"; then
        fail "Invalid PNG: $PNG"
    fi
    SIZE=$(stat -f%z "$PNG" 2>/dev/null || stat -c%s "$PNG" 2>/dev/null)
    if [[ $SIZE -lt 1000 ]]; then
        fail "PNG too small (likely empty/black frame): $PNG ($SIZE bytes)"
    fi
    log "Valid PNG: $(basename "$PNG") ($SIZE bytes)"
done

# The OS screenshots must be visually distinct: identical checksums mean the
# window was captured at one frozen moment (stale-frame trap). Campaign routes
# with a single capture are exempt. The acknowledged Arilou proof checks the
# exact movie/picker pairs in its audit and permits identical picker captures.
if [[ $EXPECTED_MIN -gt 1 && -z "${UQM_PROOF_CAPTURE_ACK:-}" ]]; then
    UNIQUE_OS_MD5=$(for PNG in "${OUTPUT_DIR}"/*.os.png; do md5 -q "$PNG"; done | sort -u | wc -l | tr -d ' ')
    if [[ $UNIQUE_OS_MD5 -lt $EXPECTED_MIN ]]; then
        fail "OS screenshots are not distinct ($UNIQUE_OS_MD5 unique, need $EXPECTED_MIN)"
    fi
fi

# RD2D proof markers (only for RD2D backend)
if [[ "${BACKEND}" == "rd2d" ]]; then
    if ! grep -q "RD2D_ADAPTER:.*backend=Metal" "${RUN_DIR}/logs/stdout.log"; then
        fail "RD2D Metal backend not evidenced in ${RUN_DIR}/logs/stdout.log"
    fi
    if ! grep -q "RD2D_FIRST_SUBMIT" "${RUN_DIR}/logs/stdout.log"; then
        fail "RD2D_FIRST_SUBMIT not evidenced in ${RUN_DIR}/logs/stdout.log"
    fi
    if ! grep -Eq 'RD2D: presented=[0-9]+ submitted=[0-9]{2,}' "${RUN_DIR}/logs/stdout.log"; then
        fail "No continuing RD2D submissions evidenced in ${RUN_DIR}/logs/stdout.log"
    fi
fi

# Teardown receipt must report terminal success.
if ! grep -q '"terminal":"success"' "${OUTPUT_DIR}/teardown-complete.json" 2>/dev/null; then
    fail "teardown-complete.json missing or not terminal success"
fi

# Check the committed capture sequence, not just the presence of PNG files.
if [[ "$GUIDED_MODE" -eq 0 ]]; then
    python3 - "${OUTPUT_DIR}/trace.jsonl" "${CAPTURE_LABELS[@]}" <<'PYTHON' || fail "Trace evidence did not validate"
import json
import sys

with open(sys.argv[1]) as source:
    events = [json.loads(line) for line in source]
labels = [event["label"].rsplit("_gen", 1)[0] for event in events if event["kind"] == "capture"]
if labels != sys.argv[2:]:
    sys.exit(f"Expected captures {sys.argv[2:]!r}, got {labels!r}")
terminals = [event["terminal_reason"] for event in events if event["kind"] == "run_end"]
if terminals != ["success"]:
    sys.exit(f"Expected one successful run, got {terminals!r}")
if not any(event["kind"] == "semantic_assertion" for event in events):
    sys.exit("No semantic assertions in trace")
PYTHON
fi

# Generate result report
RESULT_FILE="${RUN_DIR}/result.txt"
cat >"$RESULT_FILE" <<EOF
RD2D M1 Proof Result
====================
Timestamp: $(date '+%Y-%m-%d %H:%M:%S %Z')
Run Directory: ${RUN_DIR}
UQM PID: ${UQM_PID}
Window ID: ${WINDOW_ID}
Mode: $([ "${GUIDED_MODE}" -eq 1 ] && echo "Guided" || echo "Automation")
Backend: ${BACKEND}
Exit Code: ${EXIT_CODE}

Evidence:
- Automation output files: ${AUTOMATION_FILES}
- OS screenshots: ${OS_SCREENSHOTS}
- Automation script: ${SCENARIO_JSON}
- Content: ${CONTENT_DIR}

Screenshots:
$(for PNG in "${OUTPUT_DIR}"/*.os.png; do
    SIZE=$(stat -f%z "$PNG" 2>/dev/null || stat -c%s "$PNG" 2>/dev/null)
    echo "  - $(basename "$PNG") (${SIZE} bytes)"
done)

Logs:
- ${RUN_DIR}/logs/stdout.log
- ${RUN_DIR}/logs/check-content.log
EOF

log "=== Result ==="
cat "$RESULT_FILE"

if [[ "$OPEN_PREVIEW" -eq 1 ]]; then
    open -a Preview "${OUTPUT_DIR}"/*.os.png
fi
log "Capture checks passed. Inspect the retained OS images before accepting the run."
