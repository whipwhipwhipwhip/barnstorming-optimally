# barnstorming-optimally

Investigations into a (hopefully provable) optimum for Barnstorming (Atari 2600, 1982).

**The question:** in Game 1, without the barn-clipping glitch, what is the lowest in-game time that any inputs can produce?

**Answer: 1948 frames, or 32.49, if our simulator and search are right.** `runs/1948.txt` finishes in that time, and an exhaustive search finds that nothing finishes sooner. This is a computer search with a lot of checks, not a formal proof. The best glitchless run we knew of before was Alyosha's 2017 tool-assisted run, at [32.69](https://tasvideos.org/3545M).

## Status

| Claim | Evidence |
|---|---|
| 32.49 is possible | The run finishes in 32.49 in [stable-retro](https://github.com/Farama-Foundation/stable-retro), from power-on and with controller inputs only. It has not been tried in BizHawk yet. |
| Nothing is faster | A search over every start and input in our own simulator. The simulator matches stable-retro in every test so far. |

The result is for Game 1 at difficulty B, without glitches and with the switches left alone. That is the category that the withdrawn 32.04 record was listed in. It allows any starting position of the windmill, goose wings and plane that earlier play can set up.

## Layout

| Folder | Contents |
|---|---|
| `python/` | Movie replay, the readable simulator, and the checks against the emulator |
| `rust/` | The fast simulator, the lower bound, and the search for faster runs |
| `runs/` | Runs found by the search, as text and as a BizHawk movie |

Run all commands from the top folder.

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
uv run python python/replay_bk2.py Barnstorming.bin alyosha-barnstorming.bk2 --expect 32.69
```

This should report `32.69 on frame 1961, address $B6`. It also writes `ram.csv`, with one row per frame: the frame number, the inputs held, and all 128 bytes of RAM (`$80` to `$FF`).

| Option | What it does |
|---|---|
| `--expect 32.69` | Look for this final time in RAM |
| `--png final.png` | Save the final screen |
| `--out FILE` | Write the RAM log somewhere other than `ram.csv` |
| `--shift N` | Delay the inputs by N frames, if a movie does not sync |
| `--sweep K` | Try every shift from -K to K |

## Checking the goose and windmill phases

```bash
uv run python python/check_phases.py Barnstorming.bin alyosha-barnstorming.bk2
```

This predicts every goose and windmill byte one frame ahead and compares it with the emulator, on the movie and on random play. It then replays the movie from all 72 starting phases. It takes about 40 seconds.

## Checking the simulator

```bash
uv run python python/check_sim.py Barnstorming.bin alyosha-barnstorming.bk2
uv run python python/check_collisions.py Barnstorming.bin alyosha-barnstorming.bk2
```

- `check_sim.py` plays whole games in the simulator and the emulator with the same inputs, and compares them every frame. The games are the movie, edited and shuffled versions of it, random flying, an autopilot, and games on the brink of hitting something. Use `--games` and `--seed` to run more.
- `check_collisions.py` compares collisions at all 210,198 combinations of position and picture for single geese, windmills and barns.

The simulator covers Game 1 at difficulty B, and reads its tables and sprites from your ROM.

There is also a fast Rust version in `rust/`, for searching. With [Rust](https://rustup.rs) installed, build it and run the same checks on it:

```bash
cargo build --release --manifest-path rust/Cargo.toml
uv run python python/check_sim.py Barnstorming.bin alyosha-barnstorming.bk2 --rust
uv run python python/check_collisions.py Barnstorming.bin alyosha-barnstorming.bk2 --rust
```

## Why nothing is faster

No run without the barn glitch can finish in fewer than **1948 frames (32.49)**, if the simulator is right.

```bash
rust/target/release/decide Barnstorming.bin 1947 --lanes 1,2
rust/target/release/exclusions Barnstorming.bin
```

- `decide` follows every possible run frame by frame, and finds none that finishes within 1947 frames, from any of the 24 windmill and goose wing phases. To keep that manageable, one state (a "leader") stands for every plane behind it. That can only make the course easier, and so can leaving out the highest lane of geese (`--lanes 1,2`), so "no run" still holds for the real game. Runs that hit a goose are bounded separately, and need at least 1950 frames. This takes about 4 minutes and 10 GB. With `--store`, later runs read the table from disk, and take about 3 minutes and 5 GB.
- `exclusions` shows that runs that crash need at least 1951 frames, and runs that miss a barn at least 2069.

A real button can also change partway through a frame. In play the game reads it three times per frame: for the speed, for the plane's picture and for the sound. So all that a mid-frame change can do is put the picture out of step with the speed. `--mid-frame` allows that, and 1947 is still ruled out for all 24 phases (about 5 minutes and 10 GB):

```bash
rust/target/release/decide Barnstorming.bin 1947 --lanes 1,2 --mid-frame
```

`decide` has two stricter modes, which cost more:

- `--exact` also keeps track of the plane's exact speed and picture. It rules out 1947 for all 24 phases too (7 minutes and 11 GB, with the table already stored).
- `--exact --fractions` also lets a leader stand only for planes with the same fraction of a pixel. Without it, a leader can gain most of a pixel for free where one obstacle follows another.

To check the search itself, all three modes follow the real 1948-frame run and confirm that a leader stands for it on every frame. `--test` does the same for about 3 million frames of disturbed flights, made from a few hundred known runs:

```bash
rust/target/release/decide Barnstorming.bin 1948 --mill 2 --wings 4 --lanes 1,2 --scouts runs/1948.txt
uv run python python/make_scouts.py Barnstorming.bin alyosha-barnstorming.bk2 > scouts.txt
rust/target/release/decide Barnstorming.bin 1948 --scouts scouts.txt --test --exact --fractions
```

`--test-hits` checks the bound on runs that hit a goose. It steers a known run into geese, looks for the fastest real finish after each hit, and checks that none beats the bound (about 2 minutes, plus the table):

```bash
rust/target/release/decide Barnstorming.bin 1948 --scouts scouts.txt --test-hits --sample 400
```

`bound Barnstorming.bin --hits` is a separate, simpler program. It removes the geese and works backwards from the last barn, and gives a lower bound of 1946 in about 80 seconds and 10 GB. `prove` is a stricter search still, but it runs out of memory at these limits.

## The run

`runs/1948.txt` finishes in **1948 frames (32.49)**. To fly it in stable-retro, from power-on and with controller inputs only:

```bash
uv run python python/verify_run.py Barnstorming.bin runs/1948.txt --png final.png
```

`runs/1948_inputs.txt` lists its inputs from power-on, one frame per line.

`runs/1948.bk2` is the same run as a BizHawk movie. It replays to 32.49 in stable-retro, but has not been tried in BizHawk yet. It was made from the text file, with the settings copied from Alyosha's movie:

```bash
uv run python python/make_bk2.py Barnstorming.bin runs/1948.txt alyosha-barnstorming.bk2 runs/1948.bk2
uv run python python/replay_bk2.py Barnstorming.bin runs/1948.bk2 --expect 32.49
```

The run was found with:

```bash
mkdir -p store
rust/target/release/decide Barnstorming.bin 1948 --mill 2 --wings 4 --lanes 1,2 --exact --fractions --store store --trace
```

`--trace` works back from the first leader home and prints its flight. This one gave up nothing that a real plane could not do, so it was a real run, and it also misses the geese in the lane that was left out. It takes about 8 minutes and 13 GB, and `store` takes 3.5 GB of disk.

Two slower runs came first, and are kept in `runs/`: 1952 frames from a beam search (`search Barnstorming.bin 1959 --beam 600000`), and 1951 from a beam search close to a traced flight (`search --near`). A beam search keeps only the most promising states, so finding nothing faster does not prove that nothing is.

## Known RAM addresses

These apply while a game is in progress.

| Address | Meaning |
|---|---|
| `$81` | Frame counter, reset to 1 when a game starts |
| `$8F` | Plane height; larger is lower, `$7D` is the lowest |
| `$90` | Plane animation (3 pictures) |
| `$91` | Windmill animation (3 pictures, 4 frames each) |
| `$A4` | Obstacle number |
| `$A5` | Position in the goose spawn table |
| `$B6`, `$B7` | Timer, seconds and hundredths (BCD) |
| `$B8` | Timer, fraction of a hundredth (in 256ths) |
| `$D0` | Which goose lanes are active (one bit each) |
| `$D3` | Barns left (BCD) |
| `$D5`, `$D6` | Vertical and horizontal speed, in 1/16 px per frame |
| `$D7`, `$D8` | Whole pixels moved this frame, vertical and horizontal |
| `$D9`, `$DA` | Leftover fractions of a pixel, vertical and horizontal |
| `$DC` | Goose wing animation (8 steps, 8 frames each) |
| `$DF` | Position of a barn on screen |
| `$E8` | Position of a windmill on screen |
| `$E9` to `$EB` | Position of the goose in each lane |
