#!/usr/bin/env python3
"""Wrap a pinned SDK Linux kernel/matching driver with a minimal non-Android PID1."""

import argparse
import hashlib
import json
from pathlib import Path
import re
import runpy
import stat
import subprocess
import sys


ABI = b"6.12.81-android16-6-g4f69fc7b210c-ab16167562"
KERNEL_BYTES = 23749632
KERNEL_SHA = "b044f78db74915d62f87d70824538e6061c923883c808af88b905af41cee12be"
MODULE_BYTES = 28008
MODULE_SHA = "e08cf0ceab65976c59a269eb45aed670ca8f669831ccb7fd55739ee1627cd976"


def official(path, size, sha):
    data = path.lstat()
    if not stat.S_ISREG(data.st_mode) or data.st_size != size:
        raise ValueError(f"unexpected size or not a regular file: {path.name}")
    with path.open("rb") as handle:
        payload = handle.read(size + 1)
    if len(payload) != size or hashlib.sha256(payload).hexdigest() != sha:
        raise ValueError(f"stock component does not match its SHA256 pin: {path.name}")
    return payload


def attr(module, key):
    found = re.search(rb"(?:^|\x00)" + key + rb"=([^\x00]*)\x00", module)
    if not found:
        raise ValueError(f"stock kernel module has no {key.decode('ascii')} metadata")
    return found[1]


def build(folder):
    src = Path(__file__).resolve().parent
    cpio = runpy.run_path(str(src / "build-storage-fixture.py"))["cpio_file"]
    kernel = official(folder / "aosp-bzImage", KERNEL_BYTES, KERNEL_SHA)
    driver = official(folder / "goldfish_pipe.ko", MODULE_BYTES, MODULE_SHA)
    version_off = 0x200 + int.from_bytes(kernel[0x20E:0x210], "little")
    kernel_version = kernel[version_off:version_off + 512].split(b"\0", 1)[0]
    if kernel[0x202:0x206] != b"HdrS" or not kernel_version.startswith(ABI + b" "):
        raise ValueError("unexpected x86 bzImage version")
    if (driver[:6] != b"\x7fELF\x02\x01" or driver[18:20] != b"\x3e\x00"
            or attr(driver, b"name") != b"goldfish_pipe" or attr(driver, b"depends")
            or not attr(driver, b"vermagic").startswith(ABI + b" ")
            or not re.search(rb"\x00alias=acpi\*:GFSH0003:\*\x00", driver)):
        raise ValueError("unexpected stock Goldfish driver ABI/ACPI/dependencies")
    exe = folder / "goldfish-init"
    archive = folder / "goldfish-initramfs.cpio"
    if exe.exists() or exe.is_symlink() or archive.exists() or archive.is_symlink():
        raise ValueError("refusing to replace existing Goldfish fixture outputs")
    subprocess.run(["cc", "-std=c11", "-Wall", "-Wextra", "-Werror", "-static", "-Os", "-s",
                    "-Wl,--build-id=none", "-o", str(exe), str(src / "native-vmm-goldfish-pid1.c")],
                   check=True, timeout=60)
    init = exe.read_bytes()
    if init[:6] != b"\x7fELF\x02\x01" or init[18:20] != b"\x3e\x00" or len(init) > 2 << 20:
        raise ValueError("invalid primitive Linux PID 1")
    body = b"".join((cpio(1, "dev", stat.S_IFDIR | 0o755),
                     cpio(2, "dev/console", stat.S_IFCHR | 0o600, major=5, minor=1),
                     cpio(3, "dev/null", stat.S_IFCHR | 0o666, major=1, minor=3),
                     cpio(4, "sys", stat.S_IFDIR | 0o755), cpio(5, "modules", stat.S_IFDIR | 0o755),
                     cpio(6, "init", stat.S_IFREG | 0o755, init),
                     cpio(7, "modules/goldfish_pipe.ko", stat.S_IFREG | 0o644, driver), cpio(8, "TRAILER!!!", 0)))
    with archive.open("xb") as output:
        output.write(body)
    print(json.dumps({"scope": "minimal Linux PID 1, not Android init, no Android guest userspace",
                      "kernel_sha256": KERNEL_SHA, "kernel_version": kernel_version.decode("ascii"),
                      "stock_module_sha256": MODULE_SHA, "stock_module_bytes": MODULE_BYTES,
                      "stock_module_vermagic": attr(driver, b"vermagic").decode("ascii"),
                      "fixture_acpi_hid": "GFSH0003", "fixture_mmio": "0xd8000000/4096",
                      "fixture_gsi": 10, "raw_guest_initramfs_bytes": len(body),
                      "raw_guest_initramfs_sha256": hashlib.sha256(body).hexdigest()}, indent=2))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("fixture_dir", type=Path, help="existing private directory with verified aosp-bzImage and goldfish_pipe.ko")
    args = parser.parse_args()
    try:
        build(args.fixture_dir.resolve())
    except (OSError, ValueError, subprocess.SubprocessError) as err:
        sys.exit(f"Goldfish Linux fixture: {err}")
