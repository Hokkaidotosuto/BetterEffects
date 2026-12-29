"""Movies in fragments, each picture with its number; and what BAE 0.2.6 shows of them."""
import json, os, re, subprocess, sys
from pathlib import Path
import imageio_ffmpeg
F = imageio_ffmpeg.get_ffmpeg_exe(); W, H = 192, 128; OUT = Path(sys.argv[1]).resolve(); OUT.mkdir(exist_ok=True); N = 250
def picture(k):
    top = b"".join((b"\xeb" if k >> (7 - bit) & 1 else b"\x10") * (W // 8) for bit in range(8))
    return top * (H // 2) + bytes(0xFB - v for v in top) * (H // 2)
raw = b"".join(picture(k) for k in range(N))
base = ["-c:v", "libx264", "-pix_fmt", "yuv420p", "-crf", "14", "-g", "50", "-keyint_min", "50", "-x264-params", "scenecut=0"]
E = "frag_keyframe+empty_moov"
KINDS = {  # OBS until 30: frag_keyframe+empty_moov+delay_moov, a key picture every 2 s
    "a-plain": (["-bf", "2"], []), "b-obs": (["-bf", "2"], ["-movflags", E + "+delay_moov"]), "c-obs-no-b": (["-bf", "0"], ["-movflags", E + "+delay_moov"]),
    "d-obs-broken-off": (["-bf", "2"], ["-movflags", E + "+delay_moov+skip_trailer"]), "e-base-moof": (["-bf", "2"], ["-movflags", E + "+default_base_moof"]),
    "f-first-in-header": (["-bf", "0"], ["-movflags", "frag_keyframe"]), "g-sidx": (["-bf", "2"], ["-movflags", E + "+delay_moov+global_sidx+default_base_moof"]),
    "h-dash": (["-bf", "2"], ["-movflags", "dash+frag_keyframe+empty_moov+delay_moov"]), "i-browser": (["-bf", "0"], ["-movflags", "empty_moov+default_base_moof+skip_trailer", "-frag_duration", "500000"]),
    "j-one-fragment": (["-bf", "0"], ["-movflags", "empty_moov+default_base_moof", "-frag_duration", "60000000"]),
}
for name, (coded, how) in KINDS.items():
    subprocess.run([F, "-v", "error", "-y", "-f", "rawvideo", "-pix_fmt", "gray", "-s", f"{W}x{H}", "-r", "25", "-i", "-", "-f", "lavfi", "-t", "10", "-i", "sine=f=440:r=48000",
                    "-map", "0:v", "-map", "1:a", *base, *coded, "-c:a", "aac", "-b:a", "96k", *how, str(OUT / f"{name}.mp4")], input=raw, check=True)
print("made", len(KINDS))
if len(sys.argv) < 3: sys.exit()
BAE = sys.argv[2]; env = {**os.environ, "BAE_HOME": str(OUT / "home")}
def number(g): return sum((g[W * (H // 4) + W * (2 * b + 1) // 16] > g[W * (H * 3 // 4) + W * (2 * b + 1) // 16]) << (7 - b) for b in range(8))
def project(path, movie):
    source = """var f = app.project.importFile(new ImportOptions(new File(%s))); var c = app.project.items.addComp("Main", 192, 128, 1, 10, 25);
c.layers.add(f); app.project.save(new File(%s)); ["SAYS", f.duration, f.frameRate, f.hasAudio].join(" ");""" % (json.dumps(str(movie).replace("\\", "/")), json.dumps(str(path).replace("\\", "/")))
    ask = [{"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "frag", "version": "1"}}},
           {"jsonrpc": "2.0", "method": "notifications/initialized"}, {"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "script_run", "arguments": {"source": source}}}]
    agent = subprocess.Popen([BAE, "mcp", str(path), "--create", "--permission", "any-layer"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, env=env); said = None
    for one in ask:
        agent.stdin.write(json.dumps(one).encode() + b"\n"); agent.stdin.flush()
        while one.get("id") and (line := agent.stdout.readline()):
            answer = json.loads(line)
            if answer.get("id") == one["id"]: said = answer; break
    agent.stdin.close(); agent.wait(60); text = json.dumps(said); found = re.search(r"SAYS [\d.]+ [\d.]+ \w+", text); return found.group(0) if found else text[:400]
for name in KINDS:
    path = OUT / f"{name}.bae"; told = project(path, OUT / f"{name}.mp4"); got = []
    for k in (0, 40, 60, 100, 149, 249):
        png = OUT / f"{name}.{k}.png"; p = subprocess.run([BAE, "render", str(path), "--comp", "Main", "--frame", str(k), "-o", str(png), "--json"], capture_output=True, text=True, env=env, timeout=60)
        shown = None
        if png.exists():
            g = subprocess.run([F, "-v", "error", "-i", str(png), "-f", "rawvideo", "-pix_fmt", "gray", "-"], capture_output=True).stdout; shown = number(g)
        why = re.search(r"colour bars were drawn: ([^\"]*)", p.stdout + p.stderr); got.append(f"{k} ok" if shown == k and p.returncode == 0 else f"{k} exit {p.returncode} shows {shown} {why.group(1)[:140] if why else ''}")
    print(f"0.2.6 {name}: {told}: " + "; ".join(got), flush=True)
