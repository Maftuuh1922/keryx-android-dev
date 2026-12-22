#!/usr/bin/env python3
"""Require a real original AOSP opengles pipe request, not a rendered-frame claim."""

import argparse
import json
from pathlib import Path
import runpy
import sys


BASE = runpy.run_path(str(Path(__file__).with_name("native-vmm-aosp-gpu-evidence.py")))
DRIVER = "AOSP Goldfish driver evidence: driver 4 -> device 2"
GL = "AOSP Goldfish guest request: opengles (transport only; no reply)"
AUXILIARY = "AOSP Goldfish guest request: GLProcessPipe (transport only; no reply)"
CLOSE = "AOSP Goldfish pipe closure: opengles (transport CLOSED; zero reply bytes)"
REPLY_PREFIX = "AOSP_GOLDFISH_REPLY_BYTES="
REQUIRED = ("AOSP_GOLDFISH_REQUEST=SEEN", "AOSP_GOLDFISH_REPLY_BYTES=0", "AOSP_GOLDFISH_PROBE=PASS")


def inspect(lines, exit_status):
    # Reuse the independent exact GPU and encrypted-mapper HVC gates. The
    # older command's terminal PASS is not produced by this distinct command;
    # all its underlying native init, storage and GPU evidence is still needed.
    _, base = BASE["inspect"](lines, exit_status)
    missing = [name for name in base["required_native_markers_missing"] if name != "AOSP_GPU_PROBE=PASS"]
    driver, request, auxiliary, closed = None, None, None, None
    markers = set()
    invalid_reply_counter = False
    for line in lines:
        if line.startswith(REPLY_PREFIX) and line != "AOSP_GOLDFISH_REPLY_BYTES=0":
            invalid_reply_counter = True
        if line in REQUIRED:
            markers.add(line)
        elif line == DRIVER:
            driver = line
        elif driver and line == GL:
            request = line
        elif driver and line == AUXILIARY:
            auxiliary = line
        elif request and line == CLOSE:
            closed = line
    missing.extend(token for token in REQUIRED if token not in markers)
    preserved = (base["first_init"], base["second_init"], base["userdata_read"],
                 base["stock_vold_hvc1_mount"], base["gpu_control_queue"])
    passed = exit_status == 0 and not missing and not invalid_reply_counter and all((*preserved, driver, request))
    base.update({"verified": passed, "required_native_markers_missing": missing,
                 "scope": "stock AOSP opengles request only; passive transport, no graphics reply, frame or UI claim",
                 "goldfish_version_negotiation": driver, "stock_opengles_pipe_request": request,
                 "native_graphics_reply_bytes": 0 if "AOSP_GOLDFISH_REPLY_BYTES=0" in markers else None,
                 "unexpected_graphics_reply_counter": invalid_reply_counter,
                 "host_transport_closure_not_graphics_reply": closed,
                 "other_named_pipe_not_pass_criteria": auxiliary})
    return passed, base


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--log", type=Path, required=True)
    parser.add_argument("--status", type=int, required=True)
    parser.add_argument("--output", type=Path, required=True)
    arguments = parser.parse_args()
    try:
        cap = 4 * 1024 * 1024
        with arguments.log.open("rb") as source:
            data = source.read(cap + 1)
        if len(data) > cap:
            raise ValueError("stock probe diagnostic log exceeded the bound")
        complete = data[:data.rfind(b"\n") + 1]
        lines = [line.removesuffix(b"\r").decode("utf-8", errors="replace") for line in complete.split(b"\n")]
        passed, report = inspect(lines, arguments.status)
        with arguments.output.open("x", encoding="utf-8") as target:
            json.dump(report, target, indent=2)
            target.write("\n")
        return 0 if passed else 1
    except (OSError, ValueError) as error:
        print(f"stock AOSP Goldfish diagnostic: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
