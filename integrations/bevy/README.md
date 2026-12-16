# Atelier for Bevy

This optional crate uses Bevy 0.19.1 in a separate Cargo workspace. The headless tests load the [two-page finch fixture](../fixtures/README.md) with a real AssetServer. The viewer additionally needs a window and a graphics device.

## From a clean checkout

Run these commands at the repository root. The example and tests use the checked-in pages. To compare a fresh pack, follow the fixture's byte comparison instructions.

```sh
cargo build --locked -p atelier
target/debug/atelier pack integrations/fixtures/src --out target/birds/birds --max-size 18 --trim --deduplicate --padding 1 --extrude 1
cargo test --locked --manifest-path integrations/bevy/Cargo.toml
cargo run --locked --manifest-path integrations/bevy/Cargo.toml --features viewer --example finch
```

## Use it in a game

Add `atelier-bevy` as a path dependency and register `AtelierPlugin` after `DefaultPlugins`. Put the JSON and its numbered PNGs together under `assets/art/`. Use a typed load so the loader can coexist with other JSON formats.

```rust
let handle: Handle<AtelierAtlas> = server.load("art/birds.json");
```

Keep the handle until the atlas is available in `Res<Assets<AtelierAtlas>>`. The [example](examples/finch.rs) handles load failures and spawns a looping clip.

```rust
let glide = atlas.play("finch", Some("glide"))?;
commands.spawn((glide, Transform::from_scale(Vec3::splat(8.0))));
```

Call `atlas.names()` for the sprite names. Use `None` to play the entire timeline. Unknown names and tags return errors. Page paths resolve relative to the index in the same asset source. Every page must decode at its declared size before the atlas is made available.

Playback uses the recorded milliseconds and skips complete loops on large time steps. Reverse tags start on the last frame. Ping-pong omits repeated endpoints. The plugin updates the Sprite rectangle, image and Anchor while leaving the entity's Transform free for game movement. The source canvas centre stays fixed as the trimmed rectangle moves. For a custom clock, keep the playback outside the ECS query and call `advance(Duration)` directly.
