#!/usr/bin/env python3
"""Verify a real stock AOSP guest read of the native Rust bootstrap reply."""

import argparse
import json
from pathlib import Path
import runpy
import sys


BASE = runpy.run_path(str(Path(__file__).with_name("native-vmm-aosp-gpu-evidence.py")))
DRIVER = "AOSP Goldfish driver evidence: driver 4 -> device 2"
OPENGL = "AOSP Goldfish bootstrap request: opengles"
EXTENSION = "AOSP Rust bootstrap extension request: rcGetHostExtensionsString capacity=1024"
READ = "AOSP Rust bootstrap extension reply: guest read all 1028 bytes"
PASS = "AOSP_RENDER_BOOTSTRAP_EXTENSION_READ=PASS"
PUID = "AOSP Rust bootstrap process reply: guest read all 8 PUID bytes"
ORDER = (DRIVER, OPENGL, EXTENSION, READ, PASS)
MAX_LOG = 4 * 1024 * 1024


def inspect(lines, status):
    # Verify the existing exact stock init, encrypted-mapper /data syscall,
    # userdata read and GPU control record independently of the new markers.
    _, upstream = BASE["inspect"](lines, status)
    missing = [
        entry for entry in upstream["required_native_markers_missing"]
        if entry != "AOSP_GPU_PROBE=PASS"
    ]
    position = 0
    process_reply = False
    for line in lines:
        if position < len(ORDER) and line == ORDER[position]:
            position += 1
        elif 0 < position < len(ORDER) and line == PUID:
            process_reply = True
    missing.extend(ORDER[position:])
    proved = tuple(
        upstream[key] for key in (
            "first_init", "second_init", "userdata_read",
            "stock_vold_hvc1_mount", "gpu_control_queue",
        )
    )
    passed = status == 0 and not missing and all(proved)
    # Publish only exact allowlisted typed evidence, not arbitrary HVC1 or
    # COM1 graphics strings or process/GPA/socket information.
    report = {
        "verified": passed,
        "scope": (
            "stock AOSP guest read Rust RenderControl capability reply; "
            "no EGL, rendered frame, Android UI, or boot-complete proof"
        ),
        "probe_exit": status,
        "required_native_markers_missing_or_out_of_order": missing,
        "first_init": upstream["first_init"],
        "second_init": upstream["second_init"],
        "userdata_read": upstream["userdata_read"],
        "stock_vold_hvc1_mount": upstream["stock_vold_hvc1_mount"],
        "gpu_control_queue": upstream["gpu_control_queue"],
        "goldfish_version_negotiation": DRIVER if position >= 1 else None,
        "stock_opengles_pipe_request": OPENGL if position >= 2 else None,
        "stock_rendercontrol_request": EXTENSION if position >= 3 else None,
        "stock_extension_guest_read": READ if position >= 4 else None,
        "bytes_consumed_by_guest": 1028 if position >= 4 else None,
        "stock_process_guest_read_optional": PUID if process_reply else None,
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
            raise ValueError("stock bootstrap diagnostic log exceeded its bound")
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
        print(f"stock AOSP Rust bootstrap diagnostic: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
