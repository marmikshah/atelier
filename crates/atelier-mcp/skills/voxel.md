# Building voxel game art

Keep the model and motion tracks as editable source. Atelier draws each
projected frame into a regular pixel-art cel. Save a checkpoint with
`doc_checkpoint action=save` before changing an existing document.

## Block out one view

Try these `doc_draw` arguments on a new 32 × 32 document. For a direct
call, include its `doc_id`. Inside a `doc_apply` pass, a preceding
`doc_new` supplies the target.

```json
{
  "op": "voxel", "layer": 0, "frame": 0,
  "x": 16, "y": 22, "size": 2, "angle_deg": 45,
  "colors": ["#ad4831", "#ff8550", "#ffd699"],
  "boxes": [[-4, -3, 0, 8, 6, 6, 0]]
}
```

- Anchor the model at its feet with `x` and `y`. Each box gives
  `[x,y,z,width,depth,height,material]` in model units. At 0° X points
  right, Y towards the viewer and Z up. Material 0 uses the first three
  colours for X sides, Y sides and top. Material 1 uses the next three.
- Draw overlapping components together so the nearest face wins.
  Render 0°, 90° and 180° views, then inspect each frame with `doc_look`.
- To spin once over eight blank frames, set `frame=0 frame_to=7 period=8`.
  Omit this outer period for a fixed camera.

## Animate joints

For a moving arm, create eight frames, set `frame_to=7` and merge these
fields into the example.

```json
{
  "boxes": [[-1, -1, 0, 2, 2, 2, 0, "hand"]],
  "game": {"sockets": {"grip": "hand"}, "events": {"4": ["reach"]}},
  "rig": {
    "period": 8,
    "joints": {
      "elbow": [[0, 0, 0, 2]],
      "hand": [[0, -3, 0, 3], [4, 3, 0, 6]]
    },
    "bones": [["elbow", "hand", 1, 0]]
  }
}
```

Tracks interpolate increasing `[frame,x,y,z]` keys in model space.
`rig.period` closes a loop. Omit it to hold the first and last poses.
The optional eighth box field attaches that box to a named joint.
A bone takes `[fromJoint,toJoint,width,material]`. The camera clock starts
at document frame 0. Set `rig.start` to start the joint tracks on another
frame. Inspect the loop with `doc_contact_sheet`.

Including `game` replaces the frame's game data. The pivot is `[x,y]`.
Each socket maps an attachment name to a joint. Event keys in a draw are
document frame numbers. Override the inferred footprint with
`game.collision=[dx,dy,width,height]` in pixels relative to the pivot.
Confirm the projected coordinates with `doc_info`.

## Bake a character

For MCP use `voxel_character` as the only edit in `doc_apply`. It creates
a document. Try this four-direction wave.

```json
{"ops": [{"name": "voxel_character", "arguments": {
  "name": "wave", "width": 32, "height": 32, "directions": 4,
  "model": {
    "x": 16, "y": 22, "size": 2,
    "colors": ["#ad4831", "#ff8550", "#ffd699"],
    "boxes": [[-1, -1, 0, 2, 2, 2, 0, "hand"]],
    "rig": {
      "joints": {"elbow": [[0, 0, 0, 2]], "hand": [[0, -3, 0, 3], [4, 3, 0, 6]]},
      "bones": [["elbow", "hand", 1, 0]]
    }
  },
  "animations": {"wave": {"frames": 8, "duration_ms": 90, "events": {"4": ["reach"]}}},
  "sockets": {"grip": "hand"}
}}]}
```

Use 1, 4 or 8 directions. Each animation can override specific tracks in
`rig.joints`. Here event keys count from the start of each clip. For a
fixed footprint set `collision` alongside `sockets`.

For the CLI, save the `arguments` object with an extra
`"op": "voxel_character"` field in `INPUT.json`. Run
`atelier voxel INPUT.json --out OUTPUT.json` to generate a directional
editing pass, then `atelier pack OUTPUT.json --out game/hero --trim --extrude 1`
for transparent PNG pages and a JSON index. Use `atelier build` for a project
manifest. See `docs/voxel.md` for the character format.

Check the feet across turns and the hand position as each clip plays.
Align the trimmed frame using its offset and the original pivot.
Socket coordinates use the original canvas.
