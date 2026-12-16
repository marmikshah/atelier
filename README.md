<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/logo-wordmark-dark.png">
    <img src="assets/logo-wordmark.png" width="400" alt="Atelier">
  </picture>
</p>

<p align="center">
  <strong>Draw pixel art from your terminal or with an AI agent.</strong><br>
  Make layered sprites, animation and bitmap fonts offline. Replay your edits from a plain-text recipe.
</p>

<p align="center">
  <a href="https://github.com/marmikshah/atelier/actions/workflows/ci.yml"><img src="https://github.com/marmikshah/atelier/actions/workflows/ci.yml/badge.svg?branch=master" alt="CI on master"></a>
  <a href="https://github.com/marmikshah/atelier/actions/workflows/showcase.yml"><img src="https://github.com/marmikshah/atelier/actions/workflows/showcase.yml/badge.svg?branch=master" alt="Showcase replay checks"></a>
</p>

<p align="center">
  <a href="https://marmikshah.github.io/atelier/remix.html?model=opus-5.5-xhigh&amp;task=cat"><img src="showcase/gifs/opus-5.5-xhigh/cat.gif" width="96" alt="Remix the wizard cat"></a>
  <a href="https://marmikshah.github.io/atelier/remix.html?model=opus-5.5-xhigh&amp;task=torch"><img src="showcase/gifs/opus-5.5-xhigh/torch.gif" width="96" alt="Remix the torch"></a>
  <a href="https://marmikshah.github.io/atelier/remix.html?model=opus-5.5-xhigh&amp;task=potion"><img src="showcase/gifs/opus-5.5-xhigh/potion.gif" width="96" alt="Remix the potion"></a>
  <a href="https://marmikshah.github.io/atelier/remix.html?model=opus-5.5-xhigh&amp;task=alien"><img src="showcase/gifs/opus-5.5-xhigh/alien.gif" width="96" alt="Remix the alien"></a>
  <a href="https://marmikshah.github.io/atelier/remix.html?model=opus-5.5-xhigh&amp;task=car"><img src="showcase/gifs/opus-5.5-xhigh/car.gif" width="96" alt="Remix the car"></a>
  <a href="https://marmikshah.github.io/atelier/remix.html?model=opus-5.5-xhigh&amp;task=explosion"><img src="showcase/gifs/opus-5.5-xhigh/explosion.gif" width="96" alt="Remix the explosion"></a>
</p>

<p align="center">
  <strong><a href="https://marmikshah.github.io/atelier/remix.html">Remix a sprite in your browser</a></strong>
  · <a href="#install">Install</a>
  · <a href="docs/getting-started.md">First sprite</a>
  · <a href="docs/assets.md">Game assets</a>
  · <a href="https://marmikshah.github.io/atelier/gallery.html">130 animations</a>
</p>

Click any sprite above to change its colours, layers or timing. Download the GIF and recipe, then replay it locally or commit the recipe alongside your game.

## Try it

With [Atelier 0.4.0](https://github.com/marmikshah/atelier/releases/latest) installed, run this in an empty folder.

```sh
atelier demo torch --palette blue-fire
```

Open `torch.gif` to see the loop. Edit `torch.recipe` to change it. The demo also saves a layered document that you can preview while an agent works.

```sh
atelier preview torch --watch
```

Try `atelier demo` for the wizard cat, `atelier demo potion` for bubbles or `atelier demo train` for [The Saffron Line](showcase/projects/the-saffron-line/). The examples are built in and work without a network connection or model account.

## Install

**macOS or Linux** on Intel or ARM64

```sh
curl -fsSL https://github.com/marmikshah/atelier/releases/latest/download/install.sh | sh
```

**Windows x64** in PowerShell

```powershell
irm https://github.com/marmikshah/atelier/releases/latest/download/install.ps1 | iex
```

The installers check the archive checksum, install in `~/.local/bin`, update your PATH and run `atelier connect` for detected agents. Set `ATELIER_NO_CONNECT=1` to skip agent setup or `ATELIER_NO_MODIFY_PATH=1` to skip PATH changes. [Download a binary and checksums](https://github.com/marmikshah/atelier/releases/latest) to install manually. Rerun the installer to update.

**Docker** is available for isolated MCP and HTTP deployments. [Set up the container and persistent storage](docs/running.md#container-image).

```sh
docker pull ghcr.io/marmikshah/atelier:0.4.0
```

### Build from source

With Rust 1.98 or newer, install the current development branch with `cargo install --locked --git https://github.com/marmikshah/atelier atelier`. Run `atelier connect` if you want to register the CLI with your agents.

## Build assets for a game

**Unreleased · Available from this checkout.** Build the editor locally and try the [coin and spark project](docs/examples/atelier.toml) from the repository root.

```sh
cargo build --locked -p atelier
./target/debug/atelier build --manifest-path docs/examples/atelier.toml
./target/debug/atelier pack docs/examples/coin.adsl docs/examples/spark.json --out target/game/items --padding 2
./target/debug/atelier import docs/examples/generated/coin.aseprite --home target/game/store
```

The project build creates a Godot animation, an editable Aseprite file, a sprite sheet and animated previews. Run it again to see both assets come from the cache. Add `--watch` to rebuild on save.

[Build from a manifest](docs/assets.md#build-a-project) · [Pack texture atlases](docs/assets.md#pack-texture-atlases) · [Import existing art](docs/assets.md#import-existing-art)

### Review a change before saving

```sh
./target/debug/atelier apply docs/examples/spark.json --dry-run --image-out target/proposed.png
./target/debug/atelier replay docs/examples/coin.adsl --debug
./target/debug/atelier build --manifest-path docs/examples/variants.toml
./target/debug/atelier diff docs/examples/generated/variants/gold.gif docs/examples/generated/variants/silver.gif --out target/coin-diff
```

The [dry run](docs/running.md#preview-a-pass-before-saving) leaves your library unchanged. Use `n`, `b`, `j 5` and `q` in the [debugger](docs/running.md#debug-one-operation). The [comparison](docs/assets.md#compare-two-renders) intentionally exits with status 1 because the two coins differ.

Preview unsaved edits in [VS Code](integrations/vscode/README.md) or run the same two-page animation in [Godot](integrations/godot/README.md), [Unity](integrations/unity/README.md) and [Bevy](integrations/bevy/README.md).

## Choose a starting point

| Goal | Start here |
| --- | --- |
| Draw from the terminal | [Make a sprite and export it](docs/getting-started.md) |
| Connect an agent | [CLI and MCP setup, skills and compact mode](docs/running.md#agent-skills) |
| Learn from an example | [Gallery recipes, The Saffron Line and Physics Fight](showcase/README.md) |
| Run a server or manage files | [Containers, HTTP, storage and recovery](docs/running.md) |
| Help improve Atelier | [First contributions](CONTRIBUTING.md) · [Build from source](docs/development.md) · [Report a bug](https://github.com/marmikshah/atelier/issues/new/choose) |

For a new agent session, try asking it to draw a 32×32 torch, check the loop and export a GIF. Use `atelier tools --markdown` for the full editing reference. Research tools have a [separate guide](docs/atelier-vl.md).

## Showcase

<p align="center">
  <a href="showcase/projects/the-saffron-line/"><img src="showcase/projects/the-saffron-line/the-saffron-line.gif" width="576" alt="A train crosses a stone viaduct at sunset, reflected in the lake below"></a>
  <br>
  <strong>The Saffron Line</strong> · 144 × 88 pixels · 9 layers · 48 frames<br>
  <a href="showcase/projects/the-saffron-line/the-saffron-line.json">Read the editing pass</a> · <a href="showcase/projects/the-saffron-line/">Rebuild the scene</a>
</p>

[Remix a cat](https://marmikshah.github.io/atelier/remix.html?model=opus-5.5-xhigh&task=cat) or browse [community artwork](https://github.com/marmikshah/atelier/discussions/categories/show-and-tell). Other projects include [Frayed](https://apps.apple.com/app/id6806894761) and [Orbital Dodge](https://apps.apple.com/app/id6740900205).

## Uninstall

`atelier uninstall` shows what it will remove and asks for confirmation. It keeps artwork in `~/.atelier` by default. Directories created with `atelier init` stay in place.

## Stability

The [latest release](https://github.com/marmikshah/atelier/releases/latest) contains the published binaries. `master` may include newer changes. Pin a version for scripts and keep the recipe alongside each export. The gallery lists tested versions for its recipes.

Writes are journaled and committed atomically. Atelier leaves unreadable documents on disk. If the document schema changes, open older files with the version that wrote them. Back up important work with `atelier export NAME backup.atelierpack`.

## How it is built

**100% of this code was written by AI.** Atelier began as an experiment in whether agents, using only tool calls, can make art useful in games. My part has been giving direction, and I hope the result helps you make something of your own.

CI checks formatting, strict Clippy, and the Rust test suite on Linux and macOS, smoke-tests the container, and replays every showcase recipe, which must reproduce its GIF byte for byte. The [security policy](.github/SECURITY.md) describes the network and file-access boundaries.

> [!NOTE]
> **None of the code has had line-by-line human review.** Bugs, security issues, and breaking changes are still possible. Please review the code and work with copies of important data before using it in production.

## Contributing

Start with the [contributor guide](CONTRIBUTING.md) for project policy, a first change, and the checks to run. Report vulnerabilities privately through the [security policy](.github/SECURITY.md).

## License

[MIT](LICENSE) © Marmik Shah
