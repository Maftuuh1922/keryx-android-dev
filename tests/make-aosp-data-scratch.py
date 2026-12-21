#!/usr/bin/env python3
"""Stage new, regular scratch files for stock AOSP /data initialization."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import stat
import struct
import subprocess
import sys
import zipfile


MIB = 1024 * 1024
SDK_ARCHIVE_BYTES = 1122332599
METADATA_MEMBER = "x86_64/encryptionkey.img"
METADATA_BYTES = 18 * MIB
METADATA_SHA256 = "522bd0b6a2c92e37de465059bb9487bb9597a9aae032b469a8ebe0b38146d8c3"
USERDATA_BYTES = 6 * 1024 * MIB
CACHE_BYTES = 32 * MIB


def require(condition, message):
    if not condition:
        raise ValueError(message)


def stock_metadata(archive):
    # The calling workflow verifies the entire official archive. Independently
    # pin the selected member and do not use any ZIP paths for extraction.
    item = archive.lstat()
    require(stat.S_ISREG(item.st_mode) and item.st_size == SDK_ARCHIVE_BYTES,
            "expected the complete official r8 SDK regular archive")
    with zipfile.ZipFile(archive) as stock:
        items = [item for item in stock.infolist() if item.filename == METADATA_MEMBER]
        require(len(items) == 1 and items[0].file_size == METADATA_BYTES,
                "missing or unexpected stock metadata member")
        with stock.open(items[0]) as member:
            data = member.read(METADATA_BYTES + 1)
    require(len(data) == METADATA_BYTES and hashlib.sha256(data).hexdigest() == METADATA_SHA256,
            "stock metadata member SHA256/size mismatch")
    gpt = data[512:1024]
    table_lba = struct.unpack_from("<Q", gpt, 72)[0]
    first, last = struct.unpack_from("<QQ", data, 512 * table_lba + 32)
    name = data[512 * table_lba + 56:512 * table_lba + 128].decode("utf-16-le").rstrip("\0")
    require(data[510:512] == b"\x55\xaa" and gpt[:8] == b"EFI PART"
            and (table_lba, first, last, name) == (2, 2048, 34815, "metadata")
            and data[first * 512 + 1080:first * 512 + 1082] == b"\x53\xef",
            "the stock metadata GPT or ext4 geometry is unexpected")
    return data


def verify_private(path, size):
    item = path.lstat()
    require(stat.S_ISREG(item.st_mode) and stat.S_IMODE(item.st_mode) == 0o600
            and item.st_nlink == 1 and item.st_size == size,
            f"{path.name} must be a fresh 0600 regular file of the expected size")
    return item


def format_ext4(path, size, label, volume_id, data_options):
    # mkfs operates on a file that our exclusive open just created in a fresh
    # private directory. Never pass blkdevs, loop nodes, or existing paths.
    with path.open("xb") as image:
        os.fchmod(image.fileno(), 0o600)
        image.truncate(size)
    before = verify_private(path, size)
    tool = shutil.which("mkfs.ext4") or "/usr/sbin/mkfs.ext4"
    cmd = [tool, "-q", "-F", "-b", "4096", "-m", "0", "-L", label, "-U", volume_id,
           "-E", "root_owner=0:0,lazy_itable_init=1,lazy_journal_init=1"]
    if data_options:
        # Match this image's stock fstab requirements. These features permit
        # encryption and verity; only the real guest can initialize its keys.
        cmd += ["-O", "encrypt,verity,quota"]
    subprocess.run(cmd + [str(path)], check=True, timeout=60,
                   env=dict(os.environ, LC_ALL="C", TZ="UTC"))
    after = verify_private(path, size)
    require((before.st_dev, before.st_ino) == (after.st_dev, after.st_ino),
            f"mkfs replaced the {label} backing file")
    with path.open("rb") as image:
        superblock = os.pread(image.fileno(), 1024, 1024)
    require(len(superblock) == 1024 and superblock[56:58] == b"\x53\xef"
            and superblock[120:136].rstrip(b"\0") == label.encode("ascii"),
            f"invalid {label} ext4 superblock")
    compat, incompat, ro_compat = struct.unpack_from("<III", superblock, 92)
    require(compat & 0x4, f"ext4 journal missing on {label}")
    if data_options:
        require(incompat & 0x10000 and ro_compat & 0x8000 and ro_compat & 0x100,
                "userdata ext4 did not enable encrypt, verity and quota")


def create(archive, directory):
    image = stock_metadata(archive)
    directory.mkdir(mode=0o700)  # Fail before formatting if any destination exists.
    paths = {part: directory / f"{part}.img" for part in ("metadata", "userdata", "cache")}
    with paths["metadata"].open("xb") as fd:
        os.fchmod(fd.fileno(), 0o600)
        fd.write(image)
        fd.flush()
        os.fsync(fd.fileno())
    format_ext4(paths["userdata"], USERDATA_BYTES, "userdata",
                "3f9db1fb-0a08-4b57-811c-8c34a3d36d55", True)
    format_ext4(paths["cache"], CACHE_BYTES, "cache", "b9a6402b-d44b-4573-9b51-55dc7b3ec9dc", False)
    sizes = {"metadata": METADATA_BYTES, "userdata": USERDATA_BYTES, "cache": CACHE_BYTES}
    devices = {"metadata": "0000:00:06.0", "userdata": "0000:00:05.0", "cache": "0000:00:04.0"}
    identities, files = set(), {}
    for part, path in paths.items():
        info = verify_private(path, sizes[part])
        identities.add((info.st_dev, info.st_ino))
        files[part] = {"file": path.name, "bytes": info.st_size,
                       "allocated_bytes": info.st_blocks * 512, "pci_device": devices[part]}
    require(len(identities) == len(paths), "scratch disk inodes are not all distinct")
    return {"scope": "disposable_regular_files_only_no_host_mounts", "files": files,
            "metadata_seed": METADATA_MEMBER, "metadata_seed_sha256": METADATA_SHA256,
            "userdata_format": "ext4,encrypt,verity,quota; guest must provision encryption"}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--archive", type=Path, required=True)
    parser.add_argument("--output-dir", type=Path, required=True, help="new child of a private CI temporary directory")
    args = parser.parse_args()
    try:
        print(json.dumps(create(args.archive.absolute(), args.output_dir.absolute()), indent=2))
    except (OSError, ValueError, zipfile.BadZipFile, subprocess.SubprocessError) as err:
        print(f"AOSP data scratch: {err}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
