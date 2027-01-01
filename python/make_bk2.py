#!/usr/bin/env python3
"""Turn a run found by the search into a BizHawk movie.

  uv run python python/make_bk2.py Barnstorming.bin runs/1952.txt alyosha-barnstorming.bk2 runs/1952.bk2

The third file is any working movie of the same ROM: its header and settings are reused, so the
difficulty switches and controllers match. The movie starts from power-on and includes the
lead-in that sets the starting phases.
"""
import re, sys, tempfile, zipfile

from check_phases import FIRE
from replay_bk2 import install, read_movie
from verify_run import held, lead_in

LETTERS = {"Reset": "r", "P1 Up": "U", "P1 Down": "D", "P1 Button": "B"}


def main():
    if len(sys.argv) != 5:
        raise SystemExit(__doc__)
    rom, run, template, out = sys.argv[1:]
    start, digits = open(run).read().split()
    play = [held(d) for d in digits]
    play[0] = play[0] | FIRE                      # the button starts the game
    with tempfile.TemporaryDirectory() as folder:
        install(rom, folder)
        frames = lead_in(tuple(map(int, start.split(",")))) + play

    with zipfile.ZipFile(template) as z:
        files = {n: z.read(n) for n in z.namelist()}
    log_name = next(n for n in files if n.lower().startswith("input log"))
    key = next(l for l in files[log_name].decode("utf-8-sig").splitlines() if l.startswith("LogKey:"))
    groups = [[n for n in g.split("|") if n] for g in key[len("LogKey:"):].split("#") if g]
    lines = ["[Input]", key]
    for h in frames:
        lines.append("|" + "|".join("".join(LETTERS[n] if n in h else "." for n in g) for g in groups) + "|")
    lines.append("[/Input]")
    files[log_name] = ("\r\n".join(lines) + "\r\n").encode()
    header = next(n for n in files if n.lower().startswith("header"))
    files[header] = re.sub(rb"rerecordCount \d+", b"rerecordCount 0", files[header])
    comments = next((n for n in files if n.lower().startswith("comments")), "Comments.txt")
    files[comments] = b"comment Found by computer search\r\n"
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as z:
        for name, data in files.items():
            z.writestr(name, data)

    if read_movie(out)[0] != frames:
        raise SystemExit("the movie does not read back as the same inputs")
    print(f"Wrote {len(frames)} frames to {out}")


if __name__ == "__main__":
    main()
