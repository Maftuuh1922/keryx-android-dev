#!/usr/bin/env python3
"""Build Linux DRM smoke and one-pixel holdout CPIOs from the pinned Alpine package."""

import argparse
import gzip
import hashlib
import io
import json
import re
import runpy
import stat
import subprocess
import sys
import tarfile
from pathlib import Path


WIDTH, HEIGHT = 640, 480
MODULES = (
    ("i2c_core", "drivers/i2c/i2c-core", "33ae37b22d25de6b5c417a5c15adfd0c7f48d9c28de8ac3232d4f2cca02ed04e"),
    ("drm_panel_orientation_quirks", "drivers/gpu/drm/drm_panel_orientation_quirks", "732cea807907dac7528bab6597ac0d2bb82a93aa1b1c0931fee4fa8cab747e52"),
    ("fb", "drivers/video/fbdev/core/fb", "deb33f7b7429eadb944bfb10e29ab2a1d68b315af309792f4a3042adfa7969eb"),
    ("fb_sys_fops", "drivers/video/fbdev/core/fb_sys_fops", "2c4e26dc8eb0b8597f9193c2a75d14ecfb8e4b17045df0772108d4e34c34ce98"),
    ("sysimgblt", "drivers/video/fbdev/core/sysimgblt", "eff93f5f32185a4bd9ba1280986c358922eaf665a14b4099138928304309a15e"),
    ("sysfillrect", "drivers/video/fbdev/core/sysfillrect", "44619fa0399f0e706ecac4cc376c18d9160c2aab728eb984073f42b2cf3a32e6"),
    ("syscopyarea", "drivers/video/fbdev/core/syscopyarea", "91ddb1c9fc05438b7ab59d4e6b6027d19ea1ae36b57965e3ffd7687e07962525"),
    ("virtio_dma_buf", "drivers/virtio/virtio_dma_buf", "d9cbef2e35dde3711186c71d7b7d6587100e14038200dbd0196bf70d6cb45bf1"),
    ("drm", "drivers/gpu/drm/drm", "e1239e60fe1f53231a0ba5a3a98c099d0a948507a61a324792daf206f237af9a"),
    ("drm_kms_helper", "drivers/gpu/drm/drm_kms_helper", "60efed0ab82f69b472c48a2a03653b8d1253a34e9edd72cff7cc276ae06cfe6e"),
    ("drm_client_lib", "drivers/gpu/drm/clients/drm_client_lib", "8dcdf9c4b33f0e509e821f6f5339efcf3bdc24b8d2a1c1ffbeed4476ace54c74"),
    ("drm_shmem_helper", "drivers/gpu/drm/drm_shmem_helper", "35f4ed2f3dbc495d8674a16b579816ba157e5c06aa1a0f23f622d15f50734986"),
    ("virtio_gpu", "drivers/gpu/drm/virtio/virtio-gpu", "5360841d52a537e6446320e77999222e58de07f5a860e1100e73ac27120f8fd7"),
)
CONFIG = {"CONFIG_PCI": "y", "CONFIG_VIRTIO_PCI": "y", "CONFIG_VIRTIO": "y", "CONFIG_SYSFS": "y",
          "CONFIG_DEVTMPFS": "y", "CONFIG_MODULES": "y", "CONFIG_DMA_SHARED_BUFFER": "y",
          "CONFIG_DRM": "m", "CONFIG_DRM_KMS_HELPER": "m", "CONFIG_DRM_GEM_SHMEM_HELPER": "m",
          "CONFIG_DRM_VIRTIO_GPU": "m", "CONFIG_DRM_VIRTIO_GPU_KMS": "y", "CONFIG_X86_IOPL_IOPERM": "y"}


def digest(data):
    return hashlib.sha256(data).hexdigest()


def mod_attr(module, attr):
    found = re.search(rb"(?:^|\x00)" + attr.encode() + rb"=([^\x00]*)\x00", module)
    if not found:
        raise ValueError(f"module lacks {attr}")
    return found[1].decode("ascii")


def modules(archive, abi):
    members = {f"lib/modules/{abi}/kernel/{path}.ko.gz": name for name, path, _ in MODULES}
    compressed = {}
    with gzip.GzipFile(filename=archive) as stream:
        with tarfile.open(fileobj=stream, mode="r|", ignore_zeros=True) as tar:
            for item in tar:
                name = members.get(item.name.removeprefix("./"))
                if name:
                    if name in compressed or not item.isfile() or not 0 < item.size <= (1 << 20):
                        raise ValueError("unexpected or duplicate GPU module tar entry")
                    compressed[name] = tar.extractfile(item).read()
    output = {}
    for name, _, sha in MODULES:
        if name not in compressed:
            raise ValueError(f"missing official GPU component {name}")
        with gzip.GzipFile(fileobj=io.BytesIO(compressed[name])) as module:
            data = module.read((2 << 20) + 1)
        if (len(data) > 2 << 20 or data[:6] != b"\x7fELF\x02\x01" or data[18:20] != b"\x3e\x00"
                or digest(data) != sha or mod_attr(data, "name") != name
                or not mod_attr(data, "vermagic").startswith(abi + " ")):
            raise ValueError(f"GPU component did not match expected x86-64 ELF/ABI/SHA: {name}")
        depends = [item.replace("-", "_") for item in mod_attr(data, "depends").split(",") if item]
        if any(dep not in output for dep in depends):
            raise ValueError(f"GPU module plan omitted or misordered dependencies for {name}: {depends}")
        output[name] = data
    return output


def expected_rgba(wrong=False):
    frame = bytearray(WIDTH * HEIGHT * 4)
    for y in range(HEIGHT):
        for x in range(WIDTH):
            r = (3 * x + y + 0x35) % 256
            if wrong and (x, y) == (WIDTH // 2, HEIGHT // 2):
                r ^= 1
            off = 4 * (y * WIDTH + x)
            frame[off:off + 4] = bytes((r, (x + 5 * y + 0x7B) % 256, ((x ^ y) * 7 + 0x2D) % 256, 255))
    return frame


def build(repo, out, apk, headers):
    alpine = runpy.run_path(str(repo / "tests/alpine-storage-kernel.py"))
    cpio = runpy.run_path(str(repo / "tests/build-storage-fixture.py"))["cpio_file"]
    if headers is None:
        headers = next((p for p in (Path("/usr/include/libdrm"), Path("/usr/include/drm"))
                        if (p / "drm_mode.h").is_file()), None)
    if headers is None:
        raise ValueError("install distribution libdrm development headers or specify --headers; no guest runtime libdrm needed")
    out.mkdir(mode=0o700)
    if apk is None:
        apk = out / alpine["FILENAME"]
        alpine["fetch"](apk)
    kernel, _, version, config = alpine["parse_apk"](apk)
    for key, value in CONFIG.items():
        if config.get(key) != value:
            raise ValueError(f"unexpected Alpine GPU fixture config: {key}")
    drivers = modules(apk, alpine["ABI"])
    (out / "gpu-bzImage").write_bytes(kernel)
    (out / "native-vmm-gpu-modules.h").write_text("static const char *gpu_modules[] = {\n"
        + "".join(f'    "/modules/{name}.ko",\n' for name in drivers) + "    0,\n};\n")
    c_source = Path(__file__).resolve().with_name("native-vmm-gpu-pid1.c")
    receipt = {"kernel": version, "official_package": alpine["BASE"] + alpine["FILENAME"],
               "package_sha256": alpine["APK_SHA256"], "bzimage_sha256": digest(kernel),
               "gpu": "0000:00:02.0 (1af4:1050); Linux virtio_gpu DRM/KMS",
               "dimensions": [WIDTH, HEIGHT], "pixel_format": "XRGB8888; reference RGBA alpha 255",
               "scope": "synthetic Linux scanout only; no Android UI proof", "modules": [], "fixtures": {}}
    for name, _, sha in MODULES:
        receipt["modules"].append({"name": name, "sha256": sha, "bytes": len(drivers[name])})
    for name, wrong in (("gpu-positive", False), ("gpu-one-pixel-holdout", True)):
        executable = out / f"{name}-init"
        subprocess.run(["cc", "-std=c11", "-Wall", "-Wextra", "-Werror", "-static", "-Os", "-s",
                        "-Wl,--build-id=none", "-I", str(headers), "-I", str(out),
                        *(["-DGPU_BAD_PIXEL"] if wrong else []), "-o", str(executable), str(c_source)],
                       timeout=60, check=True)
        init = executable.read_bytes()
        if init[:6] != b"\x7fELF\x02\x01" or init[18:20] != b"\x3e\x00" or len(init) > 2 << 20:
            raise ValueError("invalid primitive x86-64 guest PID1")
        archive = b"".join((cpio(1, "dev", stat.S_IFDIR | 0o755),
                            cpio(2, "dev/console", stat.S_IFCHR | 0o600, major=5, minor=1),
                            cpio(3, "dev/null", stat.S_IFCHR | 0o666, major=1, minor=3),
                            cpio(4, "sys", stat.S_IFDIR | 0o755), cpio(5, "modules", stat.S_IFDIR | 0o755),
                            cpio(6, "init", stat.S_IFREG | 0o755, init),
                            *(cpio(n, f"modules/{mod}.ko", stat.S_IFREG | 0o644, data)
                              for n, (mod, data) in enumerate(drivers.items(), start=7)), cpio(42, "TRAILER!!!", 0)))
        expected = expected_rgba(wrong)
        (out / f"{name}.cpio").write_bytes(archive)
        # Kept on the host only; never included in either guest CPIO.
        (out / f"{name}.reference.rgba").write_bytes(expected)
        receipt["fixtures"][name] = {"cpio_bytes": len(archive), "cpio_sha256": digest(archive),
                                     "reference_rgba_bytes": len(expected), "reference_rgba_sha256": digest(expected)}
    print(json.dumps(receipt, indent=2))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo", type=Path, required=True, help="current native-vmm checkout containing Alpine/CPIO helpers")
    parser.add_argument("--out", type=Path, required=True, help="new private directory")
    parser.add_argument("--apk", type=Path, help="use already downloaded official Alpine file")
    parser.add_argument("--headers", type=Path, help="libdrm headers directory")
    args = parser.parse_args()
    try:
        build(args.repo.resolve(), args.out.resolve(), args.apk.resolve() if args.apk else None, args.headers)
    except (OSError, ValueError, tarfile.TarError, subprocess.SubprocessError) as exc:
        sys.exit(f"native VirtIO GPU fixture: {exc}")
