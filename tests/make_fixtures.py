"""Generate a small synthetic multi-library collection for Sonem tests (stdlib only)."""
import math, random, struct, sys, wave, os

SR = 44100
random.seed(7)

def write(path, samples, sr=SR):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with wave.open(path, "wb") as w:
        w.setnchannels(1); w.setsampwidth(2); w.setframerate(sr)
        w.writeframes(b"".join(struct.pack("<h", int(max(-1, min(1, s)) * 32000)) for s in samples))

def tone(hz, secs, harmonics=4, env=lambda t: 1.0):
    n = int(SR * secs)
    return [env(i / SR) * sum(math.sin(2 * math.pi * hz * k * i / SR) / k for k in range(1, harmonics + 1)) * 0.3 for i in range(n)]

def noise(secs, env=lambda t: 1.0, lp=0.0):
    out, prev = [], 0.0
    for i in range(int(SR * secs)):
        x = random.uniform(-1, 1)
        prev = lp * prev + (1 - lp) * x
        out.append(prev * env(i / SR) * 0.6)
    return out

def kick():
    n = int(SR * 0.5); ph = 0.0; out = []
    for i in range(n):
        t = i / SR; f = 50 + 120 * math.exp(-t * 30); ph += 2 * math.pi * f / SR
        out.append(math.sin(ph) * math.exp(-t * 8) * 0.9)
    return out

def hat(secs=0.12):
    s = noise(secs, lambda t: math.exp(-t * 40))
    return [s[i] - (s[i - 1] if i else 0) for i in range(len(s))]  # crude high-pass

def loop(bpm, bars=2):
    beat = 60 / bpm; n = int(SR * beat * 4 * bars); out = [0.0] * n
    k, h = kick(), hat()
    for b in range(4 * bars):
        st = int(b * beat * SR)
        for j, v in enumerate(k):
            if st + j < n: out[st + j] += v
        for e in (0, 0.5):
            hs = int((b + e) * beat * SR)
            for j, v in enumerate(h):
                if hs + j < n: out[hs + j] += v * 0.5
    return out

root = sys.argv[1]
# Library 1: drums / music
write(f"{root}/Drum Pack/One Shots/Kicks/Kick_Deep_01.wav", kick())
write(f"{root}/Drum Pack/One Shots/Kicks/Kick_Deep_02.wav", kick())
write(f"{root}/Drum Pack/One Shots/HiHats/HH_Closed_01.wav", hat())
write(f"{root}/Drum Pack/One Shots/Misc/Hit_Unlabelled_07.wav", hat(0.1))
write(f"{root}/Drum Pack/Loops/Drum_Loop_Groove_120bpm.wav", loop(120))
write(f"{root}/Drum Pack/Loops/Top_Loop_A.wav", loop(96))
write(f"{root}/Drum Pack/Melodic/Pad_Warm_F#m.wav", tone(185.0, 6, 6, lambda t: min(1, t * 2)))
# Library 2: film SFX
write(f"{root}/Film SFX/Foley/Cloth/Cloth_Rustle_Jacket_01.wav", noise(2.5, lambda t: abs(math.sin(t * 5)), 0.6))
write(f"{root}/Film SFX/Foley/Cloth/Cloth_Rustle_Jacket_02.wav", noise(2.2, lambda t: abs(math.sin(t * 6)), 0.6))
write(f"{root}/Film SFX/Footsteps/Gravel/Footsteps_Gravel_Walk_01.wav", sum((noise(0.15, lambda t: math.exp(-t * 30), 0.3) + [0.0] * int(SR * 0.4) for _ in range(6)), []))
write(f"{root}/Film SFX/Tonal/Drone_Dark_Low.wav", tone(92.5, 8, 8, lambda t: min(1, t)))
write(f"{root}/Film SFX/Designed/Whoosh_Fast_03.wav", noise(1.2, lambda t: math.sin(math.pi * t / 1.2) ** 2, 0.2))
write(f"{root}/Film SFX/Unsorted/Strange_Thing_44.wav", tone(369.99, 3, 3, lambda t: math.exp(-t * 0.8)))
write(f"{root}/Film SFX/Ambience/AMB_City_Street_Night.wav", noise(25, lambda t: 0.4 + 0.1 * math.sin(t), 0.8))
print("ok")
