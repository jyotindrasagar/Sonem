#!/usr/bin/env bash
# Starts a packaged Sonem, indexes a sound, searches, takes a picture. Usage: smoke.sh <folder with the programs>
set -euo pipefail
bin="$(cd "$1" && pwd)"; out="$PWD/dist"; tmp="$(mktemp -d)"
export SONEM_DATA="$tmp/data" SONEM_PORT=47990 SONEM_NO_UPDATE=1
mkdir -p "$tmp/lib/Whooshes"
python3 - "$tmp/lib/Whooshes" <<'P'
import math, struct, sys, wave
for i, n in enumerate(["Whoosh_Fast", "Whoosh_Slow", "Impact_Deep"]):
    w = wave.open(f"{sys.argv[1]}/{n}.wav", "w"); w.setparams((1, 2, 44100, 0, "NONE", ""))
    w.writeframes(b"".join(struct.pack("<h", int(12000 * math.sin(t * (i + 1) * .03) * math.exp(-t / 15000))) for t in range(44100)))
P
"$bin/sonem" add "$tmp/lib"; "$bin/sonem" index; "$bin/sonem" find whoosh | tee "$tmp/found"; grep -q Whoosh_Fast "$tmp/found"
"$bin/SonemApp" >"$out/app.log" 2>&1 & pid=$!
trap 'kill $pid 2>/dev/null || true; cat "$tmp/data/crash.log" >>"$out/app.log" 2>/dev/null || true' EXIT
for _ in $(seq 30); do "$bin/sonem" app state >/dev/null 2>&1 && break; sleep 1; done
"$bin/sonem" app search whoosh | grep "results: 3"
"$bin/sonem" app next >/dev/null; "$bin/sonem" app similar tone >/dev/null; "$bin/sonem" app copy || true
sleep 2; "$bin/sonem" app screenshot "$out/screen.png"; sleep 2
"$bin/sonem" app settings ai >/dev/null; sleep 1; "$bin/sonem" app screenshot "$out/screen-ai.png"; sleep 2
for k in Down Ctrl+S Alt+Left; do "$bin/sonem" app press $k >/dev/null; done; sleep 1; "$bin/sonem" app clip 0.1 0.4
kill -0 $pid; test -s "$out/screen.png"
echo "The app runs."
