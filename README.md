# Sona 2.0

Sound library browser and indexer for film, game and music work, written
entirely in Rust. Add every library at once, let it index (resumable), then
search and filter across all of them, or let an AI do it.

- **One catalog for all libraries.** Folder and file names become canonical
  tags (hh / hat / HiHat -> `hi-hat`, steps / walk -> `footsteps`), mapped to
  UCS-style categories and to a type: music, SFX, tonal SFX, ambience, voice.
- **Audio analysis** (Sononym-style): pitch/note (YIN), key (chroma +
  Krumhansl), BPM (onset autocorrelation, snapped to loop length), loopability,
  tonal vs noisy, brightness, attack, onset rate (pacing), loudness, and a
  feature vector for **similar sounds** by spectrum / timbre / pitch / envelope.
- **Local AI, one time only.** Optionally a local Ollama model writes a short
  description and tags per sound during indexing. Results are stored in the
  catalog; nothing runs afterwards.
- **Filters that stack**: type, category, instrument, kind (loop / one-shot),
  key, BPM range, length, tonal / noisy, library, folder, tags, favourites,
  each with live counts.
- **AI-first access**: the `sona` CLI prints compact one-line rows, a map of
  the catalog and graph-style hub nodes; `sona export` writes plain
  `MAP.md`, `sounds.tsv` and linked `hubs/*.md`. See [AI_GUIDE.md](AI_GUIDE.md).
- **Remote control**: `sona app ...` drives the open window over a local port.
- **Drag out** any row into Premiere, a DAW or Explorer with a small native
  drag image (shell-composited: no lag or wobble).

## Use

```
Sona2.exe                         desktop app (drop folders on it, or "+ Add folders")
sona add "D:\SFX" "E:\Music Libs" add libraries
sona index                        scan + analyse (Ctrl+C safe, resumes)
sona enrich --model qwen3.5:9b-128k   optional one-time AI descriptions
sona find rustle cloth type:sfx dur:<3
sona find type:tonal_sfx key:F#
sona find inst:hi-hat is:loop bpm:118..126
sona node 123 | sona similar 123 | sona map | sona export
sona app search "whoosh -reverse" | sona app select 123 | sona app state
```

Data lives in `Data\` beside the executables (`SONA_DATA` overrides), so the
app and the CLI share one catalog. Source files are only read, never changed.

## Build

Rust stable, GNU toolchain (pinned in `rust-toolchain.toml`) with MinGW GCC
on PATH:

```
cargo build --release
cargo test -p sona-core
python -I tests/make_fixtures.py <dir>   # synthetic test library
```

Crates: `sona-core` (index, analysis, query, graph, enrich), `sona-cli`
(`sona.exe`), `sona-app` (`Sona2.exe`, egui).
