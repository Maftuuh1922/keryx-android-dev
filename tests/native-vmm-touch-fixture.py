#!/usr/bin/env python3
"""Build a tiny Linux-only VirtIO touchscreen evdev proof CPIO."""

import argparse
import gzip
import hashlib
import io
import json
from pathlib import Path
import re
import runpy
import stat
import subprocess
import sys
import tarfile


MODULES = (
    ("evdev", "drivers/input/evdev", 53759, "d7f5bcd5bfea56ff71fc901d1d5d975ff73d183b5de3d3c719ff512a021e8287"),
    ("virtio_input", "drivers/virtio/virtio_input", 31823, "d19157f2ec8756d0e3207e78f96866f8fa4573aefdd0f4833756346f62f10226"),
)
CONFIG = {"CONFIG_INPUT": "y", "CONFIG_INPUT_EVDEV": "m", "CONFIG_VIRTIO_INPUT": "m",
          "CONFIG_PCI": "y", "CONFIG_VIRTIO_PCI": "y", "CONFIG_VIRTIO": "y",
          "CONFIG_DEVTMPFS": "y", "CONFIG_SYSFS": "y", "CONFIG_MODULES": "y",
          "CONFIG_X86_IOPL_IOPERM": "y", "CONFIG_BLK_DEV_INITRD": "y"}


def pin(data):
    return hashlib.sha256(data).hexdigest()


def unpack_modules(path, abi):
    targets = {f"lib/modules/{abi}/kernel/{module}.ko.gz": name for name, module, _, _ in MODULES}
    found = {}
    with gzip.GzipFile(filename=path) as stream:
        with tarfile.open(fileobj=stream, mode="r|", ignore_zeros=True) as tar:
            for item in tar:
                name = targets.get(item.name.removeprefix("./"))
                if name:
                    if name in found or not item.isfile() or not 0 < item.size <= 65536:
                        raise ValueError("unexpected or duplicate Alpine input module tar entry")
                    found[name] = tar.extractfile(item).read()
    output = {}
    for name, _, size, sha in MODULES:
        if name not in found:
            raise ValueError(f"missing pinned Alpine input module {name}")
        with gzip.GzipFile(fileobj=io.BytesIO(found[name])) as module:
            data = module.read(size + 1)
        attr = lambda key: re.search(rb"(?:^|\x00)" + key + rb"=([^\x00]*)\x00", data)
        depends, vermagic, module_name = attr(b"depends"), attr(b"vermagic"), attr(b"name")
        if (len(data) != size or pin(data) != sha or data[:6] != b"\x7fELF\x02\x01"
                or data[18:20] != b"\x3e\x00" or not depends or depends[1]
                or not vermagic or not vermagic[1].startswith(abi.encode() + b" ")
                or not module_name or module_name[1] != name.encode()):
            raise ValueError(f"Alpine input component did not match ELF/ABI/dependency/SHA pin: {name}")
        output[name] = data
    return output


def build(repo, out, apk=None):
    alpine = runpy.run_path(str(repo / "tests/alpine-storage-kernel.py"))
    cpio = runpy.run_path(str(repo / "tests/build-storage-fixture.py"))["cpio_file"]
    out.mkdir(mode=0o700)
    if apk is None:
        apk = out / alpine["FILENAME"]
        alpine["fetch"](apk)
    kernel, _, version, config = alpine["parse_apk"](apk)
    for key, want in CONFIG.items():
        if config.get(key) != want:
            raise ValueError(f"Alpine evdev fixture config mismatch: {key}={config.get(key)}")
    modules = unpack_modules(apk, alpine["ABI"])
    (out / "touch-bzImage").write_bytes(kernel)
    source = Path(__file__).resolve().with_name("native-vmm-touch-pid1.c")
    executable = out / "touch-init"
    subprocess.run(["cc", "-std=c11", "-Wall", "-Wextra", "-Werror", "-static", "-Os", "-s",
                    "-Wl,--build-id=none", "-o", str(executable), str(source)], timeout=60, check=True)
    init = executable.read_bytes()
    if init[:6] != b"\x7fELF\x02\x01" or init[18:20] != b"\x3e\x00" or len(init) > 2 << 20:
        raise ValueError("Linux touch PID 1 was not a small x86-64 ELF")
    archive = b"".join((cpio(1, "dev", stat.S_IFDIR | 0o755),
                        cpio(2, "dev/console", stat.S_IFCHR | 0o600, major=5, minor=1),
                        cpio(3, "dev/null", stat.S_IFCHR | 0o666, major=1, minor=3),
                        cpio(4, "sys", stat.S_IFDIR | 0o755), cpio(5, "modules", stat.S_IFDIR | 0o755),
                        cpio(6, "init", stat.S_IFREG | 0o755, init),
                        *(cpio(i, f"modules/{name}.ko", stat.S_IFREG | 0o644, data)
                          for i, (name, data) in enumerate(modules.items(), start=7)), cpio(16, "TRAILER!!!", 0)))
    (out / "touch-initramfs.cpio").write_bytes(archive)
    print(json.dumps({
        "scope": "fixed synthetic gesture through real Linux evdev only",
        "kernel_version": version, "package_url": alpine["BASE"] + alpine["FILENAME"],
        "pinned_apk_sha256": alpine["APK_SHA256"], "pinned_bzimage_sha256": pin(kernel),
        "config": CONFIG, "guest_initramfs_bytes": len(archive), "guest_initramfs_sha256": pin(archive),
        "guest_module_load_order": [{"name": name, "raw_bytes": len(data), "sha256": pin(data)}
                                    for name, data in modules.items()],
    }, indent=2))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo", type=Path, required=True, help="read-only native-vmm checkout supplying Alpine and CPIO helpers")
    parser.add_argument("--out", type=Path, required=True, help="fresh private output directory")
    parser.add_argument("--apk", type=Path, help="existing copy of pinned official Alpine package")
    options = parser.parse_args()
    try:
        build(options.repo.resolve(), options.out.resolve(), options.apk.resolve() if options.apk else None)
    except (OSError, ValueError, tarfile.TarError, subprocess.SubprocessError) as err:
        sys.exit(f"native VirtIO touch fixture: {err}")
