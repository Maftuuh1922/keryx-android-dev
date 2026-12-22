#!/usr/bin/env python3
"""Verify actual Linux/KVM Goldfish RGBA reads, including a one-byte holdout."""

import argparse
import json
import re
from pathlib import Path
import sys


MAX_LOG = 4 * 1024 * 1024
NEGOTIATION = "Goldfish renderer driver evidence: driver 4 -> device 2"
DRIVER = "Goldfish fixture PIO: GOLDFISH_FIXTURE_DRIVER=GFSH0003/goldfish_pipe"
HOST = "Goldfish renderer evidence: live PUID, 2 clears, 1 flush, 60 actual RGBA bytes read"
GUEST = "Goldfish renderer guest receipt: NATIVE_GOLDFISH_RENDER_{}=1"
PASS = "GOLDFISH_RENDER_SMOKE=PASS"
HOLDOUT = (
    "android-agent-native-vmm: Goldfish renderer holdout reached guest, "
    "but expected pixels differ"
)
ROLES = {"pattern-a": "A", "pattern-b": "B", "holdout": "HOLDOUT"}


# Only fixed, allowlisted diagnostic categories can leave the isolated log.
# No raw guest/kernel text, paths, or numeric PUIDs are retained.
ERROR_PREFIXES = (
    "invalid renderer fixture pattern", "expected --kernel BZIMAGE --initramfs NEWC",
    "select an explicit renderer fixture pattern", "unknown Goldfish renderer fixture pattern",
    "open Linux fixture", "Linux fixture", "not an x86 Linux bzImage",
    "requires the trusted newc", "kernel/initramfs placement",
    "cannot open /dev/kvm", "open /dev/kvm", "KVM_GET_API_VERSION", "KVM_CREATE_VM", "KVM_CREATE_VCPU", "KVM_SET_",
    "mmap", "KVM_RUN", "guest exited before", "Goldfish renderer guest receipt",
    "renderer fixture", "Goldfish renderer receipt", "native KVM worker",
    "cannot start native VMM worker", "cannot locate native VMM executable",
)

def classify_error(line):
    p="android-agent-native-vmm: "
    if not line.startswith(p) or line==HOLDOUT:
        return None
    payload=line[len(p):]
    match=re.fullmatch(r"guest Goldfish fixture reported GOLDFISH_FIXTURE_FAIL=([a-zA-Z0-9_-]{1,64}) errno=-?[0-9]{1,10}", payload)
    if match:
        return "fixture-pid1:" + match.group(1)
    for prefix in ERROR_PREFIXES:
        if payload.startswith(prefix):
            return prefix
    return "unclassified native VMM error"

def inspect(lines, status, role):
    suffix = ROLES[role]
    receipt = GUEST.format(suffix)
    terminal = HOLDOUT if role == "holdout" else PASS
    expected = (NEGOTIATION, DRIVER, HOST, receipt, terminal)
    seen = {marker: [] for marker in expected}
    forbidden = {GUEST.format(other) for other in ROLES.values() if other != suffix}
    forbidden.add(PASS if role == "holdout" else HOLDOUT)
    wrong_result = False
    error_categories = set()
    for index, line in enumerate(lines):
        if line in seen:
            seen[line].append(index)
        if line in forbidden:
            wrong_result = True
        category=classify_error(line)
        if category is not None:
            error_categories.add(category)
    missing_or_repeated = [marker for marker in expected if len(seen[marker]) != 1]
    order_correct = not missing_or_repeated and all(
        seen[earlier][0] < seen[later][0] for earlier, later in zip(expected, expected[1:])
    )
    expected_status = 1 if role == "holdout" else 0
    verified = status == expected_status and order_correct and not wrong_result
    return {
        "verified": verified,
        "scope": "Linux matched Goldfish driver, native Rust offscreen fixture; not Android",
        "expected_process_exit": expected_status,
        "observed_process_exit": status,
        "native_failure_categories": sorted(error_categories),
        "missing_or_repeated_markers": missing_or_repeated,
        "contradictory_result_marker_seen": wrong_result,
        "evidence_order_verified": order_correct,
        "driver_negotiated_4_to_2": len(seen[NEGOTIATION]) == 1,
        "driver_bound": len(seen[DRIVER]) == 1,
        "host_observed_clear_commands": 2 if len(seen[HOST]) == 1 else None,
        "host_observed_flush_commands": 1 if len(seen[HOST]) == 1 else None,
        "host_observed_guest_read_rgba_bytes": 60 if len(seen[HOST]) == 1 else None,
        "guest_pixel_comparison_receipt": receipt if len(seen[receipt]) == 1 else None,
        "terminal": terminal if len(seen[terminal]) == 1 else None,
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
    for role in ROLES:
        parser.add_argument(f"--{role}", type=Path)
        parser.add_argument(f"--{role}-status", type=int)
    parser.add_argument("--single-role", choices=tuple(ROLES))
    parser.add_argument("--single-log", type=Path)
    parser.add_argument("--single-status", type=int)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    report = {}
    roles = (args.single_role,) if args.single_role else tuple(ROLES)
    for role in roles:
        name = role.replace("-", "_")
        status = args.single_status if args.single_role else getattr(args, f"{name}_status")
        path = args.single_log if args.single_role else getattr(args, name)
        if path is None or status is None:
            parser.error("each selected role needs its own log and status")
        try:
            report[role] = inspect(read_complete(path), status, role)
        except (OSError, ValueError):
            report[role] = {
                "verified": False,
                "observed_process_exit": status,
                "failure": "Log missing, unreadable, or over the 4 MiB bound",
            }
    verified = all(result["verified"] for result in report.values())
    try:
        with args.output.open("x", encoding="utf-8") as output:
            json.dump({"verified": verified, "cases": report}, output, indent=2)
            output.write("\n")
    except OSError:
        print("Goldfish renderer verifier: could not create the typed report", file=sys.stderr)
        return 1
    return 0 if verified else 1


if __name__ == "__main__":
    sys.exit(main())
