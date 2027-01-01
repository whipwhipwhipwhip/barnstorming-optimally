//! Is there any run of at most N frames? An exhaustive search of the full game, geese included.
//!
//!   cargo run --release --bin prove -- ROM N --scouts FILE [--mill M,..] [--wings W,..] [--blur ..] [--test]
//!
//! Follows every distinct state, frame by frame, with all heights that share a situation handled
//! together (see `flock.rs`). A state is dropped only when the exact goose-free table shows that
//! it cannot finish by frame N, or when it crashes or misses a barn. If nothing is left, no such
//! run exists. Runs that miss a barn need at least 2069 frames (`exclusions.rs`). Runs that crash
//! are bounded here: from every place and time that a surviving state reaches, as if it crashed
//! there and then at the best height.
//!
//! The 24 windmill and wing phases are independent, and are swept along the course side by side so
//! that they can share the table. The three plane phases are searched together within each.
//!
//! --blur plane,speed,wings forgets those details (see `flock.rs`). That makes the search smaller.
//! "No run" is still a proof, but "there is a run" then only means that this search cannot tell.
//!
//! Scouts are known finishing runs (`make_scouts.py`). They are flown too, and the program stops
//! with an error if any of its rules would have lost one. --test instead compares flocks with the
//! ordinary simulator, for every height, at places along the scouts' runs.
use barnstorming::{flock::*, table::*, *};
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

const GAP: usize = 8; // pixels between checkpoints, where states are compared with the table
const PIECE: usize = 1 << 14; // flocks handed to a thread at a time
const ROUND: usize = 1 << 23; // flocks expanded before their results are merged
const LARGEST: usize = 50_000_000; // give up beyond this many flocks at once, to spare the memory

struct Checkpoints(HashMap<(usize, bool), Small>);

impl Checkpoints {
    /// Keeps the best value over the three plane pictures if those are blurred, and likewise for speed.
    fn new(rom: &Rom, o: usize, after: &Row, blur: Blur, threads: usize) -> Checkpoints {
        let mut rows = HashMap::new();
        solve(rom, o, after, 16, Extra::default(), threads, |x, inside, clear| {
            if x % GAP < 3 {
                let (row, touched) = inside.map_or_else(|| (clear.unwrap(), false), |r| (r, true));
                rows.insert((x, touched), if blur.plane { Small::new(&fold(row, blur, threads), threads) } else { Small::new(row, threads) });
            }
        });
        Checkpoints(rows)
    }

    /// The heights in `mask` from which it is possible to finish within `left` frames.
    fn keep(&self, g: &Game, mask: u128, left: u16) -> u128 {
        let x = if g.is_barn { g.barn_x } else { g.x[0] } as usize;
        if x % GAP >= 3 {
            return mask;
        }
        let Some(row) = self.0.get(&(x, g.is_barn && g.hit[0])) else { return 0 };
        let Some(spare) = left.checked_sub(row.least) else { return 0 };
        let from = index(&Game { y: Y0 as u8, ..*g });
        let (values, spare) = (&row.over[from..from + NY], spare.min(254) as u8);
        let (mut keep, mut rest) = (0, mask);
        while rest != 0 {
            let y = rest.trailing_zeros();
            rest &= rest - 1;
            keep |= ((values[y as usize - Y0] <= spare) as u128) << y;
        }
        keep
    }
}

/// The first third of a row (one plane picture), with the best value over what is blurred.
fn fold(row: &Row, blur: Blur, threads: usize) -> Row {
    let third = row.len() / 3;
    let mut out = vec![NONE; third];
    let mut jobs: Vec<Vec<(usize, &mut [u16])>> = (0..threads).map(|_| vec![]).collect();
    out.chunks_mut(BLOCK).enumerate().for_each(|(b, c)| jobs[b % threads].push((b, c)));
    std::thread::scope(|s| {
        for job in jobs {
            s.spawn(move || {
                for (b, out) in job {
                    let (vx, phase) = (b % NVX + VX0, b / NVX);
                    let same = if blur.speed && phase % 2 == 1 && vx == 37 { 3 } else { 1 };
                    for from in (0..3).flat_map(|p| (0..same).map(move |v| p * third + (b - v) * BLOCK)) {
                        out.iter_mut().zip(&row[from..from + BLOCK]).for_each(|(o, &v)| *o = (*o).min(v));
                    }
                }
            });
        }
    });
    out
}

/// A settled situation in 16 bytes. The frame number is the same for a whole layer: left out.
fn pack(g: &Game, rom: &Rom) -> u128 {
    let mut k = 0u128;
    let mut put = |v: u8, bits: u32| {
        debug_assert!((v as u32) < 1 << bits);
        k = k << bits | v as u128;
    };
    for i in 1..4 {
        put(g.x[i], 8);
        put(g.group[i] >> 2, 1);
        put(g.copies[i] >> 2, 1);
        put(g.stun[i], 6);
        put(g.hit[i] as u8, 1);
    }
    put((g.is_barn && g.barns == barns_after(rom, g.obstacle as usize)) as u8, 1);
    for (v, bits) in [(g.barn_wait, 7), (g.spawn, 4), (g.active, 3), (g.hit[0] as u8, 1), (g.wings, 3), (g.mill, 2),
                      (g.plane, 2), (g.fy, 4), (g.fx, 4), (g.vx, 6), (g.vy, 5),
                      (if g.is_barn { g.barn_x } else { g.x[0] }, 8), (g.obstacle, 5)] {
        put(v, bits);
    }
    k
}

fn place(k: u128) -> (usize, usize) {
    (k as usize & 31, k as usize >> 5 & 255) // obstacle, position
}

fn unpack(mut k: u128, tick: u16, rom: &Rom) -> Game {
    let mut take = |bits: u32| {
        let v = (k & ((1 << bits) - 1)) as u8;
        k >>= bits;
        v
    };
    let (obstacle, at, vy, vx, fx, fy) = (take(5), take(8), take(5), take(6), take(4), take(4));
    let (plane, mill, wings, touched) = (take(2), take(2), take(3), take(1) == 1);
    let (active, spawn, barn_wait, counted) = (take(3), take(4), take(7), take(1));
    let kind = rom.course[obstacle as usize];
    let is_barn = kind == 2;
    let mut g = Game {
        ticks: tick, frame: tick as u8, vy, vx, fy, fx, plane, mill, wings,
        wing_sprite: rom.wings[wings as usize],
        flash: if tick % 2 == 1 { 0 } else { 0x20 },
        obstacle, spawn, active, is_barn, barn_wait,
        barn_x: if is_barn { at } else { 0 },
        mask: if is_barn { at >= 0x18 } else { kind != 0 && obstacle != 0 },
        crash_kind: if tick == 0 { 0 } else { 0xFF },
        barns: barns_after(rom, obstacle as usize) + (is_barn && counted == 0) as u8,
        ..Default::default()
    };
    g.x[0] = if !is_barn { at } else if at >= 0x18 { at - 0x18 } else { at + 0x88 };
    g.hit[0] = touched;
    for i in (1..4).rev() {
        g.hit[i] = take(1) == 1;
        g.stun[i] = take(6);
        g.copies[i] = take(1) << 2;
        g.group[i] = take(1) << 2;
        g.x[i] = take(8);
    }
    g
}

#[derive(Default, Clone, Copy)]
struct Quick(u64);
impl Hasher for Quick {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, _: &[u8]) {
        unreachable!()
    }
    fn write_u128(&mut self, k: u128) {
        self.0 = mix(k);
    }
}
type Flocks = HashMap<u128, u128, BuildHasherDefault<Quick>>;

/// Compare one step of a flock with every height stepped separately.
fn test(rom: &Rom, scouts: &[Scout], blur: Blur, threads: usize) {
    let seen = &Contact::new(rom, blur);
    let exact = !(blur.plane || blur.speed || blur.wings);
    let next = AtomicUsize::new(0);
    let (steps, splits): (u64, u64) = std::thread::scope(|s| {
        let jobs: Vec<_> = (0..threads).map(|_| s.spawn(|| {
            let (mut steps, mut splits) = (0u64, 0u64);
            loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(scout) = scouts.get(i) else { return (steps, splits) };
                let mut g = scout.game;
                for (t, &input) in scout.inputs.iter().enumerate() {
                    if (t + i) % 5 == 0 {
                        for keys in 0..8u8 {
                            if keys & 3 == 3 {
                                continue;
                            }
                            let mut single: HashMap<Game, u128> = HashMap::new();
                            for y in 0x14..=0x7D {
                                let mut n = Game { y, ..g };
                                n.step(rom, keys);
                                steps += 1;
                                if n.stun[0] != 0 || n.hit[0] && !n.is_barn {
                                    continue; // crashed, or about to
                                }
                                if n.done {
                                    // nothing after the finish matters
                                    *single.entry(Game { done: true, ..Default::default() }).or_default() |= 1;
                                    continue;
                                }
                                let (n, bit) = settled(n, rom, seen);
                                *single.entry(n).or_default() |= bit;
                            }
                            let mut flock: HashMap<Game, u128> = HashMap::new();
                            let from = settled(g, rom, seen).0;
                            let (choices, count) = seen.choices(&from);
                            let even = from.frame % 2 == 1;
                            // the same inputs, or with blurred speeds any choice in the same direction
                            for &c in choices[..count].iter().filter(|c| {
                                c.0 & 3 == keys & 3 && (!even || blur.speed && from.vx == 37 || c.0 == keys)
                            }) {
                            step(&from, SKY, c, rom, seen, |n, m| {
                                if n.done {
                                    *flock.entry(Game { done: true, ..Default::default() }).or_default() |= 1;
                                } else {
                                    assert!(unpack(pack(&n, rom), t as u16 + 1, rom) == n, "packing changed a state");
                                    *flock.entry(n).or_default() |= m;
                                }
                            });
                            }
                            let covered = single.iter().all(|(n, m)| flock.get(n).map_or(false, |f| f & m == *m));
                            assert!(covered && (!exact || single == flock), "flock differs at frame {t} with keys {keys}:\n{single:?}\n{flock:?}");
                            splits += (flock.len() > 1) as u64;
                        }
                    }
                    g.step(rom, input);
                }
                assert!(g.done);
            }
        })).collect();
        jobs.into_iter().map(|j| j.join().unwrap()).fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1))
    });
    println!("{} blurred: flocks {} with the simulator on {steps} single steps, {splits} flocks split by contact",
             if exact { "nothing" } else { "some" }, if exact { "agree exactly" } else { "lose nothing compared" });
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let value = |f: &str| args.iter().position(|a| a == f).map(|i| args[i + 1].clone());
    let data = std::fs::read(&args[0]).expect("cannot read the ROM");
    let (rom, quiet) = (&Rom::new(&data), Rom::new(&data).without_geese());
    let limit: u16 = args[1].parse().expect("usage: prove ROM FRAMES");
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get().saturating_sub(2).max(1));
    let only = |f: &str, v: u8| value(f).map_or(true, |w| w.split(',').any(|w| w.parse() == Ok(v)));
    assert!(rom.groups.iter().all(|&g| g == 4) && rom.spawns[0] == 0);
    let mut scouts: Vec<Scout> = value("--scouts").map_or(vec![], |f| {
        std::fs::read_to_string(f).unwrap().lines().map(|l| Scout::read(l, rom)).collect()
    });
    if args.iter().any(|a| a == "--test") {
        for blur in [Blur::default(), Blur { plane: true, ..Default::default() }, Blur { plane: true, speed: true, wings: false },
                     Blur { plane: true, speed: true, wings: true }] {
            test(rom, &scouts, blur, threads);
        }
        return;
    }

    let blurred = value("--blur").unwrap_or_default();
    let has = |w: &str| blurred.split(',').any(|b| b == w);
    let seen = &Contact::new(rom, Blur { plane: has("plane"), speed: has("speed"), wings: has("wings") });
    let clock = Instant::now();
    let mut entry: Vec<Option<Small>> = (0..LAST + 2).map(|_| None).collect();
    let mut row = vec![NONE; BLOCK * BLOCKS];
    entry[LAST + 1] = Some(Small::new(&row, threads));
    // slowed[o][x]: fewest frames left from there at 16/16 px per frame, at any height
    let mut slowed = vec![vec![NONE; 184]; LAST + 1];
    for o in (1..=LAST).rev() {
        row = solve(&quiet, o, &row, 16, Extra::default(), threads, |x, inside, clear| {
            for r in [inside, clear].into_iter().flatten() {
                let least = (0..36).flat_map(|i| &r[i * NVX * BLOCK..][..BLOCK]).min().unwrap();
                slowed[o][x] = slowed[o][x].min(*least);
            }
        });
        entry[o] = Some(Small::new(&row, threads));
    }
    drop(row);
    let after_crash = crash_table(rom, &slowed);

    let mut groups: Vec<Group> = (0..24u8)
        .map(|i| (i / 8, i % 8))
        .filter(|&(m, w)| only("--mill", m) && only("--wings", w) && (w == 0 || !seen.blur.wings))
        .map(|(mill, wings)| Group {
            mill,
            wings,
            tick: 0,
            layer: vec![(0..if seen.blur.plane { 1 } else { 3 }).map(|plane| {
                let (g, bit) = settled(Game::new(rom, wings, mill, plane), rom, seen);
                assert!(unpack(pack(&g, rom), 0, rom) == g);
                (pack(&g, rom), bit)
            }).collect()],
            total: 0,
            widest: 0,
            crash: u16::MAX,
            answer: None,
        })
        .collect();
    println!("at most {limit} frames ({}.{:02}); {} windmill/wing phases; table ready ({:.0?})",
             limit as u32 * 427 / 25600, limit as u32 * 427 / 256 % 100, groups.len(), clock.elapsed());
    let (flown, mut checks) = (scouts.len(), 0u64);
    let mut points: HashMap<usize, Checkpoints> = HashMap::new();
    for o in 1..=LAST {
        points.retain(|&p, _| p + 1 >= o);
        points.insert(o, Checkpoints::new(&quiet, o, &entry[o + 1].as_ref().unwrap().row(), seen.blur, threads));

        // The scouts: each step must survive as a flock, and must pass the table.
        for s in &mut scouts {
            while !s.game.done && s.game.obstacle as usize <= o {
                let (before, bit) = settled(s.game, rom, seen);
                let k = s.inputs[s.game.ticks as usize];
                s.game.step(rom, k);
                let (after, height) = settled(s.game, rom, seen);
                let mut same = false;
                let (choices, count) = seen.choices(&before);
                for &c in &choices[..count] {
                    step(&before, bit, c, rom, seen, |n, m| same |= n.done && s.game.done || n == after && m & height != 0);
                }
                assert!(same, "a scout was lost by a flock step");
                if s.game.ticks > FIRST as u16 && !s.game.done && after.obstacle as usize <= o {
                    let left = s.inputs.len() as u16 - s.game.ticks;
                    assert!(points[&(after.obstacle as usize)].keep(&after, height, left) == height, "the table would drop a scout");
                    checks += 1;
                }
            }
        }
        for g in groups.iter_mut().filter(|g| g.answer.is_none()) {
            g.advance(o, limit, rom, seen, &points, &after_crash, threads);
            if let Some(found) = g.answer {
                println!("  windmill {} wings {}: {} frame {}; {} flocks, {} at once; a crash would need {}+ ({:.0?})", g.mill, g.wings,
                         if found { "THERE IS A RUN, finishing on" } else { "no run; last states died on" },
                         g.tick, g.total, g.widest, g.crash, clock.elapsed());
            }
        }
        let open: Vec<_> = groups.iter().filter(|g| g.answer.is_none()).collect();
        let held: usize = open.iter().flat_map(|g| &g.layer).map(|v| v.len()).sum();
        println!("obstacle {o}: {} phases open, {held} flocks waiting, widest so far {} ({:.0?})", open.len(),
                 groups.iter().map(|g| g.widest).max().unwrap(), clock.elapsed());
        if open.is_empty() {
            break;
        }
    }
    let home = scouts.iter().filter(|s| s.game.done).count();
    let count = |a| groups.iter().filter(|g| g.answer == a).count();
    println!("RESULT for {limit} frames: {} phases have a run, {} have none, {} undecided. A run with a crash would need {}+ frames.",
             count(Some(true)), count(Some(false)), count(None), groups.iter().map(|g| g.crash).min().unwrap());
    println!("scouts: {home} of {flown} home, {checks} table checks, none lost; {} flocks in all ({:.0?})",
             groups.iter().map(|g| g.total).sum::<u64>(), clock.elapsed());
}

/// fewest[o][x]: frames left, at least, for a plane that crashes at that place.
///
/// For 35 frames it drifts 1 pixel per frame, forwards or back. Its speed is then 4/16 at most.
/// Its speed must next pass 16/16: at once if a goose is hit on that very frame, and otherwise by
/// speeding up, which takes at least 23 more frames and covers at most 16 pixels.
fn crash_table(rom: &Rom, slowed: &[Vec<u16>]) -> Vec<Vec<u16>> {
    let end = |o: usize| if rom.course[o] == 2 { 0xB7i32 } else { 0x9F };
    let least = |o: usize, x: i32, ahead: i32| {
        (-35..=ahead).map(|d| {
            let (mut o, mut x) = (o, (x - d).min(end(o)));
            while x < 0 {
                o += 1;
                if o > LAST {
                    return 0;
                }
                x += end(o) + 1;
            }
            slowed[o][x as usize]
        }).min().unwrap()
    };
    (0..=LAST).map(|o| (0..184).map(|x| {
        if o == 0 || x > end(o) { NONE } else { (35 + least(o, x, 37)).min(58 + least(o, x, 53)) }
    }).collect()).collect()
}

struct Group {
    mill: u8,
    wings: u8,
    tick: u16,
    layer: Vec<Vec<(u128, u128)>>,
    total: u64,
    widest: usize,
    crash: u16, // least total for a run that crashes somewhere
    answer: Option<bool>,
}

impl Group {
    /// Step until some state needs the table of an obstacle after `top`.
    fn advance(&mut self, top: usize, limit: u16, rom: &Rom, seen: &Contact, points: &HashMap<usize, Checkpoints>, after_crash: &[Vec<u16>], threads: usize) {
        loop {
            let mut places = vec![[false; 256]; LAST + 2];
            self.layer.iter().flatten().for_each(|f| {
                let (o, x) = place(f.0);
                places[o][x] = true;
            });
            let mut furthest = 0;
            for (o, row) in places.iter().enumerate() {
                for x in (0..184).filter(|&x| row[x]) {
                    furthest = furthest.max(o + (x < 3 && o < LAST) as usize);
                    // nothing can be touched before frame 48: see `openings` in bound.rs
                    if self.tick >= FIRST as u16 {
                        self.crash = self.crash.min(self.tick + after_crash[o][x]);
                    }
                }
            }
            if furthest > top {
                return;
            }
            self.tick += 1;
            let (tick, layer) = (self.tick, &self.layer);
            let pieces: Vec<&[(u128, u128)]> = layer.iter().flat_map(|v| v.chunks(PIECE)).collect();
            let mut shards: Vec<Flocks> = (0..threads).map(|_| Flocks::default()).collect();
            let found = AtomicUsize::new(0);
        for round in pieces.chunks(ROUND / PIECE) {
            let next = AtomicUsize::new(0);
            let parts: Vec<Vec<Vec<(u128, u128)>>> = std::thread::scope(|s| {
                let jobs: Vec<_> = (0..threads).map(|_| s.spawn(|| {
                    let mut out: Vec<Vec<(u128, u128)>> = vec![vec![]; threads];
                    while let Some(piece) = round.get(next.fetch_add(1, Ordering::Relaxed)) {
                        for &(packed, mask) in *piece {
                            let g = unpack(packed, tick - 1, rom);
                            let (choices, count) = seen.choices(&g);
                            for &c in &choices[..count] {
                                step(&g, mask, c, rom, seen, |n, mut mask| {
                                    if n.done {
                                        found.store(1, Ordering::Relaxed);
                                        return;
                                    }
                                    if tick > FIRST as u16 {
                                        mask = points[&(n.obstacle as usize)].keep(&n, mask, limit - tick);
                                    }
                                    if mask != 0 {
                                        let key = pack(&n, rom);
                                        out[(mix(key) >> 40) as usize % threads].push((key, mask));
                                    }
                                });
                            }
                        }
                    }
                    out
                })).collect();
                jobs.into_iter().map(|j| j.join().unwrap()).collect()
            });
            std::thread::scope(|s| {
                for (t, shard) in shards.iter_mut().enumerate() {
                    let parts = &parts;
                    s.spawn(move || {
                        for &(key, mask) in parts.iter().flat_map(|p| &p[t]) {
                            *shard.entry(key).or_default() |= mask;
                        }
                    });
                }
            });
        }
            self.layer = std::thread::scope(|s| {
                let jobs: Vec<_> = shards.into_iter().map(|m| s.spawn(|| m.into_iter().collect::<Vec<_>>())).collect();
                jobs.into_iter().map(|j| j.join().unwrap()).collect()
            });
            let size: usize = self.layer.iter().map(|v| v.len()).sum();
            self.total += size as u64;
            self.widest = self.widest.max(size);
            let found = found.into_inner() != 0;
            if found || size == 0 || tick == limit {
                self.answer = Some(found);
                self.layer = vec![];
                return;
            }
            if size > LARGEST {
                println!("STOPPED: windmill {} wings {} at frame {tick} is too big for memory", self.mill, self.wings);
                std::process::exit(2);
            }
        }
    }
}
