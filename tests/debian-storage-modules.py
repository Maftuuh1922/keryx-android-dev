"""Build a guest fixture from the matching archive-authenticated Debian kernel package."""
import hashlib
import lzma
import re
import subprocess
import sys
import tarfile
from pathlib import Path, PurePosixPath
from urllib.parse import quote
from urllib.request import urlopen

BASE = "https://deb.debian.org/debian/"
INDEX = "main/binary-amd64/Packages.xz"
MIB = 1 << 20
MODS = {
    "virtio": "CONFIG_VIRTIO",
    "virtio_ring": "CONFIG_VIRTIO_RING",
    "virtio_mmio": "CONFIG_VIRTIO_MMIO",
    "virtio_blk": "CONFIG_VIRTIO_BLK",
}


def fields(pairs):
    return dict(item.split(": ", 1) for item in pairs if ": " in item and not item.startswith(" "))


def release_entry(release):
    sha256 = False
    found = []
    for line in release.splitlines():
        if line == "SHA256:":
            sha256 = True
        elif sha256 and not line.startswith(" "):
            break
        elif sha256:
            parts = line.split()
            if len(parts) == 3 and parts[2] == INDEX:
                found.append((parts[0], int(parts[1])))
    if len(found) != 1:
        raise ValueError("authenticated Debian Release has no unique amd64 Packages.xz")
    return found[0]


def download_verified(relative, dest, expected_sha, expected_len, cap):
    if not re.fullmatch(r"[a-f0-9]{64}", expected_sha) or not 0 < expected_len <= cap:
        raise ValueError(f"invalid authenticated download metadata: {relative}")
    digest = hashlib.sha256()
    received = 0
    with urlopen(BASE + quote(relative, safe="/+"), timeout=35) as upstream:
        if not upstream.url.startswith(BASE):
            raise ValueError("unexpected redirect outside official Debian archive")
        with dest.open("xb") as output:
            while chunk := upstream.read(MIB):
                received += len(chunk)
                if received > expected_len:
                    raise ValueError("official download exceeded its authenticated size")
                digest.update(chunk)
                output.write(chunk)
    if received != expected_len or digest.hexdigest() != expected_sha:
        raise ValueError(f"Debian archive SHA256/size did not match: {relative}")


def guest_release(kernel):
    with kernel.open("rb") as stream:
        header = stream.read(65536)
    if header[0x1fe:0x200] != b"\x55\xaa" or header[0x202:0x206] != b"HdrS":
        raise ValueError("invalid kernel fixture boot header")
    start = 0x200 + int.from_bytes(header[0x20e:0x210], "little")
    text = header[start:].split(b"\0", 1)[0].decode("ascii")
    release = text.split(" ", 1)[0]
    if not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+\+deb13-amd64", release):
        raise ValueError(f"installer kernel release is outside expected Debian amd64 ABI: {release}")
    return release


def package_metadata(index, release):
    wanted = "linux-image-" + release
    items = []
    with lzma.open(index, mode="rt", encoding="utf-8") as stream:
        for line in stream:
            if line.strip():
                items.append(line.rstrip("\n"))
                if len(items) > 10000:
                    raise ValueError("unexpectedly large Debian package record")
                continue
            data = fields(items)
            if data.get("Package") == wanted and data.get("Architecture") == "amd64":
                return wanted, data
            items.clear()
    raise ValueError(f"matching Debian kernel module package is unavailable: {wanted}")


def extract_config_and_modules(deb, release):
    modules = {}
    config = None
    process = subprocess.Popen(["dpkg-deb", "--fsys-tarfile", str(deb)], stdout=subprocess.PIPE)
    try:
        with tarfile.open(fileobj=process.stdout, mode="r|") as package:
            for entry in package:
                path = PurePosixPath(entry.name)
                if not entry.isfile():
                    continue
                if path == PurePosixPath("boot") / ("config-" + release):
                    if config is not None or not 0 < entry.size <= MIB:
                        raise ValueError("unexpected duplicate or oversized Debian config")
                    config = package.extractfile(entry).read().decode("ascii")
                elif path.parts[:4] in {
                    ("usr", "lib", "modules", release),
                    ("lib", "modules", release, "kernel"),
                } and path.name.endswith((".ko", ".ko.xz")):
                    stem = path.name.split(".ko", 1)[0]
                    if stem in MODS:
                        if stem in modules or not 0 < entry.size <= 8 * MIB:
                            raise ValueError(f"unexpected duplicate or oversized module {stem}")
                        data = package.extractfile(entry).read()
                        if path.name.endswith(".xz"):
                            decoder = lzma.LZMADecompressor(memlimit=64 * MIB)
                            data = decoder.decompress(data, max_length=16 * MIB + 1)
                            if not decoder.eof or decoder.unused_data or len(data) > 16 * MIB:
                                raise ValueError(f"unexpected decompression length for {stem}")
                        modules[stem] = data
        while process.stdout.read(MIB):
            pass  # Drain tar padding so dpkg-deb can exit successfully.
    finally:
        process.stdout.close()
        if process.wait():
            raise ValueError("dpkg-deb rejected the authenticated kernel package")
    if config is None:
        raise ValueError("missing matching Debian amd64 kernel configuration")
    return config, modules


def select_modules(config, modules, out):
    options = dict(line.split("=", 1) for line in config.splitlines() if line.startswith("CONFIG_") and "=" in line)
    for required in ("CONFIG_VIRTIO_MMIO_CMDLINE_DEVICES", "CONFIG_DEVTMPFS"):
        if options.get(required) != "y":
            raise ValueError(f"Debian fixture kernel cannot support proof: {required} != y")
    plan = []
    seen = set()

    def add(name):
        if name in seen:
            return
        seen.add(name)
        option = options.get(MODS[name])
        if option == "y":
            return
        data = modules.get(name)
        if option != "m" or data is None or data[:6] != b"\x7fELF\x02\x01" or data[18:20] != b"\x3e\x00":
            raise ValueError(f"required driver missing or not matching x86_64 ELF: {name}")
        dependencies = set(re.findall(rb"(?:^|\x00)depends=([A-Za-z0-9_,-]*)\x00", data))
        if len(dependencies) != 1:
            raise ValueError(f"{name}: missing unique signed module dependency field")
        for requirement in next(iter(dependencies)).decode("ascii").split(","):
            if requirement:
                if requirement not in MODS:
                    raise ValueError(f"{name}: unmatched dependency in signed package: {requirement}")
                add(requirement)
        (out / (name + ".ko")).write_bytes(data)
        plan.append(name)

    for objective in ("virtio_mmio", "virtio_blk"):
        add(objective)
    return options, plan


def main(out):
    # Release and bzImage were separately authenticated by fetch-debian-guest-kernel.sh.
    release = guest_release(out / "bzImage")
    index_digest, index_size = release_entry((out / "Release").read_text())
    index = out / "storage-Packages.xz"
    download_verified("dists/trixie/" + INDEX, index, index_digest, index_size, 64 * MIB)
    name, metadata = package_metadata(index, release)
    filename = metadata["Filename"]
    if not re.fullmatch(r"pool/main/l/linux-signed-amd64/linux-image-[A-Za-z0-9.+_~-]+_amd64\.deb", filename):
        raise ValueError("unexpected archive path for the signed Debian kernel package")
    package = out / "storage-driver-package.deb"
    download_verified(filename, package, metadata["SHA256"], int(metadata["Size"]), 192 * MIB)
    config, modules = extract_config_and_modules(package, release)
    mod_dir = out / "storage-mods"
    mod_dir.mkdir()
    options, plan = select_modules(config, modules, mod_dir)
    (out / "storage-modules.txt").write_text("\n".join(plan) + "\n")
    (out / "storage-driver-receipt.txt").write_text(
        f"debian_kernel_abi={release}\npackage={name}\npackage_url={BASE + quote(filename, safe='/+')}\n"
        f"authenticated_package_index_sha256={index_digest}\n"
        f"authenticated_package_sha256={metadata['SHA256']}\n"
        + "\n".join(f"{key}={options.get(key)}" for key in [*MODS.values(),
            "CONFIG_VIRTIO_MMIO_CMDLINE_DEVICES", "CONFIG_DEVTMPFS"]) + "\n"
        + f"guest_load_order={','.join(plan)}\n"
    )


if __name__ == "__main__":
    try:
        if len(sys.argv) != 2:
            raise ValueError("usage: debian-storage-modules.py VERIFIED_FIXTURE_DIR")
        main(Path(sys.argv[1]))
    except (OSError, ValueError, KeyError, lzma.LZMAError, tarfile.TarError) as error:
        sys.exit(f"Storage guest modules: {error}")
