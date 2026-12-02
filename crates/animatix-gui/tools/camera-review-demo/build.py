"""Export a self-contained scene review using a built Animatix CLI and Pillow."""
import argparse
import base64
from concurrent.futures import ThreadPoolExecutor
from io import BytesIO
import json
import math
from pathlib import Path
import re
import subprocess
from tempfile import TemporaryDirectory

from PIL import Image

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[3]
DEFAULT_SCENE = ROOT / "examples/manim/community/moving-camera-on-graph.amx"


def source_line(source, shot, shots):
    # Navigation is best-effort. The compiled timeline owns all shot semantics.
    subject = shot["subject"]
    kind = subject["kind"]
    if sum(s["subject"] == subject for s in shots) != 1:
        return None
    lhs = rf"^\s*camera\s*\.\s*{kind}\s*=\s*"
    if kind == "follow":
        lhs += re.escape(subject["target"]) + r"(?![.\w])"
    else:
        names = r"\s*,\s*".join(re.escape(name) for name in subject["targets"])
        lhs += r"\{\s*" + names + r"\s*\}"
    lines = [i for i, line in enumerate(source.splitlines(), 1) if re.match(lhs, line)]
    return lines[0] if len(lines) == 1 else None


def build(cli, scene, output, fps, scratch):
    source = scene.read_text(encoding="utf-8")

    def measure(times):
        raw = subprocess.check_output(
            [cli, "measure", scene, "--render", "never", "--times", ",".join(times)]
        )
        return json.loads(raw)

    target = measure(["0"])["target"]
    length = target["duration_s"]
    times = [str(min(i / fps, length)) for i in range(math.ceil(length * fps))]
    if not times or float(times[-1]) < length:
        times.append(str(length))
    shots = target["camera_shots"]
    for shot in shots:
        shot["line"] = source_line(source, shot, shots)
    samples = []
    for offset in range(0, len(times), 256):
        batch = times[offset:offset+256]
        frames = measure(batch)["frames"]
        if len(frames) != len(batch):
            raise ValueError("CLI returned a different number of samples than requested")
        for time, frame in zip(batch, frames):
            if abs(frame["time_s"] - float(time)) > 0.001:
                raise ValueError(f"CLI returned an unexpected sample for {time}s")
            samples.append([frame["camera_follow_anchor"], frame["camera_follow_aim"],
                            frame["camera_follow_actual"], frame["scene"]])

    def render(time):
        path = scratch / f"{time}.png"
        subprocess.run([cli, "image", scene, "--time", time, "-o", path], check=True)
        with Image.open(path) as image:
            buffer = BytesIO()
            image.convert("RGB").save(buffer, "WEBP", quality=87, method=2)
        return base64.b64encode(buffer.getvalue()).decode()

    with ThreadPoolExecutor(max_workers=2) as pool:
        pictures = list(pool.map(render, times))
    unique = dict.fromkeys(pictures)
    indices = {picture: i for i, picture in enumerate(unique)}
    data = dict(fps=fps, length=length, size=target["canvas_size"], shots=shots,
                composition=target["kind"] == "multi_scene",
                source=source, file=scene.name, samples=samples, pictures=list(unique),
                frames=[indices[picture] for picture in pictures])
    template = (HERE / "review.html").read_text(encoding="utf-8")
    logo = base64.b64encode((ROOT / "logo.svg").read_bytes()).decode()
    template = template.replace("__BRAND__", "data:image/svg+xml;base64," + logo)
    output.write_text(template.replace("/* SHOT_DATA */ null", json.dumps(data).replace("</", "<\\/")),
                      encoding="utf-8")


if __name__ == "__main__":
    args = argparse.ArgumentParser(description=__doc__)
    args.add_argument("--scene", type=Path, default=DEFAULT_SCENE)
    args.add_argument("--fps", type=int, default=20)
    args.add_argument("--cli", type=Path, required=True)
    args.add_argument("--output", type=Path, required=True)
    options = args.parse_args()
    if not 1 <= options.fps <= 1000:
        args.error("--fps must be between 1 and 1000 (the timeline resolves milliseconds)")
    with TemporaryDirectory() as tmp:
        build(options.cli.resolve(), options.scene.resolve(), options.output, options.fps, Path(tmp))
