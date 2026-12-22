#!/usr/bin/env python3
"""Gate the stock AOSP GPU control probe and export only bounded, typed diagnostics."""

import argparse
from collections import deque
import json
from pathlib import Path
import re
import runpy
import sys


DATA = runpy.run_path(str(Path(__file__).with_name("verify-aosp-data-evidence.py")))
MARKERS = (
    "AOSP_FIRST_STAGE_INIT=SEEN", "AOSP_SECOND_STAGE_INIT=SEEN",
    "AOSP_PCI_SYSTEM_GPT_READ=PASS", "AOSP_PCI_METADATA_IO=SEEN",
    "AOSP_PCI_USERDATA_IO=SEEN", "AOSP_DATA_MOUNT=SEEN",
    "AOSP_DATA_HVC1_EVIDENCE=SEEN", "AOSP_GPU_CONTROL_QUEUE=PASS",
    "AOSP_GPU_PROBE=PASS",
)
GPU = "AOSP PCI GPU control evidence: 0000:00:02.0 completed GET_DISPLAY_INFO (640x480, 1 scanout)"
FLUSH = re.compile(r"^AOSP PCI GPU scanout diagnostic: completed 2D transfer and visible flush "
                   r"\([1-9][0-9]{0,3}x[1-9][0-9]{0,3}\); content unverified$")
GRAPHICS = re.compile(r"^AOSP guest (COM1|HVC1) graphics diagnostic: (.+)$")
GRAPHICS_TOPIC = re.compile(
    r"(?<![A-Za-z0-9_])(?:surfaceflinger|hwcomposer|graphics[. -]composer|"
    r"composer(?:3|[-_.][A-Za-z0-9_.-]+)|hwc|(?:lib)?egl(?:_emulation)?|gralloc|"
    r"renderengine|hostconnection|vulkan|virtio[_-]gpu|virtio GPU|"
    r"goldfish[-_ ](?:egl|gfx|gpu)|gfxstream|drm)(?![A-Za-z0-9_])", re.I)
ANSI = re.compile(r"\x1b\[[0-?]*[ -/]*[@-~]")
INITSF = re.compile(r"\binit:\s+Service 'surfaceflinger'(?: \(pid [0-9]+\))? "
                    r"((?:received|killed by) signal [0-9]+|received SIG[A-Z0-9]+|"
                    r"exited with status -?[1-9][0-9]*)\b")
BACKEND = re.compile(
    r"^[0-9]{2}-[0-9]{2} [0-9:.]+ [0-9]+ [0-9]+ [EF] GFXSTREAM : "
    r"(?:\[(?:QemuPipeStream|HostConnection|eglDisplay)\.cpp\([0-9]+\)\] )?"
    r"(?:Failed to connect to opengles pipe|Failed to establish connection with the host|"
    r"Failed to connect to host \((?:QemuPipeStream|VirtioGpu)\))\.?$")


def ascii_one_line(text):
    """Drop terminal controls and ambiguity, never echo an unsanitized guest line."""
    return " ".join("".join(char if " " <= char <= "~" else " " for char in
                          ANSI.sub("", text)).split())[:320]


def inspect(lines, status):
    first = second = mounted = read = gpu = flush = None
    markers = set()
    graphics = deque(maxlen=32)
    lifecycle = deque(maxlen=8)
    backend = deque(maxlen=8)
    for line in lines:
        if line in MARKERS:
            markers.add(line)
        if first is None and DATA["FIRST"].fullmatch(line):
            first = ascii_one_line(line)
        if first and second is None and DATA["SECOND"].fullmatch(line):
            second = ascii_one_line(line)
        if second and mounted is None and DATA["HVC_MOUNT"].fullmatch(line):
            mounted = ascii_one_line(line)
        if line == DATA["USERDATA_IO"]:
            read = line
        if line == GPU:
            gpu = line
        if FLUSH.fullmatch(line):
            flush = line
        match = GRAPHICS.fullmatch(line)
        if match:
            transport, payload = match.groups()
            payload = ascii_one_line(payload)
            if GRAPHICS_TOPIC.search(payload):
                graphics.append({"transport": transport, "message": payload})
                if transport == "HVC1" and second and BACKEND.fullmatch(payload):
                    backend.append(payload)
                # A real init service SIG/exit record is a termination observation,
                # but it does not establish the reason, especially after a restart.
                exit_log = INITSF.search(payload)
                if transport == "COM1" and second and exit_log:
                    lifecycle.append({"transport": transport, "event": exit_log.group(1),
                                      "message": payload})
    missing = [marker for marker in MARKERS if marker not in markers]
    passed = status == 0 and not missing and all((first, second, mounted, read, gpu))
    report = {
        "verified": passed,
        "scope": "stock AOSP GPU controlq recognition and encrypted /data; not rendered pixels or framework/UI",
        "probe_exit": status,
        "required_native_markers_missing": missing,
        "first_init": first, "second_init": second,
        "userdata_read": read, "stock_vold_hvc1_mount": mounted,
        "gpu_control_queue": gpu,
        "gpu_transfer_flush_content_unverified": flush,
        "graphics_lifecycle_not_pass_criteria": list(lifecycle),
        "graphics_diagnostics_not_pass_criteria": list(graphics),
        "stock_gfxstream_connection_failures_not_pass_criteria": list(backend),
    }
    return passed, report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--log", type=Path, required=True)
    parser.add_argument("--status", type=int, required=True)
    parser.add_argument("--output", type=Path, required=True)
    options = parser.parse_args()
    try:
        max_log = 4 * 1024 * 1024
        with options.log.open("rb") as stream:
            data = stream.read(max_log + 1)
        if len(data) > max_log:
            raise ValueError("probe diagnostic log exceeded the bound")
        # A prefix truncated by a process kill is never a complete proof line.
        complete = data[:data.rfind(b"\n") + 1]
        lines = (line.removesuffix(b"\r").decode("utf-8", errors="replace") for line in complete.split(b"\n"))
        passed, report = inspect(lines, options.status)
        with options.output.open("x", encoding="utf-8") as output:
            json.dump(report, output, indent=2)
            output.write("\n")
        return 0 if passed else 1
    except (OSError, ValueError) as error:
        print(f"stock AOSP GPU diagnostic: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
