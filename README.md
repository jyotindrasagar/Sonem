<img src="assets/sonem-256.png" width="112" alt="Sonem logo">

# Sonem

Sound library browser and indexer for film, game and music work, written
entirely in Rust. Add every library at once, let it index (resumable), then
search and filter across all of them, or let an AI do it.

## Download

From the [releases page](https://github.com/jyotindrasagar/Sona-0wO/releases):

| System | File | How |
|---|---|---|
| Windows 10/11 | `Sonem-Setup.exe` | Run it. No admin rights needed. Windows may warn about an unknown publisher: choose More info, Run anyway. |
| macOS 11 or newer | `Sonem-macos.zip` | Unpack, move Sonem to Applications, open it. The first time, allow it under System Settings, Privacy & Security, Open Anyway. |
| Linux (x86_64) | `Sonem-linux-x86_64.tar.gz` | Unpack and run `./install.sh`. |

To remove it on Linux, delete `~/.local/lib/sonem`, `~/.local/bin/sonem` and
`~/.local/share/applications/sonem.desktop`; the catalog is `~/.local/share/sonem`.

Sonem updates itself on all three. The newest release may be for Windows only;
[PLATFORMS.md](PLATFORMS.md) says which version macOS and Linux are at.

- **One catalog for all libraries.** Folder and file names become canonical
  tags (hh / hat / HiHat -> `hi-hat`, steps / walk -> `footsteps`), mapped to
  UCS-style categories and to a type: music, SFX, tonal SFX, ambience, voice.
- **Audio analysis** (Sononym-style): pitch/note (YIN), key (chroma +
  Krumhansl), BPM (onset autocorrelation, snapped to loop length), loopability,
  tonal vs noisy, brightness, attack, onset rate (pacing), loudness, and a
  feature vector for **similar sounds** by tone / tune / tempo / length / loudness.
- **Local AI, one time only.** Optionally a local AI app (Ollama, LM Studio, Jan, GPT4All,
  KoboldCpp, llama.cpp or any OpenAI-style address) writes a short
  description and tags per sound during indexing. Results are stored in the
  catalog; nothing runs afterwards.
- **Filters that stack**: type, category, instrument, kind (loop / one-shot),
  key, BPM range, length, tonal / noisy, library, folder, tags, favourites,
  each with live counts.
- **AI-first access**: the `sonem` CLI prints compact one-line rows, a map of
  the catalog and graph-style hub nodes; `sonem export` writes plain
  `MAP.md`, `sounds.tsv` and linked `hubs/*.md`. See [AI_GUIDE.md](AI_GUIDE.md).
- **Remote control**: `sonem app ...` drives the open window over a local port.
- **Take only the part you need**: drag across the big waveform to select it,
  then drag the selection into your editor. WAV parts are exact copies of the
  samples; other formats are decoded once and never compressed again. Used
  parts are kept in `Music/Sonem Clips` (Settings, Playback).
- **Your own shortcuts**: change any of them in Settings, Shortcuts, and export
  or import them as a JSON file.
- **Drag out** any row into Premiere, a DAW or Explorer with a small native
  drag image (shell-composited: no lag or wobble).

## Use

```
SonemApp.exe                         desktop app (drop folders on it, or "+ Add folders")
sonem add "D:\SFX" "E:\Music Libs" add libraries
sonem index                        scan + analyse (Ctrl+C safe, resumes)
sonem ai                              local AI apps found on this PC
sonem enrich --model qwen3.5:4b         optional one-time AI descriptions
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

Data lives in `Data\` beside the programs on Windows, `~/Library/Application
Support/Sonem` on macOS and `~/.local/share/sonem` on Linux (`SONEM_DATA` overrides), so the
app and the CLI share one catalog. Source files are only read, never changed.

## Build

Rust stable and a C compiler: MinGW GCC with the GNU toolchain on Windows
(`stable-x86_64-pc-windows-gnu`; the MSVC one works too, without the program
icon), Xcode's command-line tools on macOS, and on Debian/Ubuntu
`build-essential pkg-config libasound2-dev`. Then:

```
cargo build --release
cargo test --workspace             # includes the broken-file tests
python -I tests/make_fixtures.py <dir>   # synthetic test library
```

Crates: `sonem-core` (index, analysis, query, graph, enrich), `sonem-cli`
(`sonem.exe`), `sonem-app` (`SonemApp.exe`, egui).

Want to change or add something? See [CONTRIBUTING.md](CONTRIBUTING.md).

## Contact and license

Questions, ideas or a problem: hello@dieablo.com, or open an issue.

MIT license, see [LICENSE](LICENSE): use it, change it and share it, as long as
the copyright notice stays in.
