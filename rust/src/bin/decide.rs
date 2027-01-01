//! Is there any run of at most N frames? The same question as `prove.rs`, with far fewer states.
//!
//!   cargo run --release --bin decide -- ROM N [--scouts FILE] [--mill M,..] [--wings W,..] [--lanes L,..] [--store DIR] [--mid-frame] [--exact [--fractions]] [--trace [--heights FILE]] [--test | --test-hits [--sample N]]
//!
//! Follows leaders, each of which stands for itself and everything behind it (see `front.rs`). A
//! leader is dropped only when the goose-free table shows that neither it nor anything behind it
//! can finish by frame N. If no leader is left, no such run exists. If one gets home there may or
//! may not be a run, because not everything behind a leader can really be reached. The plane's
//! picture is forgotten too, and slower planes are covered by faster ones, unless --exact is given.
//!
//! --lanes 1,2 leaves out the geese in the other lanes. That can only make the course easier, so "no
//! run" still holds for the real game, and each lane left out saves a lot of states.
//!
//! --fractions lets a leader stand only for planes with the same fraction of a pixel. It is stricter
//! still: it stops leaders from gaining most of a pixel for free where one obstacle follows another.
//!
//! --mid-frame lets the button change within a frame, as it can on a real console. All that it can
//! do is put the plane's picture out of step with its speed. The search without --exact already lets
//! the plane show any picture on any frame, so only the table has to change.
//!
//! --store keeps the slow first part of the table in a folder (3.5 GB) and reuses it. Empty the
//! folder if the solver changes.
//!
//! Runs that crash or hit a goose are bounded separately, from every place and time that a
//! surviving leader reaches. Runs that miss a barn need at least 2069 frames (`exclusions.rs`).
//!
//! --trace works back from the first leader home, and flies its inputs in the ordinary simulator. It
//! needs --store, and is best used on one phase.
//!
//! Scouts are known finishing runs. Those within the limit must stay behind some leader on every
//! frame, or the program stops with an error. --test instead follows many disturbed versions of the
//! scouts' runs, and checks that some leader stands for the plane on every frame. --test-hits steers
//! the scouts into geese, and checks the bound on runs that hit one.
use barnstorming::{flock::*, front::*, table::*, *};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

const PIECE: usize = 1 << 12; // leaders handed to a thread at a time
const ROUND: usize = 1 << 21; // leaders expanded before their results are merged
const LARGEST: usize = 60_000_000; // give up beyond this many leaders at once, to spare the memory
const EVERY: u16 = 16; // frames between saved layers, for --trace
const KEPT: usize = 4000; // ways home to keep while tracing back
const SLOWEST: usize = 24; // slowest speed in the table: only a crash or a goose makes it lower
const RUNS: usize = 6 * 16 * NY; // [vy][fy][y]
const PARTS: usize = 4; // the table tells quarters of a pixel apart

/// Fewest frames left for a game at x or anywhere behind it, by [plane][phase][vx][quarter][vy][fy][y].
/// Separate tables for a barn that has been touched and one that has not.
struct Table {
    rows: [Vec<Small>; 2],
    exact: bool,
}

impl Table {
    fn new(rom: &Rom, o: usize, after: &Row, exact: bool, same: bool, extra: Extra, threads: usize) -> Table {
        let mut rows: [Vec<Small>; 2] = [vec![], vec![]];
        solve(rom, o, after, 16, extra, threads, |x, inside, clear| {
            for (touched, row) in [(0, clear), (1, inside)] {
                let Some(row) = row else { continue };
                while rows[touched].len() < x {
                    rows[touched].push(Small { least: NONE, over: vec![] }); // too late to be counted
                }
                rows[touched].push(Small::new(&fold(row, exact, same, threads), threads));
            }
        });
        // take in the best of everything further back, whatever its fraction; or with `same`, of the
        // places a whole number of pixels back, which are in the same quarter
        for list in &mut rows {
            let (kinds, last) = if same { (PARTS, 0) } else { (1, RUNS * (PARTS - 1)) };
            let mut behind: Row = vec![];
            for row in list.iter_mut().rev().filter(|r| !r.over.is_empty()) {
                behind.resize(row.over.len() / PARTS * kinds, NONE);
                let size = (row.over.len() / PARTS).div_ceil(threads * RUNS) * RUNS;
                let least = row.least.min(*behind.iter().min().unwrap());
                std::thread::scope(|s| {
                    for (over, behind) in row.over.chunks_mut(size * PARTS).zip(behind.chunks_mut(size * kinds)) {
                        let was = row.least;
                        s.spawn(move || for (over, behind) in over.chunks_mut(RUNS * PARTS).zip(behind.chunks_mut(RUNS * kinds)) {
                            for i in 0..RUNS * PARTS {
                                let v = if over[i] == 255 { NONE } else { was + over[i] as u16 };
                                over[i] = (v.min(behind[i % (RUNS * kinds)]) - least).min(255) as u8;
                                if i >= last {
                                    behind[i - last] = behind[i - last].min(v);
                                }
                            }
                        });
                    }
                });
                row.least = least;
            }
        }
        Table { rows, exact }
    }

    fn alive(&self, g: &Game, mask: u128, left: u16) -> u128 {
        let Some(row) = self.rows[(g.is_barn && g.hit[0]) as usize].get(position(g) as usize) else { return 0 };
        let Some(spare) = left.checked_sub(row.least) else { return 0 };
        assert!(spare < 255 && g.vx as usize >= SLOWEST);
        let vy = VY.iter().position(|&v| v == g.vy as usize).unwrap();
        let block = (if self.exact { g.plane as usize } else { 0 } * 12 + g.mill as usize * 4 + g.frame as usize % 4) * (38 - SLOWEST) + g.vx as usize - SLOWEST;
        let values = &row.over[(block * PARTS + g.fx as usize * PARTS / 16) * RUNS + (vy * 16 + g.fy as usize) * NY..][..NY];
        let (mut keep, mut rest) = (0, mask);
        while rest != 0 {
            let y = rest.trailing_zeros();
            rest &= rest - 1;
            keep |= ((values[y as usize - Y0] as u16 <= spare) as u128) << y;
        }
        keep
    }
}

/// The best value over this quarter of a pixel and those behind it, and over the plane's pictures
/// unless `exact`. With `same`, over this quarter only.
fn fold(row: &Row, exact: bool, same: bool, threads: usize) -> Row {
    let speeds = 38 - SLOWEST;
    let mut out = vec![NONE; if exact { 36 } else { 12 } * speeds * PARTS * RUNS];
    let per = out.len() / RUNS / PARTS;
    let mut jobs: Vec<Vec<(usize, &mut [u16])>> = (0..threads).map(|_| vec![]).collect();
    out.chunks_mut(RUNS * PARTS).enumerate().for_each(|(b, c)| jobs[b % threads].push((b, c)));
    std::thread::scope(|s| {
        for job in jobs {
            s.spawn(move || {
                for (b, out) in job {
                    for b in (b..36 * speeds).step_by(per) {
                        let from = (b / speeds * NVX + b % speeds + SLOWEST - VX0) * BLOCK;
                        for (fx, part) in row[from..from + BLOCK].chunks(RUNS).enumerate() {
                            out[fx * PARTS / 16 * RUNS..][..RUNS].iter_mut().zip(part).for_each(|(o, &v)| *o = (*o).min(v));
                        }
                    }
                    for i in RUNS..if same { 0 } else { RUNS * PARTS } {
                        out[i] = out[i].min(out[i - RUNS]);
                    }
                }
            });
        }
    });
    if !exact {
        // a leader also stands for slower games
        for phase in out.chunks_mut(speeds * PARTS * RUNS) {
            for i in PARTS * RUNS..phase.len() {
                phase[i] = phase[i].min(phase[i - PARTS * RUNS]);
            }
        }
    }
    out
}

/// Least value of `slow` anywhere behind a place, or up to `ahead` pixels in front of it.
fn around(rom: &Rom, slow: &[Vec<u16>], o: usize, x: i32, ahead: i32) -> u16 {
    if o == 0 || x > end(rom, o) {
        return NONE;
    }
    let behind = *slow[o][x as usize..].iter().min().unwrap();
    (1..=ahead).map(|d| {
        let (mut o, mut x) = (o, x - d);
        while x < 0 {
            o += 1;
            if o > LAST {
                return 0;
            }
            x += end(rom, o) + 1;
        }
        slow[o][x as usize]
    }).fold(behind, u16::min)
}

struct Group {
    mill: u8,
    wings: u8,
    tick: u16,
    layer: Vec<Vec<Leader>>,
    total: u64,
    widest: usize,
    crash: u16, // least total for a run that crashes somewhere
    goose: u16, // the same for a run that hits a goose
    saved: Vec<(u16, Vec<Vec<Leader>>)>, // for --trace
    home: Option<u16>, // when the first leader finished
    answer: Option<bool>,
}

struct World<'a> {
    rom: &'a Rom,
    seen: &'a Contact,
    behind: &'a Behind,
    limit: u16,
    threads: usize,
    after_crash: Vec<Vec<u16>>,
    after_goose: Vec<Vec<u16>>,
    trace: bool,
    same: bool, // does a leader only stand for games with the same fraction of a pixel?
}

impl World<'_> {
    /// Do leaders stand for slower games too?
    fn slower(&self) -> bool {
        self.seen.blur.plane
    }
}

fn shard(k: u128, threads: usize) -> usize {
    (mix(k >> 12) >> 40) as usize % threads
}

/// One frame for a whole layer of leaders. Also tells whether any got home.
fn expand(w: &World, layer: &[Vec<Leader>], tick: u16, tables: &[Option<Table>]) -> (Vec<Vec<Leader>>, bool) {
    let pieces: Vec<&[Leader]> = layer.iter().flat_map(|v| v.chunks(PIECE)).collect();
    let mut shards: Vec<Vec<Leader>> = vec![vec![]; w.threads];
    let found = AtomicUsize::new(0);
    for round in pieces.chunks(ROUND / PIECE) {
        let next = AtomicUsize::new(0);
        let parts: Vec<Vec<Vec<Leader>>> = std::thread::scope(|s| {
            let jobs: Vec<_> = (0..w.threads).map(|_| s.spawn(|| {
                let mut out: Vec<Vec<Leader>> = vec![vec![]; w.threads];
                let table = |g: &Game| tables[g.obstacle as usize].as_ref().expect("table no longer held");
                let before = |g: &Game, m: u128| table(g).alive(g, m, w.limit - (tick - 1));
                while let Some(piece) = round.get(next.fetch_add(1, Ordering::Relaxed)) {
                    for &(packed, mask) in *piece {
                        let (g, down) = unpack(packed, tick - 1, w.rom);
                        let (ways, count) = ways(&g, down, w.slower(), w.rom, w.seen);
                        for &c in &ways[..count] {
                            if front::step(&g, mask, c, w.slower(), w.same, w.rom, w.seen, w.behind, &before, &mut |n, m, _| {
                                let m = table(&n).alive(&n, m, w.limit - tick);
                                if m != 0 {
                                    let k = pack(&n, c.down, w.rom);
                                    out[shard(k, w.threads)].push((k, m));
                                }
                            }) {
                                found.store(1, Ordering::Relaxed);
                            }
                        }
                    }
                }
                out.iter_mut().for_each(|l| thin(l, w.same));
                out
            })).collect();
            jobs.into_iter().map(|j| j.join().unwrap()).collect()
        });
        std::thread::scope(|s| {
            for (t, all) in shards.iter_mut().enumerate() {
                let parts = &parts;
                s.spawn(move || {
                    parts.iter().for_each(|p| all.extend(&p[t]));
                    thin(all, w.same);
                });
            }
        });
    }
    (shards, found.into_inner() != 0)
}

impl Group {
    /// The first 48 frames, exactly: nothing can be touched and no goose appears.
    fn open(w: &World, mill: u8, wings: u8) -> Group {
        let planes = 0..if w.seen.blur.plane { 1 } else { 3 };
        let mut layer: Vec<(Game, u128)> = planes.map(|p| settled(Game::new(w.rom, wings, mill, p), w.rom, w.seen)).collect();
        for _ in 0..FIRST {
            let mut next = std::collections::HashMap::<Game, u128>::new();
            for (g, mask) in &layer {
                let (choices, count) = w.seen.choices(g);
                for &c in &choices[..count] {
                    flock::step(g, *mask, c, w.rom, w.seen, |n, m| *next.entry(n).or_default() |= m);
                }
            }
            layer = next.into_iter().collect();
        }
        let mut shards = vec![vec![]; w.threads];
        for (g, mask) in layer {
            assert!(g.vx == 24 && g.obstacle > 0 && g.active == 0 && g.hit == [false; 4], "the opening is not as expected");
            let k = pack(&g, false, w.rom);
            assert!(unpack(k, FIRST as u16, w.rom) == (g, false), "packing changed a state");
            shards[shard(k, w.threads)].push((k, mask));
        }
        shards.iter_mut().for_each(|l| thin(l, w.same));
        let saved = if w.trace { vec![(FIRST as u16, shards.clone())] } else { vec![] };
        Group { mill, wings, tick: FIRST as u16, layer: shards, total: 0, widest: 0, crash: u16::MAX, goose: u16::MAX, saved, home: None, answer: None }
    }

    /// Step until some leader needs the table of an obstacle after `top`.
    fn advance(&mut self, w: &World, top: usize, tables: &[Option<Table>], scouts: &mut [Scout]) {
        loop {
            let mut places = vec![[false; 256]; LAST + 2];
            self.layer.iter().flatten().for_each(|l| places[(l.0 >> 12) as usize & 31][255 - (l.0 >> 4) as usize % 256] = true);
            let mut furthest = 0;
            for (o, row) in places.iter().enumerate() {
                for x in (0..184).filter(|&x| row[x]) {
                    furthest = furthest.max(o + (x < 3 && o < LAST) as usize);
                    self.crash = self.crash.min(self.tick.saturating_add(w.after_crash[o][x]));
                    self.goose = self.goose.min(self.tick.saturating_add(w.after_goose[o][x]));
                }
            }
            if furthest > top {
                return;
            }
            self.tick += 1;
            let tick = self.tick;
            let (layer, found) = expand(w, &self.layer, tick, tables);
            self.layer = layer;
            if w.trace && tick % EVERY == 0 {
                self.saved.push((tick, self.layer.clone()));
            }
            let size: usize = self.layer.iter().map(|v| v.len()).sum();
            self.total += size as u64;
            self.widest = self.widest.max(size);
            for s in scouts.iter_mut() {
                while s.game.ticks < tick {
                    let k = s.inputs[s.game.ticks as usize];
                    s.game.step(w.rom, k);
                }
                if s.game.done {
                    assert!(found || s.game.ticks < tick, "a scout got home, but no leader did");
                    continue;
                }
                let (g, height) = settled(s.game, w.rom, w.seen);
                assert!(self.layer.iter().flatten().any(|l| stands_for(l, w.slower(), w.same, &g, height, tick, w.rom)), "no leader stands for a scout at frame {tick}");
            }
            if found && self.home.is_none() {
                self.home = Some(tick);
            }
            // go on past the first leader home if there are scouts to follow
            if self.home.is_some() && scouts.iter().all(|s| s.game.done) || size == 0 || tick == w.limit {
                assert!(scouts.iter().all(|s| s.game.done), "the search ended before a scout got home");
                self.answer = Some(self.home.is_some());
                self.layer = vec![];
                return;
            }
            if size > LARGEST {
                println!("STOPPED: windmill {} wings {} has {size} leaders at frame {tick}, too many for memory", self.mill, self.wings);
                std::process::exit(2);
            }
        }
    }
}

/// A leader and height on the way home.
#[derive(Clone, Copy)]
struct Node {
    k: u128,
    y: u32,
    cost: i32, // progress given up from here on, in sixteenths of a pixel
    next: usize,
    way: Way,
    lost: i32, // progress given up on the coming frame
}

/// Work back from the first leader home, a saved stretch at a time, keeping the ways home that
/// give up the least. Then fly the best one in the ordinary simulator, and say what goes wrong.
fn trace(w: &World, g: &Group, save: Option<&str>, tables: &mut [Option<Table>], table: &mut dyn FnMut(usize) -> Table) {
    let home = g.home.unwrap();
    // ways[t]: nodes at frame t
    let mut ways_home: Vec<Vec<Node>> = vec![vec![]; home as usize + 1];
    for (from, saved) in g.saved.iter().rev().filter(|s| s.0 < home) {
        let seen: Vec<usize> = saved.iter().flatten().map(|l| (l.0 >> 12) as usize & 31).collect();
        let (low, high) = (*seen.iter().min().unwrap(), *seen.iter().max().unwrap() + 1);
        for o in 1..=LAST {
            if o < low || o > high {
                tables[o] = None;
            } else if tables[o].is_none() {
                tables[o] = Some(table(o));
            }
        }
        let mut layers = vec![saved.clone()];
        for tick in from + 1..(from + EVERY).min(home) {
            let next = expand(w, layers.last().unwrap(), tick, tables).0;
            layers.push(next);
        }
        while let Some(layer) = layers.pop() {
            let t = from + layers.len() as u16;
            let list = before(w, &layer, t, t + 1 == home, &ways_home[t as usize + 1], tables);
            assert!(!list.is_empty(), "lost the way at frame {t}");
            ways_home[t as usize] = list;
        }
    }
    let start = &ways_home[FIRST];
    println!("windmill {} wings {}: {} ways kept at frame {FIRST}; the best gives up {}/16 pixels for free", g.mill, g.wings, start.len(), start[0].cost);

    let (mut i, mut inputs, mut heights) = (0, vec![], vec![start[0].y]);
    for t in FIRST..home as usize {
        let n = ways_home[t][i];
        let (lead, _) = unpack(n.k, t as u16, w.rom);
        if n.lost != 0 {
            println!("  frame {}: gives up {}/16 at obstacle {} ({}), position {}, height {}, speed {}", t + 1, n.lost, lead.obstacle,
                     if lead.is_barn { "barn" } else { "windmill" }, position(&lead), n.y, lead.vx);
        }
        let release = t % 2 == 1 && n.way.vx <= lead.vx && lead.vx < 37 || n.way.vx < lead.vx;
        inputs.push(if w.slower() { n.way.keys & 3 | if release { 0 } else { FIRE } } else { n.way.keys });
        i = n.next;
        if t + 1 < home as usize {
            heights.push(ways_home[t + 1][i].y);
        }
    }
    // the opening: every state there is exact, so search forward for this one
    let (goal, _) = unpack(start[0].k, FIRST as u16, w.rom);
    let planes = if w.slower() { 0..1 } else { 0..3 };
    let first = planes.map(|p| (settled(Game::new(w.rom, g.wings, g.mill, p), w.rom, w.seen), None::<((Game, u128), u8)>));
    let mut layers = vec![first.collect::<std::collections::HashMap<_, _>>()];
    for _ in 0..FIRST {
        let mut next = std::collections::HashMap::new();
        for &(game, bit) in layers.last().unwrap().keys() {
            let (choices, count) = w.seen.choices(&game);
            for &c in &choices[..count] {
                flock::step(&game, bit, c, w.rom, w.seen, |n, m| { next.entry((n, m)).or_insert(Some(((game, bit), c.0))); });
            }
        }
        layers.push(next);
    }
    let (mut at, mut opening) = ((goal, 1u128 << start[0].y), vec![]);
    for layer in layers[1..].iter().rev() {
        let (from, keys) = layer.get(&at).expect("the opening does not lead here").unwrap();
        opening.push(if w.slower() { keys | FIRE } else { keys });
        at = from;
    }
    let pictures = if w.slower() { 0..3 } else { at.0.plane..at.0.plane + 1 };
    opening.reverse();
    opening.extend(inputs);
    if let Some(f) = save {
        // the heights in the opening follow from its inputs
        let mut game = Game::new(w.rom, g.wings, g.mill, 0);
        let mut all: Vec<u32> = opening[..FIRST].iter().map(|&k| { game.step(w.rom, k); game.y as u32 }).collect();
        assert!(all[FIRST - 1] == heights[0]);
        all.extend(&heights[1..]);
        std::fs::write(f, all.iter().map(|y| format!("{y}\n")).collect::<String>()).unwrap();
    }
    for plane in pictures {
        let mut game = Game::new(w.rom, g.wings, g.mill, plane);
        let mut end = "flew on past the end".to_string();
        for (t, &k) in opening.iter().enumerate() {
            let old = game;
            game.step(w.rom, k);
            let what = if game.done { "GOT HOME" } else if game.stun[0] != 0 || game.hit[0] && !game.is_barn { "crashed" }
                else if game.hit[1..].contains(&true) { "hit a goose" }
                else if t + 1 >= FIRST && t + 1 < home as usize && heights[t + 1 - FIRST] != game.y as u32 { "left the planned heights" } else { continue };
            end = format!("{what} on frame {} at obstacle {}, position {}, height {}", t + 1, old.obstacle, position(&old), game.y);
            break;
        }
        println!("  flown with plane picture {plane}: {end}");
        println!("  {},{plane},{} {}", g.mill, g.wings, opening.iter().map(|k| (b'0' + k) as char).collect::<String>());
    }
}

/// The leaders in this layer that lead to one of `goals` on the next frame, or home if `last`.
fn before(w: &World, layer: &[Vec<Leader>], t: u16, last: bool, goals: &[Node], tables: &[Option<Table>]) -> Vec<Node> {
    let mut index = std::collections::HashMap::<u128, Vec<usize>>::new();
    goals.iter().enumerate().for_each(|(i, n)| index.entry(n.k).or_default().push(i));
    let index = &index;
    let alive = |g: &Game, m: u128| tables[g.obstacle as usize].as_ref().unwrap().alive(g, m, w.limit - t);
    let alive = &alive;
    let mut all: Vec<Node> = std::thread::scope(|s| {
        let jobs: Vec<_> = layer.iter().map(|shard| s.spawn(move || {
            let mut found = vec![];
            for &(k, mask) in shard {
                let (g, down) = unpack(k, t, w.rom);
                let (ways, count) = ways(&g, down, w.slower(), w.rom, w.seen);
                for &way in &ways[..count] {
                    let mut hit = false;
                    let done = front::step(&g, mask, way, w.slower(), w.same, w.rom, w.seen, w.behind, alive, &mut |n, part, _| {
                        hit |= index.get(&pack(&n, way.down, w.rom)).is_some_and(|l| l.iter().any(|&i| part >> goals[i].y & 1 != 0));
                    });
                    if !(hit || last && done) {
                        continue;
                    }
                    for y in (0..128).filter(|y| mask >> y & 1 != 0) {
                        let mut best: Option<Node> = None;
                        let done = front::step(&g, 1 << y, way, w.slower(), w.same, w.rom, w.seen, w.behind, alive, &mut |n, part, lost| {
                            for &i in index.get(&pack(&n, way.down, w.rom)).into_iter().flatten() {
                                let cost = goals[i].cost + lost;
                                if part >> goals[i].y & 1 != 0 && best.map_or(true, |b| cost < b.cost) {
                                    best = Some(Node { k, y, cost, next: i, way, lost });
                                }
                            }
                        });
                        if last && done {
                            best = Some(Node { k, y, cost: 0, next: 0, way, lost: 0 });
                        }
                        found.extend(best);
                    }
                }
            }
            found
        })).collect();
        jobs.into_iter().flat_map(|j| j.join().unwrap()).collect()
    });
    all.sort_by_key(|n| (n.k, n.y, n.cost));
    all.dedup_by_key(|n| (n.k, n.y));
    all.sort_by_key(|n| (n.cost, n.k, n.y));
    all.truncate(KEPT);
    all
}

/// Fly on from random places on the scouts' runs, with some inputs disturbed. Start from a single
/// leader, up to 9 pixels ahead of the plane in three flights out of four, step only the leaders that stand for this game, and check that there always is one.
fn test(w: &World, scouts: &[Scout]) {
    const TRIES: usize = 60;
    const FRAMES: usize = 200;
    // Left a barn without counting it: such a run is far too slow (`exclusions.rs`).
    let missed = |g: &Game| g.barns > barns_after(w.rom, g.obstacle as usize) + g.is_barn as u8;
    let next = AtomicUsize::new(0);
    let count: Vec<[u64; 5]> = std::thread::scope(|s| {
        let jobs: Vec<_> = (0..w.threads).map(|_| s.spawn(|| {
            let (mut sums, mut seed) = ([0u64; 5], 0u128);
            loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(scout) = scouts.get(i) else { return sums };
                let mut random = |n: usize| {
                    seed += 1;
                    (mix(seed << 64 | i as u128) % n as u64) as usize
                };
                let mut path = vec![scout.game];
                for &k in &scout.inputs {
                    let mut g = *path.last().unwrap();
                    g.step(w.rom, k);
                    path.push(g);
                }
                for _ in 0..TRIES {
                    let start = FIRST + random(scout.inputs.len() - FIRST - 1);
                    let mut game = path[start];
                    let (g, height) = settled(game, w.rom, w.seen);
                    if game.done || g.vx < 24 || g.stun != [0; 4] || g.hit[1..].contains(&true) || missed(&g) {
                        continue;
                    }
                    let by = random(4).min(1) * random(10);
                    let fx = if by == 0 || w.same { g.fx } else { random(16) as u8 };
                    // thinning a list must leave something that stands for every state in it
                    let mut list: Vec<Leader> = (0..40).filter_map(|_| {
                        let (by, fx, y) = (random(4) as u8, random(16) as u8, random(4));
                        let n = ahead(&Game { fx, ..g }, by, fx, w.same, w.rom)?;
                        Some((pack(&n, false, w.rom), 1 << y | 1 << random(4)))
                    }).collect();
                    let all = list.clone();
                    thin(&mut list, w.same);
                    for (k, mask) in all {
                        let (n, _) = unpack(k, start as u16, w.rom);
                        for bit in (0..4).map(|y| 1 << y).filter(|b| mask & b != 0) {
                            assert!(list.iter().any(|l| stands_for(l, w.slower(), w.same, &n, bit, start as u16, w.rom)), "thinning lost a state: no leader stands for {n:?}");
                        }
                    }
                    let Some(lead) = ahead(&g, by as u8, fx, w.same, w.rom) else { continue };
                    let mut set = vec![(pack(&lead, false, w.rom), height)];
                    sums[4] += (by > 0) as u64;
                    // release the button for a while, and hold another direction for a while
                    let (slow, turn) = (start + random(80), start + random(80));
                    let (slow, turn) = (slow..slow + random(30), turn..turn + random(12));
                    let dir = random(3) as u8;
                    for t in start..(start + FRAMES).min(scout.inputs.len()) {
                        let mut keys = scout.inputs[t];
                        if slow.contains(&t) {
                            keys &= !FIRE;
                        }
                        if turn.contains(&t) {
                            keys = keys & FIRE | dir;
                        }
                        let before = game;
                        game.step(w.rom, keys);
                        if game.stun != [0; 4] || game.hit[1..].contains(&true) || game.hit[0] && !game.is_barn {
                            break; // left to the other bounds
                        }
                        let (n, height) = settled(game, w.rom, w.seen);
                        let (mut then, mut done) = (vec![], false);
                        for &(k, mask) in &set {
                            let (lead, down) = unpack(k, t as u16, w.rom);
                            let (ways, count) = ways(&lead, down, w.slower(), w.rom, w.seen);
                            for &c in ways[..count].iter().filter(|c| c.keys & 3 == keys & 3) {
                                done |= front::step(&lead, mask, c, w.slower(), w.same, w.rom, w.seen, w.behind, &|_, m| m, &mut |n, m, _| then.push((pack(&n, c.down, w.rom), m)));
                            }
                        }
                        if missed(&n) {
                            break;
                        }
                        if game.done {
                            assert!(done, "run {i} frame {t}, started at {start}: no leader finished, from {before:?}\n{:?}", set.iter().map(|l| unpack(l.0, t as u16, w.rom)).collect::<Vec<_>>());
                            sums[1] += 1;
                            break;
                        }
                        if game.is_barn && if game.hit[0] { game.y < 0x64 && game.barn_x >= 0x0C } else { game.barn_x < 0x30 } {
                            break; // about to crash, or missed a barn
                        }
                        thin(&mut then, w.same);
                        then.retain(|l| stands_for(l, w.slower(), w.same, &n, height, t as u16 + 1, w.rom));
                        assert!(!then.is_empty(), "run {i} frame {t}, started at {start}: no leader stands for\n{n:?}\nfrom {before:?}");
                        set = then;
                        sums[0] += 1;
                        sums[2] += (game.vx < 32 && (game.frame % 64 == 0 || w.rom.spawns[before.spawn as usize] & !before.active != 0)) as u64;
                        sums[3] = sums[3].max(set.len() as u64);
                    }
                }
            }
        })).collect();
        jobs.into_iter().map(|j| j.join().unwrap()).collect()
    });
    let sum = |i: usize| count.iter().map(|c| c[i]).sum::<u64>();
    println!("a leader stood for the plane on all {} frames flown; {} flights got home; {} frames were too slow for a goose that was due; {} flights started behind their leader",
             sum(0), sum(1), sum(2), sum(4));
}

/// The soonest that a real game can be finished from here, as far as a small beam search can tell.
fn finish(rom: &Rom, from: Game) -> Option<u16> {
    const EACH: usize = 60; // games kept for each band of heights and vertical speed
    let band_of = |g: &Game| (g.y / 4, g.vy); // climbing or diving costs progress, so keep those apart
    let mut layer = vec![from];
    while !layer.is_empty() {
        let mut next: Vec<(i32, Game)> = vec![];
        for g in &layer {
            for keys in 0..6 {
                let mut n = *g;
                n.step(rom, [0, UP, DOWN, FIRE, FIRE | UP, FIRE | DOWN][keys]);
                if n.done {
                    return Some(n.ticks);
                }
                if n.stun[0] != 0 || n.hit[0] && !n.is_barn || n.is_barn && n.hit[0] && n.barn_x >= 0x0C && n.y < 0x64
                    || n.barns > barns_after(rom, n.obstacle as usize) + n.is_barn as u8 || n.is_barn && !n.hit[0] && n.barn_x < 0x30 {
                    continue; // crashed, or missed a barn
                }
                // progress, and a little for speed
                next.push((n.obstacle as i32 * 4096 - position(&n) as i32 * 16 + n.fx as i32 + 12 * n.vx as i32, n));
            }
        }
        next.sort_unstable_by_key(|(score, n)| (band_of(n), -score, n.y, n.fy, n.plane, n.fx, n.x, n.stun));
        next.dedup_by(|a, b| a.1 == b.1);
        let (mut band, mut count) = ((u8::MAX, 0), 0);
        next.retain(|(_, n)| {
            if band_of(n) != band {
                (band, count) = (band_of(n), 0);
            }
            count += 1;
            count <= EACH
        });
        layer = next.into_iter().map(|n| n.1).collect();
    }
    None
}

/// Steer the scouts into geese. At each hit, compare the bound with what then happens: the plane must
/// be where the bound allows, and no real finish may beat it.
fn test_hits(w: &World, scouts: &[Scout], reach: usize, sample: usize) {
    // every hit that a scout can be steered into by holding one direction for a while
    let mut hits: Vec<(Game, Game)> = vec![]; // just before the hit, and just after
    for (i, s) in scouts.iter().enumerate() {
        let mut game = s.game;
        let gap = if i == 0 { 1 } else { 97 };
        for (t, &keys) in s.inputs.iter().enumerate() {
            if t > FIRST && (t + i) % gap == 0 && game.stun == [0; 4] && !game.hit[1..].contains(&true) {
                for (turn, fire) in [(UP, FIRE), (DOWN, FIRE), (UP, 0), (DOWN, 0)] {
                    let mut g = game;
                    for u in t..(t + 70).min(s.inputs.len()) {
                        let old = g;
                        g.step(w.rom, if u < t + 45 { turn | fire } else { s.inputs[u] });
                        if g.done || g.stun[0] != 0 || g.hit[0] && !g.is_barn {
                            break;
                        }
                        if g.hit[1..].contains(&true) {
                            if old.vx >= 24 {
                                hits.push((old, g));
                            }
                            break;
                        }
                    }
                }
            }
            game.step(w.rom, keys);
        }
    }
    hits.sort_by_key(|h| (h.1.ticks, h.1.obstacle, std::cmp::Reverse(h.0.barns), h.1.y, h.1.fx, h.1.vx, h.1.mill, h.1.wings, h.1.plane));
    hits.dedup_by_key(|h| (h.1.ticks, h.1.obstacle, position(&h.1), h.1.y / 8, h.1.wings));
    let (all, mut i) = (hits.len(), 0);
    hits.retain(|_| { i += 1; i * sample / all != (i - 1) * sample / all || sample >= all });
    let next = AtomicUsize::new(0);
    let hits = &hits;
    let found: Vec<(i32, u16, u16, u16)> = std::thread::scope(|s| {
        let jobs: Vec<_> = (0..w.threads).map(|_| s.spawn(|| {
            let mut found = vec![];
            while let Some((old, g)) = hits.get(next.fetch_add(1, Ordering::Relaxed)) {
                let bound = old.ticks.saturating_add(w.after_goose[old.obstacle as usize][position(old) as usize]);
                assert!(g.y as usize <= reach, "a goose was touched at height {}, below the lowest that the bound allows", g.y);
                let mut then = *g;
                then.step(w.rom, 0);
                assert!(then.vx == 16 || g.stun[1..].iter().any(|&s| s != 0), "a hit did not slow the plane to 16/16: {then:?}");
                if let Some(end) = finish(w.rom, *g) {
                    assert!(end >= bound, "a run hit a goose on frame {} and finished on frame {end}, but the bound says {bound}: {g:?}", g.ticks);
                    found.push((end as i32 - bound as i32, end, bound, g.ticks));
                }
            }
            found
        })).collect();
        jobs.into_iter().flat_map(|j| j.join().unwrap()).collect()
    });
    let best = found.iter().min_by_key(|f| f.1).expect("no run was finished");
    let near = found.iter().min().unwrap();
    println!("{} of {all} goose hits tried; a finish was found for {}, none sooner than the bound", hits.len(), found.len());
    println!("closest to the bound: finished on frame {}, {} later than the bound, after a hit on frame {}", near.1, near.0, near.3);
    println!("fastest run found with a goose hit: {} frames, after a hit on frame {} (bound there: {})", best.1, best.3, best.2);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |f: &str| args.iter().any(|a| a == f);
    let value = |f: &str| args.iter().position(|a| a == f).map(|i| args[i + 1].clone());
    let data = std::fs::read(&args[0]).expect("cannot read the ROM");
    let lanes: Vec<usize> = value("--lanes").map_or(vec![1, 2, 3], |l| l.split(',').map(|l| l.parse().unwrap()).collect());
    let (rom, quiet) = (&Rom::new(&data).with_lanes(&lanes), Rom::new(&data).without_geese());
    let limit: u16 = args[1].parse().expect("usage: decide ROM FRAMES");
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get().saturating_sub(3).max(1));
    let only = |f: &str, v: u8| value(f).map_or(true, |w| w.split(',').any(|w| w.parse() == Ok(v)));
    assert!(rom.groups.iter().all(|&g| g == 4) && rom.spawns[0] == 0);
    let read = || -> Vec<Scout> {
        value("--scouts").map_or(vec![], |f| std::fs::read_to_string(f).unwrap().lines().map(|l| Scout::read(l, rom)).collect())
    };
    let seen = &Contact::new(rom, Blur { plane: !flag("--exact"), ..Default::default() });
    let behind = &Behind::new(seen);
    let mut w = World { rom, seen, behind, limit, threads, after_crash: vec![], after_goose: vec![], trace: flag("--trace"), same: flag("--fractions") };
    assert!(!w.same || !w.slower(), "--fractions needs --exact");
    if flag("--test") {
        test(&w, &read());
        return;
    }

    let extra = Extra { mid_frame: flag("--mid-frame"), ..Default::default() };
    assert!(!extra.mid_frame || w.slower() && !flag("--store") && !w.trace, "--mid-frame cannot be used with --exact, --store or --trace");

    let clock = Instant::now();
    // the lowest place where a goose can touch the plane
    let reach = (0..rom.goose.len()).map(|i| 63 - (rom.goose[i] | 1).leading_zeros() as usize).max().unwrap() + 35;
    let mut entry: Vec<Option<Small>> = (0..LAST + 2).map(|_| None).collect();
    let mut row = vec![NONE; BLOCK * BLOCKS];
    entry[LAST + 1] = Some(Small::new(&row, threads));
    // fewest frames left at 16/16 px per frame, at any height, and high enough to touch a goose
    let mut slow = [vec![vec![NONE; 184]; LAST + 1], vec![vec![NONE; 184]; LAST + 1]];
    let store = value("--store").map(|d| std::path::PathBuf::from(d));
    let file = |o: usize| store.as_ref().map(|d| d.join(format!("entry{o}")));
    let words = |v: &[u16]| -> Vec<u8> { v.iter().flat_map(|w| w.to_le_bytes()).collect() };
    let stored = (1..=LAST).all(|o| file(o).is_some_and(|f| f.exists()));
    for o in (1..=LAST).rev() {
        if stored {
            let data = std::fs::read(file(o).unwrap()).unwrap();
            let head = &data[BLOCK * BLOCKS..];
            let head: Vec<u16> = head.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            slow[0][o].copy_from_slice(&head[1..185]);
            slow[1][o].copy_from_slice(&head[185..]);
            drop(data); // read again when needed
            entry[o] = None;
            continue;
        }
        row = solve(&quiet, o, &row, 16, extra, threads, |x, inside, clear| {
            for r in [inside, clear].into_iter().flatten() {
                for run in (0..36).flat_map(|i| r[i * NVX * BLOCK..][..BLOCK].chunks(NY)) {
                    slow[0][o][x] = slow[0][o][x].min(*run.iter().min().unwrap());
                    slow[1][o][x] = slow[1][o][x].min(*run[..=reach - Y0].iter().min().unwrap());
                }
            }
        });
        let small = Small::new(&row, threads);
        if let Some(f) = file(o) {
            let head = [&[small.least][..], &slow[0][o], &slow[1][o]].concat();
            std::fs::write(f, [&small.over[..], &words(&head)].concat()).unwrap();
        }
        entry[o] = if store.is_some() { None } else { Some(small) };
    }
    drop(row);
    // A crash: see `crash_table` in prove.rs. A goose: touched within one frame, or 3 pixels.
    let places = |f: &dyn Fn(usize, i32) -> u16| -> Vec<Vec<u16>> { (0..LAST + 1).map(|o| (0..184).map(|x| f(o, x)).collect()).collect() };
    w.after_crash = places(&|o, x| (35 + around(rom, &slow[0], o, x, 37)).min(58 + around(rom, &slow[0], o, x, 53)));
    w.after_goose = places(&|o, x| 1 + around(rom, &slow[1], o, x, 3));

    if flag("--test-hits") {
        test_hits(&w, &read(), reach, value("--sample").map_or(usize::MAX / 1_000_000, |n| n.parse().unwrap()));
        return;
    }

    let mut groups: Vec<(Group, Vec<Scout>)> = (0..24u8).map(|i| (i / 8, i % 8)).filter(|&(m, w)| only("--mill", m) && only("--wings", w))
        .map(|(m, p)| (Group::open(&w, m, p), read().into_iter().filter(|s| {
            s.inputs.len() <= limit as usize && s.game.mill == m && s.game.wings == p
        }).collect())).collect();
    println!("at most {limit} frames ({}.{:02}); {} windmill/wing phases; {} scouts within the limit; table ready ({:.0?})",
             limit as u32 * 427 / 25600, limit as u32 * 427 / 256 % 100, groups.len(), groups.iter().map(|g| g.1.len()).sum::<usize>(), clock.elapsed());
    let mut tables: Vec<Option<Table>> = (0..LAST + 2).map(|_| None).collect();
    let same = w.same;
    let mut table = |o: usize| {
        let after = match entry[o + 1].take() {
            Some(small) => small,
            None => {
                let mut data = std::fs::read(file(o + 1).expect("needs --store")).unwrap();
                let least = u16::from_le_bytes([data[BLOCK * BLOCKS], data[BLOCK * BLOCKS + 1]]);
                data.truncate(BLOCK * BLOCKS);
                Small { least, over: data }
            }
        };
        let row = after.row();
        if o == LAST {
            entry[o + 1] = Some(after); // never stored
        }
        Table::new(&quiet, o, &row, !seen.blur.plane, same, extra, threads)
    };
    for o in 1..=LAST {
        if o >= 3 {
            tables[o - 2] = None;
        }
        tables[o] = Some(table(o));
        for (g, scouts) in groups.iter_mut().filter(|g| g.0.answer.is_none()) {
            g.advance(&w, o, &tables, scouts);
            if let Some(found) = g.answer {
                println!("  windmill {} wings {}: {} frame {}; {} leaders, {} at once ({:.0?})", g.mill, g.wings,
                         if found { "CANNOT RULE OUT a run: a leader got home by" } else { "no run; last leaders dropped on" },
                         g.home.unwrap_or(g.tick), g.total, g.widest, clock.elapsed());
                if !scouts.is_empty() {
                    println!("  {} scouts followed all the way home behind leaders", scouts.len());
                }
            }
        }
        let open: Vec<_> = groups.iter().map(|g| &g.0).filter(|g| g.answer.is_none()).collect();
        println!("obstacle {o}: {} phases open, {} leaders waiting, widest so far {} ({:.0?})", open.len(),
                 open.iter().flat_map(|g| &g.layer).map(|v| v.len()).sum::<usize>(), groups.iter().map(|g| g.0.widest).max().unwrap(), clock.elapsed());
        use std::io::Write;
        std::io::stdout().flush().unwrap();
        if open.is_empty() {
            break;
        }
    }
    let count = |a| groups.iter().filter(|g| g.0.answer == a).count();
    println!("RESULT for {limit} frames: {} phases ruled out, {} not ruled out, {} unfinished", count(Some(false)), count(Some(true)), count(None));
    println!("A run with a crash would need {}+ frames, and one that hits a goose {}+.", groups.iter().map(|g| g.0.crash).min().unwrap(),
             groups.iter().map(|g| g.0.goose).min().unwrap());
    for (g, _) in groups.iter().filter(|g| w.trace && g.0.answer == Some(true)) {
        trace(&w, g, value("--heights").as_deref(), &mut tables, &mut table);
    }
}
