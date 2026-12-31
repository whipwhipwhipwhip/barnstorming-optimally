#!/usr/bin/env python3
"""Compare sim.py's collisions with the emulator at every position, one frame at a time.

  uv run python python/check_collisions.py Barnstorming.bin alyosha-barnstorming.bk2

Random games can miss a single wrong pixel, so this places the obstacles directly in the
emulator's memory: every height, every horizontal position near the plane, every picture.
Geese in all three lanes and a windmill are tested together; barns are tested separately.
"""
import argparse, os, tempfile
from multiprocessing import Pool

import numpy as np

from replay_bk2 import BUTTONS, install, power_on, read_movie, retro
import sim

HEIGHTS = range(0x14, 0x7E)


def check(job):
    rom_path, folder, movie, plane, barn, picture, xs, rust = job
    engine = sim
    if rust:
        import rust_sim as engine
    retro.data.Integrations.add_custom_path(folder)
    rom = engine.Rom(open(rom_path, "rb").read())
    env = power_on()
    env.reset()
    for held in movie[:102]:
        want = {BUTTONS[b] for b in held}
        env.step(np.array([b in want for b in env.buttons], dtype=np.int8))
    memory = env.data.memory                    # writing bytes is far quicker than loading states
    idle = np.zeros(len(env.buttons), dtype=np.int8)
    cases, hits, wrong = 0, [0] * 4, []
    for x in xs:
        for y in HEIGHTS:
            sprite = (0x00, 0x10, 0x20)[picture]
            poke = {0x81: 0x10, 0x8F: y, 0x90: plane, 0x91: picture, 0xF1: sprite, 0xD5: 0, 0xD6: 0,
                    0xD7: 0, 0xD8: 1, 0xD9: 0, 0xDA: 0, 0xD0: 0 if barn else 7, 0xAA: 0xFF, 0xAB: 9,
                    0xA4: 2 if barn else 0, 0xF3: int(barn), 0xF4: 0xFF, 0xDF: x if barn else 0, 0xE8: x,
                    0xCF: 1, 0xD1: 0, 0xB0: 0, 0xD2: 0, 0xD3: 0x10,         # game on, all barns left
                    0xB5: 0, 0xB6: 0, 0xB7: 0, 0xB8: 0}
            for lane in range(4):
                poke |= {0xB1 + lane: 0, 0xAC + lane: 0}
                if lane:
                    poke |= {0xE8 + lane: 0 if barn else x, 0xC5 + lane: 0, 0xE0 + lane: 0}
            for address, value in poke.items():
                memory.assign(address, "|u1", value)
            env.step(idle)
            out = env.get_ram()
            real = [bool(out[0xB1 + lane - 0x80] & 0x80) for lane in range(4)]
            assert (out[0x81 - 0x80], out[0x90 - 0x80], out[0x8F - 0x80]) == (0x11, plane, y)

            g = engine.Game(rom, mill=picture, plane=plane, wing_sprite=sprite)
            g.frame, g.y, g.dx, g.no_sink, g.mask = 0x10, y, 1, 9, 0xFF
            g.active, g.obstacle, g.is_barn = (0, 2, 1) if barn else (7, 0, 0)
            g.x, g.barn_x = ([x, 0, 0, 0], x) if barn else ([x] * 4, 0)
            g.step()
            cases += 1
            hits = [a + b for a, b in zip(hits, real)]
            if g.hit != real:
                wrong.append((f"{'barn' if barn else 'geese+windmill'} x={x} y={y} plane={plane} "
                              f"picture={picture}", g.hit, real))
    env.close()
    return cases, hits, wrong


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawTextHelpFormatter)
    p.add_argument("rom"); p.add_argument("movie")
    p.add_argument("--rust", action="store_true", help="check the Rust simulator instead of sim.py")
    a = p.parse_args()
    movie, _ = read_movie(a.movie)
    with tempfile.TemporaryDirectory() as folder:
        install(a.rom, folder)
        jobs = [(a.rom, folder, movie, plane, False, picture, range(s, 160, 4), a.rust)
                for plane in range(3) for picture in range(3) for s in range(1, 5)]
        jobs += [(a.rom, folder, movie, plane, True, 0, range(s, 0xB8, 4), a.rust)
                 for plane in range(3) for s in range(4)]
        with Pool(max(1, (os.cpu_count() or 2) - 2)) as pool:
            results = pool.map(check, jobs, chunksize=1)
    wrong = [w for r in results for w in r[2]]
    open_air, barns = results[:36], results[36:]
    total = lambda rs, lane: sum(r[1][lane] for r in rs)
    print(f"{sum(r[0] for r in results)} positions checked, {len(wrong)} wrong")
    print(f"touching: goose lanes {[total(open_air, n) for n in (3, 2, 1)]}, "
          f"windmill {total(open_air, 0)}, barn {total(barns, 0)}")
    for w in wrong[:10]:
        print("  %s: sim %s, emulator %s" % w)
    raise SystemExit(bool(wrong))


if __name__ == "__main__":
    main()
