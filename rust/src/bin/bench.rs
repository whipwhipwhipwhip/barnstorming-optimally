//! Measure simulator speed on one core: cargo run --release --bin bench -- ../Barnstorming.bin
use barnstorming::*;
use std::time::Instant;

fn main() {
    let path = std::env::args().nth(1).expect("usage: bench ROM");
    let rom = Rom::new(&std::fs::read(path).expect("cannot read the ROM"));
    let (mut seed, mut check, steps) = (1u64, 0u64, 100_000_000u64);
    let mut g = Game::new(&rom, 0, 0, 0);
    let start = Instant::now();
    for i in 0..steps {
        if i % 16 == 0 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        }
        g.step(&rom, FIRE | (seed >> 60) as u8 & 3);
        check += g.y as u64;
        if g.done || g.ticks > 4000 {
            g = Game::new(&rom, (seed >> 40) as u8 % 8, (seed >> 50) as u8 % 3, 0);
        }
    }
    let t = start.elapsed().as_secs_f64();
    println!("{:.1} million frames/s on one core; state is {} bytes (checksum {check})",
             steps as f64 / t / 1e6, std::mem::size_of::<Game>());
}
