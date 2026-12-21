#!/usr/bin/env python3
"""Read-only structural check of the raw GPT system.img from the AOSP SDK."""

import argparse
import json
import os
import stat
import struct
import sys
import zlib

SECTOR = 512
MAX_TABLE_BYTES = 4 * 1024 * 1024
STOCK_NAMES = ("vbmeta", "super")


def require(ok, detail):
    if not ok:
        raise ValueError(detail)


def open_regular(path):
    # On Linux, O_PATH obtains an inode handle without opening a device driver.
    # Validate that pinned inode before opening it for read via procfs.
    handle = os.open(path, os.O_PATH | os.O_NOFOLLOW | os.O_CLOEXEC)
    try:
        info = os.fstat(handle)
        require(stat.S_ISREG(info.st_mode), "expected a regular file, not a link or device")
        return os.open(f"/proc/self/fd/{handle}", os.O_RDONLY | os.O_CLOEXEC)
    finally:
        os.close(handle)


def read_exact(fd, size, offset, length):
    require(0 <= offset <= size and 0 <= length <= size - offset, "read outside disk")
    data = os.pread(fd, length, offset)
    require(len(data) == length, "short disk read")
    return data


def read_gpt(fd, size, lba, expected_peer):
    header = read_exact(fd, size, lba * SECTOR, SECTOR)
    require(header[:8] == b"EFI PART", f"missing GPT header at LBA {lba}")
    revision, header_size, header_crc, reserved = struct.unpack_from("<4I", header, 8)
    require(revision == 0x10000 and 92 <= header_size <= SECTOR and not reserved,
            f"invalid GPT header fields at LBA {lba}")
    checksum_view = bytearray(header[:header_size])
    struct.pack_into("<I", checksum_view, 16, 0)
    require(zlib.crc32(checksum_view) == header_crc, f"GPT header CRC mismatch at LBA {lba}")

    current, peer, first, last = struct.unpack_from("<4Q", header, 24)
    require((current, peer) == (lba, expected_peer), f"GPT peer mismatch at LBA {lba}")
    require(2 <= first <= last < size // SECTOR - 1, "invalid GPT usable region")
    disk_id = header[56:72]
    require(any(disk_id), "zero GPT disk identifier")

    entries, count, entry_size, table_crc = struct.unpack_from("<Q3I", header, 72)
    entry_units = entry_size // 128
    require(1 <= count <= 4096 and entry_size >= 128 and entry_size % 128 == 0
            and entry_units & (entry_units - 1) == 0, "unsupported GPT table shape")
    length = count * entry_size
    require(length <= MAX_TABLE_BYTES, "GPT table exceeds read budget")
    table_end = entries + (length + SECTOR - 1) // SECTOR
    if lba == 1:
        require(2 <= entries < table_end <= first, "primary GPT table overlaps usable data")
    else:
        require(last < entries < table_end <= lba, "backup GPT table overlaps usable data")
    table = read_exact(fd, size, entries * SECTOR, length)
    require(zlib.crc32(table) == table_crc, f"GPT entries CRC mismatch at header LBA {lba}")
    return (first, last, disk_id, count, entry_size, table)


def inspect(fd):
    before = os.fstat(fd)
    size = before.st_size
    require(size >= 68 * SECTOR and size % SECTOR == 0, "invalid raw 512-byte-sector disk size")
    sectors = size // SECTOR
    mbr = read_exact(fd, size, 0, SECTOR)
    require(mbr[510:512] == b"\x55\xaa", "missing MBR signature")
    mbr_entries = [mbr[446 + 16 * i:462 + 16 * i] for i in range(4)]
    used = [entry for entry in mbr_entries if any(entry)]
    require(len(used) == 1 and used[0][4] == 0xEE, "not a protective (non-hybrid) MBR")
    require(struct.unpack_from("<II", used[0], 8) == (1, min(sectors - 1, 0xFFFFFFFF)),
            "protective MBR span does not match the raw disk")

    primary = read_gpt(fd, size, 1, sectors - 1)
    backup = read_gpt(fd, size, sectors - 1, 1)
    require(primary == backup, "primary and backup GPT disagree")
    first, last, _, count, entry_size, table = primary
    parts = []
    identifiers = set()
    for i in range(count):
        entry = table[i * entry_size:(i + 1) * entry_size]
        if not any(entry[:16]):
            continue
        identifier = entry[16:32]
        require(any(identifier) and identifier not in identifiers, "invalid or repeated partition ID")
        identifiers.add(identifier)
        start, end = struct.unpack_from("<QQ", entry, 32)
        require(first <= start <= end <= last, "invalid GPT partition boundary")
        name = entry[56:128].decode("utf-16-le").split("\0", 1)[0]
        parts.append({"index": i + 1, "name": name, "first_lba": start, "last_lba": end,
                      "bytes": (end - start + 1) * SECTOR})
    require(tuple(p["name"] for p in parts) == STOCK_NAMES, "expected stock vbmeta/super GPT layout")
    for a, b in zip(sorted(parts, key=lambda p: p["first_lba"]),
                    sorted(parts, key=lambda p: p["first_lba"])[1:]):
        require(a["last_lba"] < b["first_lba"], "overlapping GPT partitions")

    vbmeta, super_part = parts
    require(read_exact(fd, size, vbmeta["first_lba"] * SECTOR, 4) == b"AVB0",
            "missing vbmeta AVB0 marker")
    require(super_part["bytes"] >= 8196, "super partition too small for both geometry copies")
    super_offset = super_part["first_lba"] * SECTOR
    for offset in (4096, 8192):
        require(read_exact(fd, size, super_offset + offset, 4) == b"gDla",
                "missing super liblp geometry marker")
    after = os.fstat(fd)
    require((before.st_size, before.st_mtime_ns, before.st_ctime_ns)
            == (after.st_size, after.st_mtime_ns, after.st_ctime_ns), "disk changed during inspection")
    return {"bytes": size, "sector_bytes": SECTOR, "partitions": parts,
            "checks": ["protective MBR", "matching primary/backup GPT with CRCs",
                       "vbmeta AVB0 marker", "super liblp geometry markers"],
            "avb_signature_verified": False}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("path", help="regular raw AOSP system.img, not the SDK ZIP or a block device")
    args = parser.parse_args()
    try:
        fd = open_regular(args.path)
        try:
            result = inspect(fd)
        finally:
            os.close(fd)
    except (OSError, ValueError) as error:
        print(f"inspect-aosp-disk: {error}", file=sys.stderr)
        return 1
    print(json.dumps(result, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())
