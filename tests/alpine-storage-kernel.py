"""Extract a pinned official Alpine virt kernel and just its matching block driver."""

import gzip
import hashlib
import io
import re
import sys
import tarfile
from pathlib import Path, PurePosixPath
from urllib.request import urlopen

FILENAME = "linux-virt-6.18.69-r0.apk"
BASE = "https://dl-cdn.alpinelinux.org/alpine/v3.23/main/x86_64/"
ABI = "6.18.69-0-virt"
APK_SIZE = 42310031
APK_SHA256 = "9a9899fb55b1e21bdf20d726dc0e3461252cd29444d58fcf4b123bbd19f10992"
IMAGE_PATH = PurePosixPath("boot/vmlinuz-virt")
IMAGE_SHA256 = "cc3229ea43a59e7f7bfac30f50cc796f9c4dc1b03ce5e6eb59ad4c2d5d07490e"
CONF_PATH = PurePosixPath("boot/config-" + ABI)
MODULE_PATH = PurePosixPath(f"lib/modules/{ABI}/kernel/drivers/block/virtio_blk.ko.gz")
MODULE_SHA256 = "4e7e6f7887f141c4ddb7a0ae1a71490dc68ee82ac4606f2ea761f1a2c5d6b430"
MIB = 1 << 20
REQUIRED = {
    "CONFIG_64BIT": "y", "CONFIG_BLOCK": "y", "CONFIG_BLK_DEV_INITRD": "y",
    "CONFIG_BINFMT_ELF": "y", "CONFIG_DEVTMPFS": "y", "CONFIG_MODULES": "y",
    "CONFIG_X86_IOPL_IOPERM": "y", "CONFIG_SERIAL_8250_CONSOLE": "y",
    "CONFIG_VIRTIO": "y", "CONFIG_VIRTIO_MMIO": "y",
    "CONFIG_VIRTIO_MMIO_CMDLINE_DEVICES": "y", "CONFIG_VIRTIO_BLK": "m",
}
PCI_CONFIG = ("CONFIG_PCI", "CONFIG_VIRTIO_PCI", "CONFIG_SYSFS")


def check_archive(path):
    if path.stat().st_size != APK_SIZE:
        raise ValueError("unexpected Alpine APK length")
    with path.open("rb") as data:
        if hashlib.file_digest(data, "sha256").hexdigest() != APK_SHA256:
            raise ValueError("official Alpine APK did not match its pinned SHA256")


def fetch(path):
    with urlopen(BASE + FILENAME, timeout=40) as response, path.open("xb") as output:
        if response.url != BASE + FILENAME:
            raise ValueError("Alpine fixture request redirected off the exact pinned URL")
        count = 0
        while chunk := response.read(MIB):
            count += len(chunk)
            if count > APK_SIZE:
                raise ValueError("Alpine fixture download exceeded its pinned length")
            output.write(chunk)


def parse_apk(path):
    check_archive(path)
    caps = {IMAGE_PATH: 32 * MIB, CONF_PATH: MIB, MODULE_PATH: MIB}
    assets = {}
    # Alpine APK v2 concatenates gzip/tar parts. Consume the gzip stream and
    # ignore tar padding between the control and data tar entries.
    with gzip.GzipFile(filename=path) as frames:
        with tarfile.open(fileobj=frames, mode="r|", ignore_zeros=True) as archive:
            for entry in archive:
                name = PurePosixPath(entry.name)
                if name not in caps:
                    continue
                if name in assets or not entry.isfile() or not 0 < entry.size <= caps[name]:
                    raise ValueError(f"unexpected pinned guest component: {name}")
                assets[name] = archive.extractfile(entry).read()
    if set(assets) != set(caps):
        raise ValueError("Alpine APK didn't contain all pinned guest components")
    kernel = assets[IMAGE_PATH]
    if hashlib.sha256(kernel).hexdigest() != IMAGE_SHA256 or kernel[0x202:0x206] != b"HdrS":
        raise ValueError("Alpine x86 bzImage did not match its component pin")
    version_off = 0x200 + int.from_bytes(kernel[0x20E:0x210], "little")
    version = kernel[version_off:version_off + 512].split(b"\0", 1)[0].decode("ascii")
    if not version.startswith(ABI + " "):
        raise ValueError("kernel image ABI did not match its signed-off fixture ABI")
    config = dict(line.split("=", 1) for line in assets[CONF_PATH].decode("ascii").splitlines()
                  if line.startswith("CONFIG_") and "=" in line)
    for key, value in REQUIRED.items():
        if config.get(key) != value:
            raise ValueError(f"Alpine fixture config mismatch: {key}={config.get(key)}")
    with gzip.GzipFile(fileobj=io.BytesIO(assets[MODULE_PATH])) as compressed:
        module = compressed.read(4 * MIB + 1)
    if not 0 < len(module) <= 4 * MIB or hashlib.sha256(module).hexdigest() != MODULE_SHA256:
        raise ValueError("matching decoded virtio_blk.ko SHA256 did not match")
    if module[:6] != b"\x7fELF\x02\x01" or module[18:20] != b"\x3e\x00":
        raise ValueError("matching virtio_blk module is not an x86-64 ELF")
    dependency = re.search(rb"(?:^|\x00)depends=([^\x00]*)\x00", module)
    vermagic = re.search(rb"(?:^|\x00)vermagic=([^\x00]*)\x00", module)
    if not dependency or dependency[1] or not vermagic or not vermagic[1].startswith(ABI.encode() + b" "):
        raise ValueError("unexpected dependency or ABI in Alpine virtio_blk module")
    return kernel, module, version, config


def main(out, supplied=None):
    apk = supplied if supplied else out / FILENAME
    if supplied is None:
        fetch(apk)
    kernel, module, version, config = parse_apk(apk)
    (out / "bzImage").write_bytes(kernel)
    drivers = out / "storage-mods"
    drivers.mkdir()
    (drivers / "virtio_blk.ko").write_bytes(module)
    (out / "storage-modules.txt").write_text("virtio_blk\n")
    (out / "kernel-receipt.txt").write_text(
        f"kernel_version={version}\npackage_url={BASE + FILENAME}\n"
        f"pinned_package_sha256={APK_SHA256}\npinned_bzimage_sha256={IMAGE_SHA256}\n"
        "provenance=official Alpine HTTPS artifact with independent SHA256 pins; package signature not checked\n"
    )
    (out / "storage-driver-receipt.txt").write_text(
        f"guest_load_order=virtio_blk\nmodule_sha256={MODULE_SHA256}\n"
        + "".join(f"{key}={config[key]}\n" for key in REQUIRED)
        + "".join(f"{key}={config.get(key, 'unset')}\n" for key in PCI_CONFIG)
    )


if __name__ == "__main__":
    try:
        if len(sys.argv) not in {2, 3}:
            raise ValueError("usage: alpine-storage-kernel.py FIXTURE_DIR [LOCAL_ALPINE_APK]")
        main(Path(sys.argv[1]), Path(sys.argv[2]) if len(sys.argv) == 3 else None)
    except (OSError, ValueError, tarfile.TarError) as error:
        sys.exit(f"Alpine storage fixture: {error}")
