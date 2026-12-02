"""Build an offline review of moving-camera-on-graph.amx using the Animatix CLI.

Usage: python build.py --cli target/debug/animatix --output camera-review.html
Requires Pillow and a working rendering adapter for the CLI.
"""
import argparse
import base64
from concurrent.futures import ThreadPoolExecutor
from io import BytesIO
import json
from pathlib import Path
import re
import subprocess
from tempfile import TemporaryDirectory

from PIL import Image

HERE = Path(__file__).resolve().parent
SCENE = HERE.parents[3] / "examples/manim/community/moving-camera-on-graph.amx"
FPS = 20


def build(cli, output, scratch):
    source = SCENE.read_text()
    shot = re.search(
        r"^#([\d.]+)s\n(?:(?!^#)[\s\S])*?^  camera.follow = (\w+)\.center "
        r"\[([\d.]+)s, anchor: \(([\d.]+), ([\d.]+)\), ramp: ([\d.]+), (?:lead: \([^)]*\), )?(?:smooth: ([\d.]+m?s), )?ease: (\w+)\]",
        source, re.MULTILINE,
    )
    if not shot:
        raise ValueError("The example's camera.follow declaration has changed.")
    start, target, duration, ax, ay, ramp, smooth, easing = shot.groups()
    length = float(re.search(r"duration: ([\d.]+)", source)[1])
    times = [f"{frame / FPS:.2f}" for frame in range(round(length * FPS) + 1)]
    measured = subprocess.check_output(
        [cli, "measure", SCENE, "--render", "never", "--times", ",".join(times)]
    )
    frames = json.loads(measured)["frames"]
    assert len(frames) == len(times)
    centers = []
    for time, frame in zip(times, frames):
        assert abs(frame["time_s"] - float(time)) < 0.001
        actor = next(a for a in frame["actors"] if a["label"] == target)
        x1, y1, x2, y2 = actor["bounds"]
        centers.append([round((x1 + x2) / 2, 2), round((y1 + y2) / 2, 2)])

    def render(time):
        path = scratch / f"{time}.png"
        subprocess.run([cli, "image", SCENE, "--time", time, "-o", path], check=True)
        with Image.open(path) as image:
            buffer = BytesIO()
            image.convert("RGB").save(buffer, "WEBP", quality=87, method=2)
        return base64.b64encode(buffer.getvalue()).decode()

    with ThreadPoolExecutor(max_workers=2) as pool:
        pictures = list(pool.map(render, times))
    unique = dict.fromkeys(pictures)
    indices = {picture: i for i, picture in enumerate(unique)}
    data = dict(fps=FPS, length=length, start=float(start), duration=float(duration),
                anchor=[float(ax), float(ay)], ramp=float(ramp), smooth=smooth, easing=easing,
                target=target + ".center", source=source, file=SCENE.name,
                aims=[frame["camera_follow_aim"] for frame in frames],
                line=source[:shot.end()].count("\n") + 1, centers=centers,
                pictures=list(unique), frames=[indices[picture] for picture in pictures])
    template = (HERE / "review.html").read_text()
    logo = base64.b64encode((HERE.parents[3] / "logo.svg").read_bytes()).decode()
    template = template.replace("__BRAND__", "data:image/svg+xml;base64," + logo)
    output.write_text(template.replace("/* SHOT_DATA */ null", json.dumps(data).replace("</", "<\\/")))


if __name__ == "__main__":
    args = argparse.ArgumentParser(description=__doc__)
    args.add_argument("--cli", type=Path, required=True)
    args.add_argument("--output", type=Path, required=True)
    options = args.parse_args()
    with TemporaryDirectory() as tmp:
        build(options.cli.resolve(), options.output, Path(tmp))
