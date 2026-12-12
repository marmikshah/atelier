<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/logo-wordmark-dark.png">
    <img src="assets/logo-wordmark.png" width="384" alt="Atelier">
  </picture>
</p>

**Make pixel art from a terminal or an AI agent.** Atelier is an offline editor for layered sprites, animation and bitmap fonts. A plain-text recipe records how you made each piece. Replay it, change a colour or hand it to someone else.

<p align="center">
  <img src="showcase/gifs/opus-5.5-xhigh/cat.gif" width="128" height="128" alt="Animated pixel-art cat">
  <img src="showcase/gifs/opus-5.5-xhigh/torch.gif" width="128" height="128" alt="Animated pixel-art torch">
  <img src="showcase/gifs/opus-5.5-xhigh/potion.gif" width="128" height="128" alt="Animated pixel-art potion">
  <img src="showcase/gifs/opus-5.5-xhigh/explosion.gif" width="128" height="128" alt="Animated pixel-art explosion">
</p>

[**Remix a sprite in your browser**](https://marmikshah.github.io/atelier/remix.html) · [Compare 130 animations](https://marmikshah.github.io/atelier/gallery.html) · [Share your work](https://github.com/marmikshah/atelier/discussions/categories/show-and-tell)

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
