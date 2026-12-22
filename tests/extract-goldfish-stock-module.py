#!/usr/bin/env python3
"""Extract a test kernel module from a pinned SDK archive without mounting its image."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import runpy
import stat
import subprocess
import tempfile
import zipfile

here = Path(__file__).parent
boot = runpy.run_path(str(here / "aosp-stock-bootconfig.py"))
gpt = runpy.run_path(str(here / "inspect-aosp-disk.py"))
VENDOR = "x86_64/vendor.img"
VENDOR_BYTES = 96468992
MODULE_PATH = "/lib/modules/goldfish_pipe.ko"
MODULE_BYTES = 28008
MODULE_SHA256 = "e08cf0ceab65976c59a269eb45aed670ca8f669831ccb7fd55739ee1627cd976"


def extract(archive, output):
    with tempfile.TemporaryDirectory(prefix="stock-goldfish-") as folder:
        folder = Path(folder)
        raw = folder / "vendor.img"
        with boot["regular_input"](archive) as (stream, size):
            if size != boot["ZIP_SIZE"]:
                raise ValueError("unexpected SDK archive size")
            sha256 = hashlib.sha256()
            for chunk in iter(lambda: stream.read(1 << 20), b""):
                sha256.update(chunk)
            if sha256.hexdigest() != boot["ZIP_SHA256"]:
                raise ValueError("SDK archive SHA256 mismatch")
            stream.seek(0)
            with zipfile.ZipFile(stream) as package:
                entries = [e for e in package.infolist() if e.filename == VENDOR]
                if len(entries) != 1:
                    raise ValueError("expected exact vendor archive member")
                item=entries[0]
                if item.file_size != VENDOR_BYTES or item.is_dir() or stat.S_ISLNK(item.external_attr >> 16):
                    raise ValueError("unexpected vendor image type/size")
                with package.open(item) as source, raw.open("xb") as target:
                    total = 0
                    for chunk in iter(lambda: source.read(1 << 20),b""):
                        total += len(chunk)
                        if total > VENDOR_BYTES:
                            raise ValueError("vendor member larger than expected")
                        target.write(chunk)
                    if total != VENDOR_BYTES:
                        raise ValueError("truncated vendor image")
                raw.chmod(0o444)
        fd = gpt["open_regular"](raw)
        try:
            size = os.fstat(fd).st_size
            a = gpt["read_gpt"](fd,size,1,size//512-1)
            b = gpt["read_gpt"](fd,size,size//512-1,1)
            if a != b:
                raise ValueError("vendor GPT copies disagree")
            first,last,_,count,width,entries = a
            parts=[]
            for n in range(count):
                p=entries[n*width:(n+1)*width]
                if not any(p[:16]):
                    continue
                import struct
                start,end=struct.unpack_from("<QQ",p,32)
                name=p[56:128].decode("utf-16-le").split("\0",1)[0]
                if not first<=start<=end<=last:
                    raise ValueError("vendor GPT extent outside disk")
                parts.append((start,end,name))
            parts.sort()
            if any(a[1]>=b[0] for a,b in zip(parts,parts[1:])):
                raise ValueError("overlapping vendor partitions")
            matches=[(a,b) for a,b,name in parts if name=="vendor"]
            if len(matches)!=1:
                raise ValueError("expected exact vendor partition")
            a,b=matches[0]
            start=a*512
            remaining=(b-a+1)*512
            fs=folder/"vendor.ext4"
            with fs.open("xb") as dst:
                while remaining:
                    n=min(1<<20,remaining)
                    dst.write(gpt["read_exact"](fd,size,start,n))
                    start+=n
                    remaining-=n
            fs.chmod(0o444)
        finally:
            os.close(fd)
        with fs.open("rb") as f:
            f.seek(1024+56)
            if f.read(2)!=b"\x53\xef":
                raise ValueError("unexpected vendor filesystem")
        # debugfs is read-only unless -w is supplied. No mount/loop/host device.
        result=subprocess.run(["debugfs","-R","cat "+MODULE_PATH,str(fs)],capture_output=True,check=True,timeout=30)
        data=result.stdout
        if not (len(data)==MODULE_BYTES and data[:6]==b"\x7fELF\x02\x01" and data[18:20]==b"\x3e\x00"
                and hashlib.sha256(data).hexdigest()==MODULE_SHA256):
            raise ValueError("missing or invalid x86-64 module")
        if b"vermagic=" not in data or b"name=goldfish_pipe" not in data:
            raise ValueError("unexpected kernel module metadata")
        with Path(output).open("xb") as dest:
            dest.write(data)
        Path(output).chmod(0o444)
        return {"member":VENDOR,"module":MODULE_PATH,"bytes":len(data),
                "sha256":hashlib.sha256(data).hexdigest(),"source_archive_sha256":boot["ZIP_SHA256"]}


if __name__=="__main__":
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive",type=Path)
    parser.add_argument("output",type=Path)
    args=parser.parse_args()
    try:
        print(json.dumps(extract(args.archive,args.output),indent=2))
    except (ValueError,OSError,subprocess.SubprocessError,zipfile.BadZipFile) as error:
        parser.exit(1,str(error)+"\n")
