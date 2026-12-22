#!/usr/bin/env python3
"""Verify a real Linux/KVM Goldfish textured composite and its exact guest pixel receipt."""

import argparse
import json
from pathlib import Path
import re
import sys


MAX_LOG = 4 * 1024 * 1024
ROLES = {"pattern-a": "A", "pattern-b": "B", "holdout": "HOLDOUT"}
NEGOTIATION = "Goldfish texture driver evidence: driver 4 -> device 2"
DRIVER = "Goldfish fixture PIO: GOLDFISH_FIXTURE_DRIVER=GFSH0003/goldfish_pipe"
HOST = (
    "Goldfish texture evidence: live PUID, 2 compiled shaders, 1 linked program, "
    "1 texture upload (16 bytes), 1 clear, 1 textured draw, 1 flush, 192 actual RGBA bytes read"
)
GUEST = "Goldfish texture guest receipt: NATIVE_GOLDFISH_TEXTURE_{}=1"
PASS = "GOLDFISH_TEXTURE_SMOKE=PASS"
ERROR = "android-agent-native-vmm: "
HOLDOUT = ERROR + "Goldfish texture holdout reached guest, but expected pixels differ"
GENERIC_HOLDOUT = ERROR + "native KVM worker failed (exit status: 1)"

_ERROR_PREFIXES = (
    ("open /dev/kvm", "KVM access"),
    ("open Linux fixture", "Linux input open"),
    ("Linux fixture", "Linux input"),
    ("KVM_CREATE_VM", "KVM VM creation"),
    ("KVM_CREATE_VCPU", "KVM vCPU creation"),
    ("KVM_SET_", "KVM setup"),
    ("KVM_RUN", "KVM run"),
    ("mmap", "KVM mapping"),
    ("guest exited before", "early guest exit"),
    ("guest Goldfish fixture reported", "guest fixture error"),
    ("texture fixture", "texture fixture error"),
    ("Goldfish texture", "texture evidence error"),
    ("native KVM worker", "native KVM worker"),
)
_GUEST_ERROR = re.compile(
    r"guest Goldfish fixture reported GOLDFISH_FIXTURE_FAIL=([a-zA-Z0-9_-]{1,64}) errno=-?[0-9]{1,10}"
)


def inspect(lines, status, role):
    receipt = GUEST.format(ROLES[role])
    terminal = HOLDOUT if role == "holdout" else PASS
    expected = (NEGOTIATION, DRIVER, HOST, receipt, terminal)
    # Bound storage even if a malformed log repeats one exact marker.
    first = {}
    repeated = set()
    forbidden = {GUEST.format(other) for other in ROLES.values() if other != ROLES[role]}
    forbidden.add(PASS if role == "holdout" else HOLDOUT)
    wrong_result = False
    errors = set()
    for index, line in enumerate(lines):
        if line in expected:
            if line in first:
                repeated.add(line)
            else:
                first[line] = index
        if line in forbidden:
            wrong_result = True
        if not line.startswith(ERROR) or line == HOLDOUT:
            continue
        if role == "holdout" and line == GENERIC_HOLDOUT:
            continue
        payload = line[len(ERROR):]
        # Never export arbitrary wrapper/kernel text, paths, IDs, or data.
        match = _GUEST_ERROR.fullmatch(payload)
        if match and match[1] == "render-expected-holdout-mismatch":
            errors.add("incorrect holdout scenario")
        else:
            errors.add(next((category for prefix, category in _ERROR_PREFIXES
                             if payload.startswith(prefix)), "unclassified native VMM error"))
    missing_or_repeated = [marker for marker in expected if marker not in first or marker in repeated]
    ordered = not missing_or_repeated and all(
        first[a] < first[b] for a, b in zip(expected, expected[1:])
    )
    expected_status = 1 if role == "holdout" else 0
    verified = status == expected_status and ordered and not wrong_result and not errors
    host_counts = None
    if HOST in first and HOST not in repeated:
        host_counts = {
            "compiled_shaders": 2, "linked_programs": 1, "source_texture_uploads": 1,
            "source_texture_upload_bytes": 16, "clears": 1, "textured_draws": 1,
            "flushes": 1, "guest_read_rgba_bytes": 192,
        }
    return {
        "verified": verified,
        "scope": ("Linux KVM and matched Goldfish driver; bounded Rust offscreen texture "
                  "sampling and alpha composition, no Android or general EGL proof"),
        "role": role,
        "dimensions": [8, 6],
        "source_texture_dimensions": [2, 2],
        "expected_process_exit": expected_status,
        "observed_process_exit": status,
        "required_markers_missing_or_repeated": missing_or_repeated,
        "failure_categories": sorted(errors),
        "contradictory_result_marker_seen": wrong_result,
        "evidence_order_verified": ordered,
        "driver_negotiated_4_to_2": NEGOTIATION in first and NEGOTIATION not in repeated,
        "driver_bound": DRIVER in first and DRIVER not in repeated,
        "host_observed": host_counts,
        "guest_pixel_comparison_receipt": receipt if receipt in first and receipt not in repeated else None,
        "terminal": terminal if terminal in first and terminal not in repeated else None,
    }


def read_complete(path):
    with path.open("rb") as source:
        data = source.read(MAX_LOG + 1)
    if len(data) > MAX_LOG:
        raise ValueError("guest log exceeds the 4 MiB bound")
    complete = data[:data.rfind(b"\n") + 1]
    return (
        line.removesuffix(b"\r").decode("utf-8", errors="replace")
        for line in complete.split(b"\n")
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--role", choices=tuple(ROLES), required=True)
    parser.add_argument("--log", type=Path, required=True)
    parser.add_argument("--status", type=int, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    try:
        report = inspect(read_complete(args.log), args.status, args.role)
    except (OSError, ValueError):
        report = {
            "verified": False,
            "role": args.role,
            "observed_process_exit": args.status,
            "failure_categories": ["isolated guest log missing, unreadable, or over 4 MiB"],
        }
    try:
        with args.output.open("x", encoding="utf-8") as output:
            json.dump(report, output, indent=2)
            output.write("\n")
    except OSError:
        print("Goldfish texture verifier: could not create the typed report", file=sys.stderr)
        return 1
    return 0 if report["verified"] else 1


if __name__ == "__main__":
    sys.exit(main())
