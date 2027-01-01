//! Many games at once: every plane height that shares one situation, as the bits of a mask.
//!
//! A flock is a `Game` whose height is ignored, plus a mask with bit y set for each height.
//! Nothing except contact, the barn roof and the edges of the sky depends on height, so one step
//! moves the whole mask. This is exact: `prove --test` compares it with `Game::step`.
//!
//! Details can also be blurred, to make fewer situations: see `Blur`. A blurred flock stands for
//! every version of the detail, and a step allows whatever any of them would allow. So no real run
//! is lost, but runs that are not real may appear.
//!
//! The situation is kept in a standard form. The geese are moved at the end of a frame and not at
//! the start of the next, so that the plane's last movement can be forgotten.
use crate::*;

pub const SKY: u128 = ((1 << 0x7E) - 1) & !((1 << 0x14) - 1);
pub const IN_BARN: u128 = SKY & !((1 << 0x64) - 1); // low enough to clear the roof

/// Details to forget.
#[derive(Clone, Copy, Default)]
pub struct Blur {
    /// Which of its three pictures the plane shows.
    pub plane: bool,
    /// Speeds of 35, 36 and 37 count as one after every odd frame, called 37. From there the next
    /// frame may use any of them, or 34. Needs `plane`, whose picture also depends on the button.
    pub speed: bool,
    /// Which picture the geese show.
    pub wings: bool,
}

/// Contact by height, for the details that are left. `must` is contact in every version of what
/// was blurred, and `may` is contact in at least one. Without blurring they are the same.
pub struct Contact {
    pub blur: Blur,
    first_wing: u8,
    pub goose: [Vec<u64>; 2],
    pub mill: Vec<u128>, // must
    pub barn: [Vec<u128>; 2],
}

impl Contact {
    pub fn new(rom: &Rom, blur: Blur) -> Contact {
        fn fold<T: Copy + std::ops::BitAnd<Output = T> + std::ops::BitOr<Output = T>>(t: &[T], plane: bool, first: bool) -> [Vec<T>; 2] {
            let n = t.len() / 768;
            [true, false].map(|must| {
                (0..t.len()).map(|i| {
                    let (a, p, x) = (i / 768, i / 256 % 3, i % 256);
                    let firsts = if first { 0..n } else { a..a + 1 };
                    let planes = if plane { 0..3 } else { p..p + 1 };
                    firsts.flat_map(|a| planes.clone().map(move |p| t[at(a, p, x)]))
                        .reduce(|a, b| if must { a & b } else { a | b }).unwrap()
                }).collect()
            })
        }
        assert!(blur.plane || !blur.speed);
        let [mill, _] = fold(&rom.mill, blur.plane, false);
        Contact { blur, first_wing: rom.wings[0], goose: fold(&rom.goose, blur.plane, blur.wings), mill, barn: fold(&rom.barn, blur.plane, false) }
    }

    /// The choices on the frame after this state: inputs, and the speed that they give.
    pub fn choices(&self, g: &Game) -> ([(u8, u8); 12], usize) {
        let mut list = [(0, 0); 12];
        let mut n = 0;
        let even = g.frame % 2 == 1; // the coming frame
        let speeds: &[u8] = if !even {
            &[g.vx] // the button is not read
        } else if self.blur.speed && g.vx == 37 {
            &[37, 36, 35, 34]
        } else if g.vx < 0x18 {
            &[g.vx + 1, g.vx + 1]
        } else {
            &[(g.vx + 1).min(37), (g.vx - 1).max(0x18)]
        };
        for (i, &v) in speeds.iter().enumerate() {
            let button = if i == 0 { FIRE } else { 0 };
            for dir in [0, UP, DOWN] {
                list[n] = (dir | button, v);
                n += 1;
            }
        }
        (list, n)
    }

    /// Forget the blurred details of a settled game.
    pub fn forget(&self, g: &mut Game) {
        if self.blur.plane {
            g.plane = 0;
        }
        if self.blur.speed && g.frame % 2 == 1 && g.vx >= 35 {
            g.vx = 37;
        }
        if self.blur.wings {
            (g.wings, g.wing_sprite) = (0, self.first_wing);
        }
    }
}

/// Barns left once obstacle o has been counted, if none was missed.
pub fn barns_after(rom: &Rom, o: usize) -> u8 {
    10 - (0..=o).filter(|&i| rom.course[i] == 2).count() as u8
}

/// Put a game that has just finished a step into the standard form (height goes in the mask).
pub fn settle(g: &mut Game, rom: &Rom) {
    g.geese(rom);
    let o = g.obstacle as usize;
    (g.y, g.dx, g.dy) = (0, 0, 0);
    g.sprite = [0; 4]; // worked out afresh every frame
    g.index = [0; 4]; // only picks the next group, and all groups are the same in Game 1
    // A second count needs 80 frames since the last. That only matters if the next obstacle is a
    // barn too: any other takes at least 68 frames, and a barn is first touched 48 frames later.
    if !g.is_barn {
        g.barn_wait = 0;
    } else if rom.course[o + 1] != 2 && g.barns == barns_after(rom, o) {
        g.barn_wait = 80;
    }
}

/// The heights after one frame's climb or dive, which the edges of the sky can stop.
pub fn climb(mask: u128, keys: u8, fy: u8, vy: u8) -> u128 {
    let dy = ((vy + fy) >> 4) as u32;
    if keys & UP != 0 {
        let edge = mask & ((1 << (0x14 + dy)) - 1);
        (mask ^ edge) >> dy | ((edge != 0) as u128) << 0x14
    } else if keys & DOWN != 0 {
        let edge = mask >> (0x7D - dy) << (0x7D - dy);
        (mask ^ edge) << dy | ((edge != 0) as u128) << 0x7D
    } else {
        mask
    }
}

/// One frame for a flock, with inputs and the speed they give from `Contact::choices`. Calls `out`
/// with each resulting flock. Planes that crash are dropped, on the frame of contact for a windmill. `done` is set in the result if the last barn counted.
#[inline]
pub fn step(g: &Game, mask: u128, choice: (u8, u8), rom: &Rom, seen: &Contact, out: impl FnMut(Game, u128)) {
    step_by(g, mask, choice, None, rom, seen, out)
}

/// The same, but if `run` is given the plane moves that many sixteenths, whatever its speed.
#[inline]
pub fn step_by(g: &Game, mut mask: u128, (keys, vx): (u8, u8), run: Option<u8>, rom: &Rom, seen: &Contact, mut out: impl FnMut(Game, u128)) {
    let mut n = *g;
    let (up, down, fire) = (keys & UP != 0, keys & DOWN != 0, keys & FIRE != 0);
    n.frame = n.frame.wrapping_add(1);
    n.ticks += 1;
    let f = n.frame;
    if f % 2 == 0 {
        n.vx = vx;
        n.vy = if up || down { (n.vy + 5).min(0x17) } else { 0 };
        if fire || f % 4 == 0 {
            n.plane = (n.plane + 1) % 3;
        }
    }
    if f % 4 == 0 {
        n.mill = (n.mill + 1) % 3;
    }
    n.barn_wait = n.barn_wait.saturating_sub(1);
    n.crash_kind = 0xFF;
    if n.hit[0] {
        if n.barn_x >= 0x0C {
            mask &= IN_BARN;
        }
        if mask == 0 {
            return;
        }
        if n.barn_wait == 0 {
            n.barn_wait = 0x50;
            if n.barn_x >= 0x30 && n.barns != 0 {
                n.barns -= 1;
                if n.barns == 0 {
                    n.done = true;
                    return out(n, mask);
                }
            }
        }
    }
    let mut sprite = [n.wing_sprite; 4];
    for lane in 1..4 {
        if n.stun[lane] != 0 {
            n.stun[lane] -= 1;
            if n.x[lane] != 0 {
                n.x[lane] += 2;
                sprite[lane] = n.flash;
                n.hit[lane] = false;
            }
        } else if n.hit[lane] {
            n.vx = 0x10;
            n.stun[lane] = 0x30;
        }
    }
    let speed = run.unwrap_or(n.vx - if up || down { n.vx >> 4 } else { 0 } + n.fx);
    n.dx = (speed >> 4) as i8;
    n.fx = speed & 15;
    mask = climb(mask, keys, n.fy, n.vy);
    n.fy = (n.vy + n.fy) & 15;
    n.scroll(rom);
    if n.vx >= 0x20 {
        if f % 64 == 0 {
            n.spawn = (n.spawn + 1) % 16;
        }
        n.active |= rom.spawns[n.spawn as usize];
    }

    // Contact, as masks of heights: windmills first, then a split for the barn and for each goose.
    let plane = n.plane as usize;
    let (mut must, mut may) = ([0u128; 4], [0u128; 4]);
    if n.is_barn {
        let i = at(n.mask as usize, plane, n.barn_x as usize);
        (must[0], may[0]) = (seen.barn[0][i], seen.barn[1][i]);
    } else if n.mask {
        mask &= !seen.mill[at(n.mill as usize, plane, n.x[0] as usize)];
    }
    for (lane, below) in [(3, 3), (2, 19), (1, 35)] {
        if n.x[lane] != 0 {
            let i = |gap: usize| at(sprite[lane] as usize >> 4, plane, (n.x[lane] as usize + gap) % 160);
            let near = |t: &[u64]| (t[i(0)] | if n.copies[lane] != 0 { t[i(64)] } else { 0 }) as u128;
            (must[lane], may[lane]) = (near(&seen.goose[0]) << below, near(&seen.goose[1]) << below);
        }
    }
    if f % 8 == 0 {
        n.wings = (n.wings + 1) % 8;
        n.wing_sprite = rom.wings[n.wings as usize];
    }
    n.flash = if f % 2 == 1 { 0 } else { 0x20 };
    let sinking = n.no_sink == 0 && n.vx < 0x0A;
    let mut finish = |mut n: Game, mask: u128| {
        if mask != 0 {
            let floor = mask & 1 << 0x7D;
            settle(&mut n, rom);
            seen.forget(&mut n);
            out(n, if sinking { (mask ^ floor) << 1 | floor } else { mask });
        }
    };
    let any = (0..4).filter(|&i| !n.hit[i]).fold(0, |m, i| m | may[i]);
    if mask & any == 0 {
        return finish(n, mask);
    }
    for which in 0..16u8 {
        let (mut n, mut part) = (n, mask);
        let mut valid = true;
        for i in 0..4 {
            let chosen = which >> i & 1 != 0;
            if n.hit[i] {
                valid &= !chosen;
            } else {
                part &= if chosen { may[i] } else { !must[i] };
                n.hit[i] = chosen;
            }
        }
        if valid {
            finish(n, part);
        }
    }
}

/// One game as a flock.
pub fn settled(mut g: Game, rom: &Rom, seen: &Contact) -> (Game, u128) {
    let y = g.y;
    settle(&mut g, rom);
    seen.forget(&mut g);
    (g, 1 << y)
}

/// A known finishing run (`make_scouts.py`).
pub struct Scout {
    pub game: Game, // as the ordinary simulator has it
    pub inputs: Vec<u8>,
}

impl Scout {
    pub fn read(line: &str, rom: &Rom) -> Scout {
        let (start, inputs) = line.split_once(' ').unwrap();
        let v: Vec<u8> = start.split(',').map(|v| v.parse().unwrap()).collect();
        Scout { game: Game::new(rom, v[2], v[0], v[1]), inputs: inputs.bytes().map(|b| b - b'0').collect() }
    }
}

pub fn mix(k: u128) -> u64 {
    let h = (k as u64 ^ (k >> 64) as u64).wrapping_mul(0x9E3779B97F4A7C15);
    let h = (h ^ h >> 32 ^ (k >> 71) as u64).wrapping_mul(0xD6E8FEB86659FD93);
    h ^ h >> 32
}
