# Contributing to Atelier

Atelier welcomes bug reports, questions, and pull requests through [GitHub Issues](https://github.com/marmikshah/atelier/issues) and Pull Requests. Bug fixes, client integrations, agent skills, documentation improvements, tests, standalone showcase projects, and recorded model runs are ready to submit directly; for larger architectural or document-format changes, open an issue first to align on the design. For a bug, include the commit or installed version, your operating system, the command or recipe, and what you expected to see. Use the [private reporting channel](.github/SECURITY.md) for security issues.

## Share a piece or an idea

Try the **six-colour challenge**. Pick a [gallery animation](https://marmikshah.github.io/atelier/remix.html), give it a different mood using at most six colours and post the GIF in [Show and tell](https://github.com/marmikshah/atelier/discussions/categories/show-and-tell). Link the original piece and include the palette or recipe so others can try it. Share only artwork you have permission to publish. No code changes are required.

Ask a [question](https://github.com/marmikshah/atelier/discussions/categories/q-a) or suggest an [idea](https://github.com/marmikshah/atelier/discussions/categories/ideas). It helps to include the task you wanted to finish and the first step that got in your way.

## Start with one change

Clone the repository and create a branch from the latest `master`. Pick the setup for the part you plan to change. You can run the editor and reproduce existing artwork locally without an agent account.

| Change | First command from the repository root | What to check |
| --- | --- | --- |
| Rust editor or CLI | `cargo build --locked -p atelier` | For a drawing change, run `cargo test --locked -p atelier-core`. Use `tools/check.sh` for the full workspace. |
| Website or guides | `npm ci --prefix site` | Run `npm --prefix site run dev`, then `npm --prefix site run check` and `npm --prefix site run build`. |
| Recorded model runs | `cargo build --locked -p atelier` | Run `python3 tools/showcase.py verify` to compare the exported GIFs with the recorded originals. |
| Standalone artwork | Open the project under `showcase/projects/` | Follow its README to reproduce the export or open its source artwork. |

Good first changes include adding an example pass under `docs/examples/`, testing a missing CLI error case in `tools/tests/test_quickstart.py` or adding a palette preset to `site/src/pages/Remix.tsx`. If you update the gallery matrix, [regenerate the remix data](docs/development.md#update-the-remix-gallery).

The Rust toolchain is pinned in [rust-toolchain.toml](rust-toolchain.toml). The website uses Node.js 24 or newer and Python 3. The [development guide](docs/development.md) covers platform prerequisites, Python integration tests, container checks, and the release workflow.

## Find the code that owns the change

For example, a change to `doc_paint_grid` can affect four places. Start where the behavior belongs.

1. [Core drawing](crates/atelier-core/src/document/draw.rs) converts the character grid and legend into pixels in a cel.
2. [Studio](crates/atelier-studio/src/lib.rs) opens the document, resolves palette entries, and records the changed pixels. Its [transaction code](crates/atelier-studio/src/transaction.rs) publishes the new document generation.
3. The [MCP parameters](crates/atelier-mcp/src/server/params.rs) and [drawing handler](crates/atelier-mcp/src/server/tools_draw.rs) define the public arguments and call Studio. [Mutation dispatch](crates/atelier-mcp/src/server/mutation.rs) handles revision checks and journal entries.
4. The [CLI](crates/atelier/src/call.rs) calls the same dispatcher as MCP. Exercise the change through `target/debug/atelier call` to see the result a user receives.

Pixel behavior belongs in core, persistence belongs in Studio, and client-specific argument or output handling belongs at the interface. For an example of shared CLI behavior, [skills.rs](crates/atelier/src/skills.rs) maps each client to the directory used by skill installation, `connect`, and `uninstall`.

## Prepare a change for review

Describe what a user or contributor can do after the change. Include the commands you ran and a small example that exercises the affected entry point. For a visual change, show the site at desktop and phone widths. For a stored-document or rendering change, check an existing document or replay as well as a newly created one.

Use a temporary store such as `target/try-atelier` for examples. Keep generated output there. The [showcase guide](showcase/README.md) explains where a reproducible artwork or a measured benchmark run belongs.
