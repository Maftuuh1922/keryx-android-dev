#!/usr/bin/env python3
"""Exercise the native Rust renderer stdin/stdout protocol from a real client process."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import select
import struct
import subprocess
import sys
import time


MAGIC = b"KRS1"
HEADER = struct.Struct("<4sBBH")
W, H = 8, 6
BASE, SECOND, INK = (10, 20, 30, 255), (30, 110, 80, 255), (210, 60, 34, 255)
CREATE_SURFACE, CREATE_CONTEXT, BIND, CLEAR, DRAW, READ, DESTROY_CONTEXT, DESTROY_SURFACE = range(1, 9)


def require(assertion, reason):
    if not assertion:
        raise ValueError(reason)


def frame(opcode, payload=b""):
    return HEADER.pack(MAGIC, opcode, 0, len(payload)) + payload


class Session:
    def __init__(self, executable):
        self.process = subprocess.Popen([str(executable)], stdin=subprocess.PIPE,
                                        stdout=subprocess.PIPE, stderr=subprocess.PIPE, bufsize=0)
        self.commands = 0
        self.errors = 0

    def cleanup(self):
        if self.process.poll() is None:
            self.process.kill()
            self.process.wait(timeout=5)
        for pipe in (self.process.stdin, self.process.stdout, self.process.stderr):
            if not pipe.closed:
                pipe.close()

    def read_exact(self, length, deadline):
        chunks = bytearray()
        stream = self.process.stdout.fileno()
        while len(chunks) < length:
            remaining = deadline - time.monotonic()
            require(remaining > 0 and select.select([stream], [], [], remaining)[0], "renderer reply deadline passed")
            chunk = os.read(stream, length - len(chunks))
            require(bool(chunk), "renderer closed in the middle of a reply")
            chunks.extend(chunk)
        return bytes(chunks)

    def call(self, opcode, payload=b"", *, status=0, output_size=0):
        body = frame(opcode, payload)
        require(self.process.stdin.write(body) == len(body), "could not submit complete renderer request")
        end = time.monotonic() + 8
        signature, reply, code, size = HEADER.unpack(self.read_exact(HEADER.size, end))
        require(signature == MAGIC and reply == opcode,
                f"wrong response identity for opcode {opcode}: {signature!r}/{reply}")
        require((code, size) == (status, output_size),
                f"opcode {opcode}: expected status/size {status}/{output_size}, got {code}/{size}")
        self.commands += 1
        self.errors += status != 0
        return self.read_exact(size, end)

    def eof(self):
        self.process.stdin.close()
        status = self.process.wait(timeout=8)
        require(status == 0, f"EOF between requests exited {status}")
        require(self.process.stdout.read(1) == b"", "unexpected trailing stdout bytes after the final response")
        require(self.process.stderr.read(1) == b"", "clean protocol session wrote unexpected stderr")


def expected_scene():
    # The triangle's three edges are x >= 1, y >= 1 and 4*x + 5*y < 29.
    # Evaluate at half-integer pixel centers via doubled coordinates rather
    # than reusing the native renderer's winding/barycentric implementation.
    pixels = []
    covered = 0
    for y in range(H):
        for x in range(W):
            inside = x >= 1 and y >= 1 and 4 * (2 * x + 1) + 5 * (2 * y + 1) < 58
            covered += inside
            pixels.extend(INK if inside else BASE)
    return bytes(pixels), covered


def read_pixels(session, x, y, w, h):
    return session.call(READ, struct.pack("<4H", x, y, w, h), output_size=4 * w * h)


def crop(image, x, y, w, h):
    return b"".join(image[4 * (row * W + x):4 * (row * W + x + w)] for row in range(y, y + h))


def triangle(depth, color):
    return b"".join(struct.pack("<hhH4B", x, y, depth, *color) for x, y in ((1, 1), (6, 1), (1, 5)))


def live_contract(executable):
    session = Session(executable)
    try:
        sid, = struct.unpack("<I", session.call(CREATE_SURFACE, struct.pack("<HH", W, H), output_size=4))
        cid, = struct.unpack("<I", session.call(CREATE_CONTEXT, output_size=4))
        require(sid != 0 and cid != 0, "zero cannot identify an allocated object")
        session.call(BIND, struct.pack("<II", cid, sid))
        session.call(CLEAR, struct.pack("<4BH", *BASE, 65535))
        require(read_pixels(session, 0, 0, W, H) == bytes(BASE) * (W * H), "first clear not visible in readback")
        wanted, count = expected_scene()
        require(0 < count < W * H, "invalid independent coverage fixture")
        stats = struct.unpack("<II", session.call(DRAW, triangle(100, INK), output_size=8))
        require(stats == (count, count), f"native triangle counts {stats} differ from reference {count}")
        require(read_pixels(session, 0, 0, W, H) == wanted, "triangle full readback mismatches independent reference")
        require(read_pixels(session, 2, 1, 3, 3) == crop(wanted, 2, 1, 3, 3), "cropped readback differs")
        for opcode, body, status in (
            (BIND, struct.pack("<II", cid, 0xFFFFFFFF), 1),
            (BIND, struct.pack("<II", 0xFFFFFFFF, sid), 1),
            (BIND, struct.pack("<I", cid), 1),
            (READ, struct.pack("<4H", 65535, 0, 2, 2), 1),
            (READ, struct.pack("<3H", 0, 0, 2), 1),
            (DRAW, triangle(0, (255, 255, 0, 255))[:-1], 1),
            (0x80, b"", 2),
        ):
            session.call(opcode, body, status=status)
            require(read_pixels(session, 0, 0, W, H) == wanted, f"invalid opcode {opcode} mutated binding or frame")
        rejected = struct.unpack("<II", session.call(DRAW, triangle(300, (255, 0, 0, 255)), output_size=8))
        require(rejected == (count, 0), "greater-depth triangle did not reject all covered fragments")
        require(read_pixels(session, 0, 0, W, H) == wanted, "occluded triangle or invalid command mutated previous depth/color")
        session.call(CLEAR, struct.pack("<4BH", *SECOND, 65535))
        require(read_pixels(session, 0, 0, W, H) == bytes(SECOND) * (W * H), "session not usable after command errors")
        session.call(DESTROY_CONTEXT, struct.pack("<I", cid))
        session.call(DESTROY_SURFACE, struct.pack("<I", sid))
        session.eof()
        return {"requests_with_exact_replies": session.commands, "recoverable_error_replies": session.errors,
                "triangle_covered_written": list(stats), "greater_depth_covered_written": list(rejected),
                "independently_verified_full_rgba_sha256": hashlib.sha256(wanted).hexdigest(),
                "unchanged_rgba_after_each_rejection": True}
    finally:
        session.cleanup()


def malformed_contract(executable):
    cases = {
        "incorrect_magic": HEADER.pack(b"KRS9", CREATE_CONTEXT, 0, 0),
        "nonzero_request_status": HEADER.pack(MAGIC, CREATE_CONTEXT, 1, 0),
        "oversized_request_payload": frame(CREATE_SURFACE, bytes(65)),
        "truncated_header": frame(CREATE_CONTEXT)[:-1],
        "truncated_payload": frame(CREATE_SURFACE, struct.pack("<HH", W, H))[:-1],
    }
    for name, stream in cases.items():
        process = subprocess.run([str(executable)], input=stream, capture_output=True, timeout=8)
        require(process.returncode > 0 and not process.stdout and b"panicked" not in process.stderr,
                f"{name}: framing input did not cleanly fail with nonzero and no reply")
    return sorted(cases)


def request_budget(executable):
    request = frame(0x80)
    response = HEADER.pack(MAGIC, 0x80, 2, 0)
    exact = subprocess.run([str(executable)], input=request * 128, capture_output=True, timeout=8)
    require(exact.returncode == 0 and exact.stdout == response * 128 and not exact.stderr,
            "128 framed requests must each be answered and close cleanly")
    excess = subprocess.run([str(executable)], input=request * 129, capture_output=True, timeout=8)
    require(excess.returncode > 0 and excess.stdout == response * 128 and b"panicked" not in excess.stderr,
            "129th framed request must be rejected cleanly without another response")
    return {"exact_limit_clean": 128, "first_rejected_request": 129}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", required=True, type=Path)
    args = parser.parse_args()
    try:
        program = args.binary.resolve(strict=True)
        report = live_contract(program)
        report["rejected_malformed_streams"] = malformed_contract(program)
        report["request_budget"] = request_budget(program)
    except (OSError, ValueError, subprocess.SubprocessError) as err:
        print(f"native Rust renderer process smoke: {err}", file=sys.stderr)
        return 1
    report["scope"] = "real Rust process stdin/stdout internal rendering session; not Android, EGL, GLES or VirtIO GPU"
    print(json.dumps(report, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())
