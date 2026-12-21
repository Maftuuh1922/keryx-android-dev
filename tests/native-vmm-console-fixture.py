#!/usr/bin/env python3
"""Build proof and swapped-port Alpine VirtIO console guest initramfs files."""

import argparse
import hashlib
from pathlib import Path
import runpy
import stat
import subprocess
import sys


ALPINE = runpy.run_path(str(Path(__file__).with_name("alpine-storage-kernel.py")))
CPIO_FILE = runpy.run_path(str(Path(__file__).with_name("build-storage-fixture.py")))["cpio_file"]
# All are built in to the pinned Alpine kernel; no modules, disks, or user-space
# libraries from the Alpine package are needed in either CPIO.
CONFIG = ("CONFIG_PCI", "CONFIG_VIRTIO_PCI", "CONFIG_VIRTIO_CONSOLE", "CONFIG_HVC_DRIVER",
          "CONFIG_HVC_IRQ", "CONFIG_TTY", "CONFIG_SYSFS", "CONFIG_DEVTMPFS",
          "CONFIG_BINFMT_ELF", "CONFIG_BLK_DEV_INITRD", "CONFIG_X86_IOPL_IOPERM")


def put(path, payload):
    with path.open("xb") as output:
        output.write(payload)
    path.chmod(0o444)


def pack_init(data):
    if not data.startswith(b"\x7fELF\x02\x01") or data[18:20] != b"\x3e\x00" or len(data) > (2 << 20):
        raise ValueError("guest /init is not a small Linux x86-64 ELF")
    return b"".join((
        CPIO_FILE(1, "dev", stat.S_IFDIR | 0o755),
        CPIO_FILE(2, "dev/console", stat.S_IFCHR | 0o600, major=5, minor=1),
        CPIO_FILE(3, "dev/null", stat.S_IFCHR | 0o666, major=1, minor=3),
        CPIO_FILE(4, "sys", stat.S_IFDIR | 0o755),
        CPIO_FILE(5, "init", stat.S_IFREG | 0o755, data),
        CPIO_FILE(6, "TRAILER!!!", 0),
    ))


def build(directory, apk=None):
    if apk is None:
        apk = directory / ALPINE["FILENAME"]
        ALPINE["fetch"](apk)
    kernel, _unused_storage_module, version, config = ALPINE["parse_apk"](apk)
    for key in CONFIG:
        if config.get(key) != "y":
            raise ValueError(f"pinned Alpine built-in console config absent: {key}")
    put(directory / "console-bzImage", kernel)
    source = Path(__file__).resolve().with_name("native-vmm-console-pid1.c")
    receipts = []
    for name, flags in (("console-positive", []), ("console-wrong-port", ["-DCONSOLE_WRONG_PORT"])):
        elf = directory / (name + "-init")
        if elf.exists() or elf.is_symlink():
            raise ValueError("refusing to replace any prior guest fixture output")
        subprocess.run(["cc", *flags, "-std=c11", "-Wall", "-Wextra", "-Werror", "-static", "-Os", "-s",
                        "-Wl,--build-id=none", "-o", str(elf), str(source)], check=True, timeout=60)
        archive = pack_init(elf.read_bytes())
        put(directory / (name + ".cpio"), archive)
        receipts.append(f"{name}_initramfs_bytes={len(archive)}\n"
                        f"{name}_initramfs_sha256={hashlib.sha256(archive).hexdigest()}\n")
    print(f"kernel_version={version}\npackage_url={ALPINE['BASE'] + ALPINE['FILENAME']}\n"
          f"pinned_package_sha256={ALPINE['APK_SHA256']}\npinned_bzimage_sha256={ALPINE['IMAGE_SHA256']}\n"
          "provenance=official Alpine HTTPS artifact with independent SHA256 pins; package signature not checked\n"
          "guest_endpoint=0000:00:07.0; 1af4:1043; virtio-pci/virtio_console\n"
          "guest_console_modules=none (compiled into pinned kernel)\n"
          "holdout=exact good hvc1 marker sent to hvc0, different receipt sent to hvc1\n"
          + "".join(f"{key}=y\n" for key in CONFIG) + "".join(receipts), end="")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("fixture", type=Path)
    parser.add_argument("--apk", type=Path, help="copy of the pinned official Alpine APK")
    args = parser.parse_args()
    try:
        build(args.fixture.resolve(), args.apk)
    except (OSError, ValueError, subprocess.SubprocessError) as err:
        sys.exit(f"native VirtIO console fixture: {err}")
