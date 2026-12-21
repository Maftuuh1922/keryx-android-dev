"""Create a deterministic regular-file GPT disk with one metadata ext4 partition."""

import argparse
import hashlib
import os
import shutil
import stat
import struct
import subprocess
import tempfile
import uuid
import zlib
from pathlib import Path

SECTOR = 512
PART_START = 2048
PART_SECTORS = 64 * 1024 * 1024 // SECTOR
DISK_SECTORS = 80 * 1024 * 1024 // SECTOR
ENTRIES_COUNT = 128
ENTRY_BYTES = 128
ENTRIES_SECTORS = ENTRIES_COUNT * ENTRY_BYTES // SECTOR
LAST_LBA = DISK_SECTORS - 1
BACKUP_ENTRIES = LAST_LBA - ENTRIES_SECTORS
FILESYSTEM_UUID = "0b848821-b54d-4aa1-af44-faa1cc8c7411"
DIRECTORY_HASH_UUID = "cd0e4dee-f5ea-4b52-a307-14a73602ca67"
DISK_ID = uuid.UUID("c5733be1-3c57-448c-bb4b-f166761b2feb").bytes_le
PART_ID = uuid.UUID("47ad8b08-24bc-4d71-8744-f1b510a2ffa1").bytes_le
LINUX_FS_TYPE = uuid.UUID("0fc63daf-8483-4772-8e79-3d69d8477de4").bytes_le
LABEL = "metadata"


def entries():
    table = bytearray(ENTRIES_COUNT * ENTRY_BYTES)
    name = LABEL.encode("utf-16-le").ljust(72, b"\0")
    struct.pack_into("<16s16sQQQ72s", table, 0, LINUX_FS_TYPE, PART_ID, PART_START,
                     PART_START + PART_SECTORS - 1, 0, name)
    return table


def header(current, backup, table_lba, table):
    sector = bytearray(SECTOR)
    struct.pack_into("<8sIIIIQQQQ16sQIII", sector, 0, b"EFI PART", 0x10000, 92, 0, 0,
                     current, backup, 2 + ENTRIES_SECTORS, BACKUP_ENTRIES - 1,
                     DISK_ID, table_lba, ENTRIES_COUNT, ENTRY_BYTES, zlib.crc32(table))
    struct.pack_into("<I", sector, 16, zlib.crc32(sector[:92]))
    return sector


def protective_mbr():
    sector = bytearray(SECTOR)
    struct.pack_into("<B3sB3sII", sector, 446, 0, b"\x00\x02\x00", 0xEE,
                     b"\xff\xff\xff", 1, DISK_SECTORS - 1)
    sector[510:512] = b"\x55\xaa"
    return sector


def make_partition(path):
    # Only this newly created file, inside this run's private directory, is ever
    # handed to mkfs. No loop nodes, partition tools, host devices, or mounts.
    with path.open("xb") as part:
        os.fchmod(part.fileno(), 0o600)
        part.truncate(PART_SECTORS * SECTOR)
    tool = shutil.which("mkfs.ext4") or "/usr/sbin/mkfs.ext4"
    env = dict(os.environ, E2FSPROGS_FAKE_TIME="1730000000", LC_ALL="C", TZ="UTC")
    subprocess.run(
        [tool, "-q", "-F", "-L", LABEL, "-U", FILESYSTEM_UUID, "-b", "4096", "-m", "0",
         "-E", f"root_owner=0:0,lazy_itable_init=0,lazy_journal_init=0,hash_seed={DIRECTORY_HASH_UUID}",
         str(path)],
        check=True, env=env, timeout=45,
    )
    with path.open("rb") as part:
        assert stat.S_ISREG(os.fstat(part.fileno()).st_mode)
        sb = os.pread(part.fileno(), 1024, 1024)
    if sb[56:58] != b"\x53\xef" or sb[120:136].rstrip(b"\0") != LABEL.encode():
        raise ValueError("mkfs failed to create ext4 with exact metadata volume label")


def create(output):
    table = entries()
    part_end = PART_START + PART_SECTORS - 1
    if part_end >= BACKUP_ENTRIES or PART_START <= 2 + ENTRIES_SECTORS:
        raise ValueError("invalid fixture GPT geometry")
    with tempfile.TemporaryDirectory(prefix="metadata-ext4.", dir=output.parent) as temp:
        partition = Path(temp) / "metadata.ext4"
        make_partition(partition)
        with output.open("xb") as disk:
            os.fchmod(disk.fileno(), 0o600)
            disk.truncate(DISK_SECTORS * SECTOR)
            disk.write(protective_mbr())
            disk.write(header(1, LAST_LBA, 2, table))
            disk.write(table)
            disk.seek(PART_START * SECTOR)
            with partition.open("rb") as part:
                shutil.copyfileobj(part, disk, length=1 << 20)
            if disk.tell() != (part_end + 1) * SECTOR:
                raise ValueError("unexpected formatted partition length")
            disk.seek(BACKUP_ENTRIES * SECTOR)
            disk.write(table)
            disk.write(header(LAST_LBA, 1, BACKUP_ENTRIES, table))
            disk.flush()
            os.fsync(disk.fileno())
    with output.open("rb") as disk:
        digest = hashlib.file_digest(disk, "sha256").hexdigest()
    print(f"fixture_disk_bytes={DISK_SECTORS * SECTOR}\n"
          f"partition_name={LABEL}\npartition_start_lba={PART_START}\npartition_sectors={PART_SECTORS}\n"
          f"ext4_volume_label={LABEL}\nfixture_before_sha256={digest}\n"
          "scope=disposable_regular_file_only_no_host_mounts")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    try:
        create(args.output.absolute())
    except (OSError, ValueError, subprocess.SubprocessError) as err:
        parser.exit(1, f"metadata scratch: {err}\n")
