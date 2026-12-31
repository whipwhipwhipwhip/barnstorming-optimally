//! How fast could a run be if it hits a goose, crashes, or misses a barn?
//!
//!   cargo run --release --bin exclusions -- ROM
//!
//! Heights are ignored: the plane may be wherever suits it, and may be hit whenever contact is
//! possible at any height. So these times are at least as fast as any real run of each kind.
use barnstorming::*;

const CRASH: usize = 35; // frames
const SPEEDS: usize = 38 + 2 * CRASH; // 0-37, then crash frames left drifting forwards, then backwards

fn main() {
    let path = std::env::args().nth(1).expect("usage: exclusions ROM");
    let rom = Rom::new(&std::fs::read(path).expect("cannot read the ROM"));
    assert_eq!(rom.spawns[0], 0, "geese could appear before frame 64");
    let barns: Vec<usize> = (0..64).filter(|&i| rom.course[i] == 2).collect();
    let (tenth, eleventh) = (barns[9], barns[10]);
    let any = |t: &dyn Fn(usize) -> u128| (0..3).fold(0, |m, p| m | t(p));
    let inside: Vec<bool> = (0..256).map(|x| x >= 0x30 && any(&|p| rom.barn[at(1, p, x)]) >> 0x64 != 0).collect();
    let contact = |o: usize, x: usize| match rom.course[o] {
        2 => (0..2).any(|v| any(&|p| rom.barn[at(v, p, x)]) != 0),
        3 => (0..3).any(|m| any(&|p| rom.mill[at(m, p, x)]) != 0),
        _ => false,
    };

    // Breadth-first: `seen` has every (obstacle, x, fx, speed, frame parity, hit a goose, crashed).
    let key = |o: usize, x: usize, fx: usize, v: usize, odd: usize, flags: usize| {
        ((((o * 256 + x) * 16 + fx) * SPEEDS + v) * 2 + odd) * 4 + flags
    };
    let mut seen = vec![false; key(eleventh + 1, 0, 0, 0, 0, 0)];
    let mut layer = vec![(0usize, 0usize, 0usize, 0usize, 0usize)];
    let mut best = [[None::<u32>; 4]; 2];
    for frame in 1..4000u32 {
        let mut next = vec![];
        for &(o, x, fx, v, flags) in &layer {
            if rom.course[o] == 2 && inside[x] && v < 38 {
                // barns are not counted during a crash
                for (b, target) in best.iter_mut().zip([tenth, eleventh]) {
                    if o == target {
                        b[flags].get_or_insert(frame);
                    }
                }
            }
            let mut go = |dx: i32, fx: usize, v: usize, flags: usize| {
                let to = x as i32 - dx;
                let (o, x) = if to < 0 {
                    (o + 1, if rom.course[(o + 1) % 64] == 2 { 0xB7 } else { 0x9F })
                } else {
                    (o, to as usize)
                };
                if o <= eleventh {
                    let k = key(o, x, fx, v, frame as usize % 2, flags);
                    if !seen[k] {
                        seen[k] = true;
                        next.push((o, x, fx, v, flags));
                    }
                }
            };
            // speeds possible on this frame, before any goose hit
            let mut speeds = vec![];
            if v >= 38 {
                let (back, left) = ((v - 38) / CRASH, (v - 38) % CRASH);
                if left > 0 {
                    go(1 - 2 * back as i32, fx, v - 1, flags);
                    continue;
                }
                speeds.push(if back == 1 { 0 } else { 4 });
            } else if frame % 2 == 1 {
                speeds.push(v);
            } else if v < 0x18 {
                speeds.push(v + 1);
            } else {
                speeds.extend([(v + 1).min(0x25), (v - 1).max(0x18)]);
            }
            if v < 38 && contact(o, x) {
                go(1, fx, 38 + CRASH - 1, flags | 2);
                go(-1, fx, 38 + 2 * CRASH - 1, flags | 2);
            }
            for (v, flags) in speeds.iter().map(|&v| (v, flags)).chain((frame >= 64).then_some((16, flags | 1))) {
                for run in [v + fx, v - (v >> 4) + fx] {
                    go((run >> 4) as i32, run & 15, v, flags);
                }
            }
        }
        layer = next;
        if layer.is_empty() {
            break;
        }
    }
    let show = |name: &str, t: Option<u32>| {
        let t = t.unwrap();
        println!("{name:38} {t} frames, {}.{:02}", t * 427 / 256 / 100, t * 427 / 256 % 100);
    };
    show("no goose hits, no crashes:", best[0][0]);
    show("at least one goose hit, no crashes:", best[0][1]);
    show("at least one crash:", best[0][2].min(best[0][3]));
    show("misses a barn (tenth score at the 11th):", best[1].iter().copied().flatten().min());
}
