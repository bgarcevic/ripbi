"""Record the two CLI pages of the synthetic six-hop model as a GIF.

Requires Pillow and a monospace font (DejaVu Sans Mono, Menlo, or Consolas).
From the repository root, build ripbi and run:

    cargo build -p ripbi
    python scripts/record_filter_paths.py --binary target/debug/ripbi
"""

import argparse
import math
import os
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

from record_demos import MEDIA, ROOT, THEME, Recorder, Span, Step

FIXTURE = ROOT / "crates/ripbi-cli/tests/fixtures/six-hop"
DESTINATION = MEDIA / "filter-paths.gif"
FONT_SIZE = 18
LINE_HEIGHT = 27
PADDING = 18
TITLE_HEIGHT = 38


def monospace_font():
    for name in ("DejaVuSansMono.ttf", "Menlo.ttc", "consola.ttf"):
        try:
            return ImageFont.truetype(name, FONT_SIZE)
        except OSError:
            continue
    raise SystemExit("Install DejaVu Sans Mono, Menlo, or Consolas to render the GIF.")


def render(steps: list[Step]) -> None:
    font = monospace_font()
    cell = font.getlength("0")
    columns = max(
        max(len(step.display) + 2, *(sum(len(s.text) for s in row) for row in step.output))
        for step in steps
    )
    visible_rows = 1 + max(len(step.output) for step in steps)
    width = math.ceil(columns * cell + PADDING * 2)
    height = TITLE_HEIGHT + PADDING * 2 + visible_rows * LINE_HEIGHT
    window = Image.new("RGB", (width, height), THEME["bg"])
    bar = ImageDraw.Draw(window)
    bar.rectangle((0, 0, width, TITLE_HEIGHT), fill=THEME["bar"])
    for i, color in enumerate(("#ff5f56", "#ffbd2e", "#27c93f")):
        x = PADDING + i * 20
        bar.ellipse((x - 6, 13, x + 6, 25), fill=color)
    bar.text(
        (width / 2, TITLE_HEIGHT / 2), "ripbi filter-paths",
        anchor="mm", font=font, fill=THEME["dim"],
    )

    lines: list[list[Span]] = []
    frames = []
    durations = []

    def frame(duration_ms: int) -> None:
        image = window.copy()
        draw = ImageDraw.Draw(image)
        for idx, row in enumerate(lines[-visible_rows:]):
            x = PADDING
            y = TITLE_HEIGHT + PADDING + idx * LINE_HEIGHT
            for span in row:
                ink = span.color or ("bold" if span.bold else "dim" if span.dim else "fg")
                draw.text((x, y), span.text, font=font, fill=THEME.get(ink, ink))
                x += len(span.text) * cell
        frames.append(image)
        durations.append(duration_ms)

    for index, step in enumerate(steps):
        if index:
            lines.append([])
        command = Span("", bold=True)
        lines.append([Span("$ ", "prompt"), command])
        if index:
            for end in range(4, len(step.display), 4):
                command.text = step.display[:end]
                frame(100)
        command.text = step.display
        frame(1000)
        for row in step.output:
            lines.append(row)
            frame(80)
        durations[-1] = 6000
    frames[0].save(
        DESTINATION, save_all=True, append_images=frames[1:],
        duration=durations, loop=0, optimize=True,
    )


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    binary = ROOT / "target/debug" / ("ripbi.exe" if os.name == "nt" else "ripbi")
    parser.add_argument("--binary", type=Path, default=binary)
    args = parser.parse_args()
    recorder = Recorder(args.binary.resolve(), FIXTURE)
    recorder.env["TERM"] = "xterm-256color"
    first = ["ripbi", "filter-paths", "--long", "--limit", "5"]
    commands = [first, [*first, "--offset", "5"]]
    steps = [recorder.run(" ".join(cmd), cmd, FIXTURE, check=True) for cmd in commands]
    render(steps)
    print(f"Wrote {DESTINATION.relative_to(ROOT)}")


if __name__ == "__main__":
    main()
