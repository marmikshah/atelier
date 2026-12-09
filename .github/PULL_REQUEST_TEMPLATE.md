## Summary

Describe what a user or contributor can do after this change and why it belongs in the layer(s) touched.

## Verification

- [ ] `tools/check.sh` passes (formatting, strict Clippy, `rustdoc`, and Rust tests)
- [ ] `python3 -m unittest discover -s tools/tests` passes (if CLI, replay, release, or showcase tooling changed)
- [ ] `python3 tools/showcase.py validate` passes (and `verify` if rendering or showcase recipes changed)
- [ ] `npm --prefix site run check && npm --prefix site run build` passes (if `site/`, `docs/`, `CONTRIBUTING.md`, or `showcase/` changed; include desktop & mobile screenshots for visual UI changes)
- [ ] Examples and manual tests used an isolated store under `target/` (no generated artifacts left in the working tree)
