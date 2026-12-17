#!/usr/bin/env bash
# Run EditMode tests in a disposable copy to isolate Unity's project migrations.
set -euo pipefail
: "${UNITY_EDITOR:?Set UNITY_EDITOR to your licensed Unity 6 executable}"
root=$(cd "$(dirname "$0")" && pwd)
scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
cp -R "$root/Package" "$root/Sample" "$scratch/"
"$UNITY_EDITOR" -batchmode -nographics -projectPath "$scratch/Sample" \
  -runTests -testPlatform EditMode -testResults "$scratch/results.xml" -logFile -
if [[ ! -s "$scratch/results.xml" ]]; then
  echo "Unity exited without a test report. Check the Editor startup messages above." >&2
  exit 1
fi
python3 - "$scratch/results.xml" <<'PY'
import sys
import xml.etree.ElementTree as ET

root = ET.parse(sys.argv[1]).getroot()
cases = root.findall(".//test-case")
expected = {
    "ImportsPixelsPivotsAndTimedClips",
    "OneMillisecondHoldIsNotExtended",
    "RepackedPagesKeepSubassetIdsAndInvalidInputLeavesTheOriginal",
    "FinchScenePlaysTheGlideLoop",
}
passed = {t.get("name") for t in cases if t.get("result") == "Passed"}
if root.get("result") != "Passed" or not expected.issubset(passed):
    sys.exit(f"Unity failed or did not run required EditMode tests. Passed {sorted(passed)}")
print("Unity EditMode passed", len(passed), "tests")
PY
