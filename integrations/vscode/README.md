# Atelier for VS Code

Highlight operations, comments, colours and layer or frame selectors in A-DSL. Open a read-only preview for either an A-DSL program or a recipe. The extension has no npm dependencies.

## Run a development host

1. From the repository root, run `cargo build --locked -p atelier` and `node --test integrations/vscode/test/preview.test.js`.
2. Open **integrations/vscode** as a folder in VS Code 1.95 or later and press F5. The launch configuration opens the example folder in a separate window.
3. In that window, set **Atelier › Executable** in user settings to the absolute path of `target/debug/atelier` (or `atelier.exe`). Omit the setting if the new binary is on PATH.
4. Open `coin.adsl` in a trusted workspace. Run **Atelier: Open Preview**. Choose a clip and play it. Pause, scrub to another frame, toggle onion skinning and try 16× zoom. Frame numbers start at zero.
5. Replace `#ffdd63` with `#55ccff` without saving. The preview returns to the first frame. Add an invalid operation on a new line. Click the error to select its source. The last good frame remains visible. Undo the error to recover.
6. Open a newline-terminated `.recipe` and run the same command. Preview never saves the buffer or creates a library document. Closing the tab or panel cancels the active render.

[Workspace Trust](https://code.visualstudio.com/api/extension-guides/workspace-trust) limits untrusted workspaces to highlighting. The preview uses a [restricted webview](https://code.visualstudio.com/api/extension-guides/webview#content-security-policy). The extension runs `atelier pack` in a temporary folder once per valid revision. Playback, scrubbing and onion skinning reuse the resulting frames. Previews are limited to 16 megapixels across pages and 24 MiB of PNG data. Failed renders use `replay --step last` for source diagnostics. A missing or older binary produces a diagnostic. Check the executable path and rebuild this checkout if needed.
