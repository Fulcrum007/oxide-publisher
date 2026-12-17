"""Generate the Oxide Studio Publisher application icon.

Produces assets/oxide-icon.png and a multi-resolution assets/oxide-icon.ico.
Design: a white page with a folded corner, an amber bookmark, and a blue "O" ring on a blue tile.
Requires Pillow (already used by the build environment).
"""

from __future__ import annotations

import io
import struct
from pathlib import Path

from PIL import Image, ImageDraw, ImageFilter

ROOT = Path(__file__).resolve().parents[1]
ASSETS = ROOT / "assets"
BASE = 1024
ICO_SIZES = [(16, 16), (20, 20), (24, 24), (32, 32), (40, 40), (48, 48), (64, 64), (128, 128), (256, 256)]


def scaled(value: float, size: int) -> int:
    return int(round(value * size / BASE))


def rounded_mask(size: int, box: tuple[int, int, int, int], radius: int) -> Image.Image:
    mask = Image.new("L", (size, size), 0)
    ImageDraw.Draw(mask).rounded_rectangle(box, radius=radius, fill=255)
    return mask


def vertical_gradient(size: int, top: tuple[int, int, int], bottom: tuple[int, int, int]) -> Image.Image:
    image = Image.new("RGB", (size, size))
    draw = ImageDraw.Draw(image)
    for y in range(size):
        t = y / max(1, size - 1)
        color = tuple(int(round(top[i] + (bottom[i] - top[i]) * t)) for i in range(3))
        draw.line([(0, y), (size, y)], fill=color)
    return image.convert("RGBA")


def render(size: int, *, simple: bool = False) -> Image.Image:
    # Draw at 4x and downsample for clean antialiasing.
    scale = 4 if size <= 64 else 2
    s = size * scale
    src = s / BASE

    def p(v: float) -> int:
        return int(round(v * src))

    def r(v: float) -> int:
        return max(1, int(round(v * src)))

    canvas = Image.new("RGBA", (s, s), (0, 0, 0, 0))
    margin = 58
    tile_box = (p(margin), p(margin), p(BASE - margin), p(BASE - margin))
    tile_mask = rounded_mask(s, tile_box, r(190))

    tile = vertical_gradient(s, (13, 112, 226), (0, 50, 132))
    # Soft top-left sheen.
    sheen = Image.new("RGBA", (s, s), (0, 0, 0, 0))
    sd = ImageDraw.Draw(sheen)
    sd.ellipse((p(-180), p(-240), p(560), p(440)), fill=(255, 255, 255, 26))
    sheen = sheen.filter(ImageFilter.GaussianBlur(max(1, p(80))))
    tile.alpha_composite(sheen)
    canvas.paste(tile, (0, 0), tile_mask)

    draw = ImageDraw.Draw(canvas)
    draw.rounded_rectangle(tile_box, radius=r(190), outline=(255, 255, 255, 48), width=max(1, r(10)))

    # Page shadow.
    shadow = Image.new("RGBA", (s, s), (0, 0, 0, 0))
    sdraw = ImageDraw.Draw(shadow)
    page_box = (p(292), p(178), p(746), p(858))
    sdraw.rounded_rectangle(
        (page_box[0], page_box[1] + p(22), page_box[2], page_box[3] + p(22)),
        radius=r(38),
        fill=(0, 12, 38, 95),
    )
    shadow = shadow.filter(ImageFilter.GaussianBlur(max(1, p(24))))
    canvas.alpha_composite(shadow)

    draw = ImageDraw.Draw(canvas)
    draw.rounded_rectangle(page_box, radius=r(38), fill=(252, 253, 255, 255))

    # Folded top-right corner.
    fold = [(p(610), p(178)), (p(746), p(178)), (p(746), p(314))]
    draw.polygon(fold, fill=(214, 229, 255, 255))
    draw.line(
        [(p(610), p(178)), (p(746), p(314))],
        fill=(168, 197, 238, 255),
        width=max(1, r(8)),
    )

    if not simple:
        # Amber bookmark ribbon with a swallow-tail notch.
        ribbon = [
            (p(482), p(138)),
            (p(542), p(138)),
            (p(542), p(334)),
            (p(512), p(306)),
            (p(482), p(334)),
        ]
        draw.polygon(ribbon, fill=(255, 178, 58, 255))
        draw.line(
            [(p(482), p(138)), (p(482), p(334))],
            fill=(224, 142, 26, 150),
            width=max(1, r(6)),
        )

    # Blue O ring on the page.
    center = p(512), p(522)
    outer = p(134)
    inner = p(84)
    draw.ellipse(
        (center[0] - outer, center[1] - outer, center[0] + outer, center[1] + outer),
        fill=(9, 92, 207, 255),
    )
    draw.ellipse(
        (center[0] - inner, center[1] - inner, center[0] + inner, center[1] + inner),
        fill=(252, 253, 255, 255),
    )

    if not simple:
        # Three quiet text lines under the O.
        for index, (left, right) in enumerate(((390, 634), (420, 604), (390, 588))):
            y = 704 + index * 42
            draw.rounded_rectangle(
                (p(left), p(y), p(right), p(y + 20)),
                radius=r(10),
                fill=(166, 194, 235, 235),
            )
    else:
        # Keep a single short orange rule at small sizes so the bookmark accent survives.
        draw.rounded_rectangle(
            (p(390), p(720), p(634), p(742)),
            radius=r(11),
            fill=(255, 178, 58, 220),
        )

    return canvas.resize((size, size), Image.Resampling.LANCZOS)


def write_ico(path: Path, images: list[Image.Image]) -> None:
    entries = []
    payloads = []
    offset = 6 + 16 * len(images)
    for image in images:
        buffer = io.BytesIO()
        image.save(buffer, format="PNG")
        data = buffer.getvalue()
        size = image.width
        entries.append(struct.pack("<BBBBHHII", size if size < 256 else 0, size if size < 256 else 0, 0, 0, 1, 32, len(data), offset))
        payloads.append(data)
        offset += len(data)
    with path.open("wb") as file:
        file.write(struct.pack("<HHH", 0, 1, len(images)))
        for entry in entries:
            file.write(entry)
        for data in payloads:
            file.write(data)


def main() -> None:
    ASSETS.mkdir(parents=True, exist_ok=True)
    render(512).save(ASSETS / "oxide-icon.png")
    images = [render(width, simple=width <= 24) for width, _ in ICO_SIZES]
    write_ico(ASSETS / "oxide-icon.ico", images)
    # Contact sheet for visual review.
    sheet = Image.new("RGBA", (16 + 32 + 64 + 128 + 256 + 60, 300), (238, 242, 248, 255))
    x = 10
    for width in [16, 24, 32, 64, 128, 256]:
        icon = render(width, simple=width <= 24)
        sheet.alpha_composite(icon, (x, 20))
        x += width + 10
    sheet.save(ROOT / "target" / "icon-contact.png")


if __name__ == "__main__":
    main()
