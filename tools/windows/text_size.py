"""Preferences > Appearance > UI Text Size in BAE's real window (Windows).

    python tools/windows/text_size.py path/to/bae.exe out_folder [project.aep, not used]

At several scales of the display: the tools are as large as the scale times the text size says, and a
click lands where it is made. Then the size is changed in Preferences as a person does it: the window
follows at once, Cancel takes it back, OK keeps it. Then a window of 1280 x 720 with the largest size: OK
and Cancel of Preferences and of Composition Settings are inside it. Last what is not BAE's own drawing or
floats over it: an extension's page, a script's window, a panel taken out of the dock. Changes the scale of
this computer's display and puts it back; takes the keyboard and the pointer: only for a computer nobody uses.
"""

import ctypes as C
import json
import os
import shutil
import sys
import time
import winreg
from ctypes import wintypes as W

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from bae_window import U, Bae, Results, click, until  # noqa: E402
from change_scale import scale  # noqa: E402
from press_keys import Panels, press  # noqa: E402
from use_mouse import Mouse  # noqa: E402

SIZES = {"small": 0.9, "standard": 1.0, "large": 1.25, "extra_large": 1.5}
NAMES = {"small": "Small (90%)", "standard": "Standard (100%)", "large": "Large (125%)",
         "extra_large": "Extra Large (150%)"}
# A tool's button in the toolbar, in points at the standard size.
TOOL = 24
# An extension: a red square of 100 pixels, which a click turns green.
MANIFEST = """<ExtensionManifest ExtensionBundleId="bae.sizes" ExtensionBundleVersion="1.0">
  <ExtensionList><Extension Id="bae.sizes.panel"/></ExtensionList>
  <ExecutionEnvironment><HostList><Host Name="AEFT" Version="[18.0,99.9]"/></HostList></ExecutionEnvironment>
  <DispatchInfoList><Extension Id="bae.sizes.panel"><DispatchInfo>
    <Resources><MainPath>./index.html</MainPath></Resources>
    <UI><Type>Panel</Type><Menu>Sizes</Menu></UI>
  </DispatchInfo></Extension></DispatchInfoList>
</ExtensionManifest>"""
PAGE = """<body style="margin:0;background:#000"><div style="position:absolute;left:20px;top:20px;width:100px;height:100px;
background:#f00" onmousedown="this.style.background='#0f0'"></div></body>"""
RED, GREEN = (255, 0, 0), (0, 255, 0)
# A script with a window, in the menu File > Scripts (one an agent runs shows none).
PALETTE = """var w = new Window("palette", "Script sizes"); var b = w.add("button", [0, 0, 100, 30], "Press it");
b.onClick = function () { app.project.items.addFolder("pressed"); }; w.show();"""
PRESSED = """var n = 0; for (var i = 1; i <= app.project.numItems; i++) n += app.project.item(i).name == "pressed"; "pressed " + n;"""
SCENE = 'var c = app.project.items.addComp("Sizes", 640, 360, 1, 5, 30); c.openInViewer(); c.name;'


def screen():
    """What all the screens show, and where its corner is."""
    from PIL import ImageGrab

    return ImageGrab.grab(all_screens=True).convert("RGB"), U.GetSystemMetrics(76), U.GetSystemMetrics(77)


class Sizes:
    def __init__(self, bae, results):
        self.bae, self.results = bae, results
        self.panels = Panels(bae.window)

    def find(self, name, seconds=60, last=False):
        """Where the thing called `name` is; the lowest of several with `last`."""
        def there():
            found = [r for r in self.panels.read() if r[0] == name and r[3] > r[1]]
            return sorted(found, key=lambda r: r[2])[-1 if last else 0][1:] if found else None

        return until(there, seconds, name)

    def press(self, name, last=False):
        r = self.find(name, last=last)
        if r:
            click((r[0] + r[2]) / 2, (r[1] + r[3]) / 2)
        return r

    def tool(self, wanted, seconds=60):
        """How wide the Hand tool's button is, once it is as wide as `wanted` says (or what it is then)."""
        width = lambda: (lambda r: r and r[2] - r[0])(self.find("Hand Tool", 10))
        near = lambda: (lambda w: w and abs(w - wanted) <= 1.01 and w)(width())
        return until(near, seconds, None) or width()

    def blue(self, r):
        """Whether the tool in `r` is the current one: its button is blue."""
        picture, left, top = screen()
        red, green, blue = picture.getpixel((int(r[0] + 4) - left, int((r[1] + r[3]) / 2) - top))
        return blue > 150 and red < 110

    def look(self, per_cent, size):
        """The tools' size at this scale and text size, and whether a click lands on them."""
        wanted = TOOL * per_cent / 100 * SIZES[size]
        width = self.tool(wanted)
        self.results.add(bool(width) and abs(width - wanted) <= 1.01,
                         f"{per_cent} %, {size}: a tool is {width} pixels wide, {wanted:.1f} wanted")
        for tool in ("Hand Tool", "Selection Tool"):
            r = self.press(tool)
            hit = r and until(lambda: self.blue(r), 30, None)
            self.results.add(bool(hit), f"{per_cent} %, {size}: a click on the {tool} takes it")
        self.bae.shot(f"{per_cent}_{size}")

    def preferences(self, page="Appearance"):
        press("Ctrl+Alt+;")
        self.press(page, last=False)

    def choose(self, before, size):
        self.press(NAMES[before])
        self.press(NAMES[size], last=True)

    def inside(self, what):
        """Whether OK and Cancel of the open dialog are in the window."""
        r, corner = W.RECT(), W.POINT(0, 0)
        U.GetClientRect(W.HWND(self.bae.window), C.byref(r))
        U.ClientToScreen(W.HWND(self.bae.window), C.byref(corner))
        for name in ("OK", "Cancel"):
            at = self.find(name)
            good = at and corner.x <= at[0] and corner.y <= at[1] and at[2] <= corner.x + r.right and at[3] <= corner.y + r.bottom
            self.results.add(bool(good), f"{what}: {name} is at {at}, the window {r.right} x {r.bottom} from {corner.x}, {corner.y}")

    def kept(self):
        with open(os.path.join(self.bae.home, "config", "preferences.json"), encoding="utf-8") as file:
            return json.load(file)["data"].get("appearance.ui_text_size")


def square(color):
    """The square of `color` on the screen: left, top, width and height; None without one."""
    picture, corner_x, corner_y = screen()
    near = lambda p: all(abs(a - b) <= 12 for a, b in zip(p, color))
    pixels, (wide, high) = picture.load(), picture.size
    for y in range(0, high, 10):
        for x in range(0, wide, 10):
            if not near(pixels[x, y]):
                continue
            left, right, top, bottom = x, x, y, y
            while left > 0 and near(pixels[left - 1, y]):
                left -= 1
            while right < wide - 1 and near(pixels[right + 1, y]):
                right += 1
            while top > 0 and near(pixels[x, top - 1]):
                top -= 1
            while bottom < high - 1 and near(pixels[x, bottom + 1]):
                bottom += 1
            if right - left > 40 and bottom - top > 40:
                return corner_x + left, corner_y + top, right - left + 1, bottom - top + 1
    return None


def install(home):
    """The extension and the script, where a BAE with a folder of its own looks for them."""
    folder = os.path.join(home, "data", "CEP", "extensions", "bae.sizes")
    os.makedirs(os.path.join(folder, "CSXS"))
    for name, text in (("CSXS/manifest.xml", MANIFEST), ("index.html", PAGE)):
        with open(os.path.join(folder, name), "w", encoding="utf-8") as file:
            file.write(text)
    scripts = os.path.join(home, "data", "Scripts")
    os.makedirs(scripts, exist_ok=True)
    with open(os.path.join(scripts, "Sizes.jsx"), "w", encoding="utf-8") as file:
        file.write(PALETTE)
    # Unsigned ones load too.
    for version in range(9, 14):
        with winreg.CreateKey(winreg.HKEY_CURRENT_USER, rf"Software\Adobe\CSXS.{version}") as key:
            winreg.SetValueEx(key, "PlayerDebugMode", 0, winreg.REG_SZ, "1")


def guests(exe, out, results):
    """A page, a script's window and a floating panel at 125 % with large text."""
    scale(125)
    time.sleep(3)
    home = os.path.join(out, "home")
    shutil.rmtree(home, ignore_errors=True)
    os.makedirs(os.path.join(home, "config"))
    install(home)
    bae = Bae(exe, out, {"appearance.language": "en", "appearance.ui_text_size": "large",
                         "startup_repair.enable_home_screen": False}, home=home)
    until(bae.endpoint, 60, "endpoint")
    bae.prepared()
    bae.front()
    desk, mouse, wanted = Sizes(bae, results), Mouse(bae, ""), 100 * 1.25 * SIZES["large"]
    mouse.menu("Window", "Extensions", "Sizes")
    at = until(lambda: square(RED), 60, None)
    results.add(bool(at) and abs(at[2] - wanted) <= 2 and abs(at[3] - wanted) <= 2,
                f"an extension's square of 100 is at {at}, {wanted} wanted")
    if at:
        click(at[0] + at[2] - 12, at[1] + at[3] - 12)
        results.add(bool(until(lambda: square(GREEN), 30, None)), "a click in its corner is the page's")
    bae.shot("extension")

    mouse.menu("File", "Scripts", "Sizes.jsx")
    r = desk.find("Press it")
    if r:
        results.add(abs(r[2] - r[0] - wanted) <= 2, f"a script's button of 100 is {r[2] - r[0]} pixels wide, {wanted} wanted")
        click((r[0] + r[2]) / 2, (r[1] + r[3]) / 2)
        pressed = until(lambda: "pressed 1" in bae.tool("script_run", source=PRESSED), 20, None)
        results.add(bool(pressed), "a click on it runs its script")
    else:
        results.add(False, "a script's window opens")
    bae.shot("script")

    mouse.menu("Window", "Info")
    time.sleep(3)
    mouse.hand.click(mouse.middle("^Info · Panel Menu$"))
    mouse.settle()
    mouse.hand.click(mouse.middle("^Undock Panel$"))
    time.sleep(5)
    bae.shot("floating")
    # Another size with it open: it stays where it is in the window.
    desk.preferences()
    desk.choose("large", "extra_large")
    desk.press("OK")
    width = desk.tool(TOOL * 1.25 * 1.5)
    results.add(bool(width) and abs(width - 45) <= 1.01, f"with a floating panel: a tool is {width} pixels wide, 45 wanted")
    bae.shot("floating_extra_large")
    bae.process.kill()
    bae.process.wait()


def main():
    exe, out = os.path.abspath(sys.argv[1]), sys.argv[2]
    os.makedirs(out, exist_ok=True)
    before, results = scale(), Results()
    print("scale before:", before, flush=True)
    bae = None
    try:
        scale(125)
        time.sleep(3)
        bae = Bae(exe, out, {"appearance.language": "en", "appearance.ui_text_size": "large",
                             "startup_repair.enable_home_screen": False})
        until(bae.endpoint, 60, "endpoint")
        bae.prepared()
        bae.front()
        desk = Sizes(bae, results)
        for per_cent in (125, 150, 100):
            scale(per_cent)
            dpi = lambda: U.GetDpiForWindow(W.HWND(bae.window)) == per_cent * 96 // 100
            until(dpi, 30, f"window at {per_cent} %")
            time.sleep(4)
            bae.front()
            desk.look(per_cent, "large")

        # In Preferences: at once, back with Cancel, kept with OK.
        desk.preferences()
        desk.choose("large", "extra_large")
        width = desk.tool(TOOL * 1.5)
        results.add(width is not None and abs(width - 36) <= 1.01, f"chosen in Preferences: a tool is {width} pixels wide at once, 36 wanted")
        bae.shot("chosen")
        desk.inside("Preferences, Extra Large")
        desk.press("Cancel")
        width = desk.tool(TOOL * 1.25)
        results.add(width is not None and abs(width - 30) <= 1.01, f"Cancel: {width} pixels again, 30 wanted")
        results.add(desk.kept() == "large", f"after Cancel the file says {desk.kept()}")
        desk.preferences()
        desk.choose("large", "extra_large")
        desk.press("OK")
        results.add(bool(until(lambda: desk.kept() == "extra_large", 20, None)), f"after OK the file says {desk.kept()}")
        desk.look(100, "extra_large")

        # A small window.
        U.ShowWindow(W.HWND(bae.window), 9)
        U.SetWindowPos(W.HWND(bae.window), None, 60, 40, 1296, 760, 0x0004)
        time.sleep(4)
        desk.preferences()
        desk.inside("Preferences in a small window")
        bae.shot("small_preferences")
        desk.press("Cancel")
        print("comp:", bae.tool("script_run", source=SCENE)[:200])
        time.sleep(4)
        press("Ctrl+K")
        desk.inside("Composition Settings in a small window")
        bae.shot("small_composition_settings")
        desk.press("Cancel")
        # And back to what it was, which has to work in any window.
        desk.preferences()
        desk.choose("extra_large", "standard")
        desk.press("OK")
        width = desk.tool(TOOL)
        results.add(width == TOOL, f"back to Standard: a tool is {width} pixels wide, {TOOL} wanted")
        bae.shot("standard_again")
        bae.process.kill()
        bae.process.wait()
        guests(exe, os.path.join(out, "guests"), results)
    finally:
        scale(before)
    results.end(bae)


if __name__ == "__main__":
    main()
