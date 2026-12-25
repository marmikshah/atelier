<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/logo-wordmark-dark.png">
    <img src="assets/logo-wordmark.png" width="300" alt="Atelier">
  </picture>
</p>

<p align="center">
  <strong>Pixel art you can build from source.</strong><br>
  Draw sprites and animated scenes from your terminal or with a coding agent.<br>
  Commit a plain-text recipe to Git and replay it offline, layer by layer.
</p>

<p align="center">
  <strong><a href="https://marmikshah.github.io/atelier/remix.html">Try it in your browser</a></strong>
  · <a href="#install">Install</a>
  · <a href="docs/getting-started.md">First sprite</a>
  · <a href="https://marmikshah.github.io/atelier/gallery.html">Gallery</a>
</p>

<p align="center">
  <a href="showcase/projects/the-saffron-line/"><img src="showcase/projects/the-saffron-line/the-saffron-line.gif" width="576" alt="A pixel train crosses a stone viaduct at sunset, reflected in the lake below"></a><br>
  <strong>The Saffron Line</strong> · 9 layers · 48 frames · <a href="showcase/projects/the-saffron-line/the-saffron-line.json">See how it’s drawn</a>
</p>

## Make it yours

Pick a sprite to open **Remix**. Change its palette, hide a layer or adjust the timing. Download the GIF and its editable recipe straight from your browser.

<p align="center">
  <a href="https://marmikshah.github.io/atelier/remix.html?model=opus-5.5-xhigh&amp;task=cat"><img src="showcase/gifs/opus-5.5-xhigh/cat.gif" width="80" alt="Remix the wizard cat"></a>
  <a href="https://marmikshah.github.io/atelier/remix.html?model=opus-5.5-xhigh&amp;task=torch"><img src="showcase/gifs/opus-5.5-xhigh/torch.gif" width="80" alt="Remix the torch"></a>
  <a href="https://marmikshah.github.io/atelier/remix.html?model=opus-5.5-xhigh&amp;task=potion"><img src="showcase/gifs/opus-5.5-xhigh/potion.gif" width="80" alt="Remix the potion"></a>
  <a href="https://marmikshah.github.io/atelier/remix.html?model=opus-5.5-xhigh&amp;task=alien"><img src="showcase/gifs/opus-5.5-xhigh/alien.gif" width="80" alt="Remix the alien"></a>
  <a href="https://marmikshah.github.io/atelier/remix.html?model=opus-5.5-xhigh&amp;task=car"><img src="showcase/gifs/opus-5.5-xhigh/car.gif" width="80" alt="Remix the car"></a>
  <a href="https://marmikshah.github.io/atelier/remix.html?model=opus-5.5-xhigh&amp;task=explosion"><img src="showcase/gifs/opus-5.5-xhigh/explosion.gif" width="80" alt="Remix the explosion"></a>
</p>

## Install

**macOS and Linux** · Intel or ARM64

```sh
curl -fsSL https://github.com/marmikshah/atelier/releases/latest/download/install.sh | sh
```

**Windows x64** · PowerShell

```powershell
irm https://github.com/marmikshah/atelier/releases/latest/download/install.ps1 | iex
```

The installer checks the archive, updates your PATH and [connects detected agents](docs/running.md#agent-skills). Updates keep existing MCP registrations and refresh bundled skills. Set `ATELIER_NO_MODIFY_PATH=1` or `ATELIER_NO_CONNECT=1` to skip either step. [Manual downloads](https://github.com/marmikshah/atelier/releases/latest) · [Docker](docs/running.md#container-image) · [Uninstall](docs/running.md#uninstall)

## Rebuild the train

In an empty folder, create a local workspace and run the built-in demo. No account or network connection is required.

```sh
atelier init
atelier demo train
atelier export train train.aseprite
```

Open `train.gif` to watch the loop, edit `train.recipe` in your text editor, or open `train.aseprite` to work on individual layers. [Try a palette swap on a smaller sprite](docs/getting-started.md#make-a-variation).

## Bring Atelier into your workflow

- **Pair with an agent.** [Connect your editor over MCP](docs/running.md#agent-skills) and run `atelier preview train --watch`. Ask the agent to turn the sunset into moonlight while keeping the train on schedule.
- **Watch an animation take shape.** Install [Atelier Sprite Preview](integrations/vscode/README.md) from [GitHub Releases](https://github.com/marmikshah/atelier/releases). In VS Code, run **Atelier: Follow Live Document** to watch edits, then pin a snapshot to compare frames.
- **Build for a game.** Use [Atelier 0.6.0](docs/assets.md) to check builds, assemble characters, pack texture atlases and [generate Tiled maps](docs/assets.md#paint-a-level-with-connected-tiles). Explore [Godot](integrations/godot/README.md), [Unity](integrations/unity/README.md), [Bevy](integrations/bevy/README.md) and [TypeScript](integrations/typescript/README.md).
- **Share your work.** Post a GIF and its recipe in [Show and Tell](https://github.com/marmikshah/atelier/discussions/categories/show-and-tell) so others can remix it.

Atelier’s code was written by AI under human direction and hasn’t had line-by-line human review. Work on copies of important artwork. [Storage and backups](docs/running.md#document-storage-and-recovery)

[Contribute](CONTRIBUTING.md) · [Build from source](docs/development.md) · [CI](https://github.com/marmikshah/atelier/actions/workflows/ci.yml) · [Security](.github/SECURITY.md) · [MIT](LICENSE) © Marmik Shah
