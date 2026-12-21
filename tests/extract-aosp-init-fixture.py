"""Extract only the kernel/ramdisk from a pinned public AOSP guest fixture.

This does not extract an SDK, AVD, system/vendor/data images or a host emulator.
The ramdisk is decompressed verbatim; the Android /init binary is not replaced.
"""

import argparse
import ctypes
import gzip
import hashlib
import re
import stat
import xml.etree.ElementTree as ET
import zipfile
from pathlib import Path, PurePosixPath


MIB = 1 << 20
PACKAGE = "system-images;android-37.2;default;x86_64"
BASE = "https://dl.google.com/android/repository/sys-img/android/"
METADATA = BASE + "sys-img2-3.xml"
FILENAME = "x86_64-37.2_r08.zip"
REVISION = 8
ARCHIVE_BYTES = 1122332599
UPSTREAM_SHA1 = "68d95745ade605eebc270bf36df8cfc8a1219349"
ARCHIVE_SHA256_PIN = "8c64fba67c1ddd296c57fbe1ce2f487bafb99792ff28a10337b714a058113475"
KERNEL_MEMBER = "x86_64/kernel-ranchu"
KERNEL_BYTES = 23749632
KERNEL_SHA256 = "b044f78db74915d62f87d70824538e6061c923883c808af88b905af41cee12be"
RAMDISK_MEMBER = "x86_64/ramdisk.img"
RAMDISK_BYTES = 2327818
RAMDISK_SHA256 = "a6ee489afea9e28428ceb83d8a0cb55e4ab08cfc755ae2d1f34aff35e1e55038"
RAW_CPIO_BYTES = 4802048
RAW_CPIO_SHA256 = "f0af9dca8a9203ab5d2fa7fde7800027cd5877533f4e1048beefd6b6e689d274"
AOSP_INIT_SHA256 = "e41ea86f7ec9a396099d988459e2648d35345ca9bf48e4ac1d0058c7e386caa2"
CKERNEL_MAX = 64 * MIB
RAMDISK_MAX = RAW_CPIO_BYTES
METADATA_MAX = 8 * MIB
LEGACY_LZ4_MAGIC = b"\x02\x21\x4c\x18"
LEGACY_BLOCK_MAX = 8 * MIB
LEGACY_COMPRESSED_MAX = LEGACY_BLOCK_MAX + LEGACY_BLOCK_MAX // 255 + 16


def local_name(element):
    return element.tag.rsplit("}", 1)[-1]


def direct(element, name):
    return next((child for child in element if local_name(child) == name), None)


def field(element, name):
    child = direct(element, name)
    return child.text.strip() if child is not None and child.text else ""


def verify_metadata(path):
    if not 0 < path.stat().st_size <= METADATA_MAX:
        raise ValueError("unexpected Android package metadata size")
    root = ET.parse(path).getroot()
    for remote in root.iter():
        if local_name(remote) != "remotePackage" or remote.get("path") != PACKAGE:
            continue
        revision = direct(remote, "revision")
        if revision is None or field(revision, "major") != str(REVISION):
            continue
        channel = direct(remote, "channelRef")
        if channel is not None and channel.get("ref") != "channel-0":
            continue
        for complete in remote.iter():
            if local_name(complete) != "complete":
                continue
            checksum = direct(complete, "checksum")
            if (
                field(complete, "url") == FILENAME
                and field(complete, "size") == str(ARCHIVE_BYTES)
                and field(complete, "checksum").lower() == UPSTREAM_SHA1
                and checksum.get("type", "sha1").lower() in {"sha1", "sha-1"}
            ):
                return
    raise ValueError("official metadata no longer matches this pinned stable x86_64 revision")


def verify_archive(path):
    if path.stat().st_size != ARCHIVE_BYTES:
        raise ValueError("AOSP archive has an unexpected size")
    sha1 = hashlib.sha1()
    sha256 = hashlib.sha256()
    with path.open("rb") as archive:
        for chunk in iter(lambda: archive.read(MIB), b""):
            sha1.update(chunk)
            sha256.update(chunk)
    if sha1.hexdigest() != UPSTREAM_SHA1:
        raise ValueError("AOSP archive does not match Google's package checksum")
    strong_hash = sha256.hexdigest()
    if strong_hash != ARCHIVE_SHA256_PIN:
        raise ValueError("AOSP archive did not match the independently pinned SHA256")
    return strong_hash


def copy_bounded(source, output, limit):
    size = 0
    with output.open("xb") as dest:
        for block in iter(lambda: source.read(MIB), b""):
            size += len(block)
            if size > limit:
                raise ValueError(f"{output.name} exceeds its {limit}-byte cap")
            dest.write(block)
    if size == 0:
        raise ValueError(f"{output.name} is empty")
    return size


def members(archive):
    grouped = {}
    allowed = {"kernel-ranchu", "kernel-ranchu-64", "ramdisk.img"}
    for item in archive.infolist():
        name = PurePosixPath(item.filename)
        if name.name not in allowed or name.is_absolute() or ".." in name.parts:
            continue
        if item.is_dir() or stat.S_ISLNK(item.external_attr >> 16) or item.flag_bits & 1:
            raise ValueError(f"unexpected zip member type for {item.filename}")
        entries = grouped.setdefault(name.parent, {})
        if name.name in entries:
            raise ValueError(f"duplicate zip member {item.filename}")
        entries[name.name] = item
    pairs = [
        (entry.get("kernel-ranchu-64", entry.get("kernel-ranchu")), entry["ramdisk.img"])
        for entry in grouped.values()
        if "ramdisk.img" in entry and {"kernel-ranchu", "kernel-ranchu-64"} & entry.keys()
    ]
    if len(pairs) != 1:
        raise ValueError("expected exactly one kernel and ramdisk pair in the AOSP archive")
    return pairs[0]


def extract_member(archive, item, output, limit):
    if not 0 < item.file_size <= limit:
        raise ValueError(f"unexpected decompressed member length: {item.filename}")
    with archive.open(item) as source:
        size = copy_bounded(source, output, limit)
    if size != item.file_size:
        raise ValueError(f"incomplete archive member: {item.filename}")


def inflate_legacy_lz4(source, output):
    """Validate legacy framing and delegate each block to system liblz4."""
    if source.read(4) != LEGACY_LZ4_MAGIC:
        raise ValueError("invalid initial legacy LZ4 frame magic")
    library = ctypes.CDLL("liblz4.so.1")
    decompress = library.LZ4_decompress_safe
    decompress.argtypes = [ctypes.c_void_p, ctypes.c_void_p, ctypes.c_int, ctypes.c_int]
    decompress.restype = ctypes.c_int
    destination = ctypes.create_string_buffer(LEGACY_BLOCK_MAX)
    frames, total, blocks = 1, 0, 0
    while True:
        header = source.read(4)
        if not header:
            break
        if len(header) != 4:
            raise ValueError("truncated legacy LZ4 block header")
        if header == LEGACY_LZ4_MAGIC:
            # Legacy LZ4 frames terminate at EOF or the next frame magic.
            if not blocks or frames >= 2:
                raise ValueError("unexpected number of legacy LZ4 frames")
            frames += 1
            blocks = 0
            continue
        length = int.from_bytes(header, "little")
        if not 0 < length <= LEGACY_COMPRESSED_MAX:
            raise ValueError("invalid legacy LZ4 compressed block length")
        block = source.read(length)
        if len(block) != length:
            raise ValueError("truncated legacy LZ4 compressed block")
        compressed = ctypes.create_string_buffer(block, length)
        produced = decompress(compressed, destination, length, LEGACY_BLOCK_MAX)
        if produced <= 0 or total + produced > RAW_CPIO_BYTES:
            raise ValueError("legacy LZ4 block failed or exceeded the expected total size")
        output.write(destination.raw[:produced])
        total += produced
        blocks += 1
    if not blocks or frames != 2 or total != RAW_CPIO_BYTES:
        raise ValueError("expected two complete legacy frames of the pinned AOSP archive")


def inflate_ramdisk(source, output):
    with source.open("rb") as raw:
        magic = raw.read(6)
        raw.seek(0)
        if magic in {b"070701", b"070702"}:
            copy_bounded(raw, output, RAMDISK_MAX)
            return "newc"
        if magic.startswith(b"\x1f\x8b"):
            with gzip.GzipFile(fileobj=raw) as inflated:
                copy_bounded(inflated, output, RAMDISK_MAX)
            return "gzip-newc"
        if magic[:4] != LEGACY_LZ4_MAGIC:
            raise ValueError(f"unexpected official ramdisk signature {magic.hex()}")
        with output.open("xb") as dest:
            inflate_legacy_lz4(raw, dest)
        return "two-legacy-lz4-frames-newc"


def inspect_aosp_init(path):
    """Confirm an executable x86_64 /init in the original CPIO without rewriting it."""
    archivesize = path.stat().st_size
    found = False
    with path.open("rb") as raw:
        while raw.tell() < archivesize:
            header = raw.read(110)
            if len(header) != 110 or header[:6] not in {b"070701", b"070702"}:
                raise ValueError("ramdisk must be an uncompressed newc CPIO")
            fields = [int(header[6 + i * 8:14 + i * 8], 16) for i in range(13)]
            mode, size, namesize = fields[1], fields[6], fields[11]
            if not 2 <= namesize <= 4096:
                raise ValueError("invalid CPIO entry name size")
            name = raw.read(namesize)
            if len(name) != namesize or name[-1:] != b"\0":
                raise ValueError("invalid CPIO entry name")
            start = (raw.tell() + 3) & ~3
            stop = (start + size + 3) & ~3
            if stop > archivesize:
                raise ValueError("truncated CPIO body")
            if name == b"TRAILER!!!\0":
                if not found:
                    raise ValueError("the original AOSP ramdisk didn't contain the /init ELF")
                return
            if name in {b"init\0", b"./init\0", b"/init\0"}:
                if found or not stat.S_ISREG(mode) or not mode & 0o111 or size < 64:
                    raise ValueError("expected a single executable /init in the original ramdisk")
                raw.seek(start)
                elf = raw.read(20)
                if elf[:6] != b"\x7fELF\x02\x01" or elf[18:20] != b"\x3e\x00":
                    raise ValueError("AOSP /init is not x86_64 ELF")
                init_hash = hashlib.sha256(elf)
                remaining = size - len(elf)
                while remaining:
                    data = raw.read(min(MIB, remaining))
                    if not data:
                        raise ValueError("truncated AOSP /init")
                    init_hash.update(data)
                    remaining -= len(data)
                if init_hash.hexdigest() != AOSP_INIT_SHA256:
                    raise ValueError("AOSP /init SHA256 pin did not match")
                found = True
            raw.seek(stop)
    raise ValueError("no CPIO trailer")


def sha256_file(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def extract(metadata, archive, out):
    verify_metadata(metadata)
    archive_sha256 = verify_archive(archive)
    kernel_file = out / "aosp-bzImage"
    ramdisk_file = out / "official-ramdisk.img"
    raw_cpio = out / "aosp-initramfs.cpio"
    with zipfile.ZipFile(archive) as guest:
        kernel, ramdisk = members(guest)
        if (kernel.filename, kernel.file_size, ramdisk.filename, ramdisk.file_size) != (
            KERNEL_MEMBER, KERNEL_BYTES, RAMDISK_MEMBER, RAMDISK_BYTES
        ):
            raise ValueError("official guest member names or sizes did not match this pinned release")
        extract_member(guest, kernel, kernel_file, min(CKERNEL_MAX, KERNEL_BYTES))
        extract_member(guest, ramdisk, ramdisk_file, min(RAMDISK_MAX, RAMDISK_BYTES))
    if sha256_file(kernel_file) != KERNEL_SHA256 or sha256_file(ramdisk_file) != RAMDISK_SHA256:
        raise ValueError("official guest component SHA256 pins did not match")
    with kernel_file.open("rb") as blob:
        head = blob.read(0x206)
    if head[0x1fe:0x200] != b"\x55\xaa" or head[0x202:0x206] != b"HdrS":
        raise ValueError("official AOSP kernel is not an x86 bzImage")
    compressor = inflate_ramdisk(ramdisk_file, raw_cpio)
    # This stock ramdisk is two concatenated LZ4 legacy frames. Require the
    # complete official decoded payload, including the second CPIO and padding.
    if raw_cpio.stat().st_size != RAW_CPIO_BYTES or sha256_file(raw_cpio) != RAW_CPIO_SHA256:
        raise ValueError("decoded AOSP ramdisk does not match both pinned CPIO archives")
    inspect_aosp_init(raw_cpio)
    if not re.fullmatch(r"[A-Za-z0-9/_.-]+", kernel.filename) or not re.fullmatch(
        r"[A-Za-z0-9/_.-]+", ramdisk.filename
    ):
        raise ValueError("unexpected official zip member pathname")
    (out / "aosp-fixture.txt").write_text(
        f"metadata_url={METADATA}\npackage={PACKAGE}\nrevision={REVISION}\n"
        f"archive_url={BASE + FILENAME}\narchive_bytes={ARCHIVE_BYTES}\n"
        f"official_archive_sha1={UPSTREAM_SHA1}\nobserved_archive_sha256={archive_sha256}\n"
        f"kernel_member={kernel.filename}\nkernel_sha256={KERNEL_SHA256}\n"
        f"ramdisk_member={ramdisk.filename}\nramdisk_encoding={compressor}\n"
        f"compressed_ramdisk_sha256={RAMDISK_SHA256}\n"
        f"raw_ramdisk_bytes={RAW_CPIO_BYTES}\nraw_ramdisk_sha256={RAW_CPIO_SHA256}\n"
        f"aosp_init_sha256={AOSP_INIT_SHA256}\n"
        "init=unmodified_x86_64_elf_in_original_cpio\n"
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("metadata", type=Path)
    parser.add_argument("archive", type=Path)
    parser.add_argument("out", type=Path)
    arguments = parser.parse_args()
    try:
        extract(arguments.metadata, arguments.archive, arguments.out)
    except (ValueError, OSError, ET.ParseError, zipfile.BadZipFile) as err:
        parser.exit(1, f"AOSP fixture: {err}\n")
