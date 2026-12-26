"""Top-down direct client. Pass the same arguments as direct-client."""

import array
import json
import math
import os
import queue
import subprocess
import sys
import threading
import time
from collections import deque
from pathlib import Path

import pygame as pg

KEYS = {
    pg.K_UP: 1,
    pg.K_DOWN: 2,
    pg.K_LEFT: 4,
    pg.K_RIGHT: 8,
    pg.K_LSHIFT: 16,
    pg.K_LCTRL: 32,
    pg.K_z: 64,
    pg.K_SPACE: 128,
}
INK, ICE, MINT, GOLD = "#101921", "#edf6ff", "#6ff2cf", "#ffca6a"


def tone(freq):
    samples = array.array(
        "h",
        (int(4200 * math.sin(i * math.tau * freq / 44100) * (1 - i / 4400)) for i in range(4400)),
    )
    return pg.mixer.Sound(buffer=samples)


def xz(p):
    return pg.Vector2(p[0], p[2])


class View:
    def __init__(self, seat):
        self.seat = seat
        self.camera = max(0, seat - 1)
        self.screen = pg.display.set_mode((1100, 700), pg.RESIZABLE)
        pg.display.set_caption("OpenKart / Direct")
        self.fonts = {size: pg.font.Font(None, size) for size in (22, 31, 55)}
        self.tones = [tone(f) for f in (480, 720, 960)] if pg.mixer.get_init() else []
        self.lines, self.state, self.pose, self.result = [], None, None, None
        self.note = "Connecting"
        self.last = 0
        self.correction = 0
        self.boxes = []
        self.map_scale = 1
        self.map_origin = pg.Vector2()

    def message(self, name, value):
        if name == "course":
            self.lines = [[xz(p) for p in line] for line in value if len(line) >= 2]
            points = [p for line in self.lines for p in line]
            if points:
                self.map_origin = pg.Vector2(min(p.x for p in points), min(p.y for p in points))
                self.map_scale = 163 / max(1, max(max(p - self.map_origin) for p in points))
        elif name == "view":
            self.state = value
            self.pose = None
            self.last = time.monotonic()
        elif name == "pose":
            self.pose = [xz(p) for p in value]
        elif name == "correction":
            self.correction = value
        elif name in ("event", "gate", "result"):
            if name == "result":
                self.result = value
            if self.tones:
                self.tones[("event", "gate", "result").index(name)].play()

    def text(self, x, y, text, size=22, color=ICE):
        self.screen.blit(self.fonts[size].render(str(text), True, color), (x, y))

    def draw(self):
        screen = self.screen
        w, h = screen.get_size()
        screen.fill("#122c30")
        if not self.state:
            self.text(32, 32, self.note, 31)
            return
        s = self.state
        cars = [(xz(p) / 1000, xz(f) / 32767, out) for p, f, _, out in s["cars"]]
        if self.pose and self.seat:
            cars[self.seat - 1] = (*self.pose, cars[self.seat - 1][2])
        center, direction, _ = cars[self.camera]
        angle = -90 - direction.as_polar()[1]
        scale = max(3, min(w, h) / 85)

        def project(p):
            return (p - center).rotate(angle) * scale + pg.Vector2(w * 0.5, h * 0.64)

        paths = [[project(p) for p in line] for line in self.lines]
        for color, width in [("#b5d2cd", 18), ("#33414c", 17), ("#53626a", 0.22)]:
            for line in paths:
                pg.draw.lines(screen, color, False, line, max(1, round(width * scale)))
        items = (s.get("world") or {}).get("items")
        if items:
            for ready, box in zip(items["ready"], self.boxes):
                if ready <= s["end"]:
                    center_box = project(box)
                    pg.draw.circle(screen, GOLD, center_box, 11)
                    self.text(center_box.x - 4, center_box.y - 7, "?", 22, INK)
        for i, (pos, fwd, retired) in enumerate(cars):
            point = project(pos)
            if not screen.get_rect().inflate(50, 50).collidepoint(point):
                continue
            color = "#76808a" if retired else MINT if i + 1 == self.seat else GOLD
            axis = fwd.rotate(angle) * scale
            side = axis.rotate(90)
            for sign in (-1, 1):
                for end in (-1, 1):
                    pg.draw.circle(
                        screen, INK, point + side * sign * 0.94 + axis * end, max(2, scale * 0.45)
                    )
            pg.draw.polygon(
                screen,
                color,
                [
                    point + axis * a + side * b
                    for a, b in [(1.7, 0), (0.8, 1), (-1.4, 1), (-1.4, -1), (0.8, -1)]
                ],
            )
            pg.draw.line(
                screen,
                color,
                point - axis * 1.45 - side * 1.15,
                point - axis * 1.45 + side * 1.15,
                3,
            )
            pg.draw.circle(screen, INK, point, max(2, scale * 0.65))
            pg.draw.circle(screen, ICE, point, max(1, scale * 0.44))
            self.text(point.x - 7, point.y - 39, i + 1, 22, color)

        def mini(p):
            return (p - self.map_origin) * self.map_scale + pg.Vector2(w - 200, 130)

        pg.draw.rect(screen, INK, (w - 216, 98, 197, 218), border_radius=14)
        self.text(w - 199, 107, "COURSE", 22, MINT)
        for line in self.lines:
            pg.draw.lines(screen, "#6c8791", False, [mini(p) for p in line], 3)
        for i, (pos, _, out) in enumerate(cars):
            if not out:
                pg.draw.circle(screen, MINT if i + 1 == self.seat else GOLD, mini(pos), 5)
        pg.draw.rect(screen, INK, (0, 0, w, 80))
        self.text(23, 11, "OPENKART   /   DIRECT", 22, MINT)
        self.text(23, 38, f"CAR {self.seat}" if self.seat else f"WATCH   {self.camera + 1}", 31)
        info = s["state"]
        speed = math.sqrt(sum(v * v for v in info["velocity"])) * 3.6
        if self.seat:
            self.text(224, 13, f"{speed:.0f}", 55)
            self.text(320, 35, "KM/H", 22, MINT)
            self.text(427, 13, f"LAP   {info['lap']}", 31)
            pg.draw.rect(screen, "#374854", (427, 51, 146, 7))
            pg.draw.rect(screen, MINT, (427, 51, int(146 * min(1, max(0, info["gauge"]))), 7))
            items = (s.get("world") or {}).get("items")
            slot = items["cars"][self.seat - 1]["slot"] if items else None
            self.text(615, 27, slot or "EMPTY", 31, GOLD)
        self.text(w - 202, 14, f"STEP   {s['end']}")
        self.text(w - 202, 43, f"CORRECTION   {self.correction:.2f} m", 22, MINT)
        pg.draw.rect(screen, INK, (0, h - 41, w, 41))
        self.text(
            18,
            h - 30,
            "Arrows   Drive      Shift   Drift      Ctrl   Boost      Z   Instant      Space   Item      Tab   Camera      Esc   Exit",
        )
        if self.result:
            rows = self.result["ranked"]
            pg.draw.rect(
                screen, INK, (w // 2 - 170, 95, 340, 110 + len(cars) * 32), border_radius=12
            )
            self.text(w // 2 - 140, 112, "FINAL RESULTS", 31, MINT)
            for j, row in enumerate(rows):
                self.text(
                    w // 2 - 140,
                    160 + 32 * j,
                    f"{j + 1}      CAR {row['slot'] + 1}       {row['time_ms'] / 1000:.3f} s",
                    31,
                )
            self.text(w // 2 - 140, 168 + 32 * len(rows), f"DNF   {self.result['dnf']}", 22, GOLD)
        elif time.monotonic() - self.last > 0.5:
            self.text(26, 105, "Waiting for server", 31, GOLD)
        elif info["phase"] < 2:
            self.text(w // 2 - 40, 125, str(max(1, math.ceil((188 - s["end"]) * 0.016))), 55, GOLD)


def main(args):
    executable = os.getenv("OPENKART_DIRECT_CLIENT", "target/release/direct-client")
    seat = json.loads(Path(args[-2]).read_text())["seat"]
    args.insert(2 if args[0] == "--rules" else 0, "--drive")
    pg.mixer.pre_init(44100, -16, 1, 512)
    pg.init()
    view = View(seat)
    if args[0] == "--rules":
        rules = json.loads(Path(args[1]).read_text())
        view.boxes = [xz(p) for p in (rules.get("items") or {}).get("boxes", [])]
    child = subprocess.Popen(
        [executable, *args], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, bufsize=1
    )
    messages = queue.Queue(maxsize=256)

    def reader():
        try:
            for line in child.stdout:
                name, _, value = line.partition("=")
                if name in (
                    "course",
                    "view",
                    "pose",
                    "event",
                    "gate",
                    "result",
                    "correction",
                    "key",
                    "accepted",
                ):
                    messages.put((name, None if name == "gate" else json.loads(value)))
        except (OSError, ValueError) as error:
            messages.put(("error", error))
        finally:
            messages.put(("exit", child.wait()))

    threading.Thread(target=reader, daemon=True).start()
    clock = pg.time.Clock()
    mask = 0
    pending = deque()
    applied = []
    shown = []
    try:
        while True:
            for event in pg.event.get():
                if event.type == pg.QUIT or (event.type == pg.KEYDOWN and event.key == pg.K_ESCAPE):
                    return
                old = mask
                if event.type == pg.WINDOWFOCUSLOST:
                    mask = 0
                if event.type == pg.KEYDOWN:
                    mask |= KEYS.get(event.key, 0)
                    if event.key == pg.K_TAB and view.state:
                        view.camera = (view.camera + 1) % len(view.state["cars"])
                if event.type == pg.KEYUP:
                    mask &= ~KEYS.get(event.key, 0)
                if old != mask and seat and child.poll() is None:
                    pending.append(time.monotonic())
                    print(mask, file=child.stdin, flush=True)
            while not messages.empty():
                name, value = messages.get()
                if name == "error":
                    raise SystemExit(f"Client output error ({value})")
                if name == "exit":
                    if value or not view.result:
                        raise SystemExit(f"Client exited ({value}) before settlement")
                else:
                    if name == "key" and pending:
                        applied.append(pending.popleft())
                    if name == "pose" and applied:
                        shown.extend(applied)
                        applied.clear()
                    view.message(name, value)
            view.draw()
            pg.display.flip()
            if shown and view.pose:
                flipped = time.monotonic()
                for sent in shown:
                    print(f"key_to_flip_ms={(flipped - sent) * 1000:.2f}", flush=True)
                shown.clear()
            clock.tick(60)
    finally:
        if child.poll() is None:
            child.terminate()
            child.wait()
        pg.quit()


if __name__ == "__main__":
    main(sys.argv[1:])
