#!/usr/bin/env bash
# Only include trusted workflow metadata. Inputs can contain arbitrary bytes.
set -euo pipefail
printf '### Fuzz failure in **%s** at **%s**\n\n' "$TARGET" "$GITHUB_SHA"
shopt -s nullglob
for input in "fuzz/artifacts/$TARGET/"*; do
  [[ -f "$input" ]] || continue
  printf 'Artifact **fuzz-artifacts-%s**\n\n' "$TARGET"
  printf '```sh\n'
  printf 'gh run download %s -n fuzz-artifacts-%s -D target/repro-%s\n' "$GITHUB_RUN_ID" "$TARGET" "$GITHUB_RUN_ID"
  printf 'cargo +nightly fuzz run %s target/repro-%s/*\n' "$TARGET" "$GITHUB_RUN_ID"
  printf '```\n'
  exit 0
done
echo 'No input was captured. Check the first failing step in the job log.'
