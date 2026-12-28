"""pi_compare.py <folder> [what]: the same effects drawn by two builds (<folder>/before, <folder>/after: bae.exe and
bae-aex-runner.exe), without a window: which pictures differ, and how long each took.

    list                 the match names of the effects there are, to effects.txt
    pictures <n> [part]  <n> of them chosen at random (of those with [part] in their name), a comp each, eight frames
    speed <name ...>     30 frames of 1920x1080 of these, three rounds, the two builds in turn
"""
import json, os, pathlib, random, re, shutil, subprocess, sys, threading, time

base = pathlib.Path(sys.argv[1]).resolve()
what, rest = (sys.argv[2:] or ["list"])[0], sys.argv[3:]
SCENE = r"""
var SAID = [];
function make(name, effect, w, h) {
    var c = app.project.items.addComp(name, w, h, 1, 3, 25);
    c.motionBlur = true;
    var back = c.layers.addSolid([0.1, 0.15, 0.3], "back", w, h, 1);
    var text = c.layers.addText("Abg 27");
    text.property("ADBE Transform Group").property("ADBE Position").setValueAtTime(0, [w * 0.1, h * 0.8]);
    text.property("ADBE Transform Group").property("ADBE Position").setValueAtTime(2, [w * 0.6, h * 0.5]);
    var l = c.layers.addSolid([0.9, 0.6, 0.2], "target", w, h, 1);
    try { l.property("ADBE Effect Parade").addProperty("ADBE Ramp"); } catch (e) {}
    var m = l.property("ADBE Mask Parade").addProperty("ADBE Mask Atom").property("ADBE Mask Shape");
    function box(x) { var s = new Shape(); s.vertices = [[x, h * 0.2], [x + w * 0.4, h * 0.1], [x + w * 0.5, h * 0.8], [x, h * 0.9]]; s.closed = true; return s; }
    m.setValueAtTime(0, box(w * 0.1)); m.setValueAtTime(2, box(w * 0.4));
    l.threeDLayer = true; l.motionBlur = true;
    var p = l.property("ADBE Transform Group").property("ADBE Position");
    p.setValueAtTime(0, [w * 0.4, h * 0.5, 0]); p.setValueAtTime(2, [w * 0.6, h * 0.45, 200]); p.expression = "value + [0, time * 30, 0]";
    var cam = c.layers.addCamera("camera", [w / 2, h / 2]);
    var cp = cam.property("ADBE Transform Group").property("ADBE Position");
    cp.setValueAtTime(0, [w / 2, h / 2, -w]); cp.setValueAtTime(2, [w * 0.7, h * 0.4, -w * 0.8]); cp.expression = "value + [time * 60, 0, 0]";
    var light = c.layers.addLight("light", [w / 2, h / 2]);
    var lp = light.property("ADBE Transform Group").property("ADBE Position");
    lp.setValueAtTime(0, [0, 0, -300]); lp.expression = "value + [time * 200, 0, 0]";
    if (effect) { try { l.property("ADBE Effect Parade").addProperty(effect); } catch (e) { SAID.push(name + " " + effect + ": " + e.message); return; } }
}
"""


def env(which):
    home = base / f"home-{which}"
    home.mkdir(exist_ok=True)
    return dict(os.environ, BAE_HOME=str(home), BAE_AEX_RUNNER=str(base / which / "bae-aex-runner.exe"), PYTHONUTF8="1")


def script(which, project, source, seconds=900):
    """What `source` gives in BAE, in a new project."""
    project.unlink(missing_ok=True)
    log = open(base / f"mcp-{which}.log", "w")
    p = subprocess.Popen([base / which / "bae.exe", "mcp", "--permission", "any-layer", "--create", str(project)], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=log, text=True, encoding="utf-8", env=env(which))
    late = threading.Timer(seconds, p.kill)
    late.daemon = True
    late.start()

    def call(n, method, params):
        p.stdin.write(json.dumps({"jsonrpc": "2.0", "method": method, "params": params, **({"id": n} if n else {})}) + "\n")
        p.stdin.flush()
        while n:
            line = p.stdout.readline()
            if not line:
                sys.exit("BAE ended: " + (base / f"mcp-{which}.log").read_text(errors="replace")[-2000:])
            a = json.loads(line)
            if a.get("id") == n:
                return a.get("result", a.get("error"))

    call(1, "initialize", {"protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": {"name": "compare", "version": "1"}})
    call(0, "notifications/initialized", {})
    said = call(2, "tools/call", {"name": "script_run", "arguments": {"source": source, "time_limit": seconds}})
    p.stdin.close()
    p.wait(120)
    return said["structuredContent"]["output"] if "structuredContent" in said else said


def render(which, project, comp, frames, folder):
    shutil.rmtree(folder, ignore_errors=True)
    folder.mkdir(parents=True)
    began = time.time()
    try:
        q = subprocess.run([base / which / "bae.exe", "render", str(project), "--comp", comp, "--frames", frames, "--format", "tiff", "-o", str(folder / "f_####.tif"), "--json"], capture_output=True, text=True, encoding="utf-8", errors="replace", env=env(which), timeout=240)
    except subprocess.TimeoutExpired:
        return None, "took more than 240 s"
    ms = (time.time() - began) * 1000
    (base / f"log-{which}.txt").write_text(q.stderr or "", encoding="utf-8")
    try:
        ms = json.loads(q.stdout.strip().splitlines()[-1]).get("total_ms", ms)
    except Exception:
        pass
    return ms, "" if q.returncode == 0 else q.stderr.strip()[-200:]


def trouble(which):
    """What the log of its last render says went wrong, without times and numbers of processes."""
    lines = (base / f"log-{which}.txt").read_text(encoding="utf-8", errors="replace").splitlines()
    lines = [re.sub(r"^\S*\d\d:\d\d\S*\s+|\(pid \d+\)|\b\d{4,}\b", "", l).strip()[:200] for l in lines if re.search(r"(?i)error|fail|refused|not provided|crash|no such|BAE has no", l)]
    return sorted(set(lines))


def differ(a, b):
    """The largest difference of a byte, and how many are other ones; `None`: the same."""
    worst = count = 0
    names = sorted(p.name for p in a.glob("*.tif"))
    if names != sorted(p.name for p in b.glob("*.tif")) or not names:
        return "not the same frames"
    for n in names:
        x, y = (a / n).read_bytes(), (b / n).read_bytes()
        if x == y:
            continue
        if len(x) != len(y):
            return "not as large"
        for i in range(0, len(x), 4096):
            if x[i : i + 4096] != y[i : i + 4096]:
                d = [abs(p - q) for p, q in zip(x[i : i + 4096], y[i : i + 4096])]
                worst, count = max(worst, max(d)), count + sum(v > 0 for v in d)
    return f"up to {worst}, {count} values" if count else None


def effects():
    file = base / "effects.txt"
    if not file.exists():
        said = script("after", base / "list.bae", "var o = []; for (var i = 0; i < app.effects.length; i++) o.push(app.effects[i].matchName + '\\t' + app.effects[i].category); o.join('\\n');")
        text = said.get("result") if isinstance(said, dict) else None
        if not isinstance(text, str):
            sys.exit(json.dumps(said)[:2000])
        file.write_text(text, encoding="utf-8")
    return [line.split("\t") for line in file.read_text(encoding="utf-8").splitlines() if line]


def main():
    if what == "list":
        import collections
        kinds = collections.Counter(c for _, c in effects())
        for c, n in kinds.most_common():
            print(n, c)
        return
    if what == "speed":
        project = base / "speed.bae"
        source = SCENE + "make('none', '', 1920, 1080);" + "".join(f"make({json.dumps(n)}, {json.dumps(n)}, 1920, 1080);" for n in rest) + "SAID.join('; ');"
        print(json.dumps(script("before", project, source), ensure_ascii=False)[:600])
        for name in ["none", *rest]:
            took = {"before": [], "after": []}
            for turn in range(3):
                for which in ("before", "after") if turn % 2 == 0 else ("after", "before"):
                    ms, bad = render(which, project, name, "10-39", base / "out" / which)
                    took[which].append(round(ms or 0))
                    if bad:
                        print(which, name, bad)
            print(f"{name}: before {sorted(took['before'])} ms, after {sorted(took['after'])} ms, pictures {differ(base / 'out/before', base / 'out/after') or 'the same'}", flush=True)
        return
    n, part = int(rest[0]), rest[1] if len(rest) > 1 else ""
    names = [m for m, c in effects() if not m.startswith("ADBE ") and part.lower() in f"{m} {c}".lower()]
    random.Random(27).shuffle(names)
    names = sorted(names[:n])
    if os.environ.get('PI_NAMES'): names = os.environ['PI_NAMES'].split('|')
    project = base / "pictures.bae"
    source = SCENE + "".join(f"make('c{i}', {json.dumps(m)}, 480, 270);" for i, m in enumerate(names)) + "SAID.join('; ');"
    print(json.dumps(script("before", project, source), ensure_ascii=False)[:1500], flush=True)
    same = 0
    for i, m in enumerate(names):
        (a, bad), (b, worse) = render("before", project, f"c{i}", "20-27", base / "out/before"), render("after", project, f"c{i}", "20-27", base / "out/after")
        d = differ(base / "out/before", base / "out/after")
        print(m, 'ms', round(a or 0), round(b or 0), [l[-140:] for l in (base / 'log-after.txt').read_text(encoding='utf-8', errors='replace').splitlines() if 'at other times' in l][:3], flush=True)
        was, now = trouble("before"), trouble("after")
        for line in [l for l in now if l not in was][:3]:
            print(f"{m}: NEW TROUBLE {line}", flush=True)
        for line in [l for l in was if l not in now][:3]:
            print(f"{m}: no longer: {line}", flush=True)
        if d is None and not bad and not worse:
            same += 1
            continue
        again = "" if bad else render("before", project, f"c{i}", "20-27", base / "out/again")[1] or differ(base / "out/before", base / "out/again")
        asked = [l for l in (base / "log-after.txt").read_text(encoding="utf-8", errors="replace").splitlines() if "at other times" in l][:2]
        print(f"{m}: {d or 'the same'}; before again: {again or 'the same'}; {bad} {worse} {asked}", flush=True)
    print(f"{same} of {len(names)} the same")


base_scene = """
function make(name, effect, w, h, how) {
    var c = app.project.items.addComp(name, w, h, 1, 3, 25);
    var back = c.layers.addSolid([0.1, 0.15, 0.3], "back", w, h, 1);
    var l = c.layers.addSolid([0.9, 0.6, 0.2], "target", w, h, 1);
    if (how.indexOf("text") >= 0) c.layers.addText("Abg").moveToEnd();
    if (how.indexOf("ramp") >= 0) l.property("ADBE Effect Parade").addProperty("ADBE Ramp");
    if (how.indexOf("mask") >= 0) { var s = new Shape(); s.vertices = [[20, 20], [200, 20], [200, 150], [20, 150]]; s.closed = true; l.property("ADBE Mask Parade").addProperty("ADBE Mask Atom").property("ADBE Mask Shape").setValue(s); }
    if (how.indexOf("3d") >= 0) l.threeDLayer = true;
    if (how.indexOf("blur") >= 0) { c.motionBlur = true; l.motionBlur = true; }
    if (how.indexOf("camera") >= 0) c.layers.addCamera("camera", [w / 2, h / 2]);
    if (how.indexOf("light") >= 0) c.layers.addLight("light", [w / 2, h / 2]);
    l.property("ADBE Effect Parade").addProperty(effect);
}
"""


# Whether S_ZapTo and S_ZapFrom with motion blur of their own live in After Effects on this computer: aerender starts one of
# its own beside whatever is open (no -reuse). Nothing is ended by force: one that does not come back is left and named.
AE = pathlib.Path(r"C:\Program Files\Adobe\Adobe After Effects 2026\Support Files\aerender.exe")
root = pathlib.Path(r"D:\AITEMP\baepi"); root.mkdir(exist_ok=True)
os.environ["TEMP"] = os.environ["TMP"] = str(root)
cases = [("S_ZapTo", 3, ""), ("S_ZapTo", 3, "blur"), ("S_ZapTo", 8, "blur"), ("S_ZapFrom", 3, "mask"), ("S_ZapFrom", 3, "mask blur"), ("S_ZapFrom", 8, "mask blur"), ("S_ZapTo", 8, "mask blur"), ("S_ZapFrom", 8, "blur"), ("S_ZapTo", 3, "mask")]
bae, aep = base / "ae.bae", base / "ae.aep"
if sys.argv[2] == "make":
    source = base_scene
    for k, (fx, n, how) in enumerate(cases):
        source += f"make('c{k}', '{fx}', 320, 180, '{how}'); for (var i = 1; i <= app.project.numItems; i++) if (app.project.item(i).name === 'c{k}') app.project.item(i).motionBlurSamplesPerFrame = {n};"
    aep.unlink(missing_ok=True)
    if "soft" in sys.argv: source += "app.project.gpuAccelType = GpuAccelType.SOFTWARE;"
    source += "var gpu = app.project.gpuAccelType;"
    source += "app.project.save(new File(" + json.dumps(str(aep).replace(chr(92), "/")) + ")); var said = []; for (var i = 1; i <= app.project.numItems; i++) { var c = app.project.item(i); if (c instanceof CompItem) { var e = c.layer('target').property('ADBE Effect Parade').property(1); said.push(c.name + ' ' + e.matchName + ' ' + c.motionBlurSamplesPerFrame + ' ' + c.motionBlur); } } gpu + ' ' + GpuAccelType.SOFTWARE + ' ' + GpuAccelType.CUDA + ': ' + said.join('; ');"
    print(str(script("after2", bae, source))[-700:], flush=True)
    print("aep", aep.exists() and aep.stat().st_size, "has the effect:", aep.exists() and aep.read_bytes().count(b"S_Zap"), flush=True)
    sys.exit()
def adobe():
    q = subprocess.run(["tasklist", "/fo", "csv", "/nh"], capture_output=True, text=True, errors="replace").stdout
    return {l.split('","')[1] for l in q.splitlines() if l.lower().startswith(('"afterfx', '"aerender', '"dynamiclink'))}
def look(film):
    raw = subprocess.run(["ffmpeg", "-v", "error", "-i", str(film), "-f", "rawvideo", "-pix_fmt", "rgb24", "-"], capture_output=True).stdout
    size = 320 * 180 * 3
    return [raw[i:i + size] for i in range(0, len(raw), size)]
for k in map(int, sys.argv[3:]):
    fx, n, how = cases[k]
    for old in (base / "out").glob(f"ae{k}*"): old.unlink()
    before, began = adobe(), time.time()
    log = open(base / f"ae{k}.txt", "w")
    p = subprocess.Popen([str(AE), "-project", str(aep), "-comp", f"c{k}", "-s", "20", "-e", "22", "-output", str(base / "out" / f"ae{k}.mov")], stdout=log, stderr=subprocess.STDOUT)
    while p.poll() is None and time.time() - began < 150: time.sleep(1)
    mine = adobe() - before
    said = (base / f"ae{k}.txt").read_text(encoding="utf-8", errors="replace")
    if p.poll() is None:
        print(f"{fx} {n} {how}: NOT BACK after {time.time() - began:.0f} s, left alone, processes {mine}; {said[-400:]}", flush=True); break
    films = list((base / "out").glob(f"ae{k}*")); frames = look(films[0]) if films else []
    white = [sum(f[i] > 240 and f[i + 1] > 240 and f[i + 2] > 240 for i in range(0, len(f), 3)) for f in frames]
    errors = [l[:220] for l in said.splitlines() if re.search(r"(?i)error|crash|unable|warning|wrong", l)][:4]
    spread = [(min(f), max(f), round(sum(f[::7]) / len(f[::7]), 2)) for f in frames]
    print(spread, end=" ")
    print(f"{fx} samples {n} {how or 'plain'}: {time.time() - began:.0f} s, ended {p.returncode}, frames {len(frames)}, white {white}, still there {mine}, {errors} ", flush=True)
print("done", flush=True)
