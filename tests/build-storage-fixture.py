"""Build a tiny static guest initramfs; challenge bytes are stored only in its raw disk."""
import hashlib
import secrets
import stat
import subprocess
import sys
from pathlib import Path


OFFSET = 8 * 512
DISK_SIZE = 128 * 512
MODULE_NAMES = {"virtio", "virtio_ring", "virtio_mmio", "virtio_blk"}


def cpio_file(ino, name, mode, data=b"", major=0, minor=0):
    name = name.encode("ascii") + b"\0"
    fields = (ino, mode, 0, 0, 1, 0, len(data), 0, 0, major, minor, len(name), 0)
    header = b"070701" + b"".join(f"{value:08x}".encode("ascii") for value in fields) + name
    return header + b"\0" * (-len(header) % 4) + data + b"\0" * (-len(data) % 4)


def fnv64(data):
    value = 14695981039346656037
    for char in data:
        value = ((value ^ char) * 1099511628211) & ((1 << 64) - 1)
    return value


def main(out):
    modules = (out / "storage-modules.txt").read_text().split()
    if len(modules) != len(set(modules)) or not set(modules) <= MODULE_NAMES:
        raise ValueError("invalid module plan")
    challenge = secrets.token_bytes(512)
    checksum = fnv64(challenge)
    disk = bytearray(DISK_SIZE)
    disk[OFFSET:OFFSET + len(challenge)] = challenge
    positive = out / "storage.img"
    positive.write_bytes(disk)
    positive.chmod(0o444)
    # Distinct but equally well-formed disk, same kernel/initramfs/sector.
    disk[OFFSET + 111] ^= 0x40
    assert fnv64(disk[OFFSET:OFFSET + 512]) != checksum
    holdout = out / "storage-holdout.img"
    holdout.write_bytes(disk)
    holdout.chmod(0o444)
    declarations = [
        f"#define CHALLENGE_OFFSET {OFFSET}",
        f"#define EXPECTED_CHALLENGE_FNV64 UINT64_C({checksum})",
        "static const struct module_entry module_plan[] = {",
    ]
    for module in modules:
        parameter = "device=4K@0xd0000000:5" if module == "virtio_mmio" else ""
        declarations.append(f'    {{ "/modules/{module}.ko", "{parameter}" }},')
    declarations += ["    { NULL, NULL },", "};"]
    (out / "guest-storage-plan.h").write_text("\n".join(declarations) + "\n")
    init = out / "storage-init"
    subprocess.run(["cc", "-I", str(out), "-Os", "-static", "-s", "-Wl,--build-id=none",
        "-o", str(init), str(Path(__file__).with_name("guest-storage-pid1.c"))], check=True)
    fixture = bytearray()
    fixture.extend(cpio_file(1, "dev", stat.S_IFDIR | 0o755))
    fixture.extend(cpio_file(2, "dev/console", stat.S_IFCHR | 0o600, major=5, minor=1))
    fixture.extend(cpio_file(3, "dev/null", stat.S_IFCHR | 0o666, major=1, minor=3))
    fixture.extend(cpio_file(4, "modules", stat.S_IFDIR | 0o755))
    fixture.extend(cpio_file(5, "init", stat.S_IFREG | 0o755, init.read_bytes()))
    for ino, module in enumerate(modules, start=6):
        data = (out / "storage-mods" / (module + ".ko")).read_bytes()
        fixture.extend(cpio_file(ino, "modules/" + module + ".ko", stat.S_IFREG | 0o644, data))
    fixture.extend(cpio_file(42, "TRAILER!!!", 0))
    assert challenge not in fixture
    (out / "storage-initramfs.cpio").write_bytes(fixture)
    (out / "storage-fixture.txt").write_text(
        f"disk_bytes={DISK_SIZE}\nchallenge_sector={OFFSET // 512}\n"
        "guest_requires_block_device=1\nguest_requires_blkroget=1\n"
        "holdout=one_changed_payload_byte_same_disk_size\n"
        f"expected_fingerprint={checksum:016x}\n"
        f"fixture_sha256={hashlib.sha256(fixture).hexdigest()}\n"
    )


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit("usage: build-storage-fixture.py VERIFIED_FIXTURE_DIR")
    main(Path(sys.argv[1]).resolve())
