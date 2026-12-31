"""Barnstorming (Game 1, difficulty B) as a plain Python simulator, without an emulator.

Covers everything that affects play: movement, geese, obstacles, collisions, crashes, the timer.
Sound and most drawing are left out. Tables and sprites are read from your own ROM.
Field names follow the RAM addresses in the README, so that states can be compared directly.
"""

GOOSE_X = 0        # screen x of a sprite whose RAM position is 0
PLANE_X = 28       # screen x of the plane's sprite
FULL = (1 << 160) - 1


def reverse(byte):
    return int(f"{byte:08b}"[::-1], 2)


def at_x(bits, x):
    """Put a pattern (bit 0 = leftmost pixel) at screen x, wrapping at 160."""
    bits <<= x % 160
    return (bits | bits >> 160) & FULL


class Rom:
    def __init__(self, data):
        g = self.g = lambda a: data[a & 0xFFF]
        table = lambda page, pointer, n: [g(page + g(pointer) + i) for i in range(n)]
        self.course = table(0xFC00, 0xFCE4, 64)      # 0 nothing, 2 barn, 3 windmill
        self.spawns = table(0xFD00, 0xFCE8, 16)
        self.groups = table(0xFD00, 0xFCEC, 4)
        self.lane_bit = [g(0xFCF0 + i) for i in range(4)]
        self.second = [g(0xFD01 + i) for i in range(8)]
        self.pair_from = [g(0xFD06 + i) for i in range(8)]
        self.wings = [g(0xFEBA + i) for i in range(8)]
        self.clip = [g(0xFCF4 + i) for i in range(13)]
        # The plane is a sprite plus playfield blocks, 21 lines tall, in three pictures.
        self.plane = [[at_x(reverse(g(0xFE00 + g(0xFE78 + pic) + y)), PLANE_X)
                       | sum(0xF << (16 + 4 * b) for b in range(8) if g(0xFF45 + y) & (0x80 >> b))
                       for y in range(21)] for pic in range(3)]
        self.goose = {p: [reverse(g(0xFF00 + p + y)) for y in range(13)] for p in (0x00, 0x10, 0x20)}
        self.mill = [[reverse(g((0xFF00 + g(0xFED7 + pic) if y >= 0x39 else 0xFF5A) + y))
                      for y in range(72)] for pic in range(3)]
        self.vane = [reverse(g(0xFF01 + y)) for y in range(72)]


def wide(bits):
    """Stretch an 8-pixel pattern to 32 pixels (the barn is drawn at quadruple width)."""
    return sum(0xF << (4 * i) for i in range(8) if bits >> i & 1)


class Game:
    """State after a frame. Lists are indexed by lane: 0 is the ground, 1-3 are geese (3 on top)."""

    def __init__(self, rom, wings=0, mill=0, plane=0, wing_sprite=None):
        self.rom = rom
        self.frame = 0                              # $81
        self.y, self.vy, self.vx = 0x7D, 0, 0       # $8F $D5 $D6
        self.dy = self.dx = self.fy = self.fx = 0   # $D7 $D8 $D9 $DA
        self.plane, self.mill, self.wings = plane, mill, wings  # $90 $91 $DC
        # $F1. Just after Reset the wing counter is 0 but its picture is not set yet. This never
        # matters: the picture is refreshed on frame 8, before any goose is on screen.
        self.wing_sprite = rom.wings[wings] if wing_sprite is None else wing_sprite
        self.flash = 0x20                           # $F2
        self.obstacle = self.spawn = 0              # $A4 $A5
        self.active = 0                             # $D0
        self.index, self.group = [0, 1, 1, 1], [0] * 4          # $C2+ $C5+
        self.copies = [0] * 4                       # low half of $E0+
        self.x, self.sprite = [0] * 4, [0] * 4      # $E8+ $ED+
        self.barn_x, self.is_barn, self.mask = 0, 0, 0          # $DF $F3 $F4
        self.roof = self.wall = 0                   # $A2 $A3
        self.hit, self.stun = [False] * 4, [0] * 4  # $B1+ (bit 7), $AC+
        self.crash_kind, self.no_sink = 0, 0        # $AA $AB
        self.barns, self.barn_wait = 10, 0          # $D3 $D2
        self.ticks = 0                              # frames on the clock
        self.done = False                           # $B0

    @property
    def hundredths(self):
        return self.ticks * 427 // 256

    def step(self, up=False, down=False, fire=False):
        rom, f = self.rom, (self.frame + 1) & 0xFF
        self.frame = f
        if self.stun[0]:                            # controls are dead during a crash
            up = down = True
        if not self.done:
            self.ticks += 1
            if f % 2 == 0:
                if fire:
                    self.vx = min(self.vx + 1, 0x25)
                elif self.vx != 0x18:
                    self.vx += 1 if self.vx < 0x18 else -1
                self.vy = min(self.vy + 5, 0x17) if up or down else 0

        self._geese()
        if f % 2 == 0 and (fire or f % 4 == 0):
            self.plane = (self.plane + 1) % 3
        if f % 4 == 0:
            self.mill = (self.mill + 1) % 3
        self.no_sink = max(self.no_sink - 1, 0)
        self.barn_wait = max(self.barn_wait - 1, 0)
        self.sprite[1:] = [self.wing_sprite] * 3

        self._ground_hit()
        for lane in (3, 2, 1):
            if self.stun[lane]:
                self.stun[lane] -= 1
                if self.x[lane]:
                    self.x[lane] += 2
                    self.sprite[lane] = self.flash
                    self.hit[lane] = False
            elif self.hit[lane]:
                self.vx, self.stun[lane] = 0x10, 0x30

        if not self.stun[0]:
            speed = self.vx - (self.vx >> 4 if up or down else 0)
            self.dx, self.fx = divmod(speed + self.fx, 16)
        self.dy, self.fy = divmod(self.vy + self.fy, 16)
        if not self.done:
            self.y += (self.dy if down else 0) - (self.dy if up else 0)
            self.y = max(0x14, min(self.y, 0x7D))

        self._scroll()
        if self.vx >= 0x20:
            if f % 64 == 0:
                self.spawn = (self.spawn + 1) % 16
            self.active |= rom.spawns[self.spawn]

        self._collide()
        if f % 8 == 0:
            self.wings = (self.wings + 1) % 8
            self.wing_sprite = rom.wings[self.wings]
        self.flash = 0 if f % 2 else 0x20
        if not self.no_sink and self.vx < 0x0A and self.y < 0x7D:
            self.y += 1

    def _geese(self):
        rom, active = self.rom, self.active
        for lane in (3, 2, 1):
            if active & 1:
                x = ((self.x[lane] or 0xA0) - self.dx + 1) & 0xFF
                if 0 < x <= 0xA0:
                    self.x[lane] = x
                    self.copies[lane] = self.group[lane] if x < rom.pair_from[self.group[lane]] else 0
                elif self.copies[lane]:             # the first of a pair has left
                    self.x[lane] = rom.second[self.copies[lane]]
                    self.copies[lane] = self.group[lane] = 0
                else:
                    self.index[lane] = (self.index[lane] + 1) % 4
                    self.group[lane] = rom.groups[self.index[lane]]
                    self.active ^= rom.lane_bit[lane]
                    self.x[lane] = 0
            active >>= 1

    def _ground_hit(self):
        if self.stun[0]:
            self.stun[0] -= 1
            return self._crash()
        self.crash_kind = 0xFF
        if not self.hit[0]:
            return
        windmill = self.rom.course[self.obstacle] & 1
        if windmill or (self.barn_x >= 0x0C and self.y < 0x64):
            self.no_sink, self.stun[0] = 0x46, 0x23
            return self._crash()
        if not self.barn_wait:                      # inside a barn
            self.barn_wait = 0x50
            if self.barn_x >= 0x30 and self.barns:
                self.barns -= 1
                self.done = self.done or not self.barns

    def _crash(self):
        self.hit[0] = False
        if self.crash_kind == 0xFF:
            if self.rom.course[self.obstacle] & 1:
                kind = 0 if self.x[0] < 0x20 else 2
            elif self.barn_x >= 0x39:
                kind = 2
            else:
                kind = 0 if self.y < 0x5A else 1
        else:
            kind, even = self.crash_kind, self.frame % 2 == 0
            if kind == 1:
                y = self.y - 1 if even else self.y + 5
                self.y = y + 2 if even and y < 0x64 else y
            else:
                self.y += -5 if even else 4
        self.crash_kind = kind
        self.vx, self.dx = (0, -1) if kind == 2 else (4, 1)

    def _scroll(self):
        if self.is_barn:
            self.barn_x = (self.barn_x - self.dx) & 0xFF
            gone = self.barn_x >= 0xF0
            if gone:
                self.barn_x = 0
        else:
            self.x[0] = (self.x[0] - self.dx) & 0xFF
            gone = self.x[0] >= 0xF0
        if gone:
            self.hit[0] = False
            self.obstacle = (self.obstacle + 1) % 64
            kind = self.rom.course[self.obstacle]
            self.is_barn = int(kind == 2)
            self.mask = 0xFF if kind else 0
            self.x[0] = 0x9F
            if self.is_barn:
                self.barn_x = 0xB7
        if self.is_barn:
            b = self.barn_x
            if b >= 0xA0:
                clip = (b - 0xA0) >> 2
            elif b >= 0x18:
                clip = 6
            else:
                self.mask, clip = 0, (b >> 2) + 7
            self.roof, self.wall = 0xFF & self.rom.clip[clip], 0xFE & self.rom.clip[clip]
            self.x[0] = b - 0x18 if b >= 0x18 else b + 0x88

    def _collide(self):
        touching = self.touching(self.rom.plane[self.plane], self.y)
        self.hit = [a or b for a, b in zip(self.hit, touching)]

    def near_miss(self):
        """Would the plane touch something it is clear of, if moved one pixel any way?"""
        plane = self.rom.plane[self.plane]
        moved = [(plane, self.y - 1), (plane, self.y + 1),
                 ([r << 1 for r in plane], self.y), ([r >> 1 for r in plane], self.y)]
        return any(t and not h for rows, y in moved for t, h in zip(self.touching(rows, y), self.hit))

    def touching(self, plane, plane_y):
        """For each lane, does any drawn pixel touch the plane, line by line?"""
        rom, found = self.rom, [False] * 4

        def touches(rows, first_plane_row):
            """rows: patterns from the top line down, already placed on screen."""
            start = max(0, first_plane_row - 20)
            return any(rows[i] & plane[first_plane_row - i]
                       for i in range(start, min(len(rows), first_plane_row + 1)))

        for lane, below in ((3, 3), (2, 19), (1, 35)):
            if self.x[lane]:
                x, sprite = self.x[lane] + GOOSE_X, rom.goose[self.sprite[lane]]
                pair = {0: (0,), 4: (0, 64), 2: (0, 32), 1: (0, 16)}[self.copies[lane]]
                rows = [0] * 13
                for off in pair:
                    rows = [r | at_x(s, x + off) for r, s in zip(rows, reversed(sprite))]
                found[lane] = touches(rows, plane_y - below)
        found[0] = touches(self._ground_rows(), plane_y - 53)
        return found

    def _ground_rows(self):
        rom, x = self.rom, self.x[0] + GOOSE_X
        keep = reverse(self.mask)
        if not self.is_barn:
            return [at_x(rom.mill[self.mill][y] & keep, x) for y in range(71, -1, -1)]
        roof = at_x(wide(reverse(self.roof)), x + 1)
        wall = at_x(wide(reverse(self.wall)), x + 3)
        return ([at_x(rom.vane[y] & keep, x) for y in range(71, 47, -1)] + [roof] * 24 + [wall] * 24)
