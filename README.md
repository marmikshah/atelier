<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/logo-wordmark-dark.png">
    <img src="assets/logo-wordmark.png" width="384" alt="Atelier">
  </picture>
</p>

Atelier is an offline, headless pixel-art editor for command-line tools and AI agents. Create layered sprites and animations, inspect pixels, and export PNGs, spritesheets (+JSON or Godot `.tres`), GIFs, APNGs, native `.aseprite` files, and TrueType pixel fonts. Documents stay local.

Use it directly from a shell, or connect an agent such as Claude Code or Codex through MCP (Model Context Protocol). Both interfaces expose the same editing tools; no graphical editor or running server is needed for CLI calls.

The current checkout can build an animation in one pass with `atelier apply`. Atelier can repeat a drawing across frames and return one contact sheet. [Try the four-frame example](docs/running.md#apply-an-editing-pass).

<p align="center">
  <img src="showcase/gifs/opus-5.5-xhigh/cat.gif" width="128" height="128" alt="Animated pixel-art cat">
  <img src="showcase/gifs/opus-5.5-xhigh/torch.gif" width="128" height="128" alt="Animated pixel-art torch">
  <img src="showcase/gifs/opus-5.5-xhigh/potion.gif" width="128" height="128" alt="Animated pixel-art potion">
  <img src="showcase/gifs/opus-5.5-xhigh/explosion.gif" width="128" height="128" alt="Animated pixel-art explosion">
</p>

<p align="center">
  Drawn by an agent through Atelier's tools. Each is rebuilt byte for byte from
  the <a href="showcase/replays/opus-5.5-xhigh">recipe beside it</a> in CI.
</p>

<p align="center">
  A more complex design made by combining physics simulation with Atelier MCP using Opus 5.5.
  <br>
  <img src="showcase/projects/physics-fight/fight.gif" alt="Animated fight created using physics simulation and Atelier MCP">
  <br>
  <a href="showcase/projects/physics-fight/duel.recipe">Duel recipe</a> · <a href="showcase/projects/physics-fight/">Replay instructions</a>
</p>

## Showcase

- [Atelier website](https://marmikshah.github.io/atelier/) — explore the editor, artwork, and guides.
- [Model gallery](https://marmikshah.github.io/atelier/gallery.html) — compare the same drawing brief across models and download the replays.
- [Standalone projects](showcase/README.md#standalone-projects) — open The Saffron Line as an editable document or explore the physics animation.
- [Frayed](https://apps.apple.com/app/id6806894761)
- [Orbital Dodge](https://apps.apple.com/app/id6740900205)

## Install

### Docker (recommended)

Docker is the recommended way to run Atelier — it requires no host dependencies, isolates filesystem access, and persists your artwork in a dedicated volume across macOS, Linux, and Windows:

```sh
docker pull ghcr.io/marmikshah/atelier:latest
```

Register the container in any MCP client (Claude Desktop, Cursor, Claude Code, Codex, Gemini CLI, Windsurf, or Zed):

```json
{
  "mcpServers": {
    "atelier": {
      "command": "docker",
      "args": [
        "run", "-i", "--rm",
        "--mount", "type=volume,src=atelier-data,dst=/data",
        "ghcr.io/marmikshah/atelier:latest"
      ]
    }
  }
}
```

Or run single CLI commands and HTTP Compose stacks directly through Docker — see [Container image](docs/running.md#container-image) and [Docker Compose](docs/running.md#docker-compose).

### Native binary (macOS, Linux & Windows)

To install the standalone `atelier` CLI binary on macOS, Ubuntu, or any other Linux, paste this into a terminal:

```sh
curl -fsSL https://github.com/marmikshah/atelier/releases/latest/download/install.sh | sh
```

Ubuntu Desktop comes without curl; use wget instead:

```sh
wget -qO- https://github.com/marmikshah/atelier/releases/latest/download/install.sh | sh
```

On Windows (PowerShell):

```powershell
irm https://github.com/marmikshah/atelier/releases/latest/download/install.ps1 | iex
```

It downloads Atelier for your machine, verifies its SHA-256 checksum, puts it in `~/.local/bin`, and adds that to your `PATH`. It also runs `atelier connect` to register Atelier and its bundled skills with detected agents (Claude Code, Codex, Cursor, Gemini CLI, Claude Desktop, Windsurf, and Zed). Nothing else is needed, not even Rust.

Then start a new agent session and ask for something:

> Use atelier to draw a 32×32 animated torch and save it as torch.gif.

Your art is kept in `~/.atelier`. To keep a project's art inside the project instead, run `atelier init` in its folder before you start the agent.

- **Update:** Pull `ghcr.io/marmikshah/atelier:latest` again, or re-run the native install command.
- **Installed a new coding agent afterwards?** Run `atelier connect` (or `atelier connect cursor`, `gemini`, `claude-desktop`, `windsurf`, `zed`).
- **A specific version or folder, or no profile changes:** Set `ATELIER_VERSION`, `ATELIER_INSTALL_DIR`, or `ATELIER_NO_MODIFY_PATH=1`; [install.sh](install.sh) lists every option.

## Uninstall

```sh
atelier uninstall
```

It lists what it will remove and asks before deleting anything: Atelier's registration across connected MCP clients, its skills, the `PATH` line it added, the `atelier` program, and the Linux background server if you set one up.

Your art in `~/.atelier` is kept; add `--documents` to delete it as well. Folders set up with `atelier init` are never touched.

## Other ways to run it

- **From the terminal.** Every tool is one command: `atelier call TOOL '<json>'` or `atelier apply pass.json`. [Your first sprite](docs/getting-started.md) walks through creating, drawing, and saving an image.

- **Connect specific MCP clients.** Run `atelier connect [--compact] [claude|codex|cursor|gemini|claude-desktop|windsurf|zed]`, or install only the workflow guides with `atelier skills install --for cursor` (or `--dir PATH`).

- **Shell tab completions.** Generate live completions with `atelier completions bash`, `atelier completions zsh`, or `atelier completions fish`.

- **As an HTTP server or background service.** See [Running Atelier](docs/running.md).

### Build from source

On Windows or any other platform with [Rust](https://rustup.rs) 1.98 or later:

```sh
cargo install --locked --git https://github.com/marmikshah/atelier atelier
atelier connect
```

`atelier uninstall` removes a build installed this way too, through `cargo uninstall`.

| I want to… | Start here |
| --- | --- |
| Make art from the terminal | [Getting started](docs/getting-started.md) |
| Run a server, use Docker, or choose where art is stored | [Running Atelier](docs/running.md) |
| Find a tool's arguments | `atelier tools --markdown` or `atelier tools --schema NAME` |
| Make a first change to the editor, site, or artwork | [Contributor guide](CONTRIBUTING.md) |
| Trace an edit through the four crates or run the full checks | [Development guide](docs/development.md) |
| Report a bug or security issue | [Issues](https://github.com/marmikshah/atelier/issues) · [Security](.github/SECURITY.md) |

## Stability

`master` contains the current source. The [latest release](https://github.com/marmikshah/atelier/releases/latest) lists the published version and binaries.

- **Your documents are not discarded.** Edits are journaled and committed atomically. A document that is damaged, or saved by a build with a different document schema, is refused with an error and left unchanged on disk.
- **The document format is versioned, with no migration.** If an update changes it, documents saved before it are refused, stay on disk untouched, and open again with the commit that wrote them.
- **A recipe is the plain log of the calls that built a document**, one JSON line each. It has no version of its own: what it draws depends on how the tools behave, so a recipe from one commit replays exactly on commits whose tools draw the same way.
- **Tool names and arguments can still change** between commits. Pin a commit if you script against them, and read the current surface from `atelier tools --markdown`.

## How it is built

**100% of this code was written by AI.** Atelier began as an experiment in whether agents, using only tool calls, can make art useful in games. My part has been giving direction, and I hope the result helps you make something of your own.

CI checks formatting, strict Clippy, and the Rust test suite on Linux and macOS, smoke-tests the container, and replays every showcase recipe, which must reproduce its GIF byte for byte. The [security policy](.github/SECURITY.md) describes the network and file-access boundaries.

> [!NOTE]
> **None of the code has had line-by-line human review.** Bugs, security issues, and breaking changes are still possible. Please review the code and work with copies of important data before using it in production.

## Contributing

Start with the [contributor guide](CONTRIBUTING.md) for project policy, a first change, and the checks to run. Report vulnerabilities privately through the [security policy](.github/SECURITY.md).

## License

[MIT](LICENSE) © Marmik Shah
