#!/usr/bin/env python3
"""Test a small model of Barnstorming's goose and windmill phases against the emulator.

  uv run python python/check_phases.py Barnstorming.bin alyosha-barnstorming.bk2

1. Predict every goose/windmill byte one frame ahead, on the movie and on random play.
2. Start the movie from each reachable phase, using only controller inputs beforehand.
Tables are read from your ROM. Game 1 only.
"""
import argparse, random, tempfile
from collections import Counter

import numpy as np

from replay_bk2 import BUTTONS, install, power_on, read_movie

FIRE, RESET = {"P1 Button"}, {"Reset"}
CHECKED = [0x81, 0x91, 0xA6, 0xDC, 0xF1, 0xA5, 0xD0,
           0xC3, 0xC4, 0xC5, 0xC6, 0xC7, 0xC8, 0xE9, 0xEA, 0xEB]


def run(inputs):
    """Play inputs from power-on; return RAM after each frame."""
    env = power_on()
    env.reset()
    out = []
    for held in inputs:
        want = {BUTTONS[b] for b in held}
        env.step(np.array([b in want for b in env.buttons], dtype=np.int8))
        out.append(np.array(env.get_ram(), dtype=np.uint8).copy())
    env.close()
    return np.array(out)


def predict(rom, a, b):
    """Predict the CHECKED bytes of the frame after RAM `a`.

    Ground speed ($D6) is an input to this model, so it is read from the real next frame `b`.
    """
    g = lambda addr: rom[addr & 0xFFF]
    m = {addr: int(a[addr - 0x80]) for addr in range(0x80, 0x100)}
    m[0x81] = (m[0x81] + 1) & 0xFF

    # Windmill: three pictures, four frames each.
    if m[0x81] % 4 == 0:
        m[0x91] += 1
    if m[0x91] >= 3:
        m[0x91] = 0
    m[0xA6] = g(0xFED7 + m[0x91])

    # Geese: three lanes. Each moves one pixel per frame less than the ground does.
    active = m[0xD0]
    for lane in (3, 2, 1):
        x, index, group, pending = 0xE8 + lane, 0xC2 + lane, 0xC5 + lane, 0xE0 + lane
        if active & 1:
            new = ((m[x] or 0xA0) - (m[0xD8] - 1)) & 0xFF
            if 0 < new <= 0xA0:
                m[x] = new
            elif m[pending] & 0x0F:          # first goose of a group has left
                m[x], m[group] = g(0xFD01 + (m[pending] & 0x0F)), 0
            else:                            # lane finished: line up its next group
                m[index] = (m[index] + 1) & 3
                m[group] = g(0xFD00 + g(0xFCEC + m[0x80]) + m[index])
                m[0xD0] ^= g(0xFCF0 + lane)
                m[x] = 0
        active >>= 1
        if m[0xAC + lane] and m[x]:          # this goose was just hit
            m[x] = (m[x] + 2) & 0xFF

    # Spawning only advances at 2 px/frame or more (difficulty B: every 64 frames).
    if b[0xD6 - 0x80] >= 0x20:
        if m[0x81] % 64 == 0:
            m[0xA5] = (m[0xA5] + 1) & 0x0F
        m[0xD0] |= g(0xFD00 + g(0xFCE8 + m[0x80]) + m[0xA5])

    # Wings: eight steps, eight frames each.
    if m[0x81] % 8 == 0:
        m[0xDC] = (m[0xDC] + 1) & 7
        m[0xF1] = g(0xFEBA + m[0xDC])
    return m


def compare(rom, ram):
    """Count frames checked and wrong bytes, while a game is in progress."""
    checked, wrong = 0, Counter()
    for a, b in zip(ram, ram[1:]):
        playing = all(r[0xCF - 0x80] and not r[0xD1 - 0x80] and not r[0xB0 - 0x80] for r in (a, b))
        if playing:
            m = predict(rom, a, b)
            checked += 1
            wrong.update(f"${c:02X}" for c in CHECKED if m[c] != b[c - 0x80])
    return checked, wrong


def random_play(n, rng):
    frames, held = [FIRE, FIRE | RESET], FIRE
    while len(frames) < n:
        held = (FIRE if rng.random() < 0.85 else set()) | rng.choice([set(), {"P1 Up"}, {"P1 Down"}])
        frames += [held] * rng.randint(1, 40)
    return frames[:n]


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawTextHelpFormatter)
    p.add_argument("rom"); p.add_argument("movie")
    p.add_argument("--random", type=int, default=30, help="number of random games")
    a = p.parse_args()
    rom = open(a.rom, "rb").read()
    movie, _ = read_movie(a.movie)
    play = movie[2:]                          # after the movie's own power-on and Reset
    at = lambda row, addr: int(row[addr - 0x80])

    with tempfile.TemporaryDirectory() as folder:
        install(a.rom, folder)
        print("movie: %d frames checked, wrong bytes: %s" % ((lambda c, w: (c, dict(w) or "none"))(*compare(rom, run(movie)))))
        rng, total, wrong = random.Random(1), 0, Counter()
        for _ in range(a.random):
            c, w = compare(rom, run(random_play(3000, rng)))
            total += c; wrong += w
        print(f"random: {total} frames checked, wrong bytes: {dict(wrong) or 'none'}")

        # Starting phases. An earlier game sets $90/$91, and a wait after Reset sets $DC.
        starts = {}
        for warm in range(0, 24, 2):
            for coast in range(0, 24, 4):
                for wait in range(1, 65, 8):
                    pre = [set(), RESET] + [FIRE] * warm + [set()] * coast + [RESET] + [set()] * wait
                    if warm == 0 and coast:
                        continue
                    ram = run(pre + play[:1])
                    s = ram[-1]
                    if at(s, 0xCF) and at(s, 0x81) == 1:
                        starts.setdefault((at(s, 0x91), at(s, 0xDC), at(s, 0x90)), pre)
        print(f"\nstarting phases reached (windmill, wings, plane): {len(starts)} of 72")
        print("windmill wings plane | barns left, clock, crashes, geese hit")
        for key, pre in sorted(starts.items()):
            ram = run(pre + play + [FIRE] * 60)[len(pre):]
            crashes = sum(at(y, 0xAC) > at(x, 0xAC) for x, y in zip(ram, ram[1:]))
            geese = sum(at(y, c) > at(x, c) for x, y in zip(ram, ram[1:]) for c in (0xAD, 0xAE, 0xAF))
            e = ram[-1]
            print(f"{key[0]:8d} {key[1]:5d} {key[2]:5d} | {at(e, 0xD3):02x}  {at(e, 0xB6):02x}.{at(e, 0xB7):02x}  {crashes}  {geese}")


if __name__ == "__main__":
    main()
