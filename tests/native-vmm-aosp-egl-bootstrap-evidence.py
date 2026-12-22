#!/usr/bin/env python3
"""Verify the stock Android guest received the native Rust EGL_FALSE reply."""

import argparse
import json
from pathlib import Path
import runpy
import sys


BASE = runpy.run_path(str(Path(__file__).with_name("native-vmm-aosp-gpu-evidence.py")))
DRIVER = "AOSP Goldfish driver evidence: driver 4 -> device 2"
OPENGL = "AOSP Goldfish bootstrap request: opengles"
EXTENSION = "AOSP Rust bootstrap extension request: rcGetHostExtensionsString capacity=1024"
EXTENSION_READ = "AOSP Rust bootstrap extension reply: guest read all 1028 bytes"
PUID_READ = "AOSP Rust bootstrap process reply: guest read all 8 PUID bytes"
VERSION_READ = "AOSP Rust control version reply: guest read all 4 ABI bytes"
BIND = "AOSP Rust control binding: live guest PUID accepted"
EGL_READ = "AOSP Rust EGL reply: guest read all 12 unavailable-status bytes"
PASS = "AOSP_EGL_DIAGNOSTIC_READ=PASS"
ORDER = (DRIVER, OPENGL, EXTENSION, EXTENSION_READ, VERSION_READ, BIND, EGL_READ, PASS)
MAX_LOG = 4 * 1024 * 1024


def inspect(lines, status):
    _, upstream = BASE["inspect"](lines, status)
    # This mode emits its own terminal marker instead of the passive GPU one.
    missing = [
        entry for entry in upstream["required_native_markers_missing"]
        if entry != "AOSP_GPU_PROBE=PASS"
    ]
    position = 0
    process_reply = False
    for line in lines:
        # Process registration uses a distinct pipe. It may complete before
        # or after the extension query, but must precede live binding.
        if line == PUID_READ and 0 < position <= ORDER.index(BIND):
            process_reply = True
        if position == len(ORDER) or line != ORDER[position]:
            continue
        if line != BIND or process_reply:
            position += 1
    missing.extend(ORDER[position:])
    if not process_reply:
        missing.append(PUID_READ)
    inherited_keys = (
        "first_init", "second_init", "userdata_read",
        "stock_vold_hvc1_mount", "gpu_control_queue",
    )
    inherited = {key: upstream[key] for key in inherited_keys}
    passed = status == 0 and not missing and all(inherited.values())
    # The report is allowlisted and omits raw guest console lines, actual
    # process IDs, GPAs, and arbitrary graphics strings.
    report = {
        "verified": passed,
        "scope": (
            "stock AOSP received explicit EGL-unavailable status; no EGL "
            "initialization, rendering, frame, Android UI, or boot-complete proof"
        ),
        "probe_exit": status,
        "required_native_markers_missing_or_out_of_order": missing,
        **inherited,
        "goldfish_version_negotiation": DRIVER if position >= 1 else None,
        "stock_opengles_pipe_request": OPENGL if position >= 2 else None,
        "stock_rendercontrol_request": EXTENSION if position >= 3 else None,
        "stock_extension_guest_read": EXTENSION_READ if position >= 4 else None,
        "stock_process_guest_read": PUID_READ if process_reply else None,
        "stock_control_abi_guest_read": VERSION_READ if position >= 5 else None,
        "stock_live_guest_puid_binding": BIND if position >= 6 else None,
        "stock_egl_unavailable_guest_read": EGL_READ if position >= 7 else None,
        "egl_unavailable_bytes_consumed": 12 if position >= 7 else None,
        "terminal_native_marker": PASS if position == len(ORDER) else None,
    }
    return passed, report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--log", type=Path, required=True)
    parser.add_argument("--status", type=int, required=True)
    parser.add_argument("--output", type=Path, required=True)
    arguments = parser.parse_args()
    try:
        with arguments.log.open("rb") as source:
            data = source.read(MAX_LOG + 1)
        if len(data) > MAX_LOG:
            raise ValueError("stock EGL diagnostic log exceeded its bound")
        complete = data[:data.rfind(b"\n") + 1]
        lines = [
            line.removesuffix(b"\r").decode("utf-8", errors="replace")
            for line in complete.split(b"\n")
        ]
        passed, report = inspect(lines, arguments.status)
        with arguments.output.open("x", encoding="utf-8") as output:
            json.dump(report, output, indent=2)
            output.write("\n")
        return 0 if passed else 1
    except (OSError, ValueError) as error:
        print(f"stock AOSP Rust EGL diagnostic: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
