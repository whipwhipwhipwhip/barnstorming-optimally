# barnstorming-optimally

Investigations into a (hopefully provable) optimum for Barnstorming (Atari 2600, 1982).

**The question:** in Game 1, without the barn-clipping glitch, what is the lowest in-game time that any inputs can produce?

The best glitchless run we know of is Alyosha's 2017 tool-assisted run, at [32.69](https://tasvideos.org/3545M).

## Status

Early days. So far, the repo can replay that run in [stable-retro](https://github.com/Farama-Foundation/stable-retro) from its BizHawk movie file and log the console's RAM on every frame. The replay finishes with 32.69 on the in-game clock.

## Setup

You need [uv](https://docs.astral.sh/uv/). It creates the environment for you:

```bash
uv sync
```

You also need two files that are not in this repo:

- **The ROM**, from your own copy of the game. The movie expects SHA1 `372663097b419ced64f44ef743fe8d0af4317f46`.
- **The movie** (`.bk2`), from the [TASVideos page](https://tasvideos.org/3545M).

## Replaying a movie

```bash
uv run python replay_bk2.py Barnstorming.bin alyosha-barnstorming.bk2 --expect 32.69
```

This should report `32.69 on frame 1961, address $B6`. It also writes `ram.csv`, with one row per frame: the frame number, the inputs held, and all 128 bytes of RAM (`$80` to `$FF`).

| Option | What it does |
|---|---|
| `--expect 32.69` | Look for this final time in RAM |
| `--png final.png` | Save the final screen |
| `--out FILE` | Write the RAM log somewhere other than `ram.csv` |
| `--shift N` | Delay the inputs by N frames, if a movie does not sync |
| `--sweep K` | Try every shift from -K to K |

## Known RAM addresses

| Address | Meaning |
|---|---|
| `$B6` | Timer, seconds (BCD) |
| `$B7` | Timer, hundredths (BCD) |
| `$B8` | Timer, fraction of a hundredth (in 256ths) |
