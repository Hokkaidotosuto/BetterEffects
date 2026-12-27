"""File > Import from After Effects in the real window: what comes over, and that Put Back leaves nothing (Windows).

    python tools/windows/import_from_ae.py path/to/bae.exe out_folder project.aep

Makes the settings of an After Effects 2026 in %APPDATA%, written as AE 26.2.1 writes them; on a computer
that has some of its own it does nothing. The line on the welcome page opens the window, a workspace and
the panel of a script are imported, the panels stand where they stood in AE, then everything is put back:
BAE's settings are to the letter what they were, AE's files as well. With BAE_LANG=zh-CN the same in
Chinese. See bae_window.py: only for a computer nobody uses.
"""

import glob
import json
import os
import re
import shutil
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from bae_window import ENTER, ESC, HOME_NEW_PROJECT, NEW_COMP, OPEN_FIRST_COMP, Results, click, press, start, until  # noqa: E402
from use_mouse import Mouse  # noqa: E402

HERE = os.path.dirname(os.path.abspath(__file__))
CHINESE = os.environ.get("BAE_LANG", "").startswith("zh")
AE = os.path.join(os.environ.get("APPDATA", ""), "Adobe", "After Effects")
NAME = "After Effects 2026 (26.2)"
WORKSPACE, OTHER = ("剪辑台", "调色") if CHINESE else ("Cutting", "Grading")
SCRIPT = "My Panel"
# The user's key for Composition Settings.
KEY, VK_KEY = "F5", 0x74


TABLES = []


def said(text):
    """What BAE says for `text` in the language the test runs in."""
    if not CHINESE:
        return text
    if not TABLES:
        for part in ("apps/bae/src", "crates/*/src"):
            for file in sorted(glob.glob(os.path.join(HERE, "..", "..", part, "**", "*.rs"), recursive=True)):
                with open(file, encoding="utf-8") as source:
                    TABLES.append(source.read())
    pair = re.compile(r'\(\s*"' + re.escape(text) + r'",\s*"([^"]*[^\x00-\x7f][^"]*)",?\s*\)')
    return next((found[1] for found in map(pair.search, TABLES) if found), text)


# How AE writes a workspace.
def things(**pairs):
    pair = "<prop.pair>\n<key>{}</key>\n{}\n</prop.pair>\n".format
    return "<prop.list>\n" + "".join(pair(k.replace("__", "-"), v) for k, v in pairs.items()) + "</prop.list>"


def array(kind, values):
    one = "<{0}/>\n" if kind == "bool" else f"<{kind}>{{0}}</{kind}>\n"
    return f"<array>\n<array.type><{kind}/></array.type>\n" + "".join(map(one.format, values)) + "</array>"


def split(side_by_side, share, first, second=None):
    parts = {"Orient": f"<{str(side_by_side).lower()}/>", "Place": f"<float>{share}</float>", "Sub1": first,
             "Sub1Vis": "<true/>", **({"Sub2": second} if second else {}), "Sub2Vis": "<true/>" if second else "<false/>"}
    return things(Splitter=things(**parts))


def group(*panels, front=0, flags=4, opened=()):
    whole = "<int type='signed' size='32'>{}</int>".format
    return things(Frame=things(CurrTab=whole(front), StackedViewFlags=whole(flags), StackedViewOpen=array("bool", opened),
                               TabIDs=array("string", panels), Vis="<true/>"))


def workspace(name):
    """The timeline under 60 % of the height, a stack in the last fifth of the width, the script's panel with
    the project, and an extension BAE does not have."""
    left = split(False, 0.55, group("AE Project", "AE Effect Controls"),
                 group(f"Adobe Scripting-{SCRIPT}.jsx", "AE CEP Extension-com.example.library"))
    top = split(True, 0.3, left, group("AE Composition", "AE Layer"))
    main = split(False, 0.6, top, group("AE Timeline"))
    stack = group("AEGP_Info", "AEGP_CharacterPalette", "AEGP_Align", front=1, flags=5, opened=("false", "true", "true"))
    window = things(SzPos=array("float", (0, 30, 1000, 500)))
    area = split(False, 0.5, split(True, 0.8, main, stack)).removeprefix("<prop.list>\n")
    window = window.removesuffix("</prop.list>") + area
    whole = things(DVA_Wrkspce="<float>1.2</float>", TopLevelFrame__0=window, UserName=f"<ustring>{name}</ustring>")
    return f"<?xml version='1.0'?>\n<prop.map version='4'>\n{whole}\n</prop.map>\n"


def written(text):
    """A text as AE's preferences have it: plain, or as hexadecimal digits where it is not ASCII."""
    return f'"{text}"' if text.isascii() else text.encode().hex().upper()


def put(name, text):
    os.makedirs(os.path.dirname(os.path.join(AE, "26.2", name)), exist_ok=True)
    with open(os.path.join(AE, "26.2", name), "wb") as file:
        file.write(text.encode())


def settings(out, project):
    """The settings of an AE that somebody has worked with."""
    main = '["Workspace Preference Section 4"]\r\t"Current Workspace3" = ' + written(WORKSPACE) + "\r"
    # Tool tips are off and the grid is red; the time between two auto-saves is as AE comes.
    general = '["Auto Save"]\r\t"Auto Save Interval" = "20"\r["Main Pref Section v2"]\r'
    general += '\t"Pref_TOOL_TIPS" = 00\r\t"Pref_GRID_COLOR" = "0xffff0000"\r\t"Enable Gradients" = 01\r'
    put("Adobe After Effects 26.2 Prefs-indep-general.txt", general)
    # A template the user made: "Review", half resolution. And the project opened last.
    head, record = bytearray(52), bytearray(2182)
    head[11], head[18], head[19] = 1, 0x08, 0x86
    record[70:76] = b"Review"
    record[39], record[41], record[2129] = 2, 2, 1
    put("Adobe After Effects 26.2 Prefs-indep-render.txt",
        '["Render Settings Preference Section v70 "]\r\t"Render Settings List" = ' + (head + record).hex().upper() + "\r")
    main += '["Most Recently Used (MRU) Search v2"]\r\t"MRU Project Path ID # 0, File Path" = ' + project.encode().hex().upper() + "\r"
    # AE's own shortcuts, and the user's: Composition Settings has another key, a command BAE does not have as well.
    table = '["CEggApp"]\r\t"ToggleTransmit" = "({})"\r["CSwitchboard"]\r\t"CompSettings" = "({})"\r'.format
    put("aeks/After Effects Default.txt", table("PadSlash", "Ctrl+K"))
    put("aeks/My Keys.txt", table("F6", KEY))
    main += '["General Section"]\r\t"Shortcut File Location" = "My Keys.txt"\r'
    for n, name in enumerate((WORKSPACE, OTHER)):
        put(f"ModifiedWorkspaces/UserWorkspace_{n}.xml", workspace(name))
    put("Adobe After Effects 26.2 Prefs.txt", "# Text File Version 1.1\r# After Effects Preferences\r\r" + main)


def files(folder, kind=""):
    kind = kind or (".json", ".txt") if "home" in folder else kind
    found = [f for f in glob.glob(os.path.join(folder, "**", "*"), recursive=True) if os.path.isfile(f)]
    return {os.path.relpath(f, folder): open(f, "rb").read() for f in sorted(found) if f.endswith(kind)}


class Person:
    def __init__(self, bae):
        self.bae, self.mouse = bae, Mouse(bae, "")

    def sees(self, text, seconds=20):
        """Whether something on the window says `text`."""
        found = until(lambda: [n[0] for n in self.mouse.panels.read() if text in n[0]], seconds, None)
        if not found:
            print(f"nothing says “{text}”:", [n[0][:80] for n in self.mouse.panels.read()], flush=True)
            self.bae.shot("nothing_says")
        return found

    def click(self, text):
        self.mouse.hand.click(self.mouse.middle(f"^{re.escape(said(text))}$"))
        self.mouse.settle()

    def shot(self, name):
        # (A screen reader is told of a window before a machine without a graphics card has drawn it.)
        time.sleep(3)
        self.mouse.settle()
        self.bae.shot(name)

    def open(self):
        # (In Chinese the letter to press is in its name.)
        self.mouse.menu(said("File") + r"(\(.\))?", said("Import from After Effects"))
        return self.sees(said("Choose Folder..."))

    def tabs(self):
        """Where the panels in front are: the places of their menus, just after their names."""
        ends = said("Panel Menu")
        found = [n for n in self.mouse.panels.read() if n[0].endswith(ends)]
        return {n[0].removesuffix(ends).strip(" ,，"): ((n[1] + n[3]) / 2, (n[2] + n[4]) / 2) for n in found}

    def dialog_of_key(self):
        """Whether the user's key opens the settings of the comp; closes them."""
        press(VK_KEY)
        opened = self.sees(said("Composition Settings"), 8)
        self.shot("after_the_key")
        press(ESC)
        time.sleep(1)
        return bool(opened)

    def kept(self):
        """BAE's settings as it has written them, once it has: not where its windows are, nor what it did."""
        time.sleep(3)
        kept = {}
        # (Only these: BAE holds some of its other files.)
        for name, text in files(self.bae.home, ".json").items():
            if name.startswith(("config", "state", "data")) and "endpoint" not in name:
                try:
                    kept[name] = json.loads(text)
                except ValueError:
                    kept[name] = text
        return kept


def different(before, after):
    return [name for name in sorted({*before, *after}) if before.get(name) != after.get(name)]


def main():
    exe, out = os.path.abspath(sys.argv[1]), os.path.abspath(sys.argv[2])
    results = Results()
    if os.path.exists(AE):
        sys.exit("RESULT --   there is an After Effects on this computer: nothing was done")
    # The script itself is one BAE finds: beside bae.exe, as on a computer without AE.
    panel = os.path.join(os.path.dirname(exe), "Scripts", "ScriptUI Panels", f"{SCRIPT}.jsx")
    os.makedirs(os.path.dirname(panel), exist_ok=True)
    with open(panel, "w") as file:
        file.write("var w = this; w.add('statictext', undefined, 'The panel is open'); w.layout.layout(true);")
    settings(out, os.path.abspath(sys.argv[3]))
    try:
        run(exe, out, results)
    finally:
        shutil.rmtree(AE, ignore_errors=True)
        os.remove(panel)
    sys.exit(1 if results.failed else 0)


def run(exe, out, results):
    bae = start(exe, out)
    try:
        imports(Person(bae), results)
    except Exception:
        bae.shot("stopped_here")
        raise
    finally:
        bae.process.kill()
        bae.process.wait(30)


def imports(me, results):
    from bae_window import CTRL
    bae = me.bae
    click(*bae.at_points(HOME_NEW_PROJECT))
    until(lambda: len(me.tabs()) > 3, 60, "panels")
    bae.prepared()
    print("comp:", bae.tool("script_run", source=NEW_COMP)[:200], bae.tool("script_run", source=OPEN_FIRST_COMP)[:200], flush=True)

    def press_and_see(name, *keys):
        me.mouse.settle()
        press(*keys)
        time.sleep(5)
        names = [n[0] for n in me.mouse.panels.read()]
        there = "Preset:" in " ".join(names) or "Pixel Aspect Ratio" in " ".join(names) or "Composition Settings" in " ".join(names)
        me.bae.shot(name)
        results.add(there, f"{name}: {[n for n in names if n in ('OK', 'Cancel')]}")
        press(ESC)
        time.sleep(1.5)

    def keymaps():
        for name, text in files(bae.home).items():
            if name.endswith("workspaces.json"):
                data = json.loads(text)["data"]
                print("keymaps:", json.dumps(data.get("keymaps"))[:900], json.dumps(data.get("shortcut_presets")), "active", data.get("active"), flush=True)
            elif name.endswith(".txt") and "log" not in name:
                print(name, text[:300], flush=True)

    press_and_see("before Ctrl+K", CTRL, ord("K"))
    press_and_see("before F5", VK_KEY)
    me.open()
    me.click("Import")
    me.sees(said("Done"))
    me.click("Done")
    time.sleep(3)
    keymaps()
    press_and_see("imported F5", VK_KEY)
    press_and_see("imported Ctrl+K", CTRL, ord("K"))
    click(*me.mouse.middle("^Composition New$") if me.mouse.rects("^Composition New$") else (620, 98))
    press_and_see("clicked the comp, F5", VK_KEY)
    me.mouse.menu("Composition")
    me.shot("menu")
    press(ESC)
    press(ESC)
    me.open()
    me.click("Put Back")
    press(ENTER)
    time.sleep(1)
    for kind in ("Preferences", "Workspaces", "Where Script Panels Are", "Render Templates"):
        me.mouse.hand.click(me.mouse.middle("^" + re.escape(said("Import: {name}").replace("{name}", said(kind))) + "$"))
    me.shot("only the shortcuts")
    me.click("Import")
    me.sees(said("Done"))
    me.click("Done")
    time.sleep(3)
    keymaps()
    press_and_see("only shortcuts, F5", VK_KEY)
    me.open()
    me.click("Put Back")
    press(ENTER)
    time.sleep(1)
    press(ESC)
    time.sleep(1)

    # Put Back asks where a workspace was changed after the import.
    asks = "Put Back deletes the"
    me.open()
    me.click("Import")
    me.sees(said("Done"))
    me.click("Done")
    me.mouse.settle()
    close = [n for n in me.mouse.panels.read() if n[0].startswith(SCRIPT) and "Close" in n[0]]
    print("to close:", close, [n[0] for n in me.mouse.panels.read() if "Close" in n[0]], flush=True)
    if close:
        me.mouse.hand.click(((close[0][1] + close[0][3]) / 2, (close[0][2] + close[0][4]) / 2))
    else:
        click(*me.mouse.middle(f"^{SCRIPT}$"))
        press(CTRL, ord("W"))
    time.sleep(2)
    gone = not [n for n in me.mouse.panels.read() if n[0] == "The panel is open"]
    results.add(gone, "ASK: the script's panel is closed after the import")
    me.shot("changed")
    me.open()
    me.click("Put Back")
    time.sleep(2)
    said_so = [n[0] for n in me.mouse.panels.read() if asks in n[0]]
    me.shot("asked")
    results.add(bool(said_so), f"ASK: Put Back asks first: {said_so}")
    press(ESC)
    time.sleep(2)
    me.shot("not put back")
    still = bool(me.mouse.rects("^Put Back$"))
    results.add(still, "ASK: Cancel leaves everything as it is")
    me.click("Put Back")
    time.sleep(2)
    press(ENTER)
    time.sleep(3)
    done = [n[0] for n in me.mouse.panels.read() if "as it was before the import" in n[0]]
    me.shot("put back after all")
    results.add(bool(done), f"ASK: Put Back in the question does it: {done}")


def looks_the_same(results, places, me):
    """The shares the workspace has in AE, of the part of the window that has panels."""
    def place(name):
        return next((at for tab, at in places.items() if tab.startswith(said(name))), None)

    project, timeline, stack = place("Project"), place("Timeline"), place("Character")
    if not (project and timeline and stack):
        results.add(False, f"panels of the workspace are not there: {places}")
        return
    from bae_window import U

    # (The project's tab begins the panels' part, a bar of the system ends the screen.)
    height = U.GetSystemMetrics(1) - 48 - project[1]
    share = (timeline[1] - project[1]) / height
    results.add(abs(share - 0.6) < 0.04, f"the timeline begins at {share:.2f} of the height, in After Effects at 0.60")
    share = min(r[0] for r in me.mouse.rects(f"^{said('Character')}")) / U.GetSystemMetrics(0)
    results.add(abs(share - 0.8) < 0.02, f"the stack begins at {share:.2f} of the width, in After Effects at 0.80")


if __name__ == "__main__":
    main()
