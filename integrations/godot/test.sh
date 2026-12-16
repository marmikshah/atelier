#!/usr/bin/env bash
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
project="$tmp/project"
mkdir -p "$project/fixture" "$project/art"
cp -R "$root"/integrations/godot/{addons,project.godot,*.gd,*.tres,*.tscn} "$project/"
cp "$root"/integrations/fixtures/birds* "$project/fixture/"
cp "$root"/docs/examples/{atelier.toml,coin.adsl,spark.json} "$project/art/"
touch "$project/art/.test-project"
godot=${GODOT:-godot}
run_godot() {
  "$godot" --headless --path "$project" "$@"
}
run_godot --script smoke.gd
run_godot --script build_test.gd -- "${ATELIER_BIN:-$root/target/debug/atelier}" "$project/art/atelier.toml"
run_godot --editor --import 2>&1 | tee "$tmp/import.log"
if grep -E 'SCRIPT ERROR|ERROR:' "$tmp/import.log"; then exit 1; fi
run_godot --fixed-fps 60 --script playback.gd
