#!/usr/bin/env python3
"""Check exact stock guest /data mount evidence without accepting setup hints."""

import argparse
import json
from pathlib import Path
import re
import sys


REQUIRED = (
    "AOSP_FIRST_STAGE_INIT=SEEN", "AOSP_PCI_SYSTEM_GPT_READ=PASS",
    "AOSP_PCI_METADATA_IO=SEEN", "AOSP_SECOND_STAGE_INIT=SEEN",
    "AOSP_PCI_USERDATA_IO=SEEN", "AOSP_DATA_MOUNT=SEEN", "AOSP_DATA_PROBE=PASS",
)
FIRST = re.compile(r"^AOSP guest COM1 first-stage evidence: .*\binit: init first stage started!$")
SECOND = re.compile(r"^AOSP guest COM1 second-stage evidence: .*\binit: init second stage started!$")
MOUNT = re.compile(r"^AOSP guest COM1 /data mount evidence: .*\b(?:vold|init):\s+\[libfs_mgr\]\s*"
                   r"__mount\(source=/dev(?:/block)?/dm-[0-9]+,target=/data,type=ext4\)=0(?:: [^\r\n]*)?$")
USERDATA_IO = "AOSP PCI userdata evidence: 0000:00:05.0 completed a userdata disk read"
PARTIAL = re.compile(r"(?:\[vdc\]|\b(?:vold|KeyMint|keystore2|dm-default-key|fs_mgr|apexd)\b|"
                     r"target=/data|metadata encryption|SELinux policy|init second stage)", re.I)
RAW_TIMESTAMP = re.compile(r"^\[\s*[0-9]+\.[0-9]+\]\s")


def evidence(lines, status):
    first = second = mounted = userdata_io = None
    seen = set()
    trace = []
    for line in lines:
        if line in REQUIRED:
            seen.add(line)
        if not first and FIRST.fullmatch(line):
            first = line
        if first and not second and SECOND.fullmatch(line):
            second = line
        if second and not mounted and MOUNT.fullmatch(line):
            mounted = line
        if line == USERDATA_IO:
            userdata_io = line
        if (line.startswith("AOSP guest COM1") or RAW_TIMESTAMP.match(line)) and PARTIAL.search(line):
            trace.append(line[:500])
            trace = trace[-32:]
    missing = [line for line in REQUIRED if line not in seen]
    report = {"scope": "stock encrypted mapper ext4 mount syscall, not framework or UI",
              "probe_status": status, "first_stage_line": first, "second_stage_line": second,
              "userdata_io_line": userdata_io,
              "metadata_encrypted_data_mount_syscall_line": mounted, "missing_native_markers": missing,
              "partial_guest_logs_not_mount_proof": trace}
    return status == 0 and not missing and all((first, second, mounted, userdata_io)), report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--log", type=Path, required=True)
    parser.add_argument("--status", type=int, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    try:
        with args.log.open("rb") as raw:
            data = raw.read(4 * 1024 * 1024 + 1)
        if len(data) > 4 * 1024 * 1024:
            raise ValueError("native/AOSP proof log exceeds 4 MiB")
        passed, report = evidence(data.decode(errors="replace").splitlines(), args.status)
        with args.output.open("x", encoding="utf-8") as result:
            json.dump(report, result, indent=2)
            result.write("\n")
    except (OSError, ValueError) as err:
        print(f"AOSP data evidence: {err}", file=sys.stderr)
        return 1
    print("Genuine encrypted-mapper /data mount syscall observed." if passed
          else "Stock AOSP /data mount proof is incomplete; see guest diagnostics.")
    return 0 if passed else 1


if __name__ == "__main__":
    sys.exit(main())
