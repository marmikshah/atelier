# Atelier Sprite Preview for VS Code

Play sprites directly from an Atelier atlas or preview unsaved artwork beside its source. The extension also highlights A-DSL operations, comments, colours and layer or frame selectors.

![Playing a robot animation, switching to a fox and stepping through its sword swing with onion skin enabled](player.gif)

## Play a packed atlas

Download `atelier-preview.vsix` from [GitHub Releases](https://github.com/marmikshah/atelier/releases). If the latest release predates the VSIX, download and unzip the **atelier-preview** artifact from a successful [CI run](https://github.com/marmikshah/atelier/actions/workflows/ci.yml).

1. In VS Code 1.95 or later, run **Extensions: Install from VSIX…** and select the file. This updates the existing `atelier-local.atelier-preview` extension.
2. Open a trusted folder containing a version 1 Atelier atlas JSON file and its PNG pages. The repository includes a small example at `integrations/fixtures/birds.json`.
3. Open the JSON file in the text editor. Run **Atelier: Open Preview** from the Command Palette and press **Play**. Select another sprite or animation clip using the menus above the canvas.

An atlas plays without the Atelier CLI. Keep all pages beside the JSON file. **Refresh** reloads the PNGs after a rebuild. Unsaved changes to the JSON itself trigger a new preview automatically.

## Watch an agent work

In a trusted workspace, run **Atelier: Follow Live Document**. Pick an existing document or **Wait for a new document** before asking an agent to draw something. The player follows that document by ID, shows its latest committed revision and refreshes the animation as the agent works. Changes inside one atomic pass appear together. Hide the tab to pause polling or close it to end the session.

Use the same library as the agent.

- **Binary** — Set `atelier.home` to the absolute store directory containing `documents`. Leaving it empty uses `ATELIER_HOME`, the selected workspace's existing `.atelier` directory or the default user store, in that order.
- **Docker** — Set `atelier.dockerImage` and set `atelier.dockerVolume` to the agent's existing local volume name, for example `atelier-data`. Check the actual name with `docker volume ls` if using Compose. Follow starts a separate, network-disabled container that shares this volume for store locking and reads. Only use a trusted image. No MCP URL or access token is needed.

The extension asks Atelier for document metadata and exports a temporary sheet when the revision changes. It never applies edits. Live sheets support up to 256 frames, 4 megapixels total and 8192 pixels across. **Refresh** forces a new snapshot. If several documents appear together, use the picker to follow a specific one.

## Preview artwork while editing

For `.adsl`, `.recipe` and JSON editing passes, choose how VS Code runs Atelier in **User Settings**.

| Run with | How to configure |
| --- | --- |
| Local binary (default) | Put `atelier` on PATH or set **Atelier › Executable** (`atelier.executable`) to its absolute path. |
| Local Docker image | Run `docker pull ghcr.io/marmikshah/atelier:latest` once. Set **Atelier › Docker Image** (`atelier.dockerImage`) to `ghcr.io/marmikshah/atelier:latest` or another local Atelier image. Clear it to switch back to the binary. |

Docker mode needs `docker` on PATH and a local engine that can mount the extension host’s temporary directory. Enter an image name, leaving out any `docker run` command or MCP server URL. Each source preview starts a disposable container with networking disabled and mounts only the temporary preview folder. The extension never pulls images automatically.

A JSON pass must create its own document with `doc_new`. Preview uses an isolated temporary library, including for dry runs. It leaves the source and your library untouched.

Open the source and run **Atelier: Open Preview**. A-DSL, recipe and `*.atelier.json` files also have a play icon in the editor title bar. Use strict JSON for passes and atlases.

- Click a thumbnail, drag the scrubber or use the arrow buttons to step. Frame numbers start at zero. Clip playback follows the recorded durations and forward, reverse or ping-pong order.
- Set **Speed** to 0.25× for fine movement. Use **Fit** or a fixed zoom, change the background for contrast or enable **Onion skin** to see neighbouring poses. Events on the current frame appear below the controls.
- Edit a colour in the buffer. A valid render starts at the first frame. A failed edit keeps the last valid sprite visible. Click a diagnostic with a line number to jump to the source. Closing the document or preview cancels its render.

## Compare two animations

![Two versions of a robot turning a flywheel play together. Pixel diff highlights changes to the robot’s arm and wheel in pink.](comparison.gif)

Click **Compare** to pin the current render on the left. Edit the source, let an agent update the live document or choose another sprite on the right. **Pin current** replaces the reference. **Load file…** takes a snapshot from another source file or atlas. Use the reference menus to choose a different sprite or clip. Click **Compare** again to release the reference.

When clips share a name, the menus number them in source order, such as `blink (1)` and `blink (2)`. Pinning and live updates keep the selected occurrence if it still exists.

Both clips start together. Playback, the scrubber and the arrow keys visit every frame change in either clip, including reverse and ping-pong steps. The shorter clip holds its last pose until both restart together.

Enable **Pixel diff** to highlight changed pixels in pink and see the count for the current step. The comparison restores trimmed frame offsets and aligns both canvases at the top left, padding missing space with transparency. It counts colour or opacity changes, ignoring hidden colours in fully transparent pixels. Zoom and the canvas background have no effect on the result.

## Development

From the repository root, run `cargo build --locked -p atelier` and `node --test integrations/vscode/test/*.test.js`. Open **integrations/vscode** as a folder in VS Code and press F5. The development host opens the example folder. Set the absolute executable path and try `coin.adsl` and `spark.json`.

Set `ATELIER_DOCKER_IMAGE` to a local image built from the same Atelier version to run the optional Docker comparison test.

For an unreleased build, download the **atelier-preview** artifact from a successful [CI run](https://github.com/marmikshah/atelier/actions/workflows/ci.yml) and unzip it. Installing the VSIX updates the existing `atelier-local.atelier-preview` extension.

To build and verify the installer locally, run these commands from the repository root with Node.js 24 and Python 3.

```sh
npm --prefix integrations/vscode ci --ignore-scripts
npm --prefix integrations/vscode run package
python3 tools/check_vsix.py integrations/vscode/atelier-preview.vsix
```

The extension has no runtime npm dependencies. [Workspace Trust](https://code.visualstudio.com/api/extension-guides/workspace-trust) limits untrusted workspaces to highlighting. The [webview](https://code.visualstudio.com/api/extension-guides/webview#content-security-policy) loads image data from the extension only. Source previews run `atelier pack` in a temporary folder with an isolated library. A-DSL and recipe errors use `replay --step last` for line diagnostics. Atlas previews read regular sibling PNGs directly. The combined page limits are 16 megapixels and 24 MiB of PNG data.
