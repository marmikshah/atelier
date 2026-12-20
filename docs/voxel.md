# Optional voxel game art

Draw an actor once with colored boxes, pose its joints and render the views a game needs. The [Sprig project](../showcase/projects/sprig/) includes a playable delivery game, an eight-direction character and three props. To look around first, save the [offline gallery](../showcase/voxel-gallery.html) and open it in a browser.

## Install only for projects that use it

The default CLI, MCP server, skills and Docker image omit voxel support. From a source checkout with the [Rust toolchain](development.md#build-and-check-the-editor), install a separate executable under this checkout.

~~~sh
cargo install --locked --path crates/atelier --features voxel --root target/voxel-tools
target/voxel-tools/bin/atelier skills show voxel
~~~

Use that executable wherever the commands below say `atelier`. For one shell, run `export PATH="$PWD/target/voxel-tools/bin:$PATH"` from the repository root. On Windows use `target\voxel-tools\bin\atelier.exe`. Omit `--root target/voxel-tools` if you want the feature in your usual Cargo installation. For a local debug build use `cargo build --locked -p atelier --features voxel`.

- **Project agents** can launch the separate binary with `--compact` over stdio. This keeps the normal server and global agent registrations untouched. Ask for the `atelier-voxel` prompt or the `atelier://skills/voxel` resource when needed. For CLI agents, `atelier skills show voxel` reads the guide on demand. Running `connect` or `skills install` with this binary installs the extra guide alongside the usual guides.
- **Docker users** can build with `docker build --build-arg ATELIER_FEATURES=voxel -t atelier-voxel .`.
- **To switch back**, point the project at the normal binary. If you installed guides globally, remove the optional `atelier-voxel/SKILL.md` from the target agent's skills directory. Existing rendered pixels remain readable. Replaying a recipe that contains voxel operations requires an enabled build.

## Play Starlight delivery

Run these commands from the repository root with the enabled binary.

~~~sh
atelier build --manifest-path showcase/projects/sprig/atelier.toml
python3 -m http.server 8000 --bind 127.0.0.1 --directory showcase/projects/sprig
~~~

Open [Starlight delivery](http://127.0.0.1:8000/delivery.html). Click the ground or use the arrow keys. Collect the potion, take it to the shrine, then return to the van. Turn on hitboxes to inspect the ground footprint and hand positions.

The [manifest](../showcase/projects/sprig/atelier.toml) builds a trimmed PNG atlas with a JSON index and a Godot SpriteFrames resource. The character has 336 frames across 48 named clips. The browser game reads the generated atlas directly. Use `atelier build --watch` from the project directory to rebuild edited sources, then reload the page.

## Author one character

Save this as `wave.json`. The hand moves between two keys. The elbow stays fixed and the connecting bone follows both joints.

~~~json
{
  "op": "voxel_character",
  "name": "wave",
  "width": 32,
  "height": 32,
  "directions": 4,
  "model": {
    "x": 16, "y": 22, "size": 2,
    "colors": ["#ad4831", "#ff8550", "#ffd699"],
    "boxes": [[-1, -1, 0, 2, 2, 2, 0, "hand"]],
    "rig": {
      "joints": {
        "elbow": [[0, 0, 0, 2]],
        "hand": [[0, -3, 0, 3], [4, 3, 0, 6]]
      },
      "bones": [["elbow", "hand", 1, 0]]
    }
  },
  "animations": {
    "wave": {"frames": 8, "duration_ms": 90, "events": {"4": ["reach"]}}
  },
  "sockets": {"grip": "hand"},
  "collision": [-4, -2, 8, 4],
  "outline": "#381944"
}
~~~

Pack the source directly for a game. To inspect individual layers and frames in Atelier, also expand it into an editing pass. Choose a fresh pass filename.

~~~sh
atelier pack wave.json --out game/art --trim --extrude 1
atelier voxel wave.json --out wave-pass.json
atelier apply wave-pass.json --home target/wave-store
~~~

Over MCP, remove the top-level `op` from the character and pass the remaining fields as the `arguments` of a single `voxel_character` edit in `doc_apply`. Omit `doc_id` and `repeat`. This creates a document. The normal dry run, inspection and journal behavior applies. See the [optional guide](../crates/atelier-mcp/skills/voxel.md) for an example request.

### Model and motion

- A box is `[x,y,z,width,depth,height,material]` with an optional final joint name. The coordinates locate the minimum corner. A joint makes the box relative to that joint. At 0° X points right, Y points toward the viewer and Z points up. Group surfaces that should hide each other in the same draw.
- Each material uses three entries in `colors` for its X sides, Y sides and top. Use RGB(A) arrays, hex or indices into a top-level `palette`. Use the existing [palette variants](assets.md#named-palette-variants) to recolor a whole actor during a build.
- The rig maps each joint to increasing `[frame,x,y,z]` keys. Atelier interpolates positions in scaled model space and samples bones along the segment between joints. Every animation sets the loop period to its frame count. A clip can replace individual tracks under `rig.joints` and replace the whole `rig.bones` list. Every inherited key must fit inside the clip.
- Each action accepts 1–256 frames. The default frame duration is 100 ms. Actions sort by name. Eight views follow `s, sw, w, nw, n, ne, e, se` in 45° increments. Four use `s, w, n, e`. One gives `s`. An action called `walk` produces tags such as `walk_ne`. A game can stop one-shot clips such as an attack on their last frame.
- A single voxel draw permits 512 boxes including bone samples, 128 joints and 4,096 keys. A generated pass must fit the existing document and editing budgets including 4,096 total frames, 256 edits and 8 MiB of expanded arguments. The CLI also limits files for `atelier apply` to 1 MiB. For larger expanded passes, split the actions or pack the compact source directly.

### Use the gameplay data

All coordinates in a frame's `game` record use the original untrimmed canvas. The pivot comes from the model's `x` and `y`. Draw at the actor position plus the atlas trim offset minus the pivot. A socket maps a name to a projected joint. For a held object, add the socket position minus the pivot to the actor position. Scale both differences when scaling the sprite.

The default `feet` rectangle encloses the projected ground footprint of the lowest boxes in each pose. Supply `collision: [dx,dy,width,height]` in pixels relative to the pivot for a stable footprint through jumps and turns. Animation events use local zero-based frame numbers. Fire them once on entry. The game decides how movement, damage, collisions and draw order work.

The [packed atlas and PNG sheets](assets.md#author-game-data) preserve these records. The standalone Godot `.tres` export carries the animations only. Keep the atlas index when you need the sockets, hitboxes and events in an engine.

## Use live or mixed rendering

For a fixed camera, use the [engine integrations](../integrations/fixtures/) with the baked atlas. For arbitrary turns and equipment changes, import the [optional Canvas renderer](../integrations/voxel/). Its hybrid example combines atlas animation with a live character. It supports rotation about the vertical axis at a fixed projection. Changing boxes or tracks invalidates the cached views. The module runs independently of the CLI and MCP server.

The [lower-level drawing operation](../showcase/projects/sprig/#animate-a-joint) also supports a turntable. A draw's outer `period` controls the camera. Its `rig.period` controls joint motion and `rig.start` sets the first frame of a clip. Omit the outer period for a fixed view. With `game` supplied, each draw replaces the target frames' game records. Keys in `game.events` at this level are absolute document frames.
