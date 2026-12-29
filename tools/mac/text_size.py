"""Preferences > Appearance > UI Text Size in BAE's real windows on a Mac: an extension's page and panels in windows of their own.

    python3 tools/mac/text_size.py path/to/bae out_folder

Starts BAE at three of the sizes, with the panels in windows of their own (Window > Workspace > Undocked
Panels) and an extension's page open: a red square of 100 pixels, which has to be as much larger as the
interface is, on the screen, and to turn green when its corner is clicked. The windows are listed and
photographed at each size. Lets unsigned extensions load, opens windows and takes the pointer: only for a
computer nobody uses. Needs Pillow. Ends with 1 where something is not as it should be.
"""

import json
import os
import subprocess
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from update_itself import CLICK, script, until  # noqa: E402

SIZES = {"standard": 1.0, "large": 1.25, "extra_large": 1.5}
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
WINDOWS = """
ObjC.import("CoreGraphics");
const all = ObjC.deepUnwrap(ObjC.castRefToObject($.CGWindowListCopyWindowInfo(1, 0)));
JSON.stringify(all.filter(w => w.kCGWindowOwnerPID === %d).map(w =>
    [w.kCGWindowName || "", w.kCGWindowLayer, ...["X", "Y", "Width", "Height"].map(k => w.kCGWindowBounds[k])]));
"""
MENU = """
const bae = Application("System Events").processes.whose({unixId: %d})[0];
bae.frontmost = true; delay(0.5);
let at = bae.menuBars[0].menuBarItems.byName(%s);
for (const name of %s) { at = at.menus[0].menuItems.byName(name); }
at.click();
"""
FRAME = """
const bae = Application("System Events").processes.whose({unixId: %d})[0];
const large = bae.windows().sort((a, b) => b.size()[0] * b.size()[1] - a.size()[0] * a.size()[1])[0];
large.position = [%d, %d]; large.size = [%d, %d];
"""


def square(picture, color):
    """The square of `color` in the picture: left, top, width and height."""
    near = lambda p: abs(p[0] - color[0]) + abs(p[1] - color[1]) + abs(p[2] - color[2]) <= 130
    pixels, (wide, high) = picture.load(), picture.size
    for y in range(0, high, 10):
        for x in range(0, wide, 10):
            if near(pixels[x, y]):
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
                    return left, top, right - left + 1, bottom - top + 1
    return None


class Test:
    def __init__(self, exe, out):
        self.exe, self.out, self.failed, self.bae = exe, out, 0, None

    def add(self, good, text):
        self.failed += not good
        print("RESULT", "ok " if good else "BAD", text, flush=True)

    def start(self, size):
        home = os.path.join(self.out, "home_" + size)
        folder = os.path.join(home, "data", "CEP", "extensions", "bae.sizes")
        os.makedirs(os.path.join(home, "config"))
        os.makedirs(os.path.join(folder, "CSXS"))
        for name, text in (("CSXS/manifest.xml", MANIFEST), ("index.html", PAGE)):
            with open(os.path.join(folder, name), "w") as file:
                file.write(text)
        settings = {"appearance.language": "en", "appearance.ui_text_size": size, "startup_repair.enable_home_screen": False}
        with open(os.path.join(home, "config", "preferences.json"), "w") as file:
            json.dump({"kind": "bae-preferences", "version": 1, "data": settings}, file)
        with open(os.path.join(self.out, f"bae_{size}.txt"), "wb") as log:
            self.bae = subprocess.Popen([self.exe, "--log", "info"], stdout=log, stderr=log, env={**os.environ, "BAE_HOME": home})

    def windows(self):
        """BAE's windows, the front one first: `[name, layer, left, top, width, height]`."""
        return json.loads(script(WINDOWS % self.bae.pid))

    def menu(self, first, *more):
        script(MENU % (self.bae.pid, json.dumps(first), json.dumps(more)))
        time.sleep(3)

    def picture(self, name):
        """The screen as it is, and how many pixels a point has."""
        from PIL import Image

        path = os.path.join(self.out, name + ".png")
        subprocess.run(["screencapture", "-x", "-m", path], check=True)
        picture = Image.open(path).convert("RGB")
        wide = json.loads(script('ObjC.import("CoreGraphics"); $.CGDisplayBounds($.CGMainDisplayID()).size.width'))
        return picture, picture.width / wide

    def look(self, size):
        """The page's square at this size, a click in its corner, and the other windows."""
        def there(color):
            picture, points = self.picture(size)
            at = square(picture, color)
            return at and [v / points for v in at]

        wanted = 100 * SIZES[size]
        at = until(lambda: there(RED), 60, 3)
        good = bool(at) and abs(at[2] - wanted) <= 2 and abs(at[3] - wanted) <= 2
        self.add(good, f"{size}: an extension's square of 100 is at {at}, {wanted} wanted")
        if at:
            script(CLICK % (at[0] + at[2] - 10, at[1] + at[3] - 10))
            self.add(until(lambda: there(GREEN), 20, 2), f"{size}: a click in its corner is the page's")
        for name, layer, *place in self.windows():
            print("window", size, repr(name), "layer", layer, place, flush=True)


def main():
    exe, out = map(os.path.abspath, sys.argv[1:3])
    os.makedirs(out)
    for version in range(9, 14):
        subprocess.run(["defaults", "write", f"com.adobe.CSXS.{version}", "PlayerDebugMode", "1"], check=True)
    test = Test(exe, out)
    for size in SIZES:
        test.start(size)
        try:
            test.add(until(lambda: any(w[4] > 500 for w in test.windows()), 120), f"{size}: BAE has a window")
            time.sleep(20)
            script(FRAME % (test.bae.pid, 0, 25, 1500, 900))
            test.menu("Window", "Workspace", "Undocked Panels")
            test.menu("Window", "Extensions", "Sizes")
            test.look(size)
        except subprocess.CalledProcessError as error:
            test.add(False, f"{size}: {error.stderr.strip()[-300:]}")
            test.picture(size + "_stopped")
        test.bae.kill()
        test.bae.wait()
    print("RESULT failed:", test.failed)
    sys.exit(1 if test.failed else 0)


if __name__ == "__main__":
    main()
