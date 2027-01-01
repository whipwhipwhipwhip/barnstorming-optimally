//! The backwards solver: exact fewest frames left on the course without geese. See `bin/bound.rs`.
use crate::*;

pub const NONE: u16 = 60000; // cannot finish
pub const Y0: usize = 0x14;
pub const NY: usize = 0x7D - Y0 + 1;
pub const VX0: usize = 16; // the speed after a goose hit
pub const NVX: usize = 22;
pub const VY: [usize; 6] = [0, 5, 10, 15, 20, 23];
pub const BLOCK: usize = 16 * 6 * 16 * NY; // [fx][vy][fy][y], within [plane][phase][vx]
pub const BLOCKS: usize = 3 * 12 * NVX;
pub const FIRST: usize = 48; // frames needed to reach 24/16 px per frame
pub const LAST: usize = 26; // the tenth barn

pub type Row = Vec<u16>;

pub fn block(plane: usize, phase: usize, vx: usize) -> usize {
    ((plane * 12 + phase) * NVX + vx - VX0) * BLOCK
}

pub fn cell(fx: usize, vy: usize, fy: usize) -> usize {
    ((fx * 6 + vy) * 16 + fy) * NY
}

pub fn index(g: &Game) -> usize {
    let vy = VY.iter().position(|&v| v == g.vy as usize).unwrap();
    let phase = g.mill as usize * 4 + g.frame as usize % 4;
    block(g.plane as usize, phase, g.vx as usize) + cell(g.fx as usize, vy, g.fy as usize) + g.y as usize - Y0
}

/// Inputs beyond one ordinary joystick read per frame.
#[derive(Clone, Copy, Default)]
pub struct Extra {
    /// Up and down held together, which a real joystick cannot do.
    pub opposite: bool,
    /// The button may change within a frame. In play the game reads it three times: for the speed,
    /// then for the plane's picture, then for the sound. So the picture no longer follows the speed.
    pub mid_frame: bool,
}

/// Fill one row (all states at one position): one frame plus the best of the reachable states.
/// `from(dx)` is the row that a move of dx pixels leads to. Then `contact` is called as
/// contact(plane, windmill picture, position in the row, values by height).
pub fn fill<'a>(out: &mut Row, from: impl Fn(usize) -> &'a Row, contact: impl Fn(usize, usize, usize, &mut [u16]) + Sync,
            floor: usize, extra: Extra, threads: usize) {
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
                    fill_block(b, chunk, next, None, hits, extra);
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
                    fill_block(b, chunk, next, Some(still), hits, extra);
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
pub fn fill_block(b: usize, out: &mut [u16], next: &[&Row; 4], still: Option<&Row>, hits: bool, extra: Extra) {
    let (vx, phase, plane) = (b % NVX + VX0, b / NVX % 12, b / NVX / 12);
    let f = (phase + 1) % 4; // the coming frame, modulo 4
    let even = f % 2 == 0;
    let mill = (phase / 4 + (f == 0) as usize) % 3;
    out.fill(NONE);
    for (fire, hit, turn) in [(true, false), (false, false), (true, true), (false, true)].into_iter().flat_map(|(f, h)| [(f, h, f), (f, h, !f)]) {
        // `turn`: the button when it is read for the picture
        if turn != fire && !(extra.mid_frame && even) {
            continue;
        }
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
        let plane = (plane + (even && (turn || f == 0)) as usize) % 3;
        let base = block(plane, mill * 4 + f, vx);
        for fx in 0..if still.is_some() { 1 } else { 16 } {
            for (moving, dirs) in [(false, &[0i32][..]), (true, if extra.opposite { &[-1, 1, 0] } else { &[-1, 1] })] {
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

/// Work back through obstacle o, given the frames left on arriving at the next one. Returns the
/// frames left on arriving at o. `visit(x, inside, clear)` sees each row as it is finished.
pub fn solve(rom: &Rom, o: usize, after: &Row, floor: usize, extra: Extra, threads: usize,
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
                fill(&mut row, |d| if d > x { after } else { &inside[(x - d) % 4] }, roof, floor, extra, threads);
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
        fill(&mut row, |d| if d > x { after } else { &clear[(x - d) % 4] }, contact, floor, extra, threads);
        clear[x % 4] = row;
        visit(x, None, Some(&clear[x % 4]));
    }
    std::mem::take(&mut clear[end % 4])
}

/// A row in one byte per state: the smallest value, and each difference from it (255: cannot
/// finish, or not worth keeping).
pub struct Small {
    pub least: u16,
    pub over: Vec<u8>,
}

impl Small {
    pub fn new(row: &Row, threads: usize) -> Small {
        let size = row.len().div_ceil(threads);
        let least = std::thread::scope(|s| {
            let jobs: Vec<_> = row.chunks(size).map(|c| s.spawn(|| *c.iter().min().unwrap())).collect();
            jobs.into_iter().map(|j| j.join().unwrap()).min().unwrap()
        });
        let mut over = vec![255; row.len()];
        std::thread::scope(|s| {
            for (to, from) in over.chunks_mut(size).zip(row.chunks(size)) {
                s.spawn(move || to.iter_mut().zip(from).for_each(|(t, &f)| *t = (f - least).min(255) as u8));
            }
        });
        Small { least, over }
    }

    /// The row again. Values more than 254 above the smallest come back as "cannot finish".
    pub fn row(&self) -> Row {
        self.over.iter().map(|&v| if v == 255 { NONE } else { self.least + v as u16 }).collect()
    }
}
