# Sonem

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
- **AI-first access**: the `sonem` CLI prints compact one-line rows, a map of
  the catalog and graph-style hub nodes; `sonem export` writes plain
  `MAP.md`, `sounds.tsv` and linked `hubs/*.md`. See [AI_GUIDE.md](AI_GUIDE.md).
- **Remote control**: `sonem app ...` drives the open window over a local port.
- **Drag out** any row into Premiere, a DAW or Explorer with a small native
  drag image (shell-composited: no lag or wobble).

## Use

```
SonemApp.exe                         desktop app (drop folders on it, or "+ Add folders")
sonem add "D:\SFX" "E:\Music Libs" add libraries
sonem index                        scan + analyse (Ctrl+C safe, resumes)
sonem enrich --model qwen3.5:9b-128k   optional one-time AI descriptions
sonem doctor                       health check; `sonem unreadable` lists bad files
sonem find rustle cloth type:sfx dur:<3
sonem find type:tonal_sfx key:F#
sonem find inst:hi-hat is:loop bpm:118..126
sonem node 123 | sonem similar 123 | sonem map | sonem export
sonem app search "whoosh -reverse" | sonem app select 123 | sonem app state
```

## Loading that a bad file cannot stop

Loading runs in stages (`crates/sonem-core/src/index/`): `scan` finds and
labels files, `pool` measures them in separate worker processes, `store` saves
results every second or two.

- A file that hangs is given up after 90 s (`SONEM_FILE_TIMEOUT`); one that
  crashes the decoder only takes its own worker down. Both are listed by
  `sonem unreadable`, and `sonem index --retry` tries them again.
- Pause, crash or power cut: the next run continues where it stopped.
- Offline drives and unreadable folders never delete catalog records.
- Workers run at below-normal priority and leave two cores free.
- Panics are written to `Data\crash.log`.

Data lives in `Data\` beside the executables (`SONEM_DATA` overrides), so the
app and the CLI share one catalog. Source files are only read, never changed.

## Build

Rust stable, GNU toolchain (pinned in `rust-toolchain.toml`) with MinGW GCC
on PATH:

```
cargo build --release
cargo test --workspace             # includes the broken-file tests
python -I tests/make_fixtures.py <dir>   # synthetic test library
```

Crates: `sonem-core` (index, analysis, query, graph, enrich), `sonem-cli`
(`sonem.exe`), `sonem-app` (`SonemApp.exe`, egui).
