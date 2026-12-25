# Visual regression benchmarks

Compare each sprite with a fixed reference at native resolution. From the repository root, build the CLI and choose a new output directory.

```sh
cargo build --locked -p atelier
python3 tools/visual_bench.py --out target/visual-bench
```

Open `target/visual-bench/index.html` offline. Both animations run on a shared clock. The shorter clip holds its last pose until both restart together. Pause, scrub or choose a named clip. The menu numbers repeated names in source order. A still comparison below the player highlights changed pixels in pink. The benchmark measures fidelity to a reference. Use the player to judge whether an intentional change improves the art.

In this example a deliberate palette edit changed 17 pixels across three frames of the finch animation.

![The reference finch has a blue wing. The candidate has a purple wing. Pink pixels in the difference mask mark the edit.](palette-change.png)

## Read a result

- **Exit 0** means every case matched.
- **Exit 1** means at least one case changed. Even a one-millisecond delay change or a reversed clip fails the check with zero changed pixels.
- **Exit 2** means an input, tool or report error. A failed case leaves later comparisons running. An invalid suite or existing output directory stops the run before rendering.

`report.json` contains totals and a version 1 [Atelier comparison](../../docs/assets.md#compare-two-renders) for each completed case. The runner uses `atelier diff --playback` to check RGBA pixels, dimensions, frame counts, timing, named clips and game metadata. Frame counts use the longer side of each pair. A changed pixel counts once per affected frame. Inspect `changes` for bounds, missing frames and durations. Clip changes appear in `tag_changes`. When `images_dir` is present, its filenames come from the comparison and include up to eight affected frames within the CLI's output budget. The HTML embeds the first available pixel difference and caps preview data at 32 MiB.

## Cases and references

[The default suite](suite.json) covers a spinning coin, a bird with variable timing and reverse and ping-pong clips, a repeated grid from a JSON pass, and a layered torch animation from the showcase. CI includes the optional [motion suite](motion.json) and uploads the **visual-bench** artifact for seven days. Run both locally with the motion build.

```sh
cargo build --locked -p atelier --features motion
python3 tools/visual_bench.py --binary target/debug/atelier --suite tools/visuals/suite.json tools/visuals/motion.json --out target/visual-motion
```

Each suite is a nonempty JSON list. Paths resolve relative to the suite file. Give each case a unique name. Supply up to 24 cases in one run with inputs up to 32 MiB each. Use `--suite path/to/suite.json` to compare your own assets.

```json
[
  {
    "name": "Landing",
    "reference": "approved/landing.aseprite",
    "candidate": "next/landing.adsl"
  }
]
```

To compare two implementations, run each with `--binary` against the same references in separate output directories. Review any changed artwork before updating the references. The runner never rewrites them.

The bundled references were exported with Atelier 0.5.0. Replay the listed A-DSL or recipe into a fresh `ATELIER_HOME`, then use `atelier export NAME FILE.aseprite` to preserve animation tags. For the JSON cases, run `atelier apply` with the corresponding pass and export a native-size APNG. This POSIX shell example regenerates the bounce in `target/` from the motion build.

```sh
mkdir -p target
export ATELIER_HOME="$(mktemp -d target/visual-store.XXXXXX)"
id=$(target/debug/atelier apply docs/examples/motion.json | python3 -c 'import json,sys; print(json.load(sys.stdin)["doc_id"])')
target/debug/atelier call doc_export --stdin <<EOF
{"doc_id":"$id","op":"anim","format":"apng","scale":1,"out_path":"target/dew.apng"}
EOF
```
