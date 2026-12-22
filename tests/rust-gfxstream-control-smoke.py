#!/usr/bin/env python3
"""Check opt-in RenderControl ABI and explicitly unavailable EGL using real Rust stdio."""

import argparse
import json
from pathlib import Path
import runpy
import struct
import subprocess
import sys


OLD = runpy.run_path(str(Path(__file__).with_name("rust-gfxstream-bootstrap-smoke.py")))
require = OLD["require"]
register = OLD["register"]
render = OLD["render"]
silence = OLD["silence"]
set_puid = OLD["set_puid"]
host_ext = OLD["host_ext"]
empty_capabilities = OLD["empty_capabilities"]

# Exact checksum-off QPR2 RenderControl requests. The 10000 reply reports
# a control protocol version only, never an EGL or GLES implementation.
CONTROL = bytes.fromhex("1027000008000000")
EGL_VERSION = bytes.fromhex("11270000100000000400000004000000")
EGL_CONFIG_COUNT = bytes.fromhex("142700000c00000004000000")
EGL_VENDOR, EGL_EXTENSIONS = 0x3053, 0x3055
VERSION_BYTES = b"\x01\x00\x00\x00"
EGL_VERSION_UNAVAILABLE = bytes(12)


def egl_string(name, capacity, copied=None):
    return struct.pack("<5I", 10002, 20, name, capacity, capacity if copied is None else copied)


class ControlFixture(OLD["Fixture"]):
    def __init__(self, executable):
        self.proc = subprocess.Popen([str(executable), "--stdio-fixture", "--control-diagnostics"],
                                     stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                     stderr=subprocess.PIPE, bufsize=0)
        self.buffer = bytearray()
        self.calls = 0


def verify_legacy_isolation(executable):
    fixture = OLD["Fixture"](executable)
    try:
        owner = fixture.owner()
        _, puid = register(fixture, owner)
        for request in (CONTROL, EGL_VERSION, egl_string(EGL_EXTENSIONS, 1024)):
            pipe = render(fixture, owner)
            silence(fixture, pipe, set_puid(puid))
            fixture.feed(pipe, request, error="UNSUPPORTED")
        fixture.eof()
        return [10000, 10001, 10002]
    finally:
        fixture.cleanup()


def verified_binding(fixture, owner, puid):
    pipe = render(fixture, owner)
    silence(fixture, pipe, set_puid(puid))
    require(fixture.bound(pipe) == puid, "render pipe did not bind a real live PUID")
    return pipe


def exercise(executable):
    baseline = verify_legacy_isolation(executable)
    fixture = ControlFixture(executable)
    refusals = []
    try:
        owner, peer = fixture.owner(), fixture.owner()
        pipe = render(fixture, owner)
        process, puid = register(fixture, owner, split=True)
        require(fixture.bound(pipe) is None, "process registration implicitly bound the graphics pipe")
        # QPR2 HostConnection asks capabilities, ABI version and binds PUID.
        # eglDisplay independently asks ABI version again before 10001.
        for _ in range(2):
            require(fixture.feed(pipe, host_ext(1024)) == empty_capabilities(1024), "wrong stock capability bytes")
        silence(fixture, pipe, CONTROL[:3])
        require(fixture.feed(pipe, CONTROL[3:]) == VERSION_BYTES, "10000 did not return exact signed LE control version")
        require(fixture.bound(pipe) is None, "control version implicitly bound the graphics pipe")
        silence(fixture, pipe, set_puid(puid)[:-1])
        silence(fixture, pipe, set_puid(puid)[-1:])
        require(fixture.bound(pipe) == puid, "10033 did not retain the authenticated live PUID")
        require(fixture.feed(pipe, CONTROL) == VERSION_BYTES, "bound display's second 10000 returned a different ABI")

        silence(fixture, pipe, EGL_VERSION[:13])
        version = fixture.feed(pipe, EGL_VERSION[13:])
        require(version == EGL_VERSION_UNAVAILABLE and struct.unpack("<iii", version) == (0, 0, 0),
                "10001 must report EGL major/minor zero and explicit EGL_FALSE, not an EGL version")
        caps = ((EGL_EXTENSIONS, 0), (EGL_VENDOR, 1), (EGL_EXTENSIONS, 1024), (EGL_VENDOR, 17))
        for query, capacity in caps:
            request = egl_string(query, capacity)
            silence(fixture, pipe, request[:15])
            result = fixture.feed(pipe, request[15:])
            require(result == bytes(capacity + 4) and struct.unpack_from("<i", result, capacity) == (0,),
                    f"10002 must return only zero output bytes and zero length ({capacity} requested)")
        combined = fixture.feed(pipe, EGL_VERSION + egl_string(EGL_EXTENSIONS, 3))
        require(combined == bytes(19), "coalesced explicit-unavailable EGL replies changed order or lengths")

        for opcode, request in ((10001, EGL_VERSION), (10002, egl_string(EGL_VENDOR, 2))):
            unbound = render(fixture, owner)
            require(fixture.feed(unbound, CONTROL) == VERSION_BYTES, "public ABI was lost on unbound pipe")
            fixture.feed(unbound, request, error="OWNER_REQUIRED")
            refusals.append(f"unbound {opcode}")
        _, peer_puid = register(fixture, peer)
        require(puid != peer_puid, "registry reused a process id across owners")
        foreign = render(fixture, peer)
        fixture.feed(foreign, set_puid(puid), error="INVALID_PUID")
        refusals.append("foreign PUID")
        for label, req, why in (
            ("10001 mismatched output slots", struct.pack("<4I", 10001, 16, 4, 8), "WIRE"),
            ("10002 mismatched output capacity", egl_string(EGL_VENDOR, 4, 3), "WIRE"),
            ("10002 over-limit output", egl_string(EGL_VENDOR, 65537), "WIRE"),
            ("10002 negative signed capacity", egl_string(EGL_VENDOR, 0xFFFFFFFF), "WIRE"),
            ("unsupported EGL config fetch", EGL_CONFIG_COUNT, "UNSUPPORTED"),
            ("atomic reply suppression on unsupported coalesced command", EGL_VERSION + EGL_CONFIG_COUNT, "UNSUPPORTED"),
        ):
            bad = verified_binding(fixture, owner, puid)
            fixture.feed(bad, req, error=why)
            refusals.append(label)
        require(fixture.bound(pipe) == puid and fixture.feed(pipe, EGL_VERSION) == EGL_VERSION_UNAVAILABLE,
                "a rejected peer request affected the real binding or EGL-negative reply")
        require(fixture.command(f"CLOSE {process}") == "OK CLOSED", "registered process pipe close failed")
        require(fixture.bound(pipe) is None, "a closed live registration left EGL diagnostics bound")
        fixture.feed(pipe, EGL_VERSION, error="OWNER_REQUIRED")
        refusals.append("revoked owner registration")
        fixture.eof()
        return {"scope": "standalone Rust control diagnostics: no EGL/GLES initialization, Android guest or frame",
                "default_mode_still_refuses": baseline,
                "verified_qpr2_order_in_host_fixture": [10069, 10069, 10000, 10033, 10000, 10001],
                "render_control_protocol_version": 1,
                "version_reply_hex": VERSION_BYTES.hex(), "bound_real_registry_puid": True,
                "egl_major": 0, "egl_minor": 0, "egl_version_available": False,
                "egl_string_returned_length": 0,
                "exact_zero_padded_string_capacities": [capacity for _, capacity in caps] + [3],
                "refused_without_wire_reply": refusals, "opt_in_host_stdio_requests": fixture.calls}
    finally:
        fixture.cleanup()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", required=True, type=Path)
    args = parser.parse_args()
    try:
        print(json.dumps(exercise(args.binary.resolve(strict=True)), indent=2))
    except (OSError, ValueError, subprocess.SubprocessError) as err:
        print(f"native Gfxstream control diagnostics smoke: {err}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
