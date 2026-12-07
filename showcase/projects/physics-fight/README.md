# Physics Fight

In [Ember vs Frost](fight.gif), two fighters duel in a 128 × 72 pixel arena. Opus 5.5 combined a physics simulation with Atelier's drawing tools. The [duel recipe](duel.recipe) records all 7,896 editing calls.

![Two pixel-art fighters facing each other in the arena](poster.png)

From the repository root, rebuild the animation and compare it with the published GIF.

```sh
cargo build --release --locked -p atelier
ATELIER_LOG=warn target/release/atelier replay showcase/projects/physics-fight/duel.recipe \
  --home target/duel-store --export target/duel.gif --scale 4 > target/duel.log
cmp target/duel.gif showcase/projects/physics-fight/fight.gif
```

The editable document stays in `target/duel-store`. Run `target/release/atelier library --home target/duel-store` to find its ID.
