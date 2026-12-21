"""Build an MMIO or PCI guest initramfs; challenge bytes exist only in the raw disk."""
import argparse
import hashlib
import secrets
import stat
import subprocess
import sys
from pathlib import Path


OFFSET = 8 * 512
DISK_SIZE = 128 * 512
PCI_OFFSET = (24 << 20) + OFFSET
PCI_DISK_SIZE = 32 << 20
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


def disk_fixture(path, size, offset, sector):
    with path.open("xb") as raw:
        raw.truncate(size)
        raw.seek(offset)
        raw.write(sector)
    path.chmod(0o444)


def main(out, transport="mmio"):
    modules = (out / "storage-modules.txt").read_text().split()
    if len(modules) != len(set(modules)) or not set(modules) <= MODULE_NAMES:
        raise ValueError("invalid module plan")
    pci = transport != "mmio"
    dual = transport == "pci-dual"
    offset, disk_size = (PCI_OFFSET, PCI_DISK_SIZE) if pci else (OFFSET, DISK_SIZE)
    challenge = secrets.token_bytes(512)
    checksum = fnv64(challenge)
    disk_fixture(out / "storage.img", disk_size, offset, challenge)
    # Distinct but equally well-formed disk, same kernel/initramfs/sector.
    wrong = bytearray(challenge)
    wrong[111] ^= 0x40
    assert fnv64(wrong) != checksum
    disk_fixture(out / "storage-holdout.img", disk_size, offset, wrong)
    declarations = [
        f"#define CHALLENGE_OFFSET {offset}",
        f"#define EXPECTED_CHALLENGE_FNV64 UINT64_C({checksum})",
        "static const struct module_entry module_plan[] = {",
    ]
    for module in modules:
        parameter = "device=4K@0xd0000000:5" if module == "virtio_mmio" else ""
        declarations.append(f'    {{ "/modules/{module}.ko", "{parameter}" }},')
    declarations += ["    { NULL, NULL },", "};"]
    (out / "guest-storage-plan.h").write_text("\n".join(declarations) + "\n")
    init = out / "storage-init"
    pci_define = ["-DSTORAGE_REQUIRE_PCI"] if pci else []
    if dual:
        pci_define += ["-DSTORAGE_REQUIRE_DUAL"]
    subprocess.run(["cc", *pci_define, "-I", str(out), "-Os", "-static", "-s", "-Wl,--build-id=none",
        "-o", str(init), str(Path(__file__).with_name("guest-storage-pid1.c"))], check=True)
    fixture = bytearray()
    fixture.extend(cpio_file(1, "dev", stat.S_IFDIR | 0o755))
    fixture.extend(cpio_file(2, "dev/console", stat.S_IFCHR | 0o600, major=5, minor=1))
    fixture.extend(cpio_file(3, "dev/null", stat.S_IFCHR | 0o666, major=1, minor=3))
    fixture.extend(cpio_file(4, "modules", stat.S_IFDIR | 0o755))
    fixture.extend(cpio_file(5, "init", stat.S_IFREG | 0o755, init.read_bytes()))
    if pci:
        fixture.extend(cpio_file(41, "sys", stat.S_IFDIR | 0o755))
    for ino, module in enumerate(modules, start=6):
        data = (out / "storage-mods" / (module + ".ko")).read_bytes()
        fixture.extend(cpio_file(ino, "modules/" + module + ".ko", stat.S_IFREG | 0o644, data))
    fixture.extend(cpio_file(42, "TRAILER!!!", 0))
    assert challenge not in fixture
    (out / "storage-initramfs.cpio").write_bytes(fixture)
    pci_receipt = (
        "guest_stock_pci_endpoint=0000:00:03.0\n"
        "guest_scratch_pci_endpoint=0000:00:06.0\nscratch_challenge_sector=40\n"
        if dual else "guest_pci_endpoint=0000:00:06.0\n" if pci else ""
    )
    (out / "storage-fixture.txt").write_text(
        f"guest_transport={transport}\ndisk_bytes={disk_size}\nchallenge_sector={offset // 512}\n"
        + pci_receipt
        + ("guest_pci_id=1af4:1042\nguest_block_ancestry=required\n" if pci else "")
        +
        "guest_requires_block_device=1\nguest_requires_blkroget=1\n"
        "holdout=one_changed_payload_byte_same_disk_size\n"
        f"expected_fingerprint={checksum:016x}\n"
        f"fixture_sha256={hashlib.sha256(fixture).hexdigest()}\n"
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("fixture_dir", type=Path)
    parser.add_argument("--transport", choices=("mmio", "pci", "pci-dual"), default="mmio")
    args = parser.parse_args()
    main(args.fixture_dir.resolve(), args.transport)
