# Getting started

[README](../README.md) · [Running Atelier](running.md) · [Atelier-VL & A-DSL](atelier-vl.md) · [Development](development.md)

[Install the native CLI](../README.md#install) for these examples. With just a browser, [open Remix studio](https://marmikshah.github.io/atelier/remix.html), choose a piece, change its colours or timing and download the GIF and recipe. Save before changing pieces. Browser edits live in the current tab.

[Desktop preview](images/remix-desktop.png) · [Phone preview](images/remix-phone.png)

## Your first sprite

In an empty directory, run these commands with Atelier 0.4.0 or later.

```sh
atelier init
atelier demo torch --palette blue-fire
atelier list
atelier preview torch --out first-frame.png
atelier export torch torch.aseprite
atelier doctor
```

Open `torch.gif`. The demo also created `torch.recipe` and a layered document named `torch`. The PNG is its first frame at native resolution. The Aseprite file keeps the layers. The CLI refuses to replace an existing file with these shortcuts. Give a second demo a fresh filename with `--out second.gif`.

`atelier init` selects a store in `./.atelier` unless you have set `ATELIER_HOME` or passed `--home DIR`. Skip initialization to use the default store in your home directory. Use an exact name, full document ID or unique ID prefix with `preview` and `export`. If names repeat, choose an ID from `atelier list`.

## Watch an edit

```sh
atelier preview torch --watch
```

Open the printed address on this computer. Keep that link private. The viewer shows one document and provides read-only playback, frame selection, layers, palette and recent edits. Edit the same document from a second terminal or a connected agent. **Previous edit** switches to the previous snapshot the viewer received. Press Ctrl+C in the first terminal to stop. Live previews support up to 256 frames and 4,194,304 pixels across all frames.

## Make a variation

Open `torch.recipe` in a text editor. In the last line change `#64E0FF` to `#FF99DD`, save and run the following command. A replay always creates a fresh document.

```sh
atelier replay torch.recipe --export pink.gif
```

The short report includes its new ID. Add `--json` for scripts, `--verbose` for each operation or use `atelier replay torch.recipe --show` for an annotated walkthrough without saving another copy. To open a browser remix, replay the downloaded file in the same way.

## Start from scratch

```sh
atelier new hero --size 32
atelier list
```

Use the returned ID with low-level tools. Here is a small spark for the first frame. Replace `YOUR_ID` with the document ID. The shell quoting below works in Bash and Zsh.

```sh
atelier call doc_paint_grid '{"doc_id":"YOUR_ID","layer":0,"frame":0,"x":13,"y":13,"legend":{"y":"#ffd250"},"rows":["..y..","..y..","yyyyy","..y..","..y.."]}'
atelier export hero hero.png
```

To animate a spark in one pass, use the [four-frame example](running.md#apply-an-editing-pass). To save a whole project, use `atelier export hero hero.atelierpack`. To save the sequence of editing instructions, use `atelier export hero hero.recipe`.

## How documents fit together

- A **document** contains the canvas, layers, and animation timeline.
- A **layer** holds a part of the artwork, such as a body or a moving limb.
- A **frame** is one step in the animation.
- A **cel** holds the pixels at one layer/frame intersection.

Layer and frame indices start at zero. Use `doc_info` to inspect layers, frames, and font metadata, and
`atelier library` to find stored document IDs.

A typical workflow is create → draw → inspect → adjust → export. Use
`doc_layer` to separate parts, `doc_frame` to animate, and `doc_export` for
spritesheets (+JSON or Godot `.tres`), GIFs, APNGs, layered `.aseprite` files, or fonts. Use `doc_look` for a PNG preview.

## Use artwork in a game

With Atelier 0.5.0 or later, open an empty folder and run the following commands.

```sh
atelier init --template godot
atelier build
```

Open `generated/coin.tres` in Godot or inspect `generated/items.json` and its PNG page. The [game asset guide](assets.md) covers the project manifest, texture packing and import commands.

## Find tools and arguments

```sh
atelier tools
atelier tools --markdown
atelier tools --schema doc_paint_grid
```
