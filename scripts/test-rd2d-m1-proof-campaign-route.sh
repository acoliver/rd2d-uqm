#!/usr/bin/env bash
# Exercise the real runner through its content check without starting a game.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
WORK=$(mktemp -d "$ROOT/tmp/rd2d/campaign-route-test-XXXXXXXX")
trap 'rm -rf "$WORK"' EXIT
mkdir -p "$WORK/scripts" "$WORK/tmp/rd2d" "$WORK/sc2/content/packages" "$WORK/bin"
cp "$ROOT/scripts/rd2d-m1-proof.sh" "$WORK/scripts/"
touch "$WORK/sc2/content/version" "$WORK/sc2/content/packages/uqm-0.8.0-content.uqm"
cat > "$WORK/game" <<'SH'
#!/usr/bin/env bash
[[ "$1" == --check-content ]] || exit 90
printf 'fake content preflight reached\n'
exit 2
SH
printf '#!/usr/bin/env bash\nexit 1\n' > "$WORK/bin/pgrep"
cp "$WORK/bin/pgrep" "$WORK/tmp/rd2d/window-id"
chmod +x "$WORK/game" "$WORK/bin/pgrep" "$WORK/tmp/rd2d/window-id"
export PATH="$WORK/bin:$PATH"

expect() {
    local message=$1 labels=$2 output
    shift 2
    printf '{"steps":[%s{"action":"finish"}]}' "$labels" > "$WORK/route.json"
    if output=$(bash "$WORK/scripts/rd2d-m1-proof.sh" --binary "$WORK/game" "$WORK/route.json" "$@" 2>&1); then
        printf 'Runner qualified a fake game\n' >&2
        return 1
    fi
    if [[ "$output" != *"$message"* ]]; then
        printf 'Expected %s, got:\n%s\n' "$message" "$output" >&2
        return 1
    fi
}

one='{"action":"capture","label":"first"},'
two="$one"'{"action":"capture","label":"second"},'
three="$two"'{"action":"capture","label":"third"},'
for labels in "$one" "$two" "$three"; do
    expect 'Content verification failed' "$labels" --campaign-route
done
expect 'Content verification failed' "$three"
expect 'Expected at least 3' "$one"
expect 'Expected at least 3' "$two"
expect 'Expected at least 1' '' --campaign-route
expect 'filename-safe capture labels' "$one$one" --campaign-route
expect 'filename-safe capture labels' '{"action":"capture","label":"../unsafe"},' --campaign-route
expect 'filename-safe capture labels' '{"action":"capture","label":[]},' --campaign-route
expect 'requires automation mode' "$three" --campaign-route --guided
expect 'Content verification failed' "$three" --guided
printf '11 campaign/default/guided admission checks passed; no game launched.\n'
