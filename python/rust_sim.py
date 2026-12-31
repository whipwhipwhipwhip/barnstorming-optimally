"""The Rust simulator behind the same interface as sim.py, so the same checks can run on it.

Build it first:  cargo build --release --manifest-path rust/Cargo.toml
"""
import ctypes
import sys
from pathlib import Path

import sim

NAME = {"darwin": "libbarnstorming.dylib", "win32": "barnstorming.dll"}.get(sys.platform, "libbarnstorming.so")
lib = ctypes.CDLL(str(Path(__file__).parent.parent / "rust/target/release" / NAME))
lib.rom_new.restype = ctypes.c_void_p
lib.rom_new.argtypes = [ctypes.c_char_p, ctypes.c_size_t]
lib.game_step.argtypes = [ctypes.c_void_p, ctypes.POINTER(ctypes.c_int32), ctypes.c_uint8]
lib.game_step.restype = None
lib.flat_len.restype = ctypes.c_size_t

FIELDS = ("ticks frame y vy vx dy dx fy fx plane mill wings wing_sprite flash obstacle spawn active "
          "barn_x crash_kind no_sink barns barn_wait is_barn mask done").split()
LISTS = "index group copies x sprite stun hit".split()
assert lib.flat_len() == len(FIELDS) + 4 * len(LISTS) + 2


class Rom(sim.Rom):
    def __init__(self, data):
        super().__init__(data)
        self.handle = lib.rom_new(data, len(data))


class Game(sim.Game):
    """Only step() differs: the whole rule set runs in Rust."""

    def step(self, up=False, down=False, fire=False):
        flat = [int(getattr(self, f)) for f in FIELDS]
        for name in LISTS:
            flat += map(int, getattr(self, name))
        state = (ctypes.c_int32 * (len(flat) + 2))(*flat, 0, 0)
        lib.game_step(self.rom.handle, state, up | down << 1 | fire << 2)
        for f, v in zip(FIELDS, state):
            setattr(self, f, v)
        for i, name in enumerate(LISTS):
            at = len(FIELDS) + 4 * i
            setattr(self, name, list(state[at:at + 4]))
        self.hit = [bool(h) for h in self.hit]
        self.roof, self.wall = state[-2:]
