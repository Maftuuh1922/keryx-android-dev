#!/usr/bin/env python3
"""Independently verify real Rust host bootstrap bytes, not an EGL or Android boot."""

import argparse
import json
import os
from pathlib import Path
import re
import select
import struct
import subprocess
import sys
import time


# QPR2 stock guest: exact Goldfish service selectors, little-endian process
# confirmation, and checksum-free initial RenderControl command layout.
# https://android.googlesource.com/platform/hardware/google/gfxstream/
# +/refs/heads/android17-qpr2-release/guest/renderControl_enc/renderControl_enc.cpp
PROCESS = b"pipe:GLProcessPipe\0"
RENDER = b"pipe:opengles\0"
CONFIRM = struct.pack("<i", 100)
ZERO_FLAGS = struct.pack("<I", 0)
DECIMAL = re.compile(r"[0-9]+$")
HEX = re.compile(r"(?:[0-9a-f]{2})+$")


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def host_ext(capacity, output_capacity=None):
    return struct.pack("<4I", 10069, 16, capacity, capacity if output_capacity is None else output_capacity)


def empty_capabilities(capacity):
    # RenderControl serializes the output buffer first, then an i32 return.
    # A NUL alone needs 1 byte; result -1 for insufficient capacity, +1 when
    # it fits. Unused bytes are zero-initialized and cannot leak old state.
    return bytes(capacity) + struct.pack("<i", 1 if capacity else -1)


def set_puid(puid):
    return struct.pack("<IIQ", 10033, 16, puid)


class Fixture:
    def __init__(self, exe):
        self.proc = subprocess.Popen([str(exe), "--stdio-fixture"], stdin=subprocess.PIPE,
                                     stdout=subprocess.PIPE, stderr=subprocess.PIPE, bufsize=0)
        self.buffer = bytearray()
        self.calls = 0

    def command(self, text):
        payload = (text + "\n").encode("ascii")
        require(self.proc.stdin.write(payload) == len(payload), "could not submit host fixture command")
        end = time.monotonic() + 8
        fd = self.proc.stdout.fileno()
        while b"\n" not in self.buffer:
            delay = end - time.monotonic()
            require(delay > 0 and select.select([fd], [], [], delay)[0], "fixture response deadline passed")
            chunk = os.read(fd, 4096)
            require(bool(chunk), "fixture closed before a complete response")
            self.buffer.extend(chunk)
            require(len(self.buffer) <= 140000, "fixture returned oversized control response")
        line, _, rest = self.buffer.partition(b"\n")
        self.buffer = bytearray(rest)
        self.calls += 1
        return line.decode("ascii")

    def handle(self, command, prefix):
        reply = self.command(command)
        require(reply.startswith(prefix) and DECIMAL.fullmatch(reply[len(prefix):]), f"wrong fixture ID reply: {reply!r}")
        return int(reply[len(prefix):])

    def owner(self):
        return self.handle("OWNER", "OK OWNER ")

    def open(self, owner):
        return self.handle(f"OPEN {owner}", "OK PIPE ")

    def feed(self, pipe, payload, error=None):
        reply = self.command(f"FEED {pipe} {payload.hex() if payload else '-'}")
        if error:
            require(reply == f"ERR CLOSED {error}", f"wrong refusal or data returned: {reply!r} (expected {error})")
            return None
        prefix = "OK BYTES "
        require(reply.startswith(prefix), f"fixture reported unexpected refusal: {reply!r}")
        data = reply[len(prefix):]
        require(data == "-" or HEX.fullmatch(data), "fixture reply is not exact lower-case wire bytes")
        return b"" if data == "-" else bytes.fromhex(data)

    def bound(self, pipe):
        reply = self.command(f"BOUND {pipe}")
        if reply == "OK BOUND -":
            return None
        prefix = "OK BOUND "
        require(reply.startswith(prefix) and DECIMAL.fullmatch(reply[len(prefix):]), f"wrong PUID response: {reply!r}")
        return int(reply[len(prefix):])

    def eof(self):
        self.proc.stdin.close()
        require(self.proc.wait(timeout=8) == 0, "clean host fixture EOF must exit zero")
        require(not self.buffer and not self.proc.stdout.read(1), "unexpected trailing fixture output")
        require(not self.proc.stderr.read(1), "clean host fixture EOF produced unexpected stderr")

    def cleanup(self):
        if self.proc.poll() is None:
            self.proc.kill()
            self.proc.wait(timeout=5)
        for fd in (self.proc.stdin, self.proc.stdout, self.proc.stderr):
            fd.close()


def silence(fixture, pipe, payload):
    require(fixture.feed(pipe, payload) == b"", "unexpected payload before bootstrap/command completion")


def register(fixture, owner, split=False):
    pipe = fixture.open(owner)
    if split:
        for value in PROCESS + CONFIRM[:-1]:
            silence(fixture, pipe, bytes((value,)))
        raw = fixture.feed(pipe, CONFIRM[-1:])
    else:
        raw = fixture.feed(pipe, PROCESS + CONFIRM)
    require(len(raw) == 8, "process confirmation must return exactly eight wire bytes")
    puid, = struct.unpack("<Q", raw)
    require(puid != 0, "registry returned a zero process id")
    return pipe, puid


def render(fixture, owner):
    pipe = fixture.open(owner)
    silence(fixture, pipe, RENDER[:-1])
    silence(fixture, pipe, RENDER[-1:] + ZERO_FLAGS[:1])
    silence(fixture, pipe, ZERO_FLAGS[1:])
    return pipe


def exercise(binary):
    fixture = Fixture(binary)
    refusals = []
    try:
        alice, bob, charlie = fixture.owner(), fixture.owner(), fixture.owner()
        require(len({alice, bob, charlie}) == 3, "owner handles must not alias")
        public = render(fixture, charlie)
        require(fixture.feed(public, host_ext(1024)) == empty_capabilities(1024) and fixture.bound(public) is None,
                "public extension query unexpectedly needed or created process registration")
        require(fixture.command(f"CLOSE {public}") == "OK CLOSED", "public render pipe close failed")
        process_a, puid_a = register(fixture, alice, True)
        process_b, puid_b = register(fixture, bob)
        require(puid_a != puid_b, "registry-issued process ids must be distinct")
        draw_a = render(fixture, alice)
        # QPR2 queries host extensions before declaring its PUID on the
        # graphics stream. This public empty reply cannot imply a binding.
        require(fixture.bound(draw_a) is None, "new render pipe already has a process binding")
        require(fixture.feed(draw_a, host_ext(1024)) == empty_capabilities(1024),
                "QPR2 pre-PUID extension query did not return the truthful empty list")
        require(fixture.bound(draw_a) is None, "public extension query silently bound a guest PUID")
        silence(fixture, draw_a, set_puid(puid_a)[:7])
        silence(fixture, draw_a, set_puid(puid_a)[7:])
        require(fixture.bound(draw_a) == puid_a, "live same-owner PUID did not bind")
        # Repeat the actual guest's 1024-byte query. The truthful empty list
        # is not cached as a nonempty capability string by QPR2.
        capacities = [0, 1, 1024, 1024, 17]
        for capacity in capacities:
            request = host_ext(capacity)
            silence(fixture, draw_a, request[:11])
            require(fixture.feed(draw_a, request[11:]) == empty_capabilities(capacity),
                    f"wrong output-data then signed result for capacity {capacity}")
        require(fixture.feed(draw_a, host_ext(0) + host_ext(3)) == empty_capabilities(0) + empty_capabilities(3),
                "coalesced responses differ from exact sequential wire bytes")
        bad_b = render(fixture, bob)
        fixture.feed(bad_b, set_puid(puid_a), error="INVALID_PUID")
        require(fixture.bound(draw_a) == puid_a, "foreign rejected claim changed the real owner binding")
        refusals.append("cross-owner PUID")
        draw_b = render(fixture, bob)
        silence(fixture, draw_b, set_puid(puid_b))
        require(fixture.bound(draw_b) == puid_b, "second live owner did not retain its own id")
        require(fixture.command(f"CLOSE {process_a}") == "OK CLOSED", "process pipe close failed")
        require(fixture.bound(draw_a) is None, "closed process left its PUID bound")
        stale_a = render(fixture, alice)
        fixture.feed(stale_a, set_puid(puid_a), error="OWNER_REQUIRED")
        require(fixture.bound(draw_b) == puid_b, "revocation changed unrelated owner's state")
        refusals.append("revoked PUID without live registration")
        _, next_a = register(fixture, alice)
        require(next_a not in (puid_a, puid_b), "closed registry id was reused")
        fixture.feed(render(fixture, alice), set_puid(puid_a), error="INVALID_PUID")
        refusals.append("stale PUID after fresh registration")
        parallel_a, parallel_puid = register(fixture, alice)
        require(parallel_puid not in (puid_a, puid_b, next_a), "parallel process ids aliased under one owner")
        first_a, second_a = render(fixture, alice), render(fixture, alice)
        silence(fixture, first_a, set_puid(next_a))
        silence(fixture, second_a, set_puid(parallel_puid))
        switch = render(fixture, alice)
        silence(fixture, switch, set_puid(next_a))
        fixture.feed(switch, set_puid(parallel_puid), error="INVALID_PUID")
        refusals.append("switching a bound render pipe to another PUID")
        require(fixture.command(f"CLOSE {parallel_a}") == "OK CLOSED", "parallel process close failed")
        require(fixture.bound(first_a) == next_a and fixture.bound(second_a) is None,
                "closing one of two same-owner registrations cleared or preserved the wrong binding")

        wrong = fixture.open(charlie)
        fixture.feed(wrong, PROCESS + struct.pack("<i", 99), error="WIRE")
        refusals.append("wrong process confirmation")
        extra = fixture.open(charlie)
        fixture.feed(extra, PROCESS + CONFIRM + b"\0", error="WIRE")
        process_c, actual_c = register(fixture, charlie)
        require(actual_c not in (next_a, puid_a, puid_b, parallel_puid), "failed process chunk polluted owner registry")
        refusals.append("same-chunk extra data withheld PUID")
        fixture.feed(process_c, CONFIRM, error="WIRE")
        refusals.append("duplicate confirmation on one process pipe")
        invalid = fixture.open(charlie)
        fixture.feed(invalid, b"pipe:opengles-other\0", error="WIRE")
        refusals.append("different selector")
        flags = fixture.open(charlie)
        fixture.feed(flags, RENDER + struct.pack("<I", 1), error="WIRE")
        refusals.append("nonzero initial client flags")
        for label, request, reason in (
            ("mismatched capacities", host_ext(4, 3), "WIRE"),
            ("over-limit capacity", host_ext(65537), "WIRE"),
            ("renderer version", struct.pack("<II", 10000, 8), "UNSUPPORTED"),
            ("EGL version", struct.pack("<4I", 10001, 16, 4, 4), "UNSUPPORTED"),
            ("EGL config count", struct.pack("<3I", 10004, 12, 4), "UNSUPPORTED"),
            ("GL string", struct.pack("<5I", 10003, 20, 0x1F03, 0, 0), "UNSUPPORTED"),
            ("coalesced valid reply then unsupported EGL", host_ext(1024) + struct.pack("<4I", 10001, 16, 4, 4), "UNSUPPORTED"),
        ):
            pipe = render(fixture, bob)
            silence(fixture, pipe, set_puid(puid_b))
            fixture.feed(pipe, request, error=reason)
            refusals.append(label)
        require(fixture.feed(draw_b, host_ext(1024)) == empty_capabilities(1024),
                "an unsupported peer changed another live pipe's empty capability reply")
        require(fixture.command(f"CLOSE {process_b}") == "OK CLOSED", "second process close failed")
        fixture.eof()
        return {"scope": "standalone native Rust host fixture; no stock VM attachment, EGL, GLES or frames",
                "qpr2_confirm_i32_le": 100, "distinct_host_issued_puids": 5,
                "stock_host_extensions_opcode": 10069, "checked_exact_capacity_requests": capacities + [0, 3, 1024],
                "qpr2_pre_puid_capacity_verified": 1024,
                "public_extensions_without_registration": True,
                "same_owner_parallel_registration_revocation_isolated": True,
                "reply_layout": "output capacity bytes then signed i32 little-endian result; no checksum",
                "refused_no_wire_reply": refusals, "host_stdio_requests": fixture.calls}
    finally:
        fixture.cleanup()


def main():
    args = argparse.ArgumentParser(description=__doc__)
    args.add_argument("--binary", required=True, type=Path)
    options = args.parse_args()
    try:
        print(json.dumps(exercise(options.binary.resolve(strict=True)), indent=2))
    except (OSError, ValueError, subprocess.SubprocessError) as err:
        print(f"native Gfxstream bootstrap smoke: {err}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
