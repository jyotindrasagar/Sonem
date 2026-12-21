# Sona 2.0 — guide for AI agents

Sona indexes the user's sound libraries (music, SFX, tonal SFX, ambience,
voice) into one catalog. Use the `sona` CLI or the exported plain files.
Both are read-only lookups: no model runs, results come back in milliseconds.

## Fastest path
1. `sona map` once per session: libraries, types, categories, instruments,
   keys, pitched notes, tempo bands and top tags, each with counts.
2. `sona find <query> --limit 20` to get candidates (one line each).
3. `sona node <id>` for a full card: audio facts, tags with their source,
   variations (other takes of the same sound), similar sounds.
4. `sona path <id>...` for absolute paths to hand to an editor/DAW.

## Result line format
`#id name.ext | type/CATEGORY/instrument kind | duration | key X | note X | NNbpm | tags | library:folder`
Fields that are unknown are left out.

## Query language
Free words are matched with synonyms (hh/hat/hihat -> hi-hat,
steps/walk -> footsteps, swoosh -> whoosh) against name, folder, tags,
category and descriptions, ranked by relevance. Filters (AND-combined):

| filter | meaning | examples |
|---|---|---|
| `type:` | music, sfx, tonal_sfx, ambience, voice | `type:tonal_sfx` |
| `cat:` | category (UCS-style / musical) | `cat:footsteps`, `cat:"user interface"` |
| `inst:` | instrument / drum | `inst:hi-hat`, `inst:pad` |
| `tag:` | exact tag | `tag:dark`, `tag:rustle` |
| `key:` | musical key; bare root also matches pitched SFX | `key:F#`, `key:Gbm`, `key:"C major"` |
| `note:` | dominant pitch (class or with octave) | `note:F#`, `note:A3` |
| `bpm:` | tempo, exact (+/-2) or range | `bpm:128`, `bpm:118..126` |
| `dur:` | seconds | `dur:<2`, `dur:5..30`, `dur:>60` |
| `is:` | loop, oneshot, full, stem, ambience, tonal, noisy, fav | `is:loop is:tonal` |
| `lib:` / `folder:` | library name or id / folder prefix | `lib:"Boom"` `folder:Foley/Cloth` |
| `-word` | exclude | `-indoor` |

## Hubs (graph nodes)
`sona node tag:rustle`, `cat:FOOTSTEPS`, `inst:kick`, `key:F#`, `note:F#`,
`type:tonal_sfx`, `lib:<name>`, `folder:<path>` print the count, the
breakdown by type/category/instrument/key/library, related tags, folders and
a sample of sounds. Walk hub -> sound -> similar/variations -> hub.

## Similar sounds
`sona similar <id> --k 15 [--aspect pitch|spectrum|timbre|amplitude] [--same-type]`
ranks by measured audio (spectrum, timbre, pitch, envelope), like Sononym.

## Without the CLI
`sona export` writes `Data/ai-index/`: `MAP.md`, `sounds.tsv` (one row per
sound, grep it) and `hubs/*.md` notes linked with [[wikilinks]].

## Confidence
Tags carry a source: `name`/`path` (from the file and folders), `meta`
(embedded), `audio` (measured), `ai` (local LLM), `user`. Names and user
tags are most reliable; `audio` drum guesses (kick/snare/hi-hat) on
unlabelled hits are hints. BPM and key from file names are exact; detected
ones carry a confidence in `sona node`.

## Driving the open app
When the user has Sona2.exe open, `sona app <command>` controls that window
through a local port (127.0.0.1:47820, `SONA_PORT` to change). Every
command replies with what the window now shows (query, filters, result rows,
selection, playback), so no screen reading is needed:
`sona app search "rustle type:sfx"`, `sona app select 123` (auditions it),
`sona app next`, `sona app similar`, `sona app stop`, `sona app state`,
`sona app add "D:\SFX\NewPack"`, `sona app help`.
`sona app update` checks GitHub for a new version; `sona app update now`
installs a downloaded one and restarts the window. `sona update` updates
from the command line.
