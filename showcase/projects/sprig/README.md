# Sprig

![Sprig walking on a landing pad above a city at twilight](rooftop.gif)

One voxel draw call animates the robot in [rooftop.json](rooftop.json). Six key poses describe the arms and legs through one stride. Atelier fills in the movement between them and turns the camera once over six strides. The skyline and shadow live on a separate layer. Hide that layer to export a transparent sprite.

## Play the game

[![Sprig between the camper and the shrine](delivery-desktop.png)](delivery-mobile.png)

[Install the optional voxel build](../../../docs/voxel.md#install-only-for-projects-that-use-it) to run this project. The default Atelier binary leaves out the voxel operation and the Sprig demo.

The [character](character.json) includes idle, walk, run, jump, attack and damage clips. Three sockets follow the head and hands. For each action, Atelier renders eight directions and stores the foot collision box and event timings. To edit the pose generator, change [character.py](character.py) and regenerate with `python3 character.py > character.json` inside this directory.

Run `atelier build` here, then `python3 -m http.server 8000 --bind 127.0.0.1` and open [Starlight delivery](http://127.0.0.1:8000/delivery.html). The [game](delivery.mjs) uses the same packed art the [manifest](atelier.toml) produces for an engine. See [the guide](../../../docs/voxel.md#use-the-gameplay-data) for the coordinate system and export details.

## Run the demo

From the repository root, build the CLI and run the demo with fresh output paths.

```sh
cargo build --locked -p atelier --features voxel
target/debug/atelier demo sprig --home target/sprig-store --out target/sprig.gif
cmp target/sprig.gif showcase/projects/sprig/rooftop.gif
```

Edit `target/sprig.recipe`, then rebuild with `target/debug/atelier replay target/sprig.recipe --export target/remix.gif --scale 2 --home target/sprig-store`. The demo exports at 2×. The recipe holds the original 224 × 144 pixels.

## Animate a joint

This small `doc_draw` example swings a hand on a 32 × 32 canvas. Create eight blank frames and set a palette first. The arm connects the elbow to the hand. Move the second hand key to change the reach.

```text
new 32 32 wave
pal set #db4735 #ff7b32 #ffe485 #104464 #23d2b6 #9dffdc
frame add count=7 duration_ms=100
draw L0 F0..7 voxel x=16 y=26 size=2 angle_deg=0 colors=[0,1,2,3,4,5] boxes=[[-1,-1,0,2,2,2,1,"hand"]] rig={"period":8,"joints":{"elbow":[[0,0,0,2]],"hand":[[0,-4,0,6],[4,4,0,8]]},"bones":[["elbow","hand",2,0]]}
```

Save the four lines as `wave.adsl` and run `target/debug/atelier replay wave.adsl --export target/wave.gif --home target/sprig-store`.

- **Joints.** Each named track contains increasing integer `[frame,x,y,z]` keys. A single key fixes the joint. Atelier interpolates positions in model space before projection. It holds the first and last positions outside the keyed interval. With `rig.period`, it interpolates across the loop seam. Both clocks start at document frame 0.
- **Attachments.** Append a joint name to a box to make its coordinates offsets from that joint. The box follows the joint and keeps its orientation. For a moving arm or leg, use `[fromJoint,toJoint,width,material]` in `rig.bones`. Bones stretch between the positions you supply. Key the elbow or knee to specify how it bends.
- **Limits.** Use up to 128 joints and 4,096 keys total. Joint names must be nonblank and at most 64 bytes. Use frame indices 0–4,095 and keep them below the loop period when looping. A single call can draw up to 512 boxes per frame including the cubes used to connect bones. Supply `boxes=[]` for bones alone.

## Choose a direction

In [rooftop.json](rooftop.json), remove the outer `"period": 72` and set `angle_deg` to 0 for the front, 90 for a profile or 180 for the back. Leave `rig.period` at 12 to keep the walk. The optional [walk.py](walk.py) helper selects one stride and sets the camera for you.

```sh
python3 showcase/projects/sprig/walk.py --angle 90 | target/debug/atelier apply --stdin --home target/profile-store
target/debug/atelier export sprig target/profile.gif --home target/profile-store
```

## Turn a rigid model

![Sprig rotates to reveal a battery pack](sprig.gif)

The [original turntable](sprig.json) renders a rigid robot from 36 angles on a 128 × 128 canvas. Rebuild it with a fresh store.

```sh
target/debug/atelier apply showcase/projects/sprig/sprig.json --home target/turntable-store
target/debug/atelier export Sprig target/turntable.gif --home target/turntable-store
cmp target/turntable.gif showcase/projects/sprig/sprig.gif
```

## Try a smaller model

Save these four lines as `turn.adsl` and run `target/debug/atelier replay turn.adsl --export target/turn.gif --home target/sprig-store`.

```text
new 32 32 turn
pal set #db4735 #ff7b32 #ffe485 #104464 #23d2b6 #9dffdc
frame add count=7 duration_ms=100
draw L0 F0..7 voxel x=16 y=22 size=2 angle_deg=0 period=8 colors=[0,1,2,3,4,5] boxes=[[-4,-3,0,8,6,6,0],[-2,3,2,4,1,2,1]]
```

The first box is an orange block. The second is a teal panel on the front. At frame 4 the panel is hidden behind the block. Change its Y coordinate from `3` to `-4` to put it on the back.

- **Model.** Each entry in `boxes` is `[x,y,z,width,depth,height,material]`. Start at the minimum corner and extend along the positive axes. At 0°, X points right, Y points towards the viewer and Z points up. Use integer coordinates from −256 to 256 and dimensions from 1 to 256. A call accepts up to 512 boxes, subject to a projected area limit.
- **Colour.** Group the flat `colors` list into triples for the X sides, Y sides and top, in that order. Material 0 uses the first triple. Palette indices, hex and RGB(A) work. Use opaque colours for solid surfaces. Only the nearest surface composites over the cel. For faces at the same depth, the last box wins.
- **Placement.** Screen coordinates `x` and `y` place the model origin. `size` sets pixels per unit from 1 to 64 and defaults to 1. Centre the model around X = Y = 0 so it spins in place. Keep all parts that need to hide each other in one call.
- **Motion.** Omit `period` for a fixed view at `angle_deg` (default 45°). Otherwise the angle advances by 360° per `period` frames, measured from document frame 0. For a partial turn, omit `period` and use `"repeat":{"count":5,"step":{"frame":1,"angle_deg":15}}` on a single-frame `doc_draw` edit in a JSON pass. Starting at 0° gives five views through 60°.

The source holds the 3D boxes. Each rendered cel is ordinary pixel art, so you can add an outline, paint highlights or export a sprite sheet. Edit the boxes in the source and rebuild to change the model.
