//! Search the full game, geese included, for a run of at most N frames.
//!
//!   cargo run --release --bin search -- ROM N [LAST_N] [--start MILL,PLANE,WINGS] [--scouts FILE]
//!                                          [--beam M] [--save FILE] [--near FILE [--within Y]]
//!
//! With LAST_N, tries N, N+1, ... until a run is found. Without --start, all 72 starts are
//! searched together. Every distinct state is followed, frame by frame. A state is dropped only
//! when the goose-free table shows that it cannot finish by frame N, or when it crashes or misses
//! a barn (`exclusions.rs`: a run that crashes needs at least 1951 frames, so from N = 1951 up the
//! answer is only about runs without crashes). If nothing is left, no such run exists.
//!
//! --beam M [--save FILE] keeps only the M most promising states on each frame. That can find runs
//! but proves nothing when it does not. A run that it finds is flown again in the plain simulator
//! and saved as MILL,PLANE,WINGS INPUTS, the same format as a scout.
//!
//! --near keeps only planes within Y (8) pixels of the height given for each frame, one per line, as
//! written by `decide --trace --heights FILE`. Like a beam, this can find runs but not rule them out.
//!
//! Scouts are known finishing runs (see `make_scouts.py`) that check the search itself. Each is
//! flown through the same steps, and the search stops with an error if the table ever claims
//! that a scout cannot finish when it did, or if tidying a state changes when it finishes.
//! --scouts-only flies them all to the end without searching: use a large N.
use barnstorming::{table::*, *};
use std::collections::HashMap;
use std::time::Instant;

const GAP: usize = 24; // pixels between checkpoints, where states are compared with the table
const FAR: u8 = 255;

const SLOW: usize = (24 - VX0) * BLOCK; // states below 24/16 px per frame, which come first
const GROUP: usize = NVX * BLOCK;

/// Exact frames left at the checkpoints of one obstacle, as (smallest value, difference from it).
/// Only states at 24/16 px per frame or faster are kept: slower ones, which occur just after a
/// goose hit, are compared with the smallest value of the whole row instead.
struct Checkpoints(HashMap<(usize, bool), (u16, Vec<u8>)>);

impl Checkpoints {
    fn new(rom: &Rom, o: usize, after: &Row, threads: usize) -> Checkpoints {
        let mut rows = HashMap::new();
        solve(rom, o, after, 16, Extra::default(), threads, |x, inside, clear| {
            if x % GAP < 3 {
                let (row, touched) = inside.map_or_else(|| (clear.unwrap(), false), |r| (r, true));
                let size = row.len().div_ceil(threads);
                let least = std::thread::scope(|s| {
                    let jobs: Vec<_> = row.chunks(size).map(|c| s.spawn(|| *c.iter().min().unwrap())).collect();
                    jobs.into_iter().map(|j| j.join().unwrap()).min().unwrap()
                });
                let mut small = vec![FAR; row.len() / GROUP * (GROUP - SLOW)];
                std::thread::scope(|s| {
                    for (to, from) in small.chunks_mut(GROUP - SLOW).zip(row.chunks(GROUP)) {
                        s.spawn(move || to.iter_mut().zip(&from[SLOW..]).for_each(|(t, &f)| *t = (f - least).min(FAR as u16) as u8));
                    }
                });
                rows.insert((x, touched), (least, small));
            }
        });
        Checkpoints(rows)
    }

    /// Fewest frames left without geese, or None if this is not a checkpoint.
    fn left(&self, g: &Game) -> Option<u16> {
        let x = if g.is_barn { g.barn_x } else { g.x[0] } as usize;
        if x % GAP >= 3 {
            return None;
        }
        let touched = g.is_barn && g.hit[0];
        Some(match self.0.get(&(x, touched)) {
            None => NONE,
            Some((least, _)) if g.vx < 24 => *least,
            Some((least, row)) => {
                let i = index(g);
                match row[i / GROUP * (GROUP - SLOW) + i % GROUP - SLOW] {
                    FAR => NONE,
                    v => least + v as u16,
                }
            }
        })
    }
}

/// Barns left once obstacle o has been counted, if none was missed.
fn barns_after(rom: &Rom, o: usize) -> u8 {
    10 - (0..=o).filter(|&i| rom.course[i] == 2).count() as u8
}

/// Clear what cannot affect the rest of the run, so that more states become identical.
fn tidy(g: &mut Game, rom: &Rom) {
    let o = g.obstacle as usize;
    let counted = g.is_barn && g.barns == barns_after(rom, o);
    g.dy = 0; // worked out afresh every frame
    g.sprite = [0; 4]; // likewise
    g.index = [0; 4]; // only picks the next group, and all groups are the same in Game 1
    // A second count needs 80 frames since the last. That only matters if the next obstacle is a
    // barn too: any other takes at least 68 frames, and a barn is first touched 48 frames later.
    if !g.is_barn {
        g.barn_wait = 0;
    } else if rom.course[o + 1] != 2 && counted {
        g.barn_wait = 80;
    }
}

/// A tidied state in 16 bytes. The frame number is the same for a whole layer, so it is left out.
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
    for (v, bits) in [(g.barn_wait, 7), (g.spawn, 4), (g.active, 3), (g.dx as u8, 2), (g.hit[0] as u8, 1),
                      (if g.is_barn { g.barn_x } else { g.x[0] }, 8), (g.obstacle, 5), (g.wings, 3), (g.mill, 2),
                      (g.plane, 2), (g.fy, 4), (g.fx, 4), (g.vx, 6), (g.vy, 5), (g.y, 7)] {
        put(v, bits);
    }
    k
}

fn unpack(mut k: u128, tick: u16, rom: &Rom) -> Game {
    let mut take = |bits: u32| {
        let v = (k & ((1 << bits) - 1)) as u8;
        k >>= bits;
        v
    };
    let (y, vy, vx, fx, fy) = (take(7), take(5), take(6), take(4), take(4));
    let (plane, mill, wings, obstacle, at) = (take(2), take(2), take(3), take(5), take(8));
    let (touched, dx, active, spawn, barn_wait) = (take(1) == 1, take(2) as i8, take(3), take(4), take(7));
    let counted = take(1);
    let kind = rom.course[obstacle as usize];
    let is_barn = kind == 2;
    let mut g = Game {
        ticks: tick, frame: tick as u8, y, vy, vx, dx, fy, fx, plane, mill, wings,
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

/// Mix a packed state into a 64-bit hash, to share states out between threads.
fn mix(k: u128) -> u64 {
    let h = (k as u64 ^ (k >> 64) as u64).wrapping_mul(0x9E3779B97F4A7C15);
    let h = (h ^ h >> 32 ^ (k >> 71) as u64).wrapping_mul(0xD6E8FEB86659FD93);
    h ^ h >> 32
}

#[derive(Default, Clone, Copy)]
struct Quick(u64);
impl std::hash::Hasher for Quick {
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
type Set = std::collections::HashSet<u128, std::hash::BuildHasherDefault<Quick>>;

struct Scout {
    tidied: Game,
    inputs: Vec<u8>,
    finish: u16,
}

impl Scout {
    fn read(line: &str, rom: &Rom) -> Scout {
        let (start, inputs) = line.split_once(' ').unwrap();
        let v: Vec<u8> = start.split(',').map(|v| v.parse().unwrap()).collect();
        let inputs: Vec<u8> = inputs.bytes().map(|b| b - b'0').collect();
        let first = Game::new(rom, v[2], v[0], v[1]);
        let mut g = first;
        inputs.iter().for_each(|&k| g.step(rom, k));
        assert!(g.done && g.ticks as usize == inputs.len(), "a scout does not finish");
        Scout { tidied: first, inputs, finish: g.ticks }
    }
}

/// A state on the next frame, the frame it could finish on without geese, and how it was reached.
#[derive(Clone, Copy)]
struct Item {
    key: u128,
    bound: u16,
    from: u32, // place in the previous layer * 8 + inputs
}

/// Fly a found run again, from the original start and without tidying, and save it.
fn rebuild(rom: &Rom, starts: &[Game], history: &[Vec<u32>], last: u32, file: Option<&str>) {
    let (mut at, mut inputs) = (last, vec![]);
    for layer in history.iter().rev() {
        inputs.push((at & 7) as u8);
        at = layer[(at >> 3) as usize];
    }
    inputs.push((at & 7) as u8);
    inputs.reverse();
    let first = starts[(at >> 3) as usize];
    let mut g = first;
    let mut hits = 0;
    for &k in &inputs {
        let was = g.stun;
        g.step(rom, k);
        hits += (1..4).filter(|&i| g.stun[i] > was[i]).count();
    }
    assert!(g.done && g.ticks as usize == inputs.len());
    let digits: String = inputs.iter().map(|k| (b'0' + k) as char).collect();
    println!("rebuilt in the plain simulator: {} frames, {}.{:02}, {hits} goose hits, start {},{},{}",
             g.ticks, g.hundredths() / 100, g.hundredths() % 100, first.mill, first.plane, first.wings);
    if let Some(f) = file {
        std::fs::write(f, format!("{},{},{} {digits}\n", first.mill, first.plane, first.wings)).unwrap();
    }
}

enum Answer {
    Found,
    Nothing,
}

fn search(rom: &Rom, quiet: &Rom, entry: &[Option<Small>], starts: &[Game], limit: u16, scouts: &[String], beam: Option<usize>, save: Option<&str>, near: &[i32], within: i32, threads: usize) -> Answer {
    let clock = Instant::now();
    let mut scouts: Vec<Scout> = scouts.iter().map(|l| Scout::read(l, rom)).collect();
    let (flown, mut checks, mut arrived) = (scouts.len(), 0u64, 0);
    let mut layer: Vec<u128> = starts.iter().map(|g| {
        let mut g = *g;
        tidy(&mut g, rom);
        assert!(unpack(pack(&g, rom), 0, rom) == g);
        pack(&g, rom)
    }).collect();
    let mut bounds = vec![0u16; layer.len()];
    let mut history: Vec<Vec<u32>> = vec![];
    let mut points: HashMap<usize, Checkpoints> = HashMap::new();
    let (mut total, mut widest) = (0u64, 0);
    for tick in 1..=limit {
        // Tables for the obstacles now in play. The table starts at 24/16 px per frame.
        if tick > FIRST as u16 {
            let place = |g: &Game| (g.obstacle as usize, if g.is_barn { g.barn_x } else { g.x[0] });
            let (lo, hi) = layer.iter().map(|&k| place(&unpack(k, tick, rom))).fold((99, 0), |(a, b), (o, x)| (a.min(o), b.max(o + (x < 3) as usize)));
            let lo = if starts.is_empty() { 0 } else { lo };
            let hi = if starts.is_empty() { scouts.iter().map(|s| place(&s.tidied).0).max().unwrap() } else { hi };
            let lo = scouts.iter().map(|s| s.tidied.obstacle as usize).filter(|&o| o + 1 >= lo).min().unwrap_or(lo).min(lo);
            points.retain(|&o, _| o >= lo);
            for o in lo.max(1)..=hi.min(LAST) {
                points.entry(o).or_insert_with(|| Checkpoints::new(quiet, o, &entry[o + 1].as_ref().unwrap().row(), threads));
            }
        }
        for s in &mut scouts {
            s.tidied.step(rom, s.inputs[tick as usize - 1]);
            assert!(s.tidied.done == (tick == s.finish), "tidying changed when a scout finishes");
            tidy(&mut s.tidied, rom);
            assert!(s.tidied.done || unpack(pack(&s.tidied, rom), tick, rom) == s.tidied, "packing changed a scout");
            if let (true, Some(p)) = (!s.tidied.done && tick > FIRST as u16, points.get(&(s.tidied.obstacle as usize))) {
                if let Some(left) = p.left(&s.tidied) {
                    assert!(tick + left <= s.finish, "the table would wrongly drop a scout");
                    checks += 1;
                }
            }
        }
        arrived += scouts.iter().filter(|s| s.tidied.done).count();
        scouts.retain(|s| !s.tidied.done);

        // One frame for every state, then share the results out by hash to remove duplicates.
        let size = layer.len().div_ceil(threads).max(1);
        let (points_ref, bounds_ref) = (&points, &bounds);
        let parts: Vec<(Vec<Vec<Item>>, Option<u32>)> = std::thread::scope(|s| {
            let jobs: Vec<_> = layer.chunks(size).enumerate().map(|(c, chunk)| s.spawn(move || {
                let mut out: Vec<Vec<Item>> = vec![vec![]; threads];
                let mut finished = None;
                let keys: &[u8] = if tick % 2 == 0 {
                    &[FIRE, UP | FIRE, DOWN | FIRE, 0, UP, DOWN]
                } else {
                    &[FIRE, UP | FIRE, DOWN | FIRE] // the button is not read on odd frames
                };
                for (i, &packed) in chunk.iter().enumerate() {
                    let place = c * size + i;
                    let g = unpack(packed, tick - 1, rom);
                    for &k in keys {
                        let mut n = g;
                        n.step(rom, k);
                        let from = (place as u32) << 3 | k as u32;
                        let mut bound = bounds_ref[place];
                        if n.done {
                            finished = Some(from);
                        }
                        // A beam also skips goose hits: they cost too much to be promising.
                        if near.get(tick as usize - 1).is_some_and(|y| (n.y as i32 - y).abs() > within) {
                            continue;
                        }
                        if n.done || n.stun[0] != 0 || beam.is_some() && n.hit[1..] != [false; 3] {
                            continue;
                        }
                        tidy(&mut n, rom);
                        if tick > FIRST as u16 {
                            if let Some(left) = points_ref[&(n.obstacle as usize)].left(&n) {
                                bound = bound.max(tick + left); // it can only rise along a run
                                if bound > limit {
                                    continue;
                                }
                            }
                        }
                        let key = pack(&n, rom);
                        out[(mix(key) >> 40) as usize % threads].push(Item { key, bound, from });
                    }
                }
                (out, finished)
            })).collect();
            jobs.into_iter().map(|j| j.join().unwrap()).collect()
        });
        let finished = parts.iter().find_map(|p| p.1);
        let mut items: Vec<Vec<Item>> = std::thread::scope(|s| {
            let parts = &parts;
            let jobs: Vec<_> = (0..threads).map(|t| s.spawn(move || {
                let mut seen = Set::default();
                let mut kept: Vec<Item> = parts.iter().flat_map(|p| &p.0[t]).copied().filter(|i| seen.insert(i.key)).collect();
                if let Some(m) = beam.map(|b| b / threads).filter(|&m| m < kept.len()) {
                    // Lowest bound first; the hash breaks ties at random.
                    kept.select_nth_unstable_by_key(m, |i| (i.bound, mix(i.key ^ 0x5bd1e995)));
                    kept.truncate(m);
                }
                kept
            })).collect();
            jobs.into_iter().map(|j| j.join().unwrap()).collect()
        });
        drop(parts);
        if let Some(last) = finished {
            if beam.is_some() {
                rebuild(rom, starts, &history, last, save);
            }
        }
        if beam.is_some() {
            history.push(items.iter().flatten().map(|i| i.from).collect());
        }
        bounds = items.iter().flatten().map(|i| i.bound).collect();
        layer = items.iter().flatten().map(|i| i.key).collect();
        items.clear();
        total += layer.len() as u64;
        widest = widest.max(layer.len());
        if starts.is_empty() && !scouts.is_empty() && tick < limit {
            continue;
        }
        if finished.is_some() || layer.is_empty() || tick == limit {
            let how = if finished.is_some() { "FOUND a run of" } else if beam.is_some() { "Beam found nothing (no proof) within" } else { "NO run within" };
            println!("{how} {} frames. Reached frame {tick}; {total} states, {widest} at once; {arrived} of {flown} scouts home, {checks} checks, none dropped ({:.0?})",
                     if finished.is_some() { tick } else { limit }, clock.elapsed());
            return if finished.is_some() { Answer::Found } else { Answer::Nothing };
        }
        if tick % 25 == 0 {
            let games = || layer.iter().map(|&k| unpack(k, tick, rom));
            let hi = games().map(|g| g.obstacle).max().unwrap();
            let phases: std::collections::HashSet<_> = games().map(|g| (g.mill, g.wings)).collect();
            println!("  frame {tick}: {} states, {} of 24 windmill/wing phases, up to obstacle {hi}, best possible {} ({:.0?})", layer.len(), phases.len(), bounds.iter().min().unwrap(), clock.elapsed());
        }
        if layer.len() > 80_000_000 {
            println!("STOPPED at frame {tick}: {} states is too many for memory ({:.0?})", layer.len(), clock.elapsed());
            std::process::exit(2);
        }
    }
    unreachable!()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let value = |f: &str| args.iter().position(|a| a == f).map(|i| args[i + 1].clone());
    let data = std::fs::read(&args[0]).expect("cannot read the ROM");
    let (rom, quiet) = (Rom::new(&data), Rom::new(&data).without_geese());
    let beam: Option<usize> = value("--beam").map(|v| v.parse().unwrap());
    let save = value("--save");
    let near: Vec<i32> = value("--near").map_or(vec![], |f| std::fs::read_to_string(f).unwrap().lines().map(|l| l.parse().unwrap()).collect());
    let within: i32 = value("--within").map_or(8, |v| v.parse().unwrap());
    assert!(near.is_empty() || beam.is_some(), "--near needs --beam: it proves nothing");
    let limit: u16 = args[1].parse().expect("usage: search ROM FRAMES");
    let last: u16 = args.get(2).and_then(|a| a.parse().ok()).unwrap_or(limit);
    let starts: Vec<Game> = match value("--start") {
        Some(v) => {
            let v: Vec<u8> = v.split(',').map(|v| v.parse().unwrap()).collect();
            vec![Game::new(&rom, v[2], v[0], v[1])]
        }
        None if args.iter().any(|a| a == "--scouts-only") => vec![],
        None => (0..72).map(|i| Game::new(&rom, i % 8, i / 24, i / 8 % 3)).collect(),
    };
    let scouts: Vec<String> = value("--scouts").map_or(vec![], |f| std::fs::read_to_string(f).unwrap().lines().map(String::from).collect());
    assert!(rom.groups.iter().all(|&g| g == 4) && rom.spawns[0] == 0);
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get().saturating_sub(2).max(1));
    let clock = Instant::now();
    let mut entry: Vec<Option<Small>> = (0..LAST + 2).map(|_| None).collect();
    let mut row = vec![NONE; BLOCK * BLOCKS];
    entry[LAST + 1] = Some(Small::new(&row, threads));
    for o in (2..=LAST).rev() {
        row = solve(&quiet, o, &row, 16, Extra::default(), threads, |_, _, _| {});
        entry[o] = Some(Small::new(&row, threads));
    }
    drop(row);
    println!("table ready ({:.0?}); {} starts", clock.elapsed(), starts.len());
    for n in limit..=last {
        println!("at most {n} frames ({}.{:02}):", n as u32 * 427 / 25600, n as u32 * 427 / 256 % 100);
        if let Answer::Found = search(&rom, &quiet, &entry, &starts, n, &scouts, beam, save.as_deref(), &near, within, threads) {
            break;
        }
    }
}
