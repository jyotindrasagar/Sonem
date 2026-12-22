# Changing or extending Sonem

## Without touching the code

Any program or script can drive Sonem, in any language:

- `sonem find|similar|node|facets ...` reads the catalog, one line per sound.
- `sonem app ...` controls the open window over `127.0.0.1:47820`: send one
  line, read the answer. `sonem app help` lists every command.
- `sonem export` writes the whole index as plain text files.

[AI_GUIDE.md](AI_GUIDE.md) has the search syntax. There is no plug-in system
inside the app yet; these are the stable ways in.

## In the code

| Where | What |
|---|---|
| `crates/sonem-core` | catalog, analysis, search, similarity, local AI apps, updater |
| `crates/sonem-cli` | the `sonem` command |
| `crates/sonem-app` | the window. `view.rs` draws it, `os.rs` holds everything that differs per system |

- Another AI app: add it to `APPS` in `sonem-core/src/ai.rs`.
- Another tag or category word: `sonem-core/src/taxonomy.rs`.
- Another command: `handle_cmd` in `sonem-app/src/main.rs`, and `HELP` in `control.rs`.

Build and test as in the [README](README.md#build), then open a pull request.
`cargo test --workspace` must pass. Work is done on Windows first; if a change
needs something on macOS or Linux, note it in [PLATFORMS.md](PLATFORMS.md).
