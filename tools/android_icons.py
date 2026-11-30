#!/usr/bin/env python3
"""Rasterise the isometric icon sets for the Android app.

The isometric icons (assets/icons/iso/{solid,line,duo}, made by
tools/iso_icons.py) are drawn with SVG masks, which Android vector drawables
can't express. This script renders each one to a 96x96 PNG whose alpha
channel is the icon (the colour is black); Compose tints it like any other
icon. Run it after changing the icons:

    python3 tools/android_icons.py

Needs Inkscape 1.x on PATH. Writes
android/app/src/main/res/drawable-nodpi/iso_<set>_<name>.png.
"""

import pathlib
import shutil
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
SRC = ROOT / "assets" / "icons" / "iso"
OUT = ROOT / "android" / "app" / "src" / "main" / "res" / "drawable-nodpi"
SIZE = 96  # 24dp at xxxhdpi


def main() -> int:
    inkscape = shutil.which("inkscape")
    if not inkscape:
        print("inkscape not found on PATH", file=sys.stderr)
        return 1
    OUT.mkdir(parents=True, exist_ok=True)
    for old in OUT.glob("iso_*.png"):
        old.unlink()
    actions = []
    count = 0
    for set_dir in sorted(p for p in SRC.iterdir() if p.is_dir()):
        for svg in sorted(set_dir.glob("*.svg")):
            name = svg.stem.replace("-", "_")
            png = OUT / f"iso_{set_dir.name}_{name}.png"
            actions.append(
                f"file-open:{svg};export-width:{SIZE};export-height:{SIZE};"
                f"export-type:png;export-filename:{png};export-do;file-close"
            )
            count += 1
    # One Inkscape process for every icon.
    subprocess.run(
        [inkscape, "--shell"],
        input="\n".join(actions) + "\nquit\n",
        text=True,
        check=True,
        stdout=subprocess.DEVNULL,
    )
    missing = [a for a in actions if not pathlib.Path(a.split("export-filename:")[1].split(";")[0]).exists()]
    if missing:
        print(f"{len(missing)} icons were not written", file=sys.stderr)
        return 1
    print(f"wrote {count} icons to {OUT.relative_to(ROOT)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
