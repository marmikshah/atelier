# Engine comparison fixture

The original finch and star use the same index across engine tests. From the repository root run the following commands to regenerate and compare in scratch space.

~~~sh
cargo build --locked -p atelier
target/debug/atelier pack integrations/fixtures/src --out target/birds/birds --max-size 18 --trim --deduplicate --padding 1 --extrude 1
for file in birds.json birds-0.png birds-1.png; do cmp "target/birds/$file" "integrations/fixtures/$file"; done
~~~

The 12×10 finch faces right. Frame 0 starts at (2,3) and lasts 100 ms. Frame 1 uses a different page for 80 ms. Frame 2 reuses the first rectangle at (2,1) for 160 ms. Frame 3 is blank for 40 ms. Blink includes all four. Glide loops 0,1,2,1. Rewind loops 2,1,0. Hover holds frame 1. The 5×5 star has no tags. Its zero-duration source frame plays for 1 ms in the atlas.
