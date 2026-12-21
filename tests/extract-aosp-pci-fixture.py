"""Prepare the original AOSP kernel, initramfs, and raw GPT disk for native PCI testing."""

import argparse
import hashlib
import os
import runpy
import stat
import zipfile
from pathlib import Path

SYSTEM_MEMBER = "x86_64/system.img"
CHUNK = 1 << 20
DISK_BYTES = 2_737_831_936
DISK_SHA256 = "9ff93858f8162f25ba9b087ccd867a9332763ae9c6ac189eebc0068eec76e759"


def extract_system(archive, output):
    sha256 = hashlib.sha256()
    total = 0
    with zipfile.ZipFile(archive) as package:
        members = [entry for entry in package.infolist() if entry.filename == SYSTEM_MEMBER]
        if len(members) != 1:
            raise ValueError("expected one exact stock x86_64/system.img member")
        image = members[0]
        if (image.is_dir() or stat.S_ISLNK(image.external_attr >> 16) or image.flag_bits & 1
                or image.file_size != DISK_BYTES
                or image.file_size % 512):
            raise ValueError("invalid stock system image type or declared raw size")
        # Stream the original bytes to a new regular file. Never mount it, use a
        # loop device, or resolve any ZIP member path on the host filesystem.
        with package.open(image) as source, output.open("xb") as target:
            for chunk in iter(lambda: source.read(CHUNK), b""):
                total += len(chunk)
                if total > DISK_BYTES:
                    raise ValueError("stock disk exceeds its bounded original length")
                target.write(chunk)
                sha256.update(chunk)
            if total != DISK_BYTES or sha256.hexdigest() != DISK_SHA256:
                raise ValueError("stock system.img does not match its pinned length and SHA-256")
            target.flush()
            os.fchmod(target.fileno(), 0o444)
    return total, sha256.hexdigest()


def prepare(metadata, archive, out):
    init_fixture = runpy.run_path(str(Path(__file__).with_name("extract-aosp-init-fixture.py")))
    # This existing verified extractor authenticates Google's metadata and the
    # WHOLE ZIP by its pinned SHA1 and SHA256 before either fixture is used.
    init_fixture["extract"](metadata, archive, out)
    disk = out / "aosp-system.img"
    size, digest = extract_system(archive, disk)
    (out / "aosp-system.sha256").write_text(f"{digest}  aosp-system.img\n")
    (out / "aosp-system-receipt.txt").write_text(
        f"archive_member={SYSTEM_MEMBER}\n"
        f"stock_system_bytes={size}\nstock_system_sha256={digest}\n"
        "stock_system_representation=raw_original_gpt_bytes\n"
        "access=read_only_regular_file\npci_endpoint=0000:00:03.0\n"
        "scope=first-stage Android init and stock disk I/O; not system mount or AVB verification\n"
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("metadata", type=Path)
    parser.add_argument("archive", type=Path)
    parser.add_argument("out", type=Path)
    args = parser.parse_args()
    try:
        prepare(args.metadata, args.archive, args.out)
    except (OSError, ValueError, zipfile.BadZipFile) as err:
        parser.exit(1, f"Stock AOSP PCI fixture: {err}\n")
