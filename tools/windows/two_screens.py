"""BAE's window dragged onto a screen of another scale, and back (Windows).

    python tools/windows/two_screens.py path/to/bae.exe out_folder [project.aep, not used]

Needs a second screen to the right of the first. Where both have the same scale the second gets another
one, and its own back at the end. With large text (Preferences > Appearance > UI Text Size) and an extension's
page open: on each screen the tools are as large as its scale and the text size say, a click lands where it is
made, and the page is as much larger. Then another size is chosen on the second screen. Takes the keyboard and
the pointer: only for a computer nobody uses.
"""

import ctypes as C
import os
import shutil
import sys
import time
from ctypes import wintypes as W

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from bae_window import U, Bae, Results, click, until  # noqa: E402
from change_scale import scale  # noqa: E402
from text_size import GREEN, RED, SIZES, TOOL, Sizes, install, screen, square  # noqa: E402
from use_mouse import Mouse  # noqa: E402


class Monitor(C.Structure):
    _fields_ = [("size", W.DWORD), ("r", W.RECT), ("work", W.RECT), ("flags", W.DWORD), ("name", W.WCHAR * 32)]


def screens():
    """The screens from the left: `(name, left, top, right, bottom)`."""
    found = []

    def each(monitor, *_):
        at = Monitor(C.sizeof(Monitor))
        U.GetMonitorInfoW(W.HMONITOR(monitor), C.byref(at))
        found.append((at.name, at.r.left, at.r.top, at.r.right, at.r.bottom))
        return True

    U.EnumDisplayMonitors(None, None, C.WINFUNCTYPE(W.BOOL, W.HMONITOR, W.HDC, C.POINTER(W.RECT), W.LPARAM)(each), 0)
    return sorted(found, key=lambda at: at[1])


def place(window):
    r = W.RECT()
    U.GetWindowRect(W.HWND(window), C.byref(r))
    return r.left, r.top, r.right, r.bottom


def drag(start, end):
    """The title bar taken at `start` and let go at `end`, slowly, as over a table."""
    U.SetCursorPos(int(start[0]), int(start[1]))
    time.sleep(0.3)
    U.mouse_event(2, 0, 0, 0, 0)
    time.sleep(0.3)
    for i in range(1, 41):
        U.SetCursorPos(*(int(a + (b - a) * i / 40) for a, b in zip(start, end)))
        U.mouse_event(1, 0, 0, 0, 0)
        time.sleep(0.05)
    time.sleep(1)
    U.mouse_event(4, 0, 0, 0, 0)
    time.sleep(4)


class Window:
    def __init__(self, bae, results):
        self.bae, self.results, self.desk, self.shots = bae, results, Sizes(bae, results), 0

    def shot(self, name):
        picture, left, top = screen()
        a, b, c, d = place(self.bae.window)
        self.shots += 1
        there = picture.crop((max(a - left, 0), max(b - top, 0), min(c - left, picture.width), min(d - top, picture.height)))
        there.save(os.path.join(self.bae.out, f"{self.shots:02}_{name}.png"))

    def to(self, there, per_cent, size, color):
        """Drags the window to the screen `there` and looks at everything on it."""
        a, b, c, d = place(self.bae.window)
        before = U.GetDpiForWindow(W.HWND(self.bae.window))
        larger = per_cent * 96 / 100 / before
        # Its left edge comes to lie just inside the other screen. (Not at the top, where Windows would make
        # it as large as the screen.)
        part = 0.3 * (c - a)
        drag((a + part, b + 14 * before / 96), (there[1] + 12 + part * larger, there[2] + 90))
        dpi = U.GetDpiForWindow(W.HWND(self.bae.window))
        self.results.add(dpi == per_cent * 96 // 100, f"on the screen of {per_cent} % the window is at {dpi * 100 // 96} %")
        self.look(per_cent, size, color)

    def look(self, per_cent, size, color):
        self.desk.look(per_cent, size)
        wanted = 100 * per_cent / 100 * SIZES[size]
        at = until(lambda: (lambda r: r and abs(r[2] - wanted) <= 2 and r)(square(color)), 30, None) or square(color)
        self.results.add(bool(at) and abs(at[2] - wanted) <= 2 and abs(at[3] - wanted) <= 2,
                         f"{per_cent} %, {size}: an extension's square of 100 is at {at}, {wanted} wanted")
        self.shot(f"{per_cent}_{size}")


def main():
    exe, out = map(os.path.abspath, sys.argv[1:3])
    os.makedirs(out, exist_ok=True)
    results, there = Results(), screens()
    print("screens:", [(*at, scale(name=at[0])) for at in there], flush=True)
    if len(there) < 2:
        results.skipped("one screen: nothing to drag between")
        return
    first, second = there[:2]
    before = [scale(name=at[0]) for at in (first, second)]
    if before[0] == before[1]:
        scale(150 if before[0] != 150 else 100, second[0])
        time.sleep(5)
        first, second = screens()[:2]
    scales = [scale(name=at[0]) for at in (first, second)]
    bae = None
    try:
        home = os.path.join(out, "home")
        shutil.rmtree(home, ignore_errors=True)
        os.makedirs(os.path.join(home, "config"))
        install(home)
        bae = Bae(exe, out, {"appearance.language": "en", "appearance.ui_text_size": "large",
                             "startup_repair.enable_home_screen": False}, home=home)
        until(bae.endpoint, 60, "endpoint")
        bae.prepared()
        bae.front()
        window = Window(bae, results)
        Mouse(bae, "").menu("Window", "Extensions", "Sizes")
        until(lambda: square(RED), 60, "the extension's page")
        U.ShowWindow(W.HWND(bae.window), 9)
        U.SetWindowPos(W.HWND(bae.window), None, first[1] + 40, first[2] + 40, 1360 * scales[0] // 100, 860 * scales[0] // 100, 4)
        time.sleep(3)
        window.look(scales[0], "large", RED)

        window.to(second, scales[1], "large", RED)
        at = square(RED)
        if at:
            click(at[0] + at[2] - 12, at[1] + at[3] - 12)
            results.add(bool(until(lambda: square(GREEN), 30, None)), "a click in the page's corner is the page's")
        window.to(first, scales[0], "large", GREEN)

        window.to(second, scales[1], "large", GREEN)
        window.desk.preferences()
        window.desk.choose("large", "extra_large")
        window.desk.press("OK")
        window.look(scales[1], "extra_large", GREEN)
        window.to(first, scales[0], "extra_large", GREEN)
        results.end(bae)
    finally:
        if bae:
            bae.process.kill()
        if before[0] == before[1]:
            scale(before[1], second[0])


if __name__ == "__main__":
    main()
