#!/usr/bin/env python3
"""Write known finishing runs for `search --scouts`, one per line: MILL,PLANE,WINGS INPUTS

  uv run python python/make_scouts.py Barnstorming.bin alyosha-barnstorming.bk2 > scouts.txt

The first is the movie. The rest are altered movies and autopilot runs that finish without a
crash; goose hits are allowed. Inputs are one digit per frame: up 1 + down 2 + button 4.
"""
import os, random, sys
from multiprocessing import Pool

from check_sim import autopilot, keys, shuffled
from replay_bk2 import read_movie
from sim import Game, Rom

rom_path, movie_path = sys.argv[1:3]
MOVIE = read_movie(movie_path)[0]


def fly(rom, start, play):
    game, digits = Game(rom, start[2], start[0], start[1]), ""
    for held in play + [set()] * 60:
        up, down, fire = keys(held)
        game.step(up, down, fire)
        digits += str(up + 2 * down + 4 * fire)
        if game.stun[0]:
            return None
        if game.done:
            return f"{start[0]},{start[1]},{start[2]} {digits}"
    return None


def attempt(seed):
    rom, rng = Rom(open(rom_path, "rb").read()), random.Random(seed)
    if seed == 0:
        return fly(rom, (0, 0, 0), MOVIE[2:])
    if seed % 2:
        play = shuffled(MOVIE, rng)
        for _ in range(rng.randrange(3)):
            play[rng.randrange(1900)] ^= {"P1 Button"}
        return fly(rom, (0, 0, rng.choice([0, 0, 1, 6, 7])), play)
    return fly(rom, (rng.randrange(3), rng.randrange(3), rng.randrange(8)), autopilot(rom, rng))


if __name__ == "__main__":
    with Pool(max(1, (os.cpu_count() or 2) - 2)) as pool:
        for line in pool.imap(attempt, range(1500), chunksize=8):
            if line:
                print(line)
