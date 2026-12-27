"""Edit > Quick Apply in BAE's window, used with the keyboard alone (Windows).

    python tools/windows/quick_apply.py path/to/bae.exe out_folder project.aep

BAE in Chinese: Ctrl+Enter, some letters, Enter, and what became of the layers; the same with the
Chinese input method composing. See bae_window.py: only for a computer nobody uses. Prints a RESULT
line for each case and ends with 1 where one is not as it should be. Screenshots go to the folder.
"""

import os
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from bae_window import CTRL, ENTER, ESC, HOME_NEW_PROJECT, PLACES, Bae, Results, click, press, until, use_chinese  # noqa: E402
from press_keys import Panels  # noqa: E402

ALT, DOWN, SPACE, BACK = 0x12, 0x28, 0x20, 0x08
SCENE = """
var c = app.project.items.addComp("片头", 1920, 1080, 1, 8, 25);
var bg = c.layers.addSolid([0.05, 0.07, 0.12], "背景", 1920, 1080, 1);
function dot(name, x, y, size, colour) {
  var l = c.layers.addShape(); l.name = name;
  var g = l.property("Contents").addProperty("ADBE Vector Group").property("Contents");
  g.addProperty("ADBE Vector Shape - Ellipse").property("Size").setValue([size, size]);
  g.addProperty("ADBE Vector Graphic - Fill").property("Color").setValue(colour);
  l.property("Transform").property("Position").setValue([x, y]);
}
dot("圆 1", 620, 520, 420, [0.16, 0.45, 0.95]);
dot("圆 2", 1240, 600, 300, [0.98, 0.55, 0.2]);
var t = c.layers.addText("快速应用"); t.name = "标题";
c.openInViewer(); c.time = 1; "made";
"""
FIND = """var c = null; for (var i = 1; i <= app.project.numItems; i++) if (app.project.item(i).name == "片头") c = app.project.item(i);
"""
SELECT = FIND + """for (var i = 1; i <= c.numLayers; i++) c.layer(i).selected = %s; c.selectedLayers.length + "";"""
LOOK = FIND + """var o = [];
for (var i = 1; i <= c.numLayers; i++) { var l = c.layer(i), p = l.property("ADBE Effect Parade"), e = [];
  for (var k = 1; p && k <= p.numProperties; k++) e.push(p.property(k).matchName);
  o.push(l.name + "|" + (l.adjustmentLayer ? 1 : 0) + "|" + e.join(",")); }
"LAYERS[" + o.join(";") + "]";"""
BLUR, GLOW = "ADBE Gaussian Blur 2", "ADBE Glo2"
CIRCLES = "c.layer(i).name.indexOf('圆') == 0"


class Quick:
    def __init__(self, exe, out):
        self.bae = Bae(os.path.abspath(exe), out, {"appearance.language": "zh-CN"}, "info,bae_ui_motion=debug")
        until(self.bae.endpoint, 60, "endpoint")
        time.sleep(6)
        self.bae.front()
        click(*self.bae.at_points(HOME_NEW_PROJECT))
        time.sleep(6)
        print(self.bae.tool("script_run", source=SCENE)[:200])
        until(self.bae.comps, 60, "comp in the project")
        self.bae.prepared()
        self.panels = Panels(self.bae.window)
        self.focus()

    def focus(self):
        click(*self.bae.at(PLACES["the timeline"]))

    def script(self, source):
        return self.bae.tool("script_run", source=source)

    def select(self, which):
        got = self.script(SELECT % which)
        time.sleep(1)
        return got

    def layers(self):
        """`[name, whether it is an adjustment layer, its effects]` of each layer, from the top."""
        said = self.script(LOOK)
        rows = said.partition("LAYERS[")[2].partition("]")[0]
        if not rows:
            return [[said, 0, []]]
        rows = [row.split("|") for row in rows.split(";")]
        return [[name, int(adjustment), [e for e in effects.split(",") if e]] for name, adjustment, effects in rows]

    def shown(self):
        return [n[0] for n in self.panels.read()]

    def open(self):
        press(CTRL, ENTER)
        return bool(until(lambda: "快速应用" in self.shown(), 40, None))

    def closed(self):
        return bool(until(lambda: "快速应用" not in self.shown(), 40, None))

    def became(self, good, seconds=40):
        """The layers once they are as they should be, or after `seconds`."""
        until(lambda: good(self.layers()), seconds, None)
        return self.layers()


def letters(text):
    for c in text:
        press(ord(c.upper()))
        time.sleep(0.05)


def main():
    exe, out = sys.argv[1:3]
    results = Results()
    quick = Quick(exe, os.path.abspath(out))
    bae = quick.bae
    bae.shot("project")
    effects = lambda layers, name: next((e for n, _, e in layers if n == name), None)

    def used(name, selected, type_it, keys, good, tell=None):
        """Opens it with `selected` layers, types, presses `keys`: the layers have to become `good`,
        and one Ctrl+Z has to take that back."""
        quick.select(selected)
        before = quick.layers()
        if not quick.open():
            bae.shot(name + "_not_open")
            return results.add(False, f"{name} | Ctrl+Enter opened nothing")
        type_it()
        time.sleep(2)
        seen = quick.shown()
        bae.shot(name)
        press(*keys)
        after = quick.became(good)
        gone = quick.closed()
        bae.shot(name + "_after")
        press(CTRL, ord("Z"))
        back = quick.became(lambda now: now == before)
        fine = good(after) and gone and back == before and (tell is None or tell in seen)
        results.add(fine, f"{name} | layers: {after} | closed: {gone} | one undo takes it back: {back == before}")
        if back != before:
            quick.script("app.executeCommand(16);")

    both = lambda layers: all(effects(layers, n) == [BLUR] for n in ("圆 1", "圆 2")) and len(layers) == 4
    used("initials", CIRCLES, lambda: letters("gsmh"), (ENTER,), both, "高斯模糊")
    used("english", CIRCLES, lambda: letters("gaussian"), (ENTER,), both, "高斯模糊")
    top = lambda name, adjustment, effect, count: lambda layers: (
        len(layers) == count and any(n == name and a == adjustment and e == [effect] for n, a, e in layers))
    used("nothing_selected", "false", lambda: letters("fg"), (ENTER,), top("发光", 0, GLOW, 5), "发光")
    used("new_solid", CIRCLES, lambda: letters("gsmh"), (CTRL, ENTER), top("高斯模糊", 0, BLUR, 5))
    used("adjustment", CIRCLES, lambda: letters("gsmh"), (CTRL, ALT, ENTER), top("高斯模糊 调整", 1, BLUR, 5))

    # The list alone: what was used before is first, the keys go down, Esc changes nothing.
    quick.select(CIRCLES)
    before = quick.layers()
    results.add(quick.open(), "it opens with nothing typed")
    bae.shot("empty")
    for _ in range(3):
        press(DOWN)
    time.sleep(2)
    bae.shot("down")
    press(ESC)
    results.add(quick.closed() and quick.layers() == before, "Esc closes it and nothing changed")
    # A command: a dialog of BAE's comes.
    quick.open()
    letters("xjcs")
    time.sleep(2)
    bae.shot("command")
    press(ENTER)
    there = until(lambda: "纯色设置" in quick.shown(), 40, None)
    bae.shot("command_after")
    results.add(bool(there), "xjcs and Enter open the settings of a new solid")
    press(ESC)
    time.sleep(2)

    if use_chinese(bae.window):
        # Composing: the letters are looked for as they come; the first Enter is the input method's.
        def composed():
            letters("gsmh")
            time.sleep(2)
            bae.shot("ime_composing")
            press(ENTER)

        used("ime_letters", CIRCLES, composed, (ENTER,), both, "高斯模糊")

        def characters():
            letters("gaosimohu")
            time.sleep(1)
            press(SPACE)

        used("ime_characters", CIRCLES, characters, (ENTER,), both, "高斯模糊")
    else:
        results.skipped("Chinese input method | not on this computer")
    results.end(bae)


if __name__ == "__main__":
    main()
