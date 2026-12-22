# Windows, macOS and Linux

Windows leads: daily work and most releases are for Windows only. This file
keeps track of what macOS and Linux still need. When they are due, clear the
list below and release with `.\release.ps1 -Version X.Y.Z -Notes "..." -AllPlatforms`.
Each system updates itself from the newest release that has files for it.

| System | Version | Checked |
|---|---|---|
| Windows | 2.4.1 | on a real PC |
| macOS | 2.4.1 | starts and works on GitHub's build machine; not tried by a person |
| Linux | 2.4.1 | starts and works on GitHub's build machine; not tried by a person |

## Waiting for macOS and Linux

Nothing yet. Add a line for every Windows change that needs work there.

## Known differences

- Linux: dragging a sound out of the window does not work; the file is copied
  instead (needs `xclip` or `wl-copy`).
- macOS: the app has no Apple signature, so the first start must be allowed by hand.
- macOS and Linux: an access key for an AI app is stored unencrypted, readable
  only by your user. On Windows it is encrypted.
- Not tried by a person yet on macOS and Linux: sound output, drag-out (macOS),
  starting AI apps, self-update.
