# Running Atelier

[README](../README.md) · [Getting started](getting-started.md) · [Development](development.md)

## Choose an interface

| Interface | How to use it | Best for |
| --- | --- | --- |
| Docker (recommended) | `ghcr.io/marmikshah/atelier:latest` ([Container image](#container-image)) | Zero-dependency, isolated MCP or HTTP deployments across macOS, Linux, and Windows |
| CLI | `atelier call TOOL '<json>'` / `atelier apply pass.json` | Direct terminal scripting and batched editing passes |
| MCP over stdio | Have your client launch `atelier` (or Docker) | Clients that manage their own server process |
| MCP over HTTP | Run `atelier --http` (or `docker compose up -d`), connect to `http://127.0.0.1:8765/mcp` | Clients connecting to a running server |

All interfaces use the same tools and document format. CLI calls run in-process and
need no server. Running bare `atelier` in a terminal waits for MCP input; use
`atelier --help` for interactive command help.

For a stdio client, set its server command to `atelier` (or the absolute path to
the binary) and leave its arguments empty. Without `ATELIER_HOME`, the server
uses `./.atelier` in the directory the client starts it from, if one exists,
and `~/.atelier` otherwise. To pin one store whatever the working directory,
set `ATELIER_HOME` in the client's server environment to an absolute
directory. Client configuration formats vary; many accept this shape:

```json
{
  "mcpServers": {
    "atelier": {
      "command": "atelier",
      "env": { "ATELIER_HOME": "/absolute/path/to/your/art" }
    }
  }
}
```

## Apply an editing pass

The [example pass](examples/spark.json) creates four frames and paints a spark
one pixel farther right on each frame. From the repository root, run the following.

```sh
atelier apply docs/examples/spark.json \
  --home target/spark-store --image-out target/spark-frames.png
```

Atelier runs the pass in one local process. The command prints the new
`doc_id`, `applied: 6`, and `revision: 6`. Use `atelier apply --stdin` to
read the same JSON from standard input. MCP accepts the same object as the
arguments to `doc_apply`. Set `"preview": true` for one inline contact sheet.
For a filename that looks like an option, include its directory, as in
`--file ./--spark.json` or `--image-out ./--frames.png`.

To continue editing, put the returned `doc_id` at the top of the next pass.
Include `expected_revision` there when other clients may be editing. Atelier
checks it once before the first edit and advances the revision by the number
of concrete edits. Each pass accepts up to 256 expanded edits. The first
iteration uses the arguments as written. Each following iteration adds
`step` to the named integer fields. Negative increments work too.

The edits and their recipe entries commit together. An edit failure reports
the zero-based `op_index` and `iteration` and rolls back the pass. The recipe
contains the expanded edits and works with regular `atelier replay`. Keep checkpoints, reference files and export in separate calls.

To see the result immediately, add this top-level field next to `ops` in the example pass.

```json
"inspect": {"frame": 1, "compare": 0, "palette": true, "audit": "spacing"}
```

The result includes `inspection.grid`, a frame diff, palette counts and a spacing audit. Use `layer` to isolate a layer or `region: [x0, y0, x1, y1]` to crop the grid to at most 4,096 pixels. The other audit modes are `arc`, `timing` and `seam`. A failed inspection rolls back the pass. Combine it with `--image-out sheet.png` or MCP `"preview": true` to get the contact sheet in the same call.

### Preview a pass before saving

```sh
atelier apply docs/examples/spark.json --dry-run --image-out target/proposed.png
```

The preview runs every expanded edit and inspection, then discards the staged document. Use a fresh PNG path. MCP accepts `"dry_run": true` on `doc_apply`. Add `"preview": true` to request the inline contact sheet. Using `preview` alone still commits.

A successful dry run returns `committed: false`, the expanded count in `applied`, `affected_frames` and `base_revision`. A new document has a null base and no saved ID. Affected frames include changes to hidden cels and timing. A global change to layers, tags, font or palette counts the entire timeline.

For an existing document, include its `doc_id` in the pass. If the preview reports `base_revision` of 6, set `"expected_revision": 6` alongside `ops` and run `atelier apply edits.json` without dry run. An intervening edit returns `revision_conflict`. Preview the new base before retrying.

The Saffron Line uses repeats to move a train and its reflection across 48
frames. Rebuild it from the repository root and compare your contact sheet
with the [original artwork and editable inputs](../showcase/projects/the-saffron-line/README.md).

```sh
atelier apply showcase/projects/the-saffron-line/the-saffron-line.json \
  --home target/saffron-store --image-out target/saffron-frames.png
```

### Animate from keyframes

The optional `motion` feature adds `repeat.motion` to editing passes and a
fifth agent skill, `atelier-motion`. To try the [jumping berry](examples/motion.json)
without installing anything, run these commands from the repository root.

```sh
cargo build --locked -p atelier --features motion
./target/debug/atelier apply docs/examples/motion.json --home target/dew-store
./target/debug/atelier export dew target/dew.gif --home target/dew-store
./target/debug/atelier skills show motion
```

Start with the poses that define the action. In the example, three keys move
the berry through 16 frames. Its top edge starts at row 25, reaches row 11
on frame 8 and returns to row 25 on frame 13.

```json
{
  "count": 16,
  "step": {"frame": 1},
  "motion": {
    "y": {"keys": [[3, 25], [8, 11], [13, 25]], "gravity": [3, 8, 13]}
  }
}
```

This object goes under `repeat`. Each track supplies one top-level argument
as sorted `[iteration, absolute integer]` pairs. Iterations run from zero to
`count - 1` regardless of the starting frame. A smooth cubic curve fills the
gaps, including the last key back to the first. Equal endpoints hold still.
Atelier rounds to whole pixels after sampling and redraws the part each time.
Use `step`, `values` or `curves` for other arguments in the same edit.

- Use `gravity` for a jump. Supply the iteration numbers of three consecutive
  keys with equal takeoff and landing heights and a distinct apex halfway
  between them. A parabola replaces only that interval.
- Add `"spring": {}` to a trailing part such as the leaf crown. It follows
  the sampled curve and can lag or overshoot even at keys. Keep it off parts
  that must hit a mark. `stiffness` defaults to 0.35 and `damping` to 0.65.
  Both accept 0.01 through 1. Timing is measured in iterations, so use
  equal frame durations for uniform playback.

Check the loop with `--dry-run --image-out target/poses.png`. Add a key when
you see a specific problem, such as a foot lifting early. Keep the source
pass to adjust the motion. Exported recipes contain ordinary edits and
replay on the standard build.

To install from a checkout, run `cargo install --locked --path crates/atelier --features motion`.
Point your MCP client at that binary or use [agent setup](#agent-skills)
with it. The standard build omits the motion schema and guide.
If you installed skills on disk, switching back to a standard binary leaves
the previously installed `atelier-motion/SKILL.md` in the agent's skills
directory. Remove that guide when switching back. MCP prompts and resources
follow the running binary automatically.

### Compact MCP discovery

Run `atelier connect --compact claude codex` for Claude Code and Codex. For other clients,
start stdio with `atelier --compact`, add `"args": ["--compact"]` to a stdio
client registration, or run `atelier --http --compact`. The client receives
seven tools for editing, inspecting, and exporting. Call `tool_help` with
`{}` to list names or `{"name":"doc_paint_grid"}` to fetch one full input
schema. Use that tool's arguments inside `doc_apply` and supply the document
ID once per pass. Clients that need every tool in their picker can use the
default server configuration.

## Agent skills

`atelier connect` registers the MCP server across supported clients (`claude`,
`codex`, `cursor`, `gemini`, `claude-desktop`, `windsurf`, `zed`) and installs
bundled skills wherever supported. With no client names it connects every
detected client on `PATH` or in your home config directories.

The [native installer](../README.md#install) runs `atelier connect --if-missing`.
It adds missing servers, keeps existing `atelier` entries (including custom
paths, arguments, environment, HTTP transport and compact mode), and refreshes
bundled skills. Set `ATELIER_NO_CONNECT=1` to skip both steps. When installing
an older binary without `--if-missing`, the installer skips agent setup.

To **replace** a registration after moving the binary or changing modes, run
`atelier connect cursor` or `atelier connect --compact codex` for that client.
Review custom settings first. A bare `atelier connect` replaces registrations
for all detected clients.

The four default skills cover sprite creation, scene composition, art review,
and pixel-bitmap TrueType fonts (also served over MCP Prompts and
`atelier://skills/*` Resources):

```sh
atelier skills                        # list the bundled skills
atelier skills show font              # read a guide without installing it
atelier skills install --for codex
```

`--for` accepts `claude`, `codex`, `cursor`, `gemini`, or `all`. It writes the
bundled skills to the selected agent's user skill directory, replacing existing
copies. Use `--dir PATH` instead of `--for` to choose a custom destination.

## Document storage and recovery

Store selection follows this order:

1. `--home DIR` on commands that support it (including the getting-started commands, `apply`, `call`, `library` and `replay`).
2. The `ATELIER_HOME` environment variable.
3. `./.atelier`, if it exists in the current working directory.
4. `~/.atelier`.

`atelier init` creates the directory-local store. It does not override
`ATELIER_HOME`, and Atelier does not search parent directories for a store.
Documents use UUIDs; names are labels rather than identifiers.

```sh
atelier library
atelier library verify               # inspect saved data without changing it
atelier library pack <doc-id> --out sprite.atelierpack
atelier library unpack sprite.atelierpack
atelier replay sprite.recipe --home ./replay-store
```

Replace `<doc-id>` with a UUID from the library. Archives preserve UUIDs and
restore the saved revision when the UUID is new to the store. With
`--replace --yes`, the replacement gets a revision higher than both the saved
and live revisions. If the live revision is unreadable, unpack the archive
into an empty store.
Replays rebuild documents from recorded tool calls; use a separate store to
inspect a recipe without affecting your working library.

Tools never discard saved work. A call on an unsupported or corrupt document
returns an error and leaves its files unchanged. Use `library verify` to see
what is wrong, and copy the document's directory before changing anything.
A missing, empty or incomplete journal blocks edits. Restore the matching
recipe from backup. For a torn final line, `atelier replay <doc-id>` can
rebuild the complete steps into a new document for comparison.
`atelier library reset <doc-id>` replaces a damaged document with a blank one,
keeping any readable name and dimensions. It advances the revision under the
same UUID. If the revision is unreadable or exhausted, reset returns a new
UUID and retires the old one after the replacement is durable. Reset asks for
confirmation and leaves healthy documents alone.

A document saved in a format this build does not read is not damaged. Tools
say so, and `library reset` leaves it alone unless `--discard-unsupported` is
passed; open it with the Atelier version that wrote it instead.

## Recipes

Every document keeps a recipe, `doc.recipe`, beside its pixels: the calls
that changed it, one per line, exactly as the tools received them. `atelier
replay` rebuilds the document from that file alone.

```text
{"name":"doc_new","arguments":{"doc_id":"48080aae-72aa-4f03-94ec-70b69e2791b0","height":32,"name":"potion-flask","width":32}}
{"name":"doc_palette","arguments":{"colors":["#1a1630","#f0b07a","#5ad8f8"],"doc_id":"48080aae-72aa-4f03-94ec-70b69e2791b0","op":"set"}}
{"name":"doc_layer","arguments":{"doc_id":"48080aae-72aa-4f03-94ec-70b69e2791b0","index":0,"name":"glass back","op":"rename"}}
{"name":"doc_paint_grid","arguments":{"doc_id":"48080aae-72aa-4f03-94ec-70b69e2791b0","frame":0,"layer":0,"legend":{"C":"#5ad8f8","K":0},"rows":[".KKKKKK.","KCCCCCCK","KCCCCCCK",".KKKKKK."],"x":12,"y":2}}
```

- Each line is one MCP `tools/call`: the tool `name` and its `arguments`,
  as JSON. Argument keys are written in sorted order; nothing else is
  changed, abbreviated, or implied.
- Only calls that change the document are recorded. Reads, exports, and
  failed calls are not.
- Blank lines and lines that start with `#` are ignored, so a recipe can carry
  notes.

Each recipe depends on the behaviour of the tools it calls. When a fix changes what a tool draws, the recipes that depend on it
are re-recorded rather than edited; the showcase's CI job replays every recipe
and compares the result with the committed animation, so such a change cannot
slip through unnoticed.

To rebuild a downloaded gallery recipe and save its animation, run this in the
download directory. The command exports the document created by that replay,
including when the library already contains other art.
If writing the GIF fails after the rebuild succeeds, the error includes the
saved document ID.

```sh
atelier replay torch.recipe --export torch.gif --scale 2
```

`--scale` accepts integers from 1 to 16. Use `--scale 1` for native pixel
dimensions or omit the flag for the gallery's 4× default. To log every step,
add `--verbose`. For a machine-readable summary with `doc_id`, `steps` and
`export`, use `--json`.

To see what a recipe draws without saving anything, add `--show`. Each step is
printed with its layer name and the pixels it changed, in terminal colour:

```sh
atelier replay sprite.recipe --show | less -R
```

### Debug one operation

```sh
atelier replay docs/examples/coin.adsl --debug
atelier replay docs/examples/coin.adsl --step 5 --image-out target/step.png --json
atelier replay docs/examples/coin.adsl --step last --frame 2 --json
```

Both A-DSL and recipe files use **one-based operations** and **zero-based animation frames**. Blank lines, comments and the A-DSL ID header count toward the original line number only. The full file must parse. Each selection runs through the chosen operation in a temporary library, keeping only the previous and current document. Going back or jumping rebuilds that prefix. Nothing is published.

Use `n`, `b`, `j 5` and `q` to advance, go back, jump and quit. Shaded blocks and crosses mark the changed area. Large canvases are sampled to fit the terminal. The PNG always uses native size and needs a new path.

Version 1 JSON includes `step`, `steps`, `line`, `tool`, `op`, layer, frame, all frame durations, layers, palette and tags. The selected frame defaults to the operation's target or frame zero. `bounds` gives the visible difference from the same frame before that operation as `[x,y,width,height]`. Metadata edits can leave it null. Source errors return `ok: false`, `error` and the line or step when available.

## HTTP server and Linux daemon

Run a foreground server:

```sh
atelier --http                       # 127.0.0.1:8765, endpoint /mcp
```

For a background server on Linux with `systemd --user`:

```sh
atelier install --port 8765
atelier status
```

Use `atelier install --port 8765 --home /absolute/path/to/store` to select the
daemon's store explicitly. Without it, the daemon uses `ATELIER_HOME` or
`~/.atelier`, rather than the directory-local store. `atelier status` reports
daemon state and log locations. `atelier uninstall` stops and removes the
daemon as part of [removing Atelier](#uninstall).

HTTP binds to loopback by default. A non-loopback bind requires
`ATELIER_HTTP_TOKEN`; whenever it is set, clients must send
`Authorization: Bearer <token>`. See the [security policy](../.github/SECURITY.md)
for network and file-access boundaries.

| Environment variable | Purpose |
| --- | --- |
| `ATELIER_HOME` | Document store directory |
| `ATELIER_HTTP` | HTTP bind address; alternative to `--http` |
| `ATELIER_HTTP_TOKEN` | HTTP bearer token |
| `ATELIER_ALLOWED_HOSTS` | Comma-separated additional allowed Host headers |
| `ATELIER_IMPORT_ROOT` | HTTP root for relative reference-image paths |
| `ATELIER_EXPORT_ROOT` | HTTP root for relative output paths |
| `ATELIER_LOG` | Log filter, using `RUST_LOG` syntax |

HTTP external file access is disabled unless the corresponding roots are set.
CLI and stdio calls use normal local filesystem access.

## Uninstall

```sh
atelier uninstall                 # shows what will go, then asks
atelier uninstall --documents -y  # also remove saved Atelier artwork, without asking
```

The command removes everything Atelier placed on the machine: the MCP
server registrations in Claude Code and Codex, the Linux daemon and its unit
file, the skills that `atelier skills install` wrote for Claude Code, Codex,
and Cursor, the `PATH` line the installer added to your shell profile, and
the `atelier` binary itself. A binary
that `cargo install` placed is removed through `cargo uninstall`, so cargo's
record of it goes too. It prints the plan and waits for a typed `yes`
unless `--yes` is passed; without a terminal, `--yes` is required.

Pass `--documents` to remove recognized artwork under `ATELIER_HOME/documents`
or `~/.atelier/documents`. The command removes managed files from documents
and checkpoints and prunes empty directories. It preserves unrelated files,
unrecognized document directories and symbolic links. Without this flag the
document store is kept.

## Container image

Docker is the recommended way to run Atelier with zero host dependencies and
isolated filesystem access. MCP clients can launch the published
`ghcr.io/marmikshah/atelier:latest` image over stdio. Keep the volume mount, or
documents are lost when the container exits:

```json
{
  "mcpServers": {
    "atelier": {
      "command": "docker",
      "args": [
        "run", "-i", "--rm",
        "--mount", "type=volume,src=atelier-data,dst=/data",
        "ghcr.io/marmikshah/atelier:latest"
      ]
    }
  }
}
```

Files a tool writes with `out_path` stay inside the container unless you add
a bind mount for them. With no arguments the image serves stdio; pass
`--http 0.0.0.0:8765` and `ATELIER_HTTP_TOKEN` to serve HTTP instead.

## Docker Compose

From the repository root, set a token and build the local image:

```sh
export ATELIER_HTTP_TOKEN='replace-with-your-own-secret'
docker compose up -d --build
```

Connect to `http://127.0.0.1:8765/mcp` with that bearer token. Compose binds the
host port to localhost and stores documents in the `atelier-data` named volume.
`docker compose down` stops the service and retains that volume.

The [Compose file](../docker-compose.yml) documents platform selection and
optional mounts for HTTP imports and exports. To check a built image, run
`tools/container-smoke.sh atelier:local`; use `--help` for options.
