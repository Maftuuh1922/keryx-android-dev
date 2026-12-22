#!/usr/bin/env python3
"""Append a bootconfig trailer to the exact AOSP 37.2 r8 CPIO fixture."""

import argparse
from contextlib import contextmanager
import hashlib
import json
import os
import re
import stat
import struct
import sys
import zipfile

ZIP_SIZE = 1122332599
ZIP_SHA1 = "68d95745ade605eebc270bf36df8cfc8a1219349"
ZIP_SHA256 = "8c64fba67c1ddd296c57fbe1ce2f487bafb99792ff28a10337b714a058113475"
CPIO_SIZE = 4802048
CPIO_SHA256 = "f0af9dca8a9203ab5d2fa7fde7800027cd5877533f4e1048beefd6b6e689d274"
BOOTPARAMS_MEMBER = "x86_64/VerifiedBootParams.textproto"
SYSTEM_MEMBER = "x86_64/system.img"
BOOT_DEVICES = "pci0000:00/0000:00:03.0 pci0000:00/0000:00:06.0"
VBMETA_KEYS = ("androidboot.vbmeta.size", "androidboot.vbmeta.hash_alg",
               "androidboot.vbmeta.digest")
MAGIC = b"#BOOTCONFIG\n"
GRAPHICS_LOGCAT = "*:S,vold:I,SurfaceFlinger:I,RenderEngine:I,HostConnection:I,hwc:I,gfxstream:I,GFXSTREAM:E,AndroidRuntime:W,vulkan:I,EGL:I,EGL_emulation:I,libEGL:V,DEBUG:F,servicemanager:I,RanchuHwc:I,mapper.ranchu:I,allocator-service.ranchu:I,init:I,skia:E"


def require(condition, message):
    if not condition:
        raise ValueError(message)


@contextmanager
def regular_input(path):
    """Pin a regular inode before it is opened for content reads on Linux."""
    pointer = os.open(path, os.O_PATH | os.O_NOFOLLOW | os.O_CLOEXEC)
    try:
        require(stat.S_ISREG(os.fstat(pointer).st_mode), "inputs must be regular files")
        fd = os.open(f"/proc/self/fd/{pointer}", os.O_RDONLY | os.O_CLOEXEC)
    finally:
        os.close(pointer)
    with os.fdopen(fd, "rb") as f:
        original = os.fstat(f.fileno())
        yield f, original.st_size
        current = os.fstat(f.fileno())
        require((original.st_size, original.st_ctime_ns, original.st_mtime_ns)
                == (current.st_size, current.st_ctime_ns, current.st_mtime_ns),
                "input changed while being read")


def parse_textproto(data):
    version = None
    result = {}
    for line in data.decode("ascii").splitlines():
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        if line == "major_version: 2":
            require(version is None, "duplicate VerifiedBootParams version")
            version = 2
            continue
        match = re.fullmatch(r'param:\s*"([a-z0-9._]+)=([a-z0-9]+)"', line)
        require(match is not None, "unexpected VerifiedBootParams field")
        key, value = match.groups()
        require(key in VBMETA_KEYS and key not in result,
                "unexpected or duplicate VerifiedBootParams key")
        result[key] = value
    require(version == 2 and set(result) == set(VBMETA_KEYS), "missing VerifiedBootParams field")
    require(re.fullmatch(r"[1-9][0-9]{0,7}", result[VBMETA_KEYS[0]]) is not None,
            "invalid vbmeta size")
    require(result[VBMETA_KEYS[1]] == "sha256"
            and re.fullmatch(r"[0-9a-f]{64}", result[VBMETA_KEYS[2]]) is not None,
            "invalid fixture vbmeta algorithm or digest")
    return result


def verified_sdk_params(path):
    with regular_input(path) as (f, size):
        require(size == ZIP_SIZE, "not the exact stock r8 archive size")
        sha1 = hashlib.sha1(usedforsecurity=False)
        sha256 = hashlib.sha256()
        for chunk in iter(lambda: f.read(1024 * 1024), b""):
            sha1.update(chunk)
            sha256.update(chunk)
        require(sha1.hexdigest() == ZIP_SHA1 and sha256.hexdigest() == ZIP_SHA256,
                "whole SDK archive hash mismatch")
        f.seek(0)
        with zipfile.ZipFile(f) as z:
            members = [m for m in z.infolist() if m.filename == BOOTPARAMS_MEMBER]
            require(len(members) == 1 and 0 < members[0].file_size <= 4096,
                    "invalid SDK VerifiedBootParams entry")
            images = [m for m in z.infolist() if m.filename == SYSTEM_MEMBER]
            require(len(images) == 1 and 2_700_000_000 <= images[0].file_size <= 3_000_000_000,
                    "invalid SDK system.img entry")
            params = parse_textproto(z.read(members[0]))
            return params, images[0].file_size


def render_bootconfig(params, vold_hvc=False, graphics_hvc=False):
    require(not (vold_hvc and graphics_hvc), "select only one diagnostic log filter")
    values = {"androidboot.hardware": "ranchu", "androidboot.boot_devices": BOOT_DEVICES}
    values.update((key, params[key]) for key in VBMETA_KEYS)
    if graphics_hvc:
        # Observability only: no graphics mode or security-property overrides.
        values["androidboot.logcat"] = GRAPHICS_LOGCAT
    elif vold_hvc:
        # The stock ranchu init service passes this existing property to logcat.
        # One explicit filter; no arbitrary guest arguments or policy override.
        values["androidboot.logcat"] = "*:S,vold:I"
    return "".join(f'{key} = "{value}"\n' for key, value in values.items()).encode("ascii")


def trailer(prefix_len, text):
    # Linux bootconfig length includes NUL terminator and alignment padding.
    data = text + b"\0"
    footer_size = 8 + len(MAGIC)
    data += bytes((-(prefix_len + len(data) + footer_size)) % 4)
    return data + struct.pack("<II", len(data), sum(data) & 0xFFFFFFFF) + MAGIC


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--archive", required=True, help="complete official r8 x86_64 archive")
    parser.add_argument("--initramfs", "--ramdisk", required=True,
                        help="exact r8 ramdisk decompressed to raw CPIO")
    parser.add_argument("--output", required=True, help="new augmented initramfs (does not overwrite)")
    logs = parser.add_mutually_exclusive_group()
    logs.add_argument("--vold-hvc", action="store_true",
                      help="enable only stock vold log output on the ranchu diagnostic console")
    logs.add_argument("--graphics-hvc", action="store_true",
                      help="enable allowlisted AOSP graphics and vold diagnostics only")
    args = parser.parse_args()
    try:
        with regular_input(args.initramfs) as (f, size):
            require(size == CPIO_SIZE, "not the exact stock CPIO size")
            original = f.read(CPIO_SIZE + 1)
            require(hashlib.sha256(original).hexdigest() == CPIO_SHA256,
                    "stock CPIO hash mismatch")
        params, system_size = verified_sdk_params(args.archive)
        text = render_bootconfig(params, args.vold_hvc, args.graphics_hvc)
        suffix = trailer(len(original), text)
        with open(args.output, "xb") as f:
            f.write(original)
            f.write(suffix)
    except (OSError, ValueError, zipfile.BadZipFile) as error:
        print(f"aosp-stock-bootconfig: {error}", file=sys.stderr)
        return 1
    print(json.dumps({
        "archive_sha1": ZIP_SHA1, "archive_sha256": ZIP_SHA256, "original_cpio_bytes": len(original),
        "original_cpio_sha256": CPIO_SHA256, "bootconfig_text": text.decode("ascii"),
        "system_member": SYSTEM_MEMBER, "system_member_uncompressed_bytes": system_size,
        "augmented_initramfs_bytes": len(original) + len(suffix),
        "augmented_initramfs_sha256": hashlib.sha256(original + suffix).hexdigest(),
        "avb_signature_verified": False,
    }, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())
