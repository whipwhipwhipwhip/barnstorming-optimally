//! Barnstorming (Game 1, difficulty B): a fast port of `sim.py`, with the same names and order.
//!
//! Collisions are looked up in tables built from the ROM's sprites. `step` uses only fixed-size
//! data, so a `Game` is cheap to copy, compare and hash.

pub mod flock;
pub mod front;
pub mod table;

pub const UP: u8 = 1;
pub const DOWN: u8 = 2;
pub const FIRE: u8 = 4;

const GOOSE_X: usize = 0;
const PLANE_X: usize = 28;

type Line = [u64; 3]; // 160 pixels, bit 0 = leftmost

fn put(line: &mut Line, x: usize) {
    let x = x % 160;
    line[x / 64] |= 1 << (x % 64);
}

/// An 8-pixel pattern (top bit leftmost), each pixel `width` wide, wrapping at the screen edge.
fn pattern(byte: u8, x: usize, width: usize) -> Line {
    let mut line = [0; 3];
    for i in 0..8 * width {
        if byte & (0x80 >> (i / width)) != 0 {
            put(&mut line, x + i);
        }
    }
    line
}

fn overlap(a: &Line, b: &Line) -> bool {
    (a[0] & b[0]) | (a[1] & b[1]) | (a[2] & b[2]) != 0
}

pub struct Rom {
    pub course: [u8; 64], // 0 nothing, 2 barn, 3 windmill
    pub spawns: [u8; 16],
    pub groups: [u8; 4],
    pub lane_bit: [u8; 4],
    pub second: [u8; 8],
    pub pair_from: [u8; 8],
    pub wings: [u8; 8],
    /// Bit r: does the goose touch when the plane is r lines below the goose's top line?
    pub goose: Vec<u64>, // [sprite][plane][x]
    /// Bit y: does the obstacle touch a plane at height y?
    pub mill: Vec<u128>, // [picture][plane][x]
    pub barn: Vec<u128>, // [vane shown][plane][barn_x]
    pub clip: [(u8, u8); 256], // roof and wall patterns by barn_x
}

pub fn at(a: usize, b: usize, x: usize) -> usize {
    (a * 3 + b) * 256 + x
}

impl Rom {
    /// The same course with no geese. Every goose-free run of the real game is also a run here.
    pub fn without_geese(mut self) -> Rom {
        self.spawns = [0; 16];
        self
    }

    /// The same course with geese in some lanes only: 1 is the lowest, 3 the highest.
    pub fn with_lanes(mut self, lanes: &[usize]) -> Rom {
        let keep = lanes.iter().fold(0, |m, &l| m | self.lane_bit[l]);
        self.spawns.iter_mut().for_each(|s| *s &= keep);
        self
    }

    /// The same course with windmills that cannot be hit.
    pub fn without_windmills(mut self) -> Rom {
        self.mill.fill(0);
        self
    }

    pub fn new(data: &[u8]) -> Rom {
        assert_eq!(data.len(), 4096, "expected a 4 KB ROM");
        let g = |a: usize| data[a & 0xFFF];
        let p = |a: usize| g(a) as usize;

        let mut plane = [[[0u64; 3]; 21]; 3];
        for (pic, rows) in plane.iter_mut().enumerate() {
            for (y, row) in rows.iter_mut().enumerate() {
                *row = pattern(g(0xFE00 + p(0xFE78 + pic) + y), PLANE_X, 1);
                for i in 0..32 {
                    if g(0xFF45 + y) & (0x80 >> (i / 4)) != 0 {
                        put(row, 16 + i);
                    }
                }
            }
        }
        // rows are listed from the top line down; r is the plane's row on the first of them
        let touches = |rows: &[Line], pic: usize, r: i32| {
            rows.iter().enumerate().any(|(i, row)| {
                let q = r - i as i32;
                (0..21).contains(&q) && overlap(row, &plane[pic][q as usize])
            })
        };
        let heights = |rows: &[Line], pic: usize| {
            (0..128).filter(|&y| touches(rows, pic, y - 53)).fold(0u128, |m, y| m | 1 << y)
        };

        let mut clip = [(0, 0); 256];
        for (b, c) in clip.iter_mut().enumerate() {
            let i = match b {
                0xA0.. => (b - 0xA0) >> 2,
                0x18.. => 6,
                _ => (b >> 2) + 7,
            };
            *c = (g(0xFCF4 + i), 0xFE & g(0xFCF4 + i));
        }

        let (mut goose, mut mill, mut barn) = (vec![0; 9 * 256], vec![0; 9 * 256], vec![0; 6 * 256]);
        for pic in 0..3 {
            for x in 0..256 {
                for s in 0..3 {
                    let rows: Vec<Line> =
                        (0..13).rev().map(|y| pattern(g(0xFF00 + s * 16 + y), x + GOOSE_X, 1)).collect();
                    goose[at(s, pic, x)] =
                        (0..64).filter(|&r| touches(&rows, pic, r)).fold(0u64, |m, r| m | 1 << r);

                    let blades = 0xFF00 + p(0xFED7 + s);
                    let rows: Vec<Line> = (0..72)
                        .rev()
                        .map(|y| pattern(g(y + if y >= 0x39 { blades } else { 0xFF5A }), x + GOOSE_X, 1))
                        .collect();
                    mill[at(s, pic, x)] = heights(&rows, pic);
                }
                for vane in 0..2 {
                    let left = GOOSE_X + if x >= 0x18 { x - 0x18 } else { x + 0x88 };
                    let mut rows: Vec<Line> = (48..72)
                        .rev()
                        .map(|y| if vane == 1 { pattern(g(0xFF01 + y), left, 1) } else { [0; 3] })
                        .collect();
                    rows.extend([pattern(clip[x].0, left + 1, 4); 24]);
                    rows.extend([pattern(clip[x].1, left + 3, 4); 24]);
                    barn[at(vane, pic, x)] = heights(&rows, pic);
                }
            }
        }
        let table = |page: usize, pointer: usize, i: usize| g(page + p(pointer) + i);
        Rom {
            course: std::array::from_fn(|i| table(0xFC00, 0xFCE4, i)),
            spawns: std::array::from_fn(|i| table(0xFD00, 0xFCE8, i)),
            groups: std::array::from_fn(|i| table(0xFD00, 0xFCEC, i)),
            lane_bit: std::array::from_fn(|i| g(0xFCF0 + i)),
            second: std::array::from_fn(|i| g(0xFD01 + i)),
            pair_from: std::array::from_fn(|i| g(0xFD06 + i)),
            wings: std::array::from_fn(|i| g(0xFEBA + i)),
            goose,
            mill,
            barn,
            clip,
        }
    }
}

/// State after a frame. Arrays are indexed by lane: 0 is the ground, 1-3 are geese (3 on top).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Game {
    pub ticks: u16, // frames on the clock
    pub frame: u8,
    pub y: u8,
    pub vy: u8,
    pub vx: u8,
    pub dy: u8,
    pub dx: i8,
    pub fy: u8,
    pub fx: u8,
    pub plane: u8,
    pub mill: u8,
    pub wings: u8,
    pub wing_sprite: u8,
    pub flash: u8,
    pub obstacle: u8,
    pub spawn: u8,
    pub active: u8,
    pub barn_x: u8,
    pub is_barn: bool,
    pub mask: bool,
    pub crash_kind: u8,
    pub no_sink: u8,
    pub barns: u8,
    pub barn_wait: u8,
    pub done: bool,
    pub index: [u8; 4],
    pub group: [u8; 4],
    pub copies: [u8; 4],
    pub x: [u8; 4],
    pub sprite: [u8; 4],
    pub hit: [bool; 4],
    pub stun: [u8; 4],
}

impl Game {
    /// A new game. The three phases are set by what was played before Reset, and by waiting.
    pub fn new(rom: &Rom, wings: u8, mill: u8, plane: u8) -> Game {
        Game {
            y: 0x7D,
            plane,
            mill,
            wings,
            wing_sprite: rom.wings[wings as usize],
            flash: 0x20,
            index: [0, 1, 1, 1],
            barns: 10,
            ..Default::default()
        }
    }

    pub fn hundredths(&self) -> u32 {
        self.ticks as u32 * 427 / 256
    }

    #[inline]
    pub fn step(&mut self, rom: &Rom, keys: u8) {
        self.frame = self.frame.wrapping_add(1);
        let f = self.frame;
        let fire = keys & FIRE != 0;
        let crashing = self.stun[0] != 0; // controls are dead during a crash
        let (up, down) = (crashing || keys & UP != 0, crashing || keys & DOWN != 0);
        if !self.done {
            self.ticks += 1;
            if f % 2 == 0 {
                if fire {
                    self.vx = (self.vx + 1).min(0x25);
                } else if self.vx < 0x18 {
                    self.vx += 1;
                } else if self.vx > 0x18 {
                    self.vx -= 1;
                }
                self.vy = if up || down { (self.vy + 5).min(0x17) } else { 0 };
            }
        }

        self.geese(rom);
        if f % 2 == 0 && (fire || f % 4 == 0) {
            self.plane = (self.plane + 1) % 3;
        }
        if f % 4 == 0 {
            self.mill = (self.mill + 1) % 3;
        }
        self.no_sink = self.no_sink.saturating_sub(1);
        self.barn_wait = self.barn_wait.saturating_sub(1);
        for lane in 1..4 {
            self.sprite[lane] = self.wing_sprite;
        }

        self.ground_hit(rom);
        for lane in 1..4 {
            if self.stun[lane] != 0 {
                self.stun[lane] -= 1;
                if self.x[lane] != 0 {
                    self.x[lane] += 2;
                    self.sprite[lane] = self.flash;
                    self.hit[lane] = false;
                }
            } else if self.hit[lane] {
                self.vx = 0x10;
                self.stun[lane] = 0x30;
            }
        }

        if self.stun[0] == 0 {
            let speed = self.vx - if up || down { self.vx >> 4 } else { 0 } + self.fx;
            self.dx = (speed >> 4) as i8;
            self.fx = speed & 15;
        }
        let rise = self.vy + self.fy;
        self.dy = rise >> 4;
        self.fy = rise & 15;
        if !self.done {
            let mut y = self.y as i32;
            y += if down { self.dy as i32 } else { 0 } - if up { self.dy as i32 } else { 0 };
            self.y = y.clamp(0x14, 0x7D) as u8;
        }

        self.scroll(rom);
        if self.vx >= 0x20 {
            if f % 64 == 0 {
                self.spawn = (self.spawn + 1) % 16;
            }
            self.active |= rom.spawns[self.spawn as usize];
        }

        self.collide(rom);
        if f % 8 == 0 {
            self.wings = (self.wings + 1) % 8;
            self.wing_sprite = rom.wings[self.wings as usize];
        }
        self.flash = if f % 2 == 1 { 0 } else { 0x20 };
        if self.no_sink == 0 && self.vx < 0x0A && self.y < 0x7D {
            self.y += 1;
        }
    }

    pub fn geese(&mut self, rom: &Rom) {
        let mut active = self.active;
        for lane in (1..4).rev() {
            if active & 1 != 0 {
                let from = if self.x[lane] == 0 { 0xA0 } else { self.x[lane] as i32 };
                let x = (from - self.dx as i32 + 1) as u8;
                if x != 0 && x <= 0xA0 {
                    self.x[lane] = x;
                    let group = self.group[lane];
                    self.copies[lane] = if x < rom.pair_from[group as usize] { group } else { 0 };
                } else if self.copies[lane] != 0 {
                    // the first of a pair has left
                    self.x[lane] = rom.second[self.copies[lane] as usize];
                    self.copies[lane] = 0;
                    self.group[lane] = 0;
                } else {
                    self.index[lane] = (self.index[lane] + 1) % 4;
                    self.group[lane] = rom.groups[self.index[lane] as usize];
                    self.active ^= rom.lane_bit[lane];
                    self.x[lane] = 0;
                }
            }
            active >>= 1;
        }
    }

    fn windmill(&self, rom: &Rom) -> bool {
        rom.course[self.obstacle as usize] & 1 != 0
    }

    fn ground_hit(&mut self, rom: &Rom) {
        if self.stun[0] != 0 {
            self.stun[0] -= 1;
            return self.crash(rom);
        }
        self.crash_kind = 0xFF;
        if !self.hit[0] {
            return;
        }
        if self.windmill(rom) || (self.barn_x >= 0x0C && self.y < 0x64) {
            self.no_sink = 0x46;
            self.stun[0] = 0x23;
            return self.crash(rom);
        }
        if self.barn_wait == 0 {
            // inside a barn
            self.barn_wait = 0x50;
            if self.barn_x >= 0x30 && self.barns != 0 {
                self.barns -= 1;
                self.done |= self.barns == 0;
            }
        }
    }

    fn crash(&mut self, rom: &Rom) {
        self.hit[0] = false;
        if self.crash_kind == 0xFF {
            self.crash_kind = if self.windmill(rom) {
                if self.x[0] < 0x20 { 0 } else { 2 }
            } else if self.barn_x >= 0x39 {
                2
            } else if self.y < 0x5A {
                0
            } else {
                1
            };
        } else {
            let even = self.frame % 2 == 0;
            self.y = match (self.crash_kind, even) {
                (1, true) if self.y < 0x65 => self.y + 1,
                (1, true) => self.y - 1,
                (1, false) => self.y + 5,
                (_, true) => self.y - 5,
                (_, false) => self.y + 4,
            };
        }
        (self.vx, self.dx) = if self.crash_kind == 2 { (0, -1) } else { (4, 1) };
    }

    pub fn scroll(&mut self, rom: &Rom) {
        let place = if self.is_barn { &mut self.barn_x } else { &mut self.x[0] };
        *place = (*place as i32 - self.dx as i32) as u8;
        if *place >= 0xF0 {
            if self.is_barn {
                self.barn_x = 0;
            }
            self.hit[0] = false;
            self.obstacle = (self.obstacle + 1) % 64;
            let kind = rom.course[self.obstacle as usize];
            self.is_barn = kind == 2;
            self.mask = kind != 0;
            self.x[0] = 0x9F;
            if self.is_barn {
                self.barn_x = 0xB7;
            }
        }
        if self.is_barn {
            let b = self.barn_x;
            self.mask &= b >= 0x18;
            self.x[0] = if b >= 0x18 { b - 0x18 } else { b + 0x88 };
        }
    }

    fn collide(&mut self, rom: &Rom) {
        let (plane, y) = (self.plane as usize, self.y as u32);
        for (lane, below) in [(3, 3), (2, 19), (1, 35)] {
            let row = y.wrapping_sub(below);
            if self.x[lane] != 0 && row < 64 {
                let near = |gap: u8| {
                    let x = (self.x[lane] as usize + gap as usize) % 160;
                    rom.goose[at(self.sprite[lane] as usize >> 4, plane, x)] >> row & 1 != 0
                };
                let gap = [0, 16, 32, 0, 64][self.copies[lane] as usize];
                self.hit[lane] |= near(0) || (gap != 0 && near(gap));
            }
        }
        let ground = if self.is_barn {
            rom.barn[at(self.mask as usize, plane, self.barn_x as usize)]
        } else if self.mask {
            rom.mill[at(self.mill as usize, plane, self.x[0] as usize)]
        } else {
            0
        };
        self.hit[0] |= ground >> y & 1 != 0;
    }
}

// ---- Interface for rust_sim.py: the state as a flat array, in the order of its FIELDS. ----

const FLAT: usize = 55;

macro_rules! fields {
    ($m:ident) => {
        $m!(ticks u16, frame u8, y u8, vy u8, vx u8, dy u8, dx i8, fy u8, fx u8, plane u8, mill u8,
            wings u8, wing_sprite u8, flash u8, obstacle u8, spawn u8, active u8, barn_x u8,
            crash_kind u8, no_sink u8, barns u8, barn_wait u8)
    };
}

fn load(a: &[i32]) -> Game {
    let mut g = Game::default();
    let mut i = 0;
    let mut next = || {
        i += 1;
        a[i - 1]
    };
    macro_rules! get { ($($f:ident $t:ty),*) => { $( g.$f = <$t>::try_from(next()).unwrap(); )* } }
    fields!(get);
    g.is_barn = next() != 0;
    g.mask = next() != 0;
    g.done = next() != 0;
    for list in [&mut g.index, &mut g.group, &mut g.copies, &mut g.x, &mut g.sprite, &mut g.stun] {
        for v in list {
            *v = u8::try_from(next()).unwrap();
        }
    }
    for v in &mut g.hit {
        *v = next() != 0;
    }
    g
}

fn save(g: &Game, rom: &Rom, a: &mut [i32]) {
    let mut out: Vec<i32> = Vec::with_capacity(FLAT);
    macro_rules! put { ($($f:ident $t:ty),*) => { $( out.push(g.$f as i32); )* } }
    fields!(put);
    out.extend([g.is_barn as i32, if g.mask { 0xFF } else { 0 }, g.done as i32]);
    for list in [&g.index, &g.group, &g.copies, &g.x, &g.sprite, &g.stun] {
        out.extend(list.iter().map(|&v| v as i32));
    }
    out.extend(g.hit.iter().map(|&v| v as i32));
    let (roof, wall) = rom.clip[g.barn_x as usize];
    out.extend([roof as i32, wall as i32]);
    a.copy_from_slice(&out);
}

/// # Safety
/// `data` must point to `len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn rom_new(data: *const u8, len: usize) -> *mut Rom {
    Box::into_raw(Box::new(Rom::new(std::slice::from_raw_parts(data, len))))
}

/// # Safety
/// `rom` must come from `rom_new`, and `state` must point to `FLAT` integers.
#[no_mangle]
pub unsafe extern "C" fn game_step(rom: *const Rom, state: *mut i32, keys: u8) {
    let state = std::slice::from_raw_parts_mut(state, FLAT);
    let mut g = load(state);
    g.step(&*rom, keys);
    save(&g, &*rom, state);
}

#[no_mangle]
pub extern "C" fn flat_len() -> usize {
    FLAT
}
