"""Write a deterministic Linux newc initramfs, without host mknod/root."""

import sys
from pathlib import Path
from stat import S_IFCHR, S_IFDIR, S_IFREG


def archive(init):
    records = bytearray()

    def pad():
        records.extend(b"\0" * (-len(records) % 4))

    def add(ino, name, mode=0, data=b"", major=0, minor=0):
        name = name.encode("ascii") + b"\0"
        # newc: magic plus 13 8-digit hexadecimal fields; uid/gid/mtime fixed.
        fields = (ino, mode, 0, 0, 1, 0, len(data), 0, 0, major, minor, len(name), 0)
        records.extend(b"070701" + b"".join(f"{value:08x}".encode("ascii") for value in fields))
        records.extend(name)
        pad()
        records.extend(data)
        pad()

    add(1, "dev", S_IFDIR | 0o755)
    add(2, "dev/console", S_IFCHR | 0o600, major=5, minor=1)
    add(3, "dev/null", S_IFCHR | 0o666, major=1, minor=3)
    add(4, "init", S_IFREG | 0o755, init)
    add(5, "TRAILER!!!")
    return records


if __name__ == "__main__":
    if len(sys.argv) != 3:
        raise SystemExit("usage: make-linux-initramfs.py INIT_ELF OUT_CPIO")
    init_binary = Path(sys.argv[1]).read_bytes()
    if len(init_binary) < 64 or init_binary[:6] != b"\x7fELF\x02\x01" or init_binary[18:20] != b"\x3e\x00":
        raise SystemExit("Expected an ELF64 little-endian x86-64 init.")
    Path(sys.argv[2]).write_bytes(archive(init_binary))
