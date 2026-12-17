# Atelier for Godot 4

Open this directory as a Godot project and press F6 on `finch.tscn` or run the project. The sample uses a self-contained `SpriteFrames` resource. Neither the editor add-on nor Atelier needs to run during playback.

## Bring art into your game

1. Copy `addons/atelier` into the project and enable Atelier under Project Settings → Plugins.
2. Copy [coin.adsl, spark.json and atelier.toml](../../docs/examples/) into an art folder inside the project. Open the **Atelier** bottom panel, choose your local executable and manifest, then click **Build project**. A synchronous local build lists built and cached stems or the failing asset. Successful builds refresh the filesystem.
3. Use **Open PNG or SpriteFrames** to inspect `generated/coin.png` or `generated/coin.tres`. Assign the latter directly to an AnimatedSprite2D.
4. For a packed atlas copy [birds.json and both PNG pages](../fixtures/) into the project. Click **Import packed atlas** and select the index. Assign `birds.atelier.tres` to the node and play `finch__glide`. Reimport after repacking. The add-on stages the entire resource before replacing its previous generated file and leaves authored scenes alone.

Names use `sprite__tag`, or the sprite name alone for untagged art. Tags loop over inclusive ranges. Ping-pong skips repeated endpoints. [AtlasTexture](https://docs.godotengine.org/en/stable/classes/class_atlastexture.html) margins restore the source canvas. [SpriteFrames](https://docs.godotengine.org/en/stable/classes/class_spriteframes.html) uses 1,000 units per second with each entry weighted by its own milliseconds. Pages are embedded so a missing or broken source page leaves the last import playable. Keep the generated resource separate from edits you wish to retain.

## Test

Tested with Godot 4.7.2. Run `cargo build --locked -p atelier` and `bash integrations/godot/test.sh` from the repository root. Set `GODOT` or `ATELIER_BIN` to an absolute executable path if needed. The harness works in a disposable project and checks editor startup, imports, failed rebuilds, missing pages, repeated imports, alignment, animation order and actual headless playback.

For a new project, run `atelier init --template godot` in an empty folder and then `atelier build --watch`. The starter builds three SpriteFrames resources plus the packed items atlas. The Game engines workflow runs the headless harness on Linux with Godot 4.7.2 when the renderer, examples, integrations or shared inputs change.
