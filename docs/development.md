# Development

[README](../README.md) · [Getting started](getting-started.md) · [Running Atelier](running.md)

Run commands below from the repository root. The [contributor guide](../CONTRIBUTING.md)
walks through a first change and traces a drawing tool through the code.

## Repository map

| Path | Responsibility |
| --- | --- |
| `crates/atelier/` | CLI commands, replay, library commands, client registration, bundled skills, and Linux daemon |
| `crates/atelier-mcp/` | Tool schemas and dispatch, plus stdio and HTTP transports |
| `crates/atelier-studio/` | Storage, transactions, journals, portable archives, checkpoints, and analysis |
| `crates/atelier-core/` | Document model, pixel operations, rendering, and exports |
| `site/` | Vite website with an editor homepage, model gallery, and guides |
| `docs/` | User and development guides published from the same Markdown on GitHub and the site |
| `showcase/` | Frozen briefs, recorded model runs, their recipes and expected GIFs |
| `showcase/projects/` | Standalone artwork with its editable inputs or a link to the original source |
| `assets/` | Wordmarks used by the repository README |
| `tools/` | Development checks, showcase runner, and container smoke test |

An edit travels through these layers:

```text
CLI call or MCP request
  → atelier-mcp: validate arguments and dispatch the tool
  → atelier-studio: load, edit, journal, and persist the document
  → atelier-core: operate on pixels, layers, and frames
```

Start with [main.rs](../crates/atelier/src/main.rs) for CLI routing,
[server/mod.rs](../crates/atelier-mcp/src/server/mod.rs) for tool dispatch, and
[params.rs](../crates/atelier-mcp/src/server/params.rs) for input schemas.
The core has no MCP or server dependencies. The website displays recorded
showcase results; it is separate from the editor.

## Build and check the editor

Use Linux or macOS with a native build toolchain and Rust installed through
rustup. [rust-toolchain.toml](../rust-toolchain.toml) pins the development
version and components, which is also the minimum supported version.
Python 3 is needed for showcase tooling.

```sh
cargo build --locked -p atelier
./target/debug/atelier --help
tools/check.sh
python3 -m unittest discover -s tools/tests
python3 tools/showcase.py verify
```

`tools/check.sh` checks formatting, strict Clippy, rustdoc, and Rust tests.
The Python tests cover showcase tooling, CLI output, and release retries. The replay verifier rebuilds every
committed showcase GIF offline and checks for byte-identical output; build the
editor first so `target/debug/atelier` exists.

For an optimized binary, an installed build of your checkout, or browsable
Rust API documentation:

```sh
cargo build --release --locked -p atelier
cargo install --locked --path crates/atelier
cargo doc --locked --no-deps --open
```

### Optional research tools

The standard CLI includes the full [Atelier-VL workflow](atelier-vl.md). Run `cargo build --locked -p atelier --no-default-features` for the editor without the research-only decompiler, scoring and corruption commands. A-DSL encoding, decoding and replay remain available. Rust library users opt into `atelier-studio/research` explicitly.

For [keyframe animation](running.md#animate-from-keyframes), add `--features motion` to either build. Run `cargo test --locked --workspace --features motion` to include the sampler, editing pass and agent guide tests.

## Test game assets

The [asset workflows](assets.md) run against the built CLI in temporary projects. Run `cargo test --locked -p atelier --test assets`. Add `--no-default-features` to cover the smaller editor build. The integration tests include a watch process, failed builds, atlas pages and importing into a fresh library.

CLI orchestration lives under `crates/atelier/src/assets/`. The core owns the [atlas layout](../crates/atelier-core/src/atlas.rs) and [image decoding](../crates/atelier-core/src/document/import.rs). Studio [encodes imported artwork as a recipe](../crates/atelier-studio/src/import.rs). When renderer behavior changes within one package version, bump the render cache revision in `assets/build.rs` and check a clean build against an incremental one.

## Work on the website

The website uses Node.js 24 or newer. Its build uses Python 3 to check the gallery data.

```sh
npm ci --prefix site
npm --prefix site run dev
```

The dev command prepares the artwork and starts Vite with hot reload. Open
`/` for the editor homepage, `/gallery.html` for comparisons, `/remix.html` for layered editing, and `/guide.html` for the
first guide. Run these checks before submitting site changes.

```sh
npm --prefix site run check
npm --prefix site run build
```

The check covers formatting, strict TypeScript, gallery state, and guide links.
The build writes the site to `site/dist` and checks that every guide includes its
article in the published HTML. Use `npm --prefix site run preview` to inspect that build.

The interactive homepage and gallery live in [site/src/pages/](../site/src/pages/).
[Gallery data](../site/src/data.ts) comes from the recorded matrix.
[Guide rendering](../site/scripts/guides.ts) reads the contributor guide, the
Markdown in `docs/`, and the showcase READMEs. Edit that Markdown to update both
GitHub and the site. The [guide layout](../site/scripts/guide-pages.tsx) generates
`site/guide.html` and the pages under `site/guides/`, including `guides/development.html`.
Each guide works with JavaScript disabled. Project assets open their original
files, and code links open on GitHub.

### Update the remix gallery

When gallery recipes change, rebuild the static, indexed layers from the repository root. Only this regeneration step needs Pillow. The site checks the source hashes on every build check.

```sh
cargo build --locked --release -p atelier
uv run --with 'pillow>=12.1' tools/remix.py
npm --prefix site run check
```

Commit the updated files in `site/public/remix/` with the recipes. The gallery format supports six opaque colours plus transparency and normal, visible layers. Browser recipes preserve layers, pixels and timing as editable grids. The original recipes and their full operation history remain available in the gallery.

## Understand and reproduce the showcase

[showcase/runs.json](../showcase/runs.json) describes the runs and tasks.
Each recorded animation has a recipe under `showcase/replays/` and a GIF
under `showcase/gifs/`. The website prepares its data from these committed files.
Standalone scenes live in [showcase/projects/](../showcase/README.md#standalone-projects).
Adding a scene there leaves the counts in the benchmark intact.

Run `python3 tools/showcase.py validate` to check the matrix, providers, briefs,
and artifact paths using Python alone. The website runs this same check before
copying the artwork. Use `verify` with a built editor to compare the rendered GIFs.

To inspect one recipe in an isolated store:

```sh
./target/debug/atelier replay showcase/replays/opus-5.5-xhigh/cat.recipe --home ./replay-store
./target/debug/atelier library --home ./replay-store
```

Use the returned document ID with the tools from [Getting started](getting-started.md),
adding `--home ./replay-store` to each call. To collect new runs, start with
`python3 tools/showcase.py run --help`. Collection drives an authenticated Codex,
Claude Code, or Antigravity (`agy`) CLI, chosen with `--client`, and writes to the
ignored `target/showcase/` directory; verifying existing artwork needs none of them.

To benchmark the longest committed recipe and check the result byte for byte,
build the release CLI and run the following from the repository root.

```sh
cargo build --locked --release -p atelier
bench_dir=$(mktemp -d)
time target/release/atelier replay showcase/replays/sonnet-5.5-xhigh/beam.recipe \
  --home "$bench_dir/store" --export "$bench_dir/beam.gif" > "$bench_dir/replay.log"
cmp "$bench_dir/beam.gif" showcase/gifs/sonnet-5.5-xhigh/beam.gif
```

## CI and publishing

CI checks native builds and the showcase tooling. A separate workflow verifies replay bytes.
Pull requests confined to `integrations/vscode/` run the extension and offline report tests
against a Linux debug build, along with tooling, site and VSIX checks. Pushes to
`master`, releases and other non-draft pull requests run the full platform matrix.
The Linux container check builds the Godot starter inside the image and tests MCP
over stdio and HTTP. Changes to [install.sh](../install.sh), [install.ps1](../install.ps1)
or [binaries.yml](../.github/workflows/binaries.yml) also trigger the native
builds and installer tests.

The Pages workflow checks and builds website changes, then publishes the showcase
from `master`. See [Running Atelier](running.md#docker-compose) for local
container use.

## Releasing

Merge the version bump and [changelog](../CHANGELOG.md) to `master`. Keep the workspace
version in `Cargo.toml` and `Cargo.lock` in sync with the version and image tag in
[server.json](../server.json). Run `tools/check-version.sh X.Y.Z` to check the
workspace manifest and MCP metadata. The VS Code extension has its own version.

Dispatch the [Release workflow](../.github/workflows/release.yml) from the Actions
page on `master`. It creates the tag automatically and handles these steps.

1. Verifies it was started on the live `master` commit, that the version is
   consistent, and that the Git tag and GitHub Release for `vX.Y.Z` are available
   (`tools/release-vacancy.sh`).
2. Runs the CI and Showcase workflows as its gate.
3. Builds the native binaries for macOS and Linux on x86-64 and arm64
   ([binaries.yml](../.github/workflows/binaries.yml)), installing,
   using, and uninstalling each through [install.sh](../install.sh) on its
   own platform and on fresh Ubuntu images. It also tests the Windows x64 ZIP with [install.ps1](../install.ps1).
4. Verifies the VSIX built by CI and runs the quick start and full gallery against
   the packaged Linux x64 binary. Builds and smoke-tests the linux/amd64 image.
   The prepare job saves its OCI archive, native packages, both installers, the
   VSIX and checksums as one Actions artifact.
5. Publishes the versioned image, verifies the downloadable assets in a draft
   GitHub Release, publishes the release and then updates the container's
   `latest` tag to the same digest.
6. Downloads the public installers and archives and checks them against the frozen manifest. In parallel, publishes `server.json` to the MCP Registry.

If publication stops partway, use **Re-run failed jobs** on the original run
while its commit is still the head of `master`. The publisher reuses the
prepared artifact, checks the image digest and each uploaded asset, and resumes
the remaining steps. A conflicting tag, release or asset stops publication.

The `publish` and `registry` jobs run in the `release` environment, where
protection rules such as required reviewers can be added. The registry reads
the image's labels anonymously, so the GHCR package must stay public; a
package pushed by this public repository's workflow is public from its first
release.

## Keep a fuzz regression

The [scheduled workflow](../.github/workflows/fuzz.yml) explores inputs on nightly. Keep each confirmed regression in the regular stable Rust tests so every PR exercises it after the artifact expires.

1. Read the failed job summary for the revision and target. In a disposable checkout at that revision, download the named artifact with the printed `gh run download` command. If the summary says no input was captured, investigate the first failing step before looking for a test case.
2. Install `cargo-fuzz` with `cargo install cargo-fuzz --locked` and a nightly toolchain. Replay one file with `cargo +nightly fuzz run parse_dsl PATH`. Substitute the failing target and file. Use `cargo +nightly fuzz tmin parse_dsl PATH` to reduce it, then remove irrelevant details by hand.
3. Review the minimal case. Keep raw artifacts private and follow the [security policy](../.github/SECURITY.md) for security reports. Write a test of the expected production behavior. Check it fails before the fix, passes after it and leaves the fuzz assertion intact.
4. Run `cargo test --locked` on the pinned stable toolchain and replay the original file on nightly. Saved regression tests use inline data or checked-in fixtures and require no artifact downloads.

| Target | Production code and test location |
| --- | --- |
| `parse_dsl` | `atelier-studio/src/dsl.rs` |
| `parse_journal` | `atelier-studio/src/journal.rs` |
| `unpack_archive` | `atelier-studio/src/archive.rs` |
| `import_aseprite` | `atelier-core/src/document/aseprite.rs` |

For example, the December A-DSL failure reduces to `new a=true b=false c=true`. Its three flags must survive re-encoding without becoming dimensions. Run `cargo test --locked -p atelier-studio flags_do_not_become_positional_dimensions` to exercise it.

## Inspect a showcase regression

```sh
cargo build --locked -p atelier
python3 tools/showcase.py verify --report-dir target/showcase-diff
```

Verification still requires byte-identical GIFs. On the first failure a fresh report directory records the model, task, failure category and first differing frame in `report.json`. For a mismatch, compare `expected.gif`, `actual.gif` and the numbered PNGs. Pink marks changed pixels. A timing change can leave an empty mask. An encoding-only difference still fails. The report lists files omitted by the 32 MiB media limit. CI keeps the artifact for seven days.

For a game's CI, render into scratch space and run `atelier diff tests/golden/hero.gif target/hero.gif --json --out target/hero-diff > target/hero.json`. Keep the exit status and upload the JSON and any images on failure. Review and update golden artwork separately.
