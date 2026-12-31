//! Exact fastest time on the course without geese, by working backwards from the last barn.
//!
//!   cargo run --release --bin bound -- ROM [--no-windmills] [--hits] [--opposite]
//!
//! For every state at 24/16 px per frame or faster, this computes the fewest frames left until
//! the tenth barn is counted. Nothing is pruned or approximated. After the first 48 frames the
//! plane cannot drop below that speed without a goose hit or a crash. --hits also allows a goose
//! hit on any frame, even with no goose there, which covers every run that has them. Runs that
//! crash or miss a barn are left out: `exclusions.rs` shows that they are too slow to matter.
//!
//! Without --hits, the best run is then rebuilt with the ordinary simulator, as a check on the table.
//! --opposite also allows up and down to be held together, which a real joystick cannot do.
use barnstorming::*;
use std::collections::HashMap;

const NONE: u16 = 60000; // cannot finish
const Y0: usize = 0x14;
const NY: usize = 0x7D - Y0 + 1;
const VX0: usize = 16; // the speed after a goose hit
const NVX: usize = 22;
const VY: [usize; 6] = [0, 5, 10, 15, 20, 23];
const BLOCK: usize = 16 * 6 * 16 * NY; // [fx][vy][fy][y], within [plane][phase][vx]
const BLOCKS: usize = 3 * 12 * NVX;
const FIRST: usize = 48; // frames needed to reach 24/16 px per frame
const LAST: usize = 26; // the tenth barn

type Row = Vec<u16>;

fn block(plane: usize, phase: usize, vx: usize) -> usize {
    ((plane * 12 + phase) * NVX + vx - VX0) * BLOCK
}

fn cell(fx: usize, vy: usize, fy: usize) -> usize {
    ((fx * 6 + vy) * 16 + fy) * NY
}

fn index(g: &Game) -> usize {
    let vy = VY.iter().position(|&v| v == g.vy as usize).unwrap();
    let phase = g.mill as usize * 4 + g.frame as usize % 4;
    block(g.plane as usize, phase, g.vx as usize) + cell(g.fx as usize, vy, g.fy as usize) + g.y as usize - Y0
}

/// Fill one row (all states at one position): one frame plus the best of the reachable states.
/// `from(dx)` is the row that a move of dx pixels leads to. Then `contact` is called as
/// contact(plane, windmill picture, position in the row, values by height).
fn fill<'a>(out: &mut Row, from: impl Fn(usize) -> &'a Row, contact: impl Fn(usize, usize, usize, &mut [u16]) + Sync,
            floor: usize, opposite: bool, threads: usize) {
    let hits = floor < 24;
    let next: [&Row; 4] = [from(1), from(1), from(2), from(3)];
    let (next, contact) = (&next, &contact);
    let mut jobs: Vec<Vec<(usize, &mut [u16])>> = (0..threads).map(|_| vec![]).collect();
    for (b, chunk) in out.chunks_mut(BLOCK).enumerate() {
        jobs[b % threads].push((b, chunk));
    }
    std::thread::scope(|s| {
        for job in jobs {
            s.spawn(move || {
                for (b, chunk) in job {
                    if b % NVX + VX0 < floor {
                        continue; // not needed
                    }
                    fill_block(b, chunk, next, None, hits, opposite);
                    for (i, run) in chunk.chunks_mut(NY).enumerate() {
                        contact(b / NVX / 12, b / NVX % 12 / 4, b * BLOCK + i * NY, run);
                    }
                }
            });
        }
    });
    if !hits {
        return;
    }
    // At 15/16 px per frame the plane can move 0 pixels, which leads back into this row. That
    // needs fx = 0 and leads to fx = 15, from where every move is at least 1 pixel. So fx = 0 is
    // done again, now that the rest of the row is ready.
    let mut still = vec![NONE; 36 * BLOCK];
    for i in 0..36 {
        still[i * BLOCK + cell(15, 0, 0)..][..BLOCK / 16].copy_from_slice(&out[i * NVX * BLOCK + cell(15, 0, 0)..][..BLOCK / 16]);
    }
    let still = &still;
    let mut jobs: Vec<Vec<(usize, &mut [u16])>> = (0..threads).map(|_| vec![]).collect();
    for (b, chunk) in out.chunks_mut(BLOCK).enumerate() {
        jobs[b % threads].push((b, &mut chunk[..BLOCK / 16]));
    }
    std::thread::scope(|s| {
        for job in jobs {
            s.spawn(move || {
                for (b, chunk) in job {
                    fill_block(b, chunk, next, Some(still), hits, opposite);
                    for (i, run) in chunk.chunks_mut(NY).enumerate() {
                        contact(b / NVX / 12, b / NVX % 12 / 4, b * BLOCK + i * NY, run);
                    }
                }
            });
        }
    });
}

/// `still` holds this row's own states at speed 16, for moves of 0 pixels. If it is given, only
/// the states with fx = 0 are filled.
fn fill_block(b: usize, out: &mut [u16], next: &[&Row; 4], still: Option<&Row>, hits: bool, opposite: bool) {
    let (vx, phase, plane) = (b % NVX + VX0, b / NVX % 12, b / NVX / 12);
    let f = (phase + 1) % 4; // the coming frame, modulo 4
    let even = f % 2 == 0;
    let mill = (phase / 4 + (f == 0) as usize) % 3;
    out.fill(NONE);
    for (fire, hit) in [(true, false), (false, false), (true, true), (false, true)] {
        if !even && !fire || hit && !hits {
            continue; // the button is only read on even frames
        }
        let vx = match (even, fire) {
            (false, _) => vx,
            (_, true) => (vx + 1).min(0x25),
            (_, false) if vx < 0x18 => vx + 1,
            (_, false) => (vx - 1).max(0x18),
        };
        let vx = if hit { 16 } else { vx };
        let plane = (plane + (even && (fire || f == 0)) as usize) % 3;
        let base = block(plane, mill * 4 + f, vx);
        for fx in 0..if still.is_some() { 1 } else { 16 } {
            for (moving, dirs) in [(false, &[0i32][..]), (true, if opposite { &[-1, 1, 0] } else { &[-1, 1] })] {
                let run = vx - if moving { vx >> 4 } else { 0 } + fx;
                let row = match (run >> 4, still) {
                    (0, None) => continue,
                    (0, Some(s)) => &s[(plane * 12 + mill * 4 + f) * BLOCK..][..BLOCK],
                    (d, _) => &next[d][base..base + BLOCK],
                };
                for vy in 0..6 {
                    let vy2 = match (even, moving) {
                        (false, _) => vy,
                        (_, true) => (vy + 1).min(5),
                        (_, false) => 0,
                    };
                    for fy in 0..16 {
                        let rise = VY[vy2] + fy;
                        let d = rise >> 4;
                        let to = &row[cell(run & 15, vy2, rise & 15)..][..NY];
                        let at = cell(fx, vy, fy);
                        let out = &mut out[at..at + NY];
                        for &dir in dirs {
                            let best = |o: &mut u16, v: u16| *o = (*o).min(v + 1);
                            let d = if dir == 0 { 0 } else { d };
                            if dir <= 0 {
                                out[d..].iter_mut().zip(to).for_each(|(o, &v)| best(o, v));
                                out[..d].iter_mut().for_each(|o| best(o, to[0]));
                            } else {
                                out.iter_mut().zip(&to[d..]).for_each(|(o, &v)| best(o, v));
                                out[NY - d..].iter_mut().for_each(|o| best(o, to[NY - 1]));
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Multiply-and-rotate hashing: much quicker than the default for small keys.
#[derive(Default, Clone, Copy)]
struct Quick(u64);
impl std::hash::Hasher for Quick {
    fn finish(&self) -> u64 {
        self.0 ^ self.0 >> 32
    }
    fn write(&mut self, bytes: &[u8]) {
        for c in bytes.chunks(8) {
            let mut b = [0; 8];
            b[..c.len()].copy_from_slice(c);
            self.0 = (self.0.rotate_left(5) ^ u64::from_le_bytes(b)).wrapping_mul(0x517cc1b727220a95);
        }
    }
}
type Map<V> = HashMap<Game, V, std::hash::BuildHasherDefault<Quick>>;

struct Start {
    states: Vec<(Game, Vec<u8>)>,
}

/// All distinct states after the first 48 frames, each with one way to reach it.
fn openings(rom: &Rom, mill: u8, plane: u8, keys: &[u8]) -> Start {
    let mut layer = vec![(Game::new(rom, 0, mill, plane), vec![])];
    for _ in 0..FIRST {
        let mut next: Map<Vec<u8>> = Map::default();
        for (g, path) in &layer {
            for &k in keys {
                let mut n = *g;
                n.step(rom, k);
                next.entry(n).or_insert_with(|| [&path[..], &[k]].concat());
            }
        }
        layer = next.into_iter().collect();
    }
    Start { states: layer }
}

/// Work back through obstacle o, given the frames left on arriving at the next one. Returns the
/// frames left on arriving at o. `visit(x, inside, clear)` sees each row as it is finished.
fn solve(rom: &Rom, o: usize, after: &Row, floor: usize, opposite: bool, threads: usize,
         mut visit: impl FnMut(usize, Option<&Row>, Option<&Row>)) -> Row {
    let empty = || vec![NONE; BLOCK * BLOCKS];
    let barn = rom.course[o] == 2;
    let mut clear: Vec<Row> = (0..4).map(|_| empty()).collect(); // not touching anything yet
    let mut inside: Vec<Row> = (0..if barn { 4 } else { 0 }).map(|_| empty()).collect();
    let end = if barn { 0xB7 } else { 0x9F };
    for x in 0..=end {
        let inner = barn && x <= 80;
        if inner {
            let mut row = std::mem::take(&mut inside[x % 4]);
            if o == LAST {
                // counted on the next frame
                for run in row.chunks_mut(NY) {
                    for (i, v) in run.iter_mut().enumerate() {
                        *v = if x >= 0x30 && i + Y0 >= 0x64 { 1 } else { NONE };
                    }
                }
            } else {
                let roof = |_: usize, _: usize, _: usize, run: &mut [u16]| {
                    if x >= 0x0C {
                        run[..0x64 - Y0].fill(NONE)
                    }
                };
                fill(&mut row, |d| if d > x { after } else { &inside[(x - d) % 4] }, roof, floor, opposite, threads);
            }
            inside[x % 4] = row;
            visit(x, Some(&inside[x % 4]), None);
        }
        if barn && x < 0x30 {
            continue; // too late to be counted: `clear` stays NONE
        }
        let mut row = std::mem::take(&mut clear[x % 4]);
        let contact = |plane: usize, mill: usize, at_run: usize, run: &mut [u16]| {
            let touch = match rom.course[o] {
                2 => rom.barn[at(1, plane, x)] >> Y0,
                3 => rom.mill[at(mill, plane, x)] >> Y0,
                _ => 0,
            };
            if touch != 0 {
                assert!(inner || !barn);
                for (i, v) in run.iter_mut().enumerate().filter(|(i, _)| touch >> i & 1 != 0) {
                    *v = if barn { inside[x % 4][at_run + i] } else { NONE };
                }
            }
        };
        fill(&mut row, |d| if d > x { after } else { &clear[(x - d) % 4] }, contact, floor, opposite, threads);
        clear[x % 4] = row;
        visit(x, None, Some(&clear[x % 4]));
    }
    std::mem::take(&mut clear[end % 4])
}

/// Try to beat the table: fly random states through one obstacle with the ordinary simulator.
/// No flight may arrive sooner than the table says is possible.
fn challenge(rom: &Rom, entry: &[Row], keys: &[u8]) {
    let mut seed = 1u64;
    let mut random = |n: usize| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((seed >> 33) as usize) % n
    };
    let (mut flights, mut exact, mut near) = (0u64, 0u64, 0u64);
    for i in 0..6_000_000 {
        let o = 2 + random(LAST - 2);
        let is_barn = rom.course[o] == 2;
        let mut g = Game::new(rom, 0, random(3) as u8, random(3) as u8);
        (g.obstacle, g.is_barn, g.mask) = (o as u8, is_barn, rom.course[o] != 0);
        (g.barn_x, g.x[0]) = (if is_barn { 0xB7 } else { 0 }, 0x9F);
        (g.frame, g.y) = (random(4) as u8, (Y0 + random(NY)) as u8);
        (g.vx, g.fx) = (if i % 2 == 0 { 37 } else { 24 + random(14) as u8 }, random(16) as u8);
        (g.vy, g.fy) = (VY[random(6)] as u8, random(16) as u8);
        let promised = entry[o][index(&g)];
        // Aim for a height that suits this obstacle, then for one that suits the next.
        let aim = |kind: u8, r: usize| if kind == 2 { 100 + r % 26 } else { 30 + r % 35 };
        let (a, b) = (aim(rom.course[o], random(1000)), aim(rom.course[o + 1], random(1000)));
        let (turn, sloppy) = (random(160) as u8, random(3) * 4);
        while g.obstacle as usize == o && g.stun[0] == 0 {
            let x = if is_barn { g.barn_x } else { g.x[0] };
            let target = if x > turn { a } else { b };
            let y = g.y as usize;
            let k = if random(100) < sloppy { keys[random(keys.len())] }
                else if y > target + 1 { UP | FIRE } else if y + 1 < target { DOWN | FIRE } else { FIRE };
            let scored = g.barns;
            g.step(rom, k);
            if scored != g.barns { g.barn_wait = 0; }
        }
        if g.stun[0] != 0 || is_barn && g.barns == 10 {
            continue; // crashed or missed the barn
        }
        let left = entry[o + 1][index(&g)];
        if left < NONE {
            let total = g.ticks + left;
            assert!(total >= promised, "beat the table: {total} < {promised} at obstacle {o}");
            flights += 1;
            exact += (total == promised) as u64;
            near += (total <= promised + 2) as u64;
        }
    }
    println!("challenge: {flights} random flights, none beat the table; {exact} equalled it, {near} came within 2 frames");
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |f: &str| args.iter().any(|a| a == f);
    let path = args.iter().find(|a| !a.starts_with("--")).expect("usage: bound ROM [--no-windmills] [--opposite]");
    let (opposite, hits) = (has("--opposite"), has("--hits"));
    let mut rom = Rom::new(&std::fs::read(path).expect("cannot read the ROM")).without_geese();
    if has("--no-windmills") {
        rom = rom.without_windmills();
    }
    let barns: Vec<usize> = (0..64).filter(|&i| rom.course[i] == 2).collect();
    assert_eq!(barns[9], LAST);
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get().saturating_sub(2).max(1));
    let clock = std::time::Instant::now();

    let mut keys = vec![FIRE, UP | FIRE, DOWN | FIRE, 0, UP, DOWN];
    if opposite {
        keys.extend([UP | DOWN, UP | DOWN | FIRE]);
    }
    let starts: Vec<(u8, u8, Start)> = std::thread::scope(|s| {
        let (rom, keys) = (&rom, &keys);
        let jobs: Vec<_> = (0..9u8).map(|i| s.spawn(move || openings(rom, i / 3, i % 3, keys))).collect();
        jobs.into_iter().zip(0..).map(|(j, i)| (i / 3, i % 3, j.join().unwrap())).collect()
    });
    for (_, _, s) in &starts {
        assert!(s.states.iter().all(|(g, _)| g.vx == 24 && g.obstacle == 1 && g.stun == [0; 4]));
    }
    println!("{} opening states ({:.0?})", starts.iter().map(|s| s.2.states.len()).sum::<usize>(), clock.elapsed());

    // entry[o]: frames left on arriving at obstacle o
    let mut entry: Vec<Row> = vec![vec![]; LAST + 2];
    let mut best: Vec<(u16, usize)> = vec![(NONE, 0); 9];
    entry[LAST + 1] = vec![NONE; BLOCK * BLOCKS];
    for o in (1..=LAST).rev() {
        let after = std::mem::take(&mut entry[o + 1]);
        entry[o] = solve(&rom, o, &after, if hits { 16 } else { 24 }, opposite, threads, |x, _, clear| {
            if let (1, Some(clear)) = (o, clear) {
                for (b, (_, _, s)) in best.iter_mut().zip(&starts) {
                    for (i, (g, _)) in s.states.iter().enumerate().filter(|(_, s)| s.0.x[0] as usize == x) {
                        *b = (*b).min((clear[index(g)] + FIRST as u16, i));
                    }
                }
            }
        });
        entry[o + 1] = after;
    }
    println!("table done ({:.0?})", clock.elapsed());

    println!("windmill plane | frames  clock");
    for ((mill, plane, _), (t, _)) in starts.iter().zip(&best) {
        let h = *t as u32 * 427 / 256;
        println!("{mill:8} {plane:5} | {t:6}  {}.{:02}", h / 100, h % 100);
    }

    challenge(&rom, &entry, &keys);
    if hits {
        return;
    }
    // Rebuild the best run with the ordinary simulator.
    let n = (0..9).min_by_key(|&i| best[i].0).unwrap();
    let (total, opening) = best[n];
    let (mut game, mut inputs) = starts[n].2.states[opening].clone();
    // Work through one obstacle at a time, keeping its exact values at checkpoints every 24 pixels.
    // Speeds below 34/16 are left out after the start: if the run needed one, this would fail.
    while !game.done {
        let o = game.obstacle as usize;
        let floor = if o == 1 { 24 } else { 34 };
        let mut store: HashMap<(usize, bool), Row> = HashMap::new();
        solve(&rom, o, &entry[o + 1], floor, opposite, threads, |x, inside, clear| {
            if x % 24 < 3 {
                let (row, touched) = inside.map_or_else(|| (clear.unwrap(), false), |r| (r, true));
                let part = row.chunks(BLOCK * NVX).flat_map(|c| &c[(floor - VX0) * BLOCK..]).copied().collect();
                store.insert((x, touched), part);
            }
        });
        // None: not at a checkpoint. Some(NONE): cannot finish.
        let left = |g: &Game| -> Option<u16> {
            if g.obstacle as usize != o {
                return Some(entry[g.obstacle as usize][index(g)]);
            }
            let x = if g.is_barn { g.barn_x } else { g.x[0] } as usize;
            if x % 24 >= 3 {
                return None;
            }
            let (i, group) = (index(g), BLOCK * NVX);
            let slow = (floor - VX0) * BLOCK;
            if i % group < slow {
                return Some(NONE);
            }
            let at = i / group * (group - slow) + i % group - slow;
            Some(store.get(&(x, g.is_barn && g.hit[0])).map_or(NONE, |r| r[at]))
        };
        // Depth first, stopping at the first state on the next checkpoint that keeps to the total.
        while !game.done && game.obstacle as usize == o {
            let mut seen: Map<()> = Map::default();
            let mut path: Vec<(Game, usize)> = vec![(game, 0)];
            game = loop {
                let (g, tried) = path.last_mut().expect("the table promised a run that the simulator cannot fly");
                if *tried == keys.len() {
                    path.pop();
                    inputs.pop();
                    continue;
                }
                let (mut n, k) = (*g, keys[*tried]);
                *tried += 1;
                n.step(&rom, k);
                if n.stun[0] != 0 || seen.insert(n, ()).is_some() {
                    continue;
                }
                let good = if n.done { Some(n.ticks == total) } else { left(&n).map(|v| n.ticks + v == total) };
                if good != Some(false) {
                    inputs.push(k);
                    path.push((n, 0));
                    if good == Some(true) {
                        break n;
                    }
                }
            };
        }
    }
    let mut check = Game::new(&rom, 0, starts[n].0, starts[n].1);
    inputs.iter().for_each(|&k| check.step(&rom, k));
    let vertical = inputs.iter().filter(|&&k| k & (UP | DOWN) != 0).count();
    let coasting = inputs.iter().filter(|&&k| k & FIRE == 0).count();
    let h = check.hundredths();
    println!("rebuilt in the simulator: done={} barns left={} frames={} clock={}.{:02}; {vertical} frames of up/down, {coasting} without the button ({:.0?})",
             check.done, check.barns, check.ticks, h / 100, h % 100, clock.elapsed());
    assert!(check.done && check.ticks == total);
}
