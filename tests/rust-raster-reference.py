#!/usr/bin/env python3
"""Independent exact-rational reference for the native Rust CPU smoke scene."""

import argparse
from dataclasses import dataclass
from fractions import Fraction
import hashlib
import json
from pathlib import Path
import stat
import struct
import sys
import zlib


W, H = 64, 48
FRAME_BYTES = W * H * 4
CLEAR = (12, 18, 28, 255)
TEXELS = ((240, 160, 32, 255), (32, 192, 240, 255), (180, 40, 220, 255), (240, 240, 240, 255))


@dataclass(frozen=True)
class Vertex:
    x: int
    y: int
    z: int
    rgba: tuple
    uv: tuple = (0, 0)


def nearest(value):
    whole, fraction = divmod(value.numerator, value.denominator)
    return whole + int(2 * fraction >= value.denominator)


def weights(vertices, x, y):
    a, b, c = vertices
    # Solve P=A+(B-A)t+(C-A)u directly by Cramer's rule using rational
    # pixel centers. This is independent of the Rust fixed-point edge steps.
    dx, dy = Fraction(2 * (x - a.x) + 1, 2), Fraction(2 * (y - a.y) + 1, 2)
    bx, by, cx, cy = b.x - a.x, b.y - a.y, c.x - a.x, c.y - a.y
    determinant = bx * cy - by * cx
    b_weight = (dx * cy - dy * cx) / determinant
    c_weight = (bx * dy - by * dx) / determinant
    result = (1 - b_weight - c_weight, b_weight, c_weight)
    for fraction, (start, end) in zip(result, ((b, c), (c, a), (a, b))):
        if fraction < 0:
            return None
        if fraction == 0 and not (end.y < start.y or (end.y == start.y and end.x > start.x)):
            return None
    return result


def triangle(image, depth, verts, textured=False):
    coverage = writes = rejected = 0
    for y in range(H):
        for x in range(W):
            coeffs = weights(verts, x, y)
            if coeffs is None:
                continue
            coverage += 1
            offset = y * W + x
            z = nearest(sum(c * v.z for c, v in zip(coeffs, verts)))
            if z >= depth[offset]:
                rejected += 1
                continue
            color = [nearest(sum(c * v.rgba[i] for c, v in zip(coeffs, verts))) for i in range(4)]
            if textured:
                # Preserve half-up rounding at BOTH specified steps: the
                # interpolated UNORM coordinate and the nearest 2x2 texel.
                uv = [nearest(sum(c * v.uv[i] for c, v in zip(coeffs, verts))) for i in range(2)]
                tex = TEXELS[2 * nearest(Fraction(uv[1], 65535)) + nearest(Fraction(uv[0], 65535))]
                color = [nearest(Fraction(src * texel, 255)) for src, texel in zip(color, tex)]
            alpha = color[3]
            under = image[offset][:3]
            image[offset] = tuple(nearest(Fraction(src * alpha + dst * (255 - alpha), 255))
                                  for src, dst in zip(color[:3], under)) + (255,)
            depth[offset] = z
            writes += 1
    return {"covered": coverage, "written": writes, "depth_rejected": rejected}


def reference(holdout=False):
    image = [CLEAR] * (W * H)
    depth = [65535] * (W * H)
    first = (Vertex(4, 4, 400, (254 if holdout else 255, 30, 30, 255)),
             Vertex(56, 4, 400, (30, 255, 30, 255)), Vertex(4, 44, 400, (30, 30, 255, 255)))
    second = (Vertex(24, 10, 100, (255, 255, 255, 192), (0, 0)),
              Vertex(60, 10, 100, (255, 255, 255, 192), (65535, 0)),
              Vertex(60, 42, 100, (255, 255, 255, 192), (65535, 65535)))
    third = tuple(Vertex(v.x, v.y, 300, (255, 0, 0, 255)) for v in second)
    stats = [triangle(image, depth, first), triangle(image, depth, second, True)]
    before = tuple(image)
    stats.append(triangle(image, depth, third))
    if tuple(image) != before or stats[2]["written"] or not stats[2]["depth_rejected"]:
        raise ValueError("reference did not fully occlude the third triangle")
    return bytes(component for pixel in image for component in pixel), stats


def read_frame(path):
    info = path.lstat()
    if not stat.S_ISREG(info.st_mode) or info.st_size != FRAME_BYTES:
        raise ValueError(f"{path.name}: expected exactly {FRAME_BYTES} bytes in a regular RGBA file")
    with path.open("rb") as reader:
        data = reader.read(FRAME_BYTES + 1)
    if len(data) != FRAME_BYTES:
        raise ValueError(f"{path.name}: RGBA size changed while reading")
    return data


def describe_difference(actual, want):
    for index, (got, expected) in enumerate(zip(actual, want)):
        if got != expected:
            x, y = (index // 4) % W, (index // 4) // W
            return f"first mismatch at ({x},{y}) RGBA component {index % 4}: got {got}, expected {expected}"
    return "no missing or different byte"


def png_bytes(frame):
    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    row = W * 4
    rows = b"".join(b"\0" + frame[i:i + row] for i in range(0, len(frame), row))
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", W, H, 8, 6, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))


def verify(actual, alternate):
    wanted, stats = reference()
    negative, negative_stats = reference(True)
    if wanted == negative or stats != negative_stats:
        raise ValueError("invalid independent holdout reference")
    if actual != wanted:
        raise ValueError("Rust positive frame differs: " + describe_difference(actual, wanted))
    if alternate == wanted:
        raise ValueError("Rust alternate frame wrongly matches the positive reference")
    if alternate != negative:
        raise ValueError("Rust alternate frame differs from its own reference: " + describe_difference(alternate, negative))
    changed = [(i, x, y) for i, (x, y) in enumerate(zip(wanted, negative)) if x != y]
    if any(i % 4 != 0 or abs(x - y) != 1 for i, x, y in changed):
        raise ValueError("independent holdout must change only red components by one")
    return {"scope": "native Rust CPU raster, not host GPU acceleration, GLES or Android",
            "width": W, "height": H, "frame_bytes": FRAME_BYTES,
            "positive_rgba_sha256": hashlib.sha256(actual).hexdigest(),
            "holdout_rgba_sha256": hashlib.sha256(alternate).hexdigest(),
            "holdout_red_components_changed": len(changed), "reference_triangle_stats": stats}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--actual", required=True, type=Path, help="native Rust normal raw RGBA")
    parser.add_argument("--holdout", required=True, type=Path, help="native Rust alternate raw RGBA")
    parser.add_argument("--png", type=Path, help="new PNG, generated only from verified native actual bytes")
    args = parser.parse_args()
    try:
        if args.actual.samefile(args.holdout):
            raise ValueError("native proof and holdout must be distinct files")
        actual, alternate = read_frame(args.actual), read_frame(args.holdout)
        report = verify(actual, alternate)
        if args.png:
            with args.png.open("xb") as image:
                image.write(png_bytes(actual))
        print(json.dumps(report, indent=2))
    except (OSError, ValueError) as err:
        print(f"native Rust raster reference: {err}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
