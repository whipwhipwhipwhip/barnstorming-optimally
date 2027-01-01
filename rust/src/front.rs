//! Leaders: one state that stands for itself and every state behind it.
//!
//! A leader is a settled flock (see `flock.rs`) that stands for all games with the same clock,
//! obstacle, height, speeds and geese history, and the same or less progress. "The same geese
//! history" means that a game that is b pixels behind sees every goose b pixels further right.
//!
//! `step` flies the leader, and then the best game on each pixel behind it, with the exact flock
//! step. It stops at the first pixel where nothing special happens. Every game further back then
//! does the same thing, only further back (or crashes), so that pixel's result stands for them.
//!
//! With `slower`, a leader at speed v also stands for games at any lower speed. A lower speed can
//! only help in one way: below 32/16 px per frame no goose appears, and the place in the table of
//! geese does not move on. A game that uses this was at most 1/16 faster two frames earlier, 2/16
//! four frames earlier, and so on. So ahead of every frame on which a goose or the table could
//! move on, extra leaders are sent out that slow down on that schedule (`down`). All others speed
//! up whenever they can. This needs the plane's picture to be forgotten.
//!
//! With `same`, a leader only stands for games a whole number of pixels behind, which have the same
//! fraction of a pixel. That matters where one obstacle gives way to the next: whole pixels of
//! overshoot are lost there but the fraction is kept, so a game 1/16 behind can come out 15/16 ahead.
//! Without `same` a leader may use that for free.
//!
//! Games that touch a goose are left out. They drop to 16/16 px per frame, and `decide.rs` bounds
//! them separately.
use crate::{flock::*, *};

pub type Leader = (u128, u128); // packed state, heights

/// Position on screen of the obstacle in play.
pub fn position(g: &Game) -> u8 {
    if g.is_barn { g.barn_x } else { g.x[0] }
}

pub fn end(rom: &Rom, o: usize) -> i32 {
    if rom.course[o] == 2 { 0xB7 } else { 0x9F }
}

fn place(g: &mut Game, at: u8) {
    if g.is_barn {
        g.barn_x = at;
        g.mask = at >= 0x18;
        g.x[0] = if at >= 0x18 { at - 0x18 } else { at + 0x88 };
    } else {
        g.x[0] = at;
    }
}

fn pair(rom: &Rom, x: u8, group: u8) -> u8 {
    if x < rom.pair_from[group as usize] { group } else { 0 }
}

/// The game `back` pixels behind the leader, with the most progress on that pixel. None if there
/// is no such game: the obstacle or a goose would not have appeared yet. With `same`, the game has
/// the leader's fraction.
pub fn follower(g: &Game, back: i32, same: bool, rom: &Rom) -> Option<Game> {
    let mut n = *g;
    if back == 0 {
        return Some(n);
    }
    let at = position(g) as i32 + back;
    if at > end(rom, g.obstacle as usize) {
        return None;
    }
    place(&mut n, at as u8);
    if !same {
        n.fx = 15;
    }
    for i in (1..4).filter(|&i| g.x[i] != 0) {
        let x = g.x[i] as i32 + back;
        if x > 0xA0 {
            return None;
        }
        n.x[i] = x as u8;
        n.copies[i] = pair(rom, n.x[i], n.group[i]);
    }
    Some(n)
}

/// A leader `by` pixels ahead of this game, with the given fraction, that stands for it. None if
/// there cannot be one: the obstacle or a goose would have left. Used to test `step`.
pub fn ahead(g: &Game, by: u8, fx: u8, same: bool, rom: &Rom) -> Option<Game> {
    let mut n = Game { fx, ..*g };
    // a barn that is not touched in time is missed
    let first = if g.is_barn && !g.hit[0] { 0x30 } else { 0 };
    if by == 0 && fx < g.fx || position(g) < by + first {
        return None;
    }
    place(&mut n, position(g) - by);
    for i in (1..4).filter(|&i| g.x[i] != 0) {
        n.x[i] = g.x[i].checked_sub(by).filter(|&x| x > 0)?;
        n.copies[i] = pair(rom, n.x[i], n.group[i]);
    }
    (follower(&n, by as i32, same, rom).map(|f| Game { fx: g.fx, ..f }) == Some(*g)).then_some(n)
}

/// For each plane picture and barn position: the heights, not under the roof, that may touch the
/// barn there or at any position further back.
pub struct Behind(Vec<u128>);

impl Behind {
    pub fn new(seen: &Contact) -> Behind {
        let mut all = vec![0; 3 * 256];
        for p in 0..3 {
            let mut sum = 0;
            for x in (0..=0xB7).rev() {
                sum |= seen.barn[1][at((x >= 0x18) as usize, p, x)] & if x >= 0x0C { IN_BARN } else { SKY };
                all[p * 256 + x] = sum;
            }
        }
        Behind(all)
    }
}

/// One way to fly the next frame: the inputs, the speed after it, and whether to go on slowing down.
#[derive(Clone, Copy, Default)]
pub struct Way {
    pub keys: u8,
    pub vx: u8,
    pub down: bool,
}

/// Would a goose appear, or the table move on, at 32/16 px per frame or more on the coming frame?
fn due(g: &Game, rom: &Rom) -> bool {
    g.frame.wrapping_add(1) % 64 == 0 || rom.spawns[g.spawn as usize] & !g.active != 0
}

/// Could that happen when a game that is now at speed `vx`, after the coming frame, has slowed to 31?
fn due_later(g: &Game, vx: u8, rom: &Rom) -> bool {
    let ahead = 2 * (vx as u32 - 31) + 2; // the last frame to look at, counted from now
    (1..=ahead).any(|i| (g.frame as u32 + i) % 64 == 0) || due(g, rom)
        // a last goose that could leave by then, letting the next one in
        || (1..4).any(|i| g.x[i] != 0 && g.group[i] == 0 && g.x[i] as u32 <= 2 * ahead + 3)
}

pub fn ways(g: &Game, down: bool, slower: bool, rom: &Rom, seen: &Contact) -> ([Way; 12], usize) {
    let (mut list, mut n) = ([Way::default(); 12], 0);
    if !slower {
        let (choices, count) = seen.choices(g);
        for (to, &(keys, vx)) in list.iter_mut().zip(&choices[..count]) {
            *to = Way { keys, vx, down: false };
        }
        return (list, count);
    }
    let v = g.vx;
    let mut speeds = [(0, false); 3];
    let mut count = 0;
    let mut add = |vx: u8, down: bool| {
        speeds[count] = (vx, down);
        count += 1;
    };
    if g.frame % 2 == 0 {
        // the coming frame is odd: no change of speed
        if !down || v > 31 {
            add(v, down);
        } else if due(g, rom) {
            add(31, false); // slow enough just in time, and free to speed up again
        }
    } else if down {
        add(v - 1, v > 32 || !due(g, rom));
    } else {
        add((v + 1).min(37), false);
        for w in [v, v - 1] {
            if (31..37).contains(&w) && due_later(g, w, rom) {
                add(w, w > 31 || !due(g, rom));
            }
        }
    }
    for &(vx, down) in &speeds[..count] {
        for keys in [0, UP, DOWN] {
            list[n] = Way { keys, vx, down };
            n += 1;
        }
    }
    (list, n)
}

/// One frame for a leader and everything behind it. `alive` gives the heights at which this game,
/// or any that it stands for, can still finish in time. `out` also gets the progress given up on
/// this frame, in sixteenths of a pixel. Returns true if the last barn counts.
#[allow(clippy::too_many_arguments)]
pub fn step(g: &Game, mask: u128, way: Way, slower: bool, same: bool, rom: &Rom, seen: &Contact, behind: &Behind,
            alive: &impl Fn(&Game, u128) -> u128, out: &mut impl FnMut(Game, u128, i32)) -> bool {
    debug_assert!(g.vx >= 0x18 && g.stun == [0; 4] && !g.hit[1..].contains(&true));
    let Way { keys, vx, .. } = way;
    let speed = vx - if keys & 3 != 0 { vx >> 4 } else { 0 };
    let mut done = false;
    for back in 0.. {
        let Some(from) = follower(g, back, same, rom) else { break };
        let m = alive(&from, mask);
        if m == 0 {
            break;
        }
        let waited = from.barn_wait <= 1; // a touched barn counts now, if it is far enough right
        let unsure = from.hit[0] && waited && from.barn_x < 0x30;
        let mut plain = false;
        // The games on this pixel can move a few distances. Take the best game for each: at the
        // slowest, 23/16, a game moves at least 1 pixel. With the same fraction there is only one.
        let most = (speed + from.fx) >> 4;
        let least = if same { most } else if slower { 1 } else { speed >> 4 };
        for dx in (least..=most).rev() {
            let run = if dx == most { speed + from.fx } else { dx * 16 + 15 };
            let lost = back * 16 + (speed + g.fx) as i32 - run as i32;
            flock::step_by(&from, m, (keys, vx), Some(run), rom, seen, |n, part| {
                if n.done {
                    done = true;
                    return;
                }
                if n.hit[1..].contains(&true) {
                    return;
                }
                plain |= !unsure && n.obstacle == from.obstacle && n.hit[0] == from.hit[0]
                    && part == climb(m, keys, from.fy, n.vy)
                    && (n.hit[0] || !n.is_barn || part & behind.0[n.plane as usize * 256 + n.barn_x as usize] == 0)
                    && (1..4).all(|i| n.group[i] == from.group[i]
                        && if from.x[i] == 0 { n.x[i] == 0 } else { n.x[i] + dx == from.x[i] + 1 });
                out(n, part, lost);
            });
            if plain {
                break;
            }
        }
        if plain {
            break;
        }
    }
    done
}

/// Pack a leader. States that only differ in progress differ only in the lowest 12 bits, where
/// more progress is a larger number. The frame number is left out.
pub fn pack(g: &Game, down: bool, rom: &Rom) -> u128 {
    let mut k = 0u128;
    let mut put = |v: u8, bits: u32| {
        debug_assert!((v as u32) < 1 << bits);
        k = k << bits | v as u128;
    };
    let here = position(g);
    put(down as u8, 1);
    for i in 1..4 {
        put((g.x[i] != 0) as u8, 1);
        put(if g.x[i] != 0 { g.x[i].wrapping_sub(here) } else { 0 }, 8);
        put(g.group[i] >> 2, 1);
    }
    for (v, bits) in [((g.is_barn && g.barns == barns_after(rom, g.obstacle as usize)) as u8, 1), (g.barn_wait, 7),
                      (g.spawn, 4), (g.active, 3), (g.hit[0] as u8, 1), (g.wings, 3), (g.mill, 2), (g.plane, 2),
                      (g.fy, 4), (g.vx, 6), (g.vy, 5), (g.obstacle, 5), (255 - here, 8), (g.fx, 4)] {
        put(v, bits);
    }
    k
}

pub fn unpack(mut k: u128, tick: u16, rom: &Rom) -> (Game, bool) {
    let mut take = |bits: u32| {
        let v = (k & ((1 << bits) - 1)) as u8;
        k >>= bits;
        v
    };
    let (fx, here, obstacle, vy, vx, fy) = (take(4), 255 - take(8), take(5), take(5), take(6), take(4));
    let (plane, mill, wings, touched) = (take(2), take(2), take(3), take(1) == 1);
    let (active, spawn, barn_wait, counted) = (take(3), take(4), take(7), take(1));
    let kind = rom.course[obstacle as usize];
    let is_barn = kind == 2;
    let mut g = Game {
        ticks: tick, frame: tick as u8, vy, vx, fy, fx, plane, mill, wings,
        wing_sprite: rom.wings[wings as usize],
        flash: if tick % 2 == 1 { 0 } else { 0x20 },
        obstacle, spawn, active, is_barn, barn_wait,
        mask: kind != 0,
        crash_kind: 0xFF,
        barns: barns_after(rom, obstacle as usize) + (is_barn && counted == 0) as u8,
        ..Default::default()
    };
    place(&mut g, here);
    g.hit[0] = touched;
    for i in (1..4).rev() {
        g.group[i] = take(1) << 2;
        let x = take(8).wrapping_add(here);
        if take(1) == 1 {
            g.x[i] = x;
            g.copies[i] = pair(rom, x, g.group[i]);
        }
    }
    (g, take(1) == 1)
}

/// Drop every height that a leader further ahead already stands for.
pub fn thin(list: &mut Vec<Leader>, same: bool) {
    list.sort_unstable_by(|a, b| b.0.cmp(&a.0));
    let (mut key, mut covered) = (u128::MAX, [0; 16]); // by fraction, if that matters
    list.retain_mut(|(k, mask)| {
        if *k >> 12 != key {
            (key, covered) = (*k >> 12, [0; 16]);
        }
        let covered = &mut covered[if same { *k as usize & 15 } else { 0 }];
        *mask &= !*covered;
        *covered |= *mask;
        *mask != 0
    });
    // `retain_mut` can leave the same state twice, with different heights: join those
    list.dedup_by(|b, a| a.0 == b.0 && { a.1 |= b.1; true });
}

/// Does this leader stand for the game, at this height?
pub fn stands_for(l: &Leader, slower: bool, same: bool, g: &Game, height: u128, tick: u16, rom: &Rom) -> bool {
    let (lead, _) = unpack(l.0, tick, rom);
    let like = if slower && g.vx <= lead.vx { Game { vx: lead.vx, ..*g } } else { *g };
    let (a, b) = (pack(&lead, false, rom), pack(&like, false, rom));
    l.1 & height != 0 && a >> 12 == b >> 12 && a >= b && (!same || a & 15 == b & 15)
}
