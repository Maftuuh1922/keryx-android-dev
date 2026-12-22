#!/usr/bin/env python3
"""Build a first-party disposable PCI fixture; no driver or Android image in this initramfs."""
import argparse,hashlib,json,runpy,stat,subprocess
from pathlib import Path
t=Path(__file__).resolve().parent
ap=argparse.ArgumentParser();ap.add_argument("out",type=Path);ap.add_argument("--apk",type=Path);a=ap.parse_args()
out=a.out;out.mkdir(mode=0o700)
alpine=runpy.run_path(str(t/"alpine-storage-kernel.py"));cpio=runpy.run_path(str(t/"build-storage-fixture.py"))["cpio_file"]
apk=a.apk
if apk is None:
    apk=out/alpine["FILENAME"];alpine["fetch"](apk)
kernel,_,release,config=alpine["parse_apk"](apk)
for key in ("CONFIG_PCI","CONFIG_SYSFS","CONFIG_X86_IOPL_IOPERM","CONFIG_BLK_DEV_INITRD"):
    if config.get(key)!="y":raise ValueError("pinned guest kernel configuration mismatch")
(out/"kernel").write_bytes(kernel)
init=out/"fixture-init"
subprocess.run(["cc","-std=c11","-Wall","-Wextra","-Werror","-static","-Os","-s","-Wl,--build-id=none",
                "-o",init,t/"native-vmm-address-space-pid1.c"],check=True,timeout=45)
test=subprocess.run([init.absolute()],stdout=subprocess.PIPE,stderr=subprocess.PIPE,timeout=5)
if test.returncode!=25 or test.stdout or test.stderr:raise ValueError("fixture failed to refuse host execution")
data=init.read_bytes()
if not (0<len(data)<2<<20 and data.startswith(b"\x7fELF\x02\x01") and data[18:20]==b"\x3e\0"):raise ValueError("invalid init ELF")
image=b"".join((cpio(1,"dev",stat.S_IFDIR|0o755),cpio(2,"dev/console",stat.S_IFCHR|0o600,major=5,minor=1),
                cpio(3,"sys",stat.S_IFDIR|0o755),cpio(4,"init",stat.S_IFREG|0o755,data),cpio(5,"TRAILER!!!",0)))
(out/"initramfs.cpio").write_bytes(image)
print(json.dumps({"scope":"first-party Linux PID 1; not Android","kernel":release,"official_apk_sha256":alpine["APK_SHA256"],
                  "kernel_sha256":hashlib.sha256(kernel).hexdigest(),"initramfs_sha256":hashlib.sha256(image).hexdigest()}))
