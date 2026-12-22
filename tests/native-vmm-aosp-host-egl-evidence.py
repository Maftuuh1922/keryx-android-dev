#!/usr/bin/env python3
"""Verify stock Android consumed an initialized driver-backed EGL config response."""

import argparse
import json
from pathlib import Path
import runpy
import sys


BASE = runpy.run_path(str(Path(__file__).with_name("native-vmm-aosp-gpu-evidence.py")))
BOOT = runpy.run_path(str(Path(__file__).with_name("native-vmm-aosp-egl-bootstrap-evidence.py")))
DRIVER, OPENGL, EXTENSION, EXTENSION_READ, PUID_READ, VERSION_READ, BIND = (
    BOOT[k] for k in ("DRIVER","OPENGL","EXTENSION","EXTENSION_READ","PUID_READ","VERSION_READ","BIND")
)
HOST = "AOSP host EGL evidence: real surfaceless driver initialized and pbuffer readback verified"
VERSION = "AOSP host EGL version reply: guest read all 12 initialized-status bytes"
COUNT = "AOSP host EGL config count reply: guest read all 8 bytes"
TABLE = "AOSP host EGL config table reply: guest read complete driver-backed table"
PASS = "AOSP_HOST_EGL_CONFIG_READ=PASS"
ORDER = (DRIVER, OPENGL, EXTENSION, EXTENSION_READ, VERSION_READ, BIND, VERSION, COUNT, TABLE, PASS)
MAX_LOG = 4 << 20


def inspect(lines, status):
    _, legacy = BASE["inspect"](lines, status)
    inherited = {k: bool(legacy[k]) for k in (
        "first_init", "second_init", "userdata_read", "stock_vold_hvc1_mount", "gpu_control_queue")}
    required = [k for k in legacy["required_native_markers_missing"] if k != "AOSP_GPU_PROBE=PASS"]
    wanted = set(ORDER) | {HOST, PUID_READ}
    seen, duplicated = {}, set()
    conflict = False
    for i, line in enumerate(lines):
        if line in (BOOT["EGL_READ"], BOOT["PASS"]):
            conflict = True
        if line in wanted:
            if line in seen:
                duplicated.add(line)
            else:
                seen[line] = i
    required += [k for k in (*ORDER, HOST, PUID_READ) if k not in seen]
    ordered = all(a in seen and b in seen and seen[a] < seen[b] for a,b in zip(ORDER, ORDER[1:]))
    # Process registration is a separate pipe; real host EGL may be initialized at startup.
    independent = (HOST in seen and VERSION in seen and seen[HOST] < seen[VERSION] and
                   DRIVER in seen and PUID_READ in seen and BIND in seen and
                   seen[DRIVER] < seen[PUID_READ] < seen[BIND])
    passed = (status == 0 and all(inherited.values()) and not required and not duplicated
              and ordered and independent and not conflict)
    # Only allowlisted metadata. No raw guest log, vendor strings or paths.
    return passed, {
        "verified": passed,
        "scope": "stock Android guest read real driver-backed EGL version and config; no proof of guest rendering, Home, or framework boot",
        "probe_exit": status,
        "inherited": inherited,
        "required_native_markers_missing": required,
        "duplicate_native_markers": sorted(duplicated),
        "ordered_wire_receipts": ordered,
        "host_initialization_and_process_binding_order": independent,
        "contradictory_unavailable_status": conflict,
        "host_pbuffer_readback": HOST in seen,
        "stock_version_guest_read": VERSION in seen,
        "stock_config_count_guest_read": COUNT in seen,
        "stock_config_table_guest_read": TABLE in seen,
        "terminal_seen": PASS in seen,
    }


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
        print(f"stock AOSP host EGL diagnostic: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
