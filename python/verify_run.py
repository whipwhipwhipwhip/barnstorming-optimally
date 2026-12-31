#!/usr/bin/env python3
"""Fly a run found by `search --save` in the real emulator, using controller inputs only.

  uv run python python/verify_run.py Barnstorming.bin found.txt [--png final.png] [--out inputs.txt]

A lead-in from power-on (a short game, Reset, a wait) sets the starting phases. Nothing is
written to the emulator's memory. --out saves every input from power-on, one frame per line.
"""
import argparse, tempfile

import numpy as np

from check_phases import FIRE, RESET
from check_sim import bcd
from replay_bk2 import BUTTONS, install, power_on


def held(digit):
    k = int(digit)
    return {b for bit, b in ((1, "P1 Up"), (2, "P1 Down"), (4, "P1 Button")) if k & bit}


def fly(inputs):
    env = power_on()
    env.reset()
    ram = []
    for h in inputs:
        want = {BUTTONS[b] for b in h}
        env.step(np.array([b in want for b in env.buttons], dtype=np.int8))
        ram.append([0] * 128 + [int(v) for v in env.get_ram()])
    screen = env.get_screen().copy()
    env.close()
    return ram, screen


def lead_in(want):
    """Inputs from power-on after which the next frame starts a game in the wanted phases."""
    for warm in range(0, 24):
        for coast in range(0, 24):
            for wait in range(1, 65, 8):
                pre = [set(), RESET] + [FIRE] * warm + [set()] * coast + [RESET] + [set()] * wait
                if warm == 0 and coast:
                    continue
                m = fly(pre + [FIRE])[0][-1]
                if m[0xCF] and m[0x81] == 1 and (m[0x91], m[0x90], m[0xDC]) == want:
                    return pre
    raise SystemExit(f"could not reach start {want}")


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawTextHelpFormatter)
    p.add_argument("rom"); p.add_argument("run"); p.add_argument("--png"); p.add_argument("--out")
    a = p.parse_args()
    start, digits = open(a.run).read().split()
    play = [held(d) for d in digits]
    play[0] = play[0] | FIRE                      # the button starts the game
    with tempfile.TemporaryDirectory() as folder:
        install(a.rom, folder)
        pre = lead_in(tuple(map(int, start.split(","))))
        ram, screen = fly(pre + play + [set()] * 120)
    game = ram[len(pre):]
    pairs = list(zip(game, game[1:]))
    scored = [(i + 2, y[0xA4]) for i, (x, y) in enumerate(pairs) if x[0xD3] != y[0xD3]]
    crashes = sum(y[0xAC] > x[0xAC] for x, y in pairs)
    geese = sum(y[c] > x[c] for x, y in pairs for c in (0xAD, 0xAE, 0xAF))
    end = game[-1]
    print(f"start {start}: {len(pre)} lead-in frames from power-on, then {len(digits)} frames of play")
    print(f"clock {bcd(end[0xB5])}:{end[0xB6]:02x}.{end[0xB7]:02x}, barns left {end[0xD3]:x}, crashes {crashes}, geese hit {geese}")
    print("barns counted (frame, obstacle):", scored)
    print("each barn counted once:", len({o for _, o in scored}) == len(scored) == 10)
    if a.png:
        from PIL import Image
        Image.fromarray(screen).save(a.png)
    if a.out:
        with open(a.out, "w") as f:
            f.writelines("+".join(sorted(h)) + "\n" for h in pre + play)


if __name__ == "__main__":
    main()
