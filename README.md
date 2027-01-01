# barnstorming-optimally

Investigations into a (hopefully provable) optimum for Barnstorming (Atari 2600, 1982).

**The question:** in Game 1, without the barn-clipping glitch, what is the lowest in-game time that any inputs can produce?

**So far: between 1948 and 1951 frames, or 32.49 to 32.54.** The best glitchless run we knew of before was Alyosha's 2017 tool-assisted run, at [32.69](https://tasvideos.org/3545M).

## Status

Early days. The repo can replay that run in [stable-retro](https://github.com/Farama-Foundation/stable-retro) from its BizHawk movie file and log the console's RAM on every frame. The replay finishes with 32.69 on the in-game clock.

It also has a Python simulator of the game (`python/sim.py`), which matches stable-retro in every test so far. Nothing has been compared with BizHawk yet beyond the final time.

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

## The lower bound so far

No run without the barn glitch can finish in fewer than **1948 frames (32.49)**, if the simulator is right.

```bash
rust/target/release/bound Barnstorming.bin --hits
rust/target/release/exclusions Barnstorming.bin
rust/target/release/decide Barnstorming.bin 1948 --lanes 1,2
```

- `bound` removes the geese and works backwards from the last barn, finding the exact fewest frames left from every state. `--hits` also lets a goose hit happen on any frame, which covers runs that hit geese. It takes about 80 seconds and 10 GB of memory. Without `--hits` it also rebuilds a best run in the simulator, and `--no-windmills` leaves only the barns.
  That gives 1946.
- `exclusions` shows that runs that crash need at least 1951 frames, and runs that miss a barn at least 2069.
- `decide` brings the geese back, and follows every possible run frame by frame. To keep that manageable, one state stands for every plane behind it. That can only make the course easier, so the first frame on which any state gets home is a lower bound. Leaving out the highest lane of geese (`--lanes 1,2`) also only makes it easier. From each of the 24 windmill and goose wing phases, nothing gets home before frame 1948. This takes about 6 minutes and 6 GB.

`decide --exact` is stricter: it also keeps track of the plane's exact speed and picture.

```bash
mkdir -p store
rust/target/release/decide Barnstorming.bin 1948 --lanes 1,2 --store store --exact
```

This rules out 1948 frames for 21 of the 24 phases, in about 26 minutes and 12 GB. The three left all start with the wings in phase 4, one for each windmill phase, so the overall bound is still 1948. Putting the highest lane of geese back does not rule out windmill 0 or 1 either; windmill 2 needed more than 16 GB. A state getting home is not a real run: it only means that this method cannot rule one out.

`prove` is a stricter search still, but it runs out of memory at these limits.

## The best run so far

`runs/1951.txt` finishes in **1951 frames (32.54)**. To fly it in stable-retro, from power-on and with controller inputs only:

```bash
uv run python python/verify_run.py Barnstorming.bin runs/1951.txt --png final.png
```

`runs/1951_inputs.txt` lists its inputs from power-on, one frame per line.

`runs/1951.bk2` is the same run as a BizHawk movie. It replays to 32.54 in stable-retro, but has not been tried in BizHawk yet. It was made from the text file, with the settings copied from Alyosha's movie:

```bash
uv run python python/make_bk2.py Barnstorming.bin runs/1951.txt alyosha-barnstorming.bk2 runs/1951.bk2
uv run python python/replay_bk2.py Barnstorming.bin runs/1951.bk2 --expect 32.54
```

The run was found with:

```bash
mkdir -p store
rust/target/release/decide Barnstorming.bin 1949 --mill 2 --wings 2 --lanes 1,2 --exact --store store --trace --heights near.txt
rust/target/release/search Barnstorming.bin 1951 --start 2,2,2 --beam 600000 --near near.txt --save found.txt
```

The first command works out the most promising flight, which is not quite possible in the real game. The second searches the real game close to it. They need up to 17 GB of memory, and `store` takes 3.5 GB of disk. An earlier run of 1952 frames (`runs/1952.txt`) came from a search without that guide: `search Barnstorming.bin 1959 --beam 600000`.

`--beam` keeps only the most promising states, so finding nothing faster does not prove that nothing is. Without `--beam` the search is exhaustive, but it currently runs out of memory.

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
