# Artwork and model runs

Open the [voxel gallery](voxel-gallery.html) in a browser to rotate four 3D pixel artworks offline. Drag a model to change the angle, or pause and step through the frames. Switch **Scene** off to save a transparent PNG. **Recipe** downloads the full animation as a JSON pass you can edit and run with `atelier apply`.

## Standalone projects

[The Saffron Line](projects/the-saffron-line/) is an editable 48-frame train animation. [Physics Fight](projects/physics-fight/) pairs a physics simulation with Atelier drawing tools. [Sprig](projects/sprig/) uses the same robot for a turntable and a walk cycle with animated joints. Each project has its own source and export instructions.

To add a project, create `showcase/projects/<name>/`. Include the preview, the editable inputs you can share, and a README that explains how the piece was made and which command reproduces it. Link the project here. A project can have any canvas size, timeline, or set of inputs.

## Model comparisons

Each model draws the same fixed briefs. A run records the model, brief, original counts, GIF, and recipe. The [model gallery](https://marmikshah.github.io/atelier/gallery.html) reads this collection.

| Path | Contents |
| --- | --- |
| [tasks/](tasks/) | The frozen text each model receives |
| [runs.json](runs.json) | Collection method, provenance, and one record per model and brief |
| [replays/](replays/) | The exact editing calls for each run |
| [gifs/](gifs/) | The expected bytes for each replay |

From the repository root, run `python3 tools/showcase.py validate` to check the manifest, task briefs, and artifact paths. To reproduce the GIFs, build the CLI with `cargo build --locked -p atelier`, then run `python3 tools/showcase.py verify`. CI performs the same byte comparison. The [development guide](../docs/development.md#understand-and-reproduce-the-showcase) covers replaying a single run or collecting a new one.
