# The Saffron Line

A train crosses a stone viaduct at sunset. The 144 × 88 pixel scene uses nine layers and 48 frames. The [editing pass](the-saffron-line.json) builds the landscape, train, and reflection. The [animation](the-saffron-line.gif) and [contact sheet](contact-sheet.png) show the expected result.

![The train crossing the viaduct at sunset](poster.png)

## Rebuild the scene

Run these commands from the repository root with the checkout's CLI. They keep the new document in a separate store and the outputs under `target/`.

```sh
cargo build --locked -p atelier
target/debug/atelier apply showcase/projects/the-saffron-line/the-saffron-line.json \
  --home target/saffron-store --image-out target/saffron-frames.png
cmp target/saffron-frames.png showcase/projects/the-saffron-line/contact-sheet.png
```

The pass reports 235 edits and the new document ID. Use that ID with `atelier call doc_info` or export an animation with `doc_export` at scale 4.

## Open the saved document

The [portable archive](the-saffron-line.atelierpack) contains the editable scene. To open it in a separate store, run the following from the repository root.

```sh
target/debug/atelier library unpack showcase/projects/the-saffron-line/the-saffron-line.atelierpack \
  --home target/saffron-archive
target/debug/atelier library --home target/saffron-archive
```
