"""Extract standalone workspace assets from an unpacked Penpot 2.19.5 frontend."""
import argparse
import shutil
from pathlib import Path

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("frontend", type=Path, help="official image's /var/www/app directory")
parser.add_argument("output", type=Path, help="new directory for the editor runtime")
args = parser.parse_args()
if (args.frontend / "version.txt").read_text().strip() != "2.19.5":
    parser.error("expected Penpot 2.19.5")
patterns = [
    "LICENSE", "version.txt", "index.html", "rasterizer.html",
    "css/*.css", "fonts/*", "images/favicon.*", "images/cursors/*", "images/sprites/*",
    "images/icons/*", "images/colorpicker-no-image.png", "images/export-no-shapes.png",
    "js/libs.js", "js/polyfills.js", "js/shared.js", "js/main.js", "js/main-workspace.js",
    "js/rasterizer.js", "js/render-wasm.*", "js/render.js", "js/worker/*.js",
    "js/worker/manifest.json", "js/translation.en.js", "js/translation.zh_cn.js",
]
args.output.mkdir(parents=True, exist_ok=False)
for pattern in patterns:
    for source in args.frontend.glob(pattern):
        if source.is_file():
            dest = args.output / source.relative_to(args.frontend)
            dest.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(source, dest)
