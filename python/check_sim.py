#!/usr/bin/env python3
"""Compare sim.py with the emulator, frame by frame, on the movie and on random play.

  uv run python python/check_sim.py Barnstorming.bin alyosha-barnstorming.bk2

Both sides get the same controller inputs from the same start. The simulator is never
corrected from the emulator after the start, so one wrong pixel or fraction shows up as a mismatch.
"""
import argparse, copy, os, random, tempfile
from collections import Counter
from multiprocessing import Pool

from check_phases import FIRE, RESET, run
from replay_bk2 import install, read_movie
import sim
from sim import Game, Rom


def bcd(v):
    return (v >> 4) * 10 + (v & 15)


def from_ram(row):
    """The compared variables, from emulator RAM."""
    m = lambda a: int(row[a - 0x80])
    v = {"frame": m(0x81), "y": m(0x8F), "vy": m(0xD5), "vx": m(0xD6), "dy": m(0xD7), "dx": m(0xD8),
         "fy": m(0xD9), "fx": m(0xDA), "plane": m(0x90), "mill": m(0x91), "wings": m(0xDC),
         "obstacle": m(0xA4), "spawn": m(0xA5), "active": m(0xD0), "is_barn": m(0xF3),
         "mask": m(0xF4), "barn_x": m(0xDF), "barns": bcd(m(0xD3)), "barn_wait": m(0xD2),
         "no_sink": m(0xAB), "crash_kind": m(0xAA), "done": m(0xB0) >> 7,
         "clock": bcd(m(0xB5)) * 6000 + bcd(m(0xB6)) * 100 + bcd(m(0xB7)), "clock_fraction": m(0xB8)}
    for i in range(4):
        v[f"x{i}"], v[f"hit{i}"], v[f"stun{i}"] = m(0xE8 + i), m(0xB1 + i) >> 7, m(0xAC + i)
        if i:
            v[f"index{i}"], v[f"group{i}"] = m(0xC2 + i), m(0xC5 + i)
            v[f"copies{i}"], v[f"sprite{i}"] = m(0xE0 + i) & 15, m(0xED + i)
    return v


def from_sim(s):
    v = {k: int(getattr(s, k)) for k in
         ("frame", "y", "vy", "vx", "dy", "fy", "fx", "plane", "mill", "wings", "obstacle", "spawn",
          "active", "is_barn", "mask", "barn_x", "barns", "barn_wait", "no_sink", "crash_kind", "done")}
    v |= {"dx": s.dx & 0xFF, "clock": s.hundredths, "clock_fraction": s.ticks * 427 % 256}
    for i in range(4):
        v[f"x{i}"], v[f"hit{i}"], v[f"stun{i}"] = s.x[i], int(s.hit[i]), s.stun[i]
        if i:
            v[f"index{i}"], v[f"group{i}"] = s.index[i], s.group[i]
            v[f"copies{i}"], v[f"sprite{i}"] = s.copies[i], s.sprite[i]
    return v


def autopilot(rom, rng):
    """Fly the course with careless aim, to get many barns, near misses and finishes.

    The simulator only chooses the inputs here. The emulator still judges the result.
    """
    game, play = Game(rom), []
    careful = rng.random() < 0.7
    lowest_over, highest_inside = (50, 103) if careful else (66, 98)
    slack = rng.randint(0, 2 if careful else 6)
    over, inside = 45, 110
    while len(play) < 3500 and not game.done:
        kind = rom.course[game.obstacle]
        if game.frame % 32 == 0:
            over, inside = rng.randint(38, lowest_over), rng.randint(highest_inside, 122)
        target = inside if kind == 2 else over if kind == 3 else game.y
        held = set() if rng.random() < 0.02 else set(FIRE)
        if game.y > target + slack:
            held.add("P1 Up")
        elif game.y < target - slack:
            held.add("P1 Down")
        play.append(held)
        game.step(*keys(held))
    return play + [set()] * 60


def keys(held):
    return "P1 Up" in held, "P1 Down" in held, "P1 Button" in held


def shuffled(movie, rng):
    """The movie with pieces swapped, reversed or slid, so total up/down input is unchanged."""
    play = [set(f) for f in movie[2:]]
    for _ in range(rng.randint(1, 3)):
        n = rng.randint(2, 40)
        at = rng.randrange(1, len(play) - 2 * n)
        a, b = play[at:at + n], play[at + n:at + 2 * n]
        play[at:at + 2 * n] = rng.choice([b + a, a[::-1] + b, a[1:] + a[:1] + b, rng.sample(a, n) + b])
    return play + [FIRE] * 100


def brink(movie, rom, rng, start):
    """Leave the movie at a random point with k frames of up or down, where k frames hits an
    obstacle and k-1 does not (or the reverse). Which of the two is returned is random."""
    line = [set(f) for f in movie[2:]]

    def first_hit(play, at, base):
        game = copy.deepcopy(base)
        for i, held in enumerate(play[at:at + 160]):
            was = game.hit[:]
            game.step(*keys(held))
            for lane in range(4):
                scored = lane == 0 and game.is_barn and game.y >= 0x64
                if game.hit[lane] and not was[lane] and not scored:
                    return at + i, lane
        return None

    for _ in range(40):
        at, move = rng.randrange(1, 1850), rng.choice([{"P1 Up"}, {"P1 Down"}])
        base = Game(rom, *start)
        for held in line[:at]:
            base.step(*keys(held))
        if any(base.stun):
            continue
        before = None
        for k in range(0, 45):
            play = line[:at] + [FIRE | move] * k + [FIRE] * 200
            hit = first_hit(play, at, base)
            if k and (hit is None) != (before[0] is None):
                return rng.choice([play, before[1]])[:at + 200]
            before = hit, play
    return line


STYLES = ["edited movie", "random flying", "autopilot", "shuffled movie", "brink of a hit"]


def random_game(seed, movie, rom):
    """Inputs for one game. The style depends on the seed; see STYLES."""
    rng = random.Random(seed)
    warm, wait = rng.randrange(0, 24), rng.randrange(1, 65)
    pre = [set(), RESET] + [rng.choice([FIRE, FIRE, set()]) for _ in range(warm)] + [RESET] + [set()] * wait
    play = [FIRE]
    if seed % 5 == 4:                           # start as the movie does, so its path stays valid
        return movie[:2], brink(movie, rom, rng, (0, 0, 0))
    elif seed % 5 == 3:
        if rng.random() < 0.5:
            pre = movie[:2]
        play = shuffled(movie, rng)
    elif seed % 5 == 2:
        play = [FIRE] + autopilot(rom, rng)
    elif seed % 5 == 0:
        play = [set(f) for f in movie[2:]] + [FIRE] * 400
        for _ in range(rng.randint(1, 6)):
            at, n = rng.randrange(1, 1900), rng.randint(1, 12)
            play[at:at + n] = [rng.choice([FIRE, FIRE | {"P1 Up"}, FIRE | {"P1 Down"}, set()])] * rng.randint(1, 12)
    else:
        fire = rng.choice([1.0, 0.95, 0.6])
        while len(play) < 2400:
            held = (FIRE if rng.random() < fire else set()) | rng.choice(
                [set(), set(), {"P1 Up"}, {"P1 Down"}, {"P1 Down"}])
            play += [held] * rng.randint(1, 45)
    return pre, play


def check(job):
    rom_path, folder, name, movie, rust = job
    rom = Rom(open(rom_path, "rb").read())
    pre, play = ((movie[:2], movie[2:] + [set()] * 60) if name == "movie"
                 else random_game(int(name.split()[1]), movie, rom))
    from replay_bk2 import retro
    retro.data.Integrations.add_custom_path(folder)
    ram = run(pre + play)[len(pre):]
    first = from_ram(ram[0])
    if first["frame"] != 1:
        return name, 0, "game did not start", Counter()
    engine = sim
    if rust:
        import rust_sim as engine
    game = engine.Game(engine.Rom(open(rom_path, "rb").read()), first["wings"], first["mill"], first["plane"], first["sprite1"])
    seen, was = Counter(), None
    for i, (held, row) in enumerate(zip(play, ram)):
        game.step(*keys(held))
        a, b = from_sim(game), from_ram(row)
        bad = {k: (a[k], b[k]) for k in b if a[k] != b[k]}
        if bad:
            return name, i, f"play frame {i + 1}: (sim, emulator) {bad}", seen
        seen["frames one pixel from a new hit"] += game.near_miss()
        if was:
            seen["crashes"] += b["stun0"] > was["stun0"]
            seen["goose hits"] += sum(b[f"stun{n}"] > was[f"stun{n}"] for n in (1, 2, 3))
            seen["barns scored"] += was["barns"] - b["barns"]
            seen["finishes"] += b["done"] > was["done"]
        was = b
        if b["done"]:
            return name, i + 1, None, seen
    return name, len(play), None, seen


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawTextHelpFormatter)
    p.add_argument("rom"); p.add_argument("movie")
    p.add_argument("--rust", action="store_true", help="check the Rust simulator instead of sim.py")
    p.add_argument("--games", type=int, default=200)
    p.add_argument("--seed", type=int, default=0)
    a = p.parse_args()
    movie, _ = read_movie(a.movie)
    with tempfile.TemporaryDirectory() as folder:
        install(a.rom, folder)
        jobs = [(a.rom, folder, name, movie, a.rust) for name in
                ["movie"] + [f"seed {n}" for n in range(a.seed, a.seed + a.games)]]
        frames, failed, seen = 0, [], Counter()
        styles = {s: Counter() for s in STYLES}
        with Pool(max(1, (os.cpu_count() or 2) - 2)) as pool:
            for name, n, error, events in pool.imap(check, jobs):
                frames += n
                seen += events
                if name != "movie":
                    styles[STYLES[int(name.split()[1]) % 5]] += events
                if name == "movie":
                    print(f"movie: {n} frames, {error or 'no mismatches'}")
                if error:
                    failed.append((name, error))
    print(f"{len(jobs)} games, {frames} frames compared; {len(failed)} games with a mismatch")
    print("covered:", ", ".join(f"{v} {k}" for k, v in seen.items()))
    for style, events in styles.items():
        print(f"  {style}:", ", ".join(f"{v} {k}" for k, v in events.items()))
    for name, error in failed[:12]:
        print(f"  {name}, {error}")
    raise SystemExit(bool(failed))


if __name__ == "__main__":
    main()
