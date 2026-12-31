#!/usr/bin/env python3
"""Replay a BizHawk Atari 2600 movie (.bk2) in stable-retro and log RAM per frame.

  uv run python python/replay_bk2.py barnstorming.a26 movie.bk2 --expect 32.69
  uv run python python/replay_bk2.py barnstorming.a26 movie.bk2 --expect 32.69 --sweep 10

BizHawk and Stella may disagree about where frames start, especially just after
power-on. --shift N delays the inputs by N frames (negative drops N frames);
--sweep K tries every shift from -K to K. A failed replay here does NOT prove
that the movie or the game cannot be used.
"""
import argparse, csv, hashlib, json, shutil, tempfile, zipfile
from pathlib import Path

import numpy as np
import stable_retro as retro

BUTTONS = {"P1 Up": "UP", "P1 Down": "DOWN", "P1 Left": "LEFT", "P1 Right": "RIGHT",
           "P1 Button": "BUTTON", "Reset": "RESET", "Select": "SELECT"}


def read_movie(path):
    """Return (list of sets of held buttons, dict of the small text files)."""
    with zipfile.ZipFile(path) as z:
        texts = {n: z.read(n).decode("utf-8-sig") for n in z.namelist()
                 if n.lower().endswith((".txt", ".json"))}
    log = next(t for n, t in texts.items() if n.lower().startswith("input log"))
    key = next(l for l in log.splitlines() if l.startswith("LogKey:"))
    names = [n for n in key[len("LogKey:"):].replace("#", "|").split("|") if n]
    if "P1 Button" not in names:
        raise SystemExit(f"Unexpected controls in this movie: {names}")
    frames = []
    for line in log.splitlines():
        if line.startswith("|"):
            cells = line.replace("|", "")
            if len(cells) != len(names):
                raise SystemExit(f"Cannot parse input line {line!r} against {names}")
            frames.append({n for n, c in zip(names, cells) if c != "."})
    return frames, {n: t for n, t in texts.items() if not n.lower().startswith("input log")}


def install(rom, folder):
    """Register the ROM as a temporary stable-retro game."""
    game = Path(folder) / "UserRom-Atari2600"
    game.mkdir()
    shutil.copy(rom, game / "rom.a26")
    (game / "rom.sha").write_text(hashlib.sha1(Path(rom).read_bytes()).hexdigest() + "\n")
    (game / "data.json").write_text(json.dumps({"info": {}}))
    (game / "scenario.json").write_text(json.dumps({"done": {}, "reward": {}}))
    (game / "metadata.json").write_text("{}")
    retro.data.Integrations.add_custom_path(str(folder))


def power_on():
    """Start a new emulator. reset() alone does not give a clean restart."""
    return retro.make("UserRom-Atari2600", state=retro.State.NONE,
                      inttype=retro.data.Integrations.CUSTOM_ONLY,
                      use_restricted_actions=retro.Actions.ALL,
                      obs_type=retro.Observations.RAM, render_mode="rgb_array")


def replay(frames, shift, extra):
    """Replay from power-on. Return RAM per frame, the inputs, and the last screen."""
    env = power_on()
    held = [set()] * shift + frames if shift >= 0 else frames[-shift:]
    held = held + [set()] * extra
    env.reset()
    out = []
    for pressed in held:
        want = {BUTTONS[p] for p in pressed if p in BUTTONS}
        action = np.array([b in want for b in env.buttons], dtype=np.int8)
        env.step(action)
        out.append(np.array(env.get_ram(), dtype=np.uint8).copy())
    screen = env.get_screen().copy()
    env.close()
    return np.array(out), held, screen


def find_time(ram, text):
    """First frame and address where the time appears as two adjacent BCD bytes."""
    a, b = (int(p, 16) for p in text.split("."))
    for x, y in ((a, b), (b, a)):
        f, c = np.where((ram[:, :-1] == x) & (ram[:, 1:] == y))
        # must still be there on the last frame: a stopped clock, not a passing match
        keep = (ram[-1, c] == x) & (ram[-1, c + 1] == y)
        if keep.any():
            return int(f[keep][0]), 0x80 + int(c[keep][0])
    return None


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawTextHelpFormatter)
    p.add_argument("rom"); p.add_argument("movie")
    p.add_argument("--shift", type=int, default=0)
    p.add_argument("--sweep", type=int, default=0, metavar="K")
    p.add_argument("--extra", type=int, default=120, help="frames to run on after the movie ends")
    p.add_argument("--expect", help="final in-game time to look for, e.g. 32.69")
    p.add_argument("--out", default="ram.csv")
    p.add_argument("--png", help="save the final screen here (needs Pillow)")
    a = p.parse_args()

    frames, texts = read_movie(a.movie)
    for name, text in texts.items():
        print(f"--- {name}\n{text.strip()[:1500]}")
    unsupported = sorted({b for f in frames for b in f} - set(BUTTONS))
    print(f"--- {len(frames)} input frames; inputs used but not replayed: {unsupported or 'none'}")
    print("ROM SHA1:", hashlib.sha1(Path(a.rom).read_bytes()).hexdigest())

    with tempfile.TemporaryDirectory() as folder:
        install(a.rom, folder)
        shifts = range(-a.sweep, a.sweep + 1) if a.sweep else [a.shift]
        for shift in shifts:
            ram, held, screen = replay(frames, shift, a.extra)
            hit = find_time(ram, a.expect) if a.expect else None
            if a.expect:
                print(f"shift {shift:+d}:", f"{a.expect} on frame {hit[0]}, address ${hit[1]:02X}"
                      if hit else f"{a.expect} not found")
            if hit:
                break
        again, _, _ = replay(frames, shift, a.extra)
        moved = [f"${0x80 + i:02X}" for i in np.where((ram != again).any(axis=0))[0]]
        print("Bytes that differ on a second replay:", " ".join(moved) or "none")
        if a.png:
            from PIL import Image
            Image.fromarray(screen).save(a.png)

    with open(a.out, "w", newline="") as f:
        w = csv.writer(f)
        w.writerow(["frame", "inputs"] + [f"{0x80 + i:02X}" for i in range(ram.shape[1])])
        for i, (h, row) in enumerate(zip(held, ram)):
            w.writerow([i, "+".join(sorted(h))] + row.tolist())
    print(f"Wrote {len(ram)} frames to {a.out} (last shift tried: {shift:+d})")


if __name__ == "__main__":
    main()