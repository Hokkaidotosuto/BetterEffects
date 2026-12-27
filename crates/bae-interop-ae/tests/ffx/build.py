#!/usr/bin/env python3
"""Saves the animation presets of this folder with After Effects (macOS): build.jsx through tools/ae/ae_script, then the
XMP after each file's data is cut off (when, and with which program, it was made). `styles.ffx`: the layer "stroke keyed"
of tests/aep/t27.aep.gz, whose styles only After Effects' menu can add."""
import gzip
import json
import pathlib
import subprocess
import tempfile

here = pathlib.Path(__file__).resolve().parent
ae_script = here.parents[3] / "tools/ae/ae_script"
STYLES = """
app.open(new File(%s));
for (var i = 1; i <= app.project.numItems; i++) {
    var comp = app.project.item(i);
    if (comp instanceof CompItem && comp.name == "Styles") {
        var layer = comp.layer("stroke keyed"), styles = layer.property("ADBE Layer Styles");
        styles.property("frameFX/enabled").selected = true;
        layer.savePreset(new File(OUT + "/style.ffx"));
    }
}
"""
with tempfile.TemporaryDirectory() as folder:
    out = pathlib.Path(folder)
    project = out / "t27.aep"
    project.write_bytes(gzip.decompress((here.parent / "aep/t27.aep.gz").read_bytes()))
    for name, script in ("build", (here / "build.jsx").read_text()), ("styles", STYLES % json.dumps(str(project))):
        file = out / f"{name}.jsx"
        file.write_text(f"var OUT = {json.dumps(str(out))};\n{script}")
        subprocess.run([ae_script, file], check=True)
    for preset in out.glob("*.ffx"):
        data = preset.read_bytes()
        (here / preset.name).write_bytes(data[: 8 + int.from_bytes(data[4:8], "big")])
