#!/usr/bin/env python3
"""Publish a stock scanout only on a verified run. A frame is not Android Home proof."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import runpy
import stat
import struct
import sys
import zlib

GPU = runpy.run_path(str(Path(__file__).with_name("native-vmm-aosp-gpu-evidence.py")))
EGL = runpy.run_path(str(Path(__file__).with_name("native-vmm-aosp-egl-bootstrap-evidence.py")))
STOCK_SHA = "9ff93858f8162f25ba9b087ccd867a9332763ae9c6ac189eebc0068eec76e759"
CAPTURE = re.compile(r"AOSP visual frame evidence: complete guest transfer and flush; "
                     r"width=([1-9][0-9]{0,3}) height=([1-9][0-9]{0,3}) bytes=([1-9][0-9]{0,7})")
PASS = "AOSP_VISUAL_PROBE=PASS"
NO_FRAME = "AOSP visual diagnostic: no guest-rendered scanout after bounded observation"
MAX_LOG = 4 << 20
MAX_W, MAX_H = 1920, 1080


class Invalid(Exception):
    """Only fixed public diagnostic codes may be passed to this exception."""


def regular(path, max_bytes, exact=None):
    # Private fresh directory + no symlinks, FIFOs, devices, directories or hardlink aliases.
    fd = os.open(path, os.O_RDONLY | os.O_NONBLOCK | os.O_NOFOLLOW | os.O_CLOEXEC)
    with os.fdopen(fd, "rb") as fp:
        st = os.fstat(fp.fileno())
        if (not stat.S_ISREG(st.st_mode) or st.st_nlink != 1 or st.st_size > max_bytes
                or (exact is not None and st.st_size != exact)):
            raise Invalid("unsafe_file_or_invalid_length")
        data = fp.read(max_bytes + 1)
        if len(data) != st.st_size:
            raise Invalid("capture_changed_during_read")
        return data


def markers(lines, status, before, after):
    # Convert both inherited proof streams into booleans. Never echo any guest text,
    # arbitrary path, process ID, command line, or raw initialization/error string.
    _, gpu = GPU["inspect"](lines, status)
    _, egl = EGL["inspect"](lines, status)
    fields = {
        "first_stage_init": bool(gpu["first_init"]), "second_stage_init": bool(gpu["second_init"]),
        "userdata_disk_read": bool(gpu["userdata_read"]),
        "encrypted_userdata_mount_hvc_vold": bool(gpu["stock_vold_hvc1_mount"]),
        "gpu_get_display_info": bool(gpu["gpu_control_queue"]),
    }
    caps = [(i, CAPTURE.fullmatch(line)) for i, line in enumerate(lines)
            if line.startswith("AOSP visual frame evidence:")]
    end = [i for i, line in enumerate(lines) if line == PASS]
    stock_ok = before == after == STOCK_SHA
    report = dict(schema=1, product="Android Agent for Linux", source="stock Android 17 AOSP API 37.2 x86_64 r08",
                  scope="stock VirtIO 2D scanout only; no identification of launcher or boot-complete",
                  probe_exit=status, stock_disk_unchanged=stock_ok, expected_stock_disk_sha256=STOCK_SHA,
                  stock_egl_unavailable_consumed=(bool(egl["stock_egl_unavailable_guest_read"]) or
                      "AOSP visual diagnostic: stock EGL unavailable reply read" in lines),
                  stock_graphics_hard_failure_observed=(
                      "AOSP visual diagnostic: stock graphics hard failure observed" in lines),
                  stock_opengles_request=bool(egl["stock_opengles_pipe_request"]),
                  guest_scanout_marker_seen=bool(caps), bounded_no_frame_marker=NO_FRAME in lines,
                  timeout_observed=status in (124,137,142), **fields)
    reason = None
    if not stock_ok:
        reason = "stock_image_integrity_not_verified"
    elif report["bounded_no_frame_marker"]:
        reason = "no_guest_scanout_observed"
    elif report["timeout_observed"]:
        reason = "capture_timeout"
    elif status != 0:
        reason = "probe_failed_before_verified_scanout"
    elif not all(fields.values()):
        reason = "stock_boot_or_gpu_evidence_incomplete"
    elif len(caps) != 1 or caps[0][1] is None or len(end) != 1 or end[0] <= caps[0][0]:
        reason = "missing_ambiguous_or_unordered_capture"
    if reason:
        return report, None, reason
    width, height, n = map(int, caps[0][1].groups())
    if width > MAX_W or height > MAX_H or n != 4 * width * height:
        return report, None, "invalid_scanout_dimensions"
    return report, (width,height,n), None


def png(w,h,rgba):
    def chunk(tag,data):
        return struct.pack(">I",len(data)) + tag + data + struct.pack(">I",zlib.crc32(tag+data))
    stride = 4*w
    raster = b"".join(b"\x00"+rgba[i:i+stride] for i in range(0,len(rgba),stride))
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR",struct.pack(">IIBBBBB",w,h,8,6,0,0,0))
            + chunk(b"IDAT",zlib.compress(raster,6)) + chunk(b"IEND",b""))


def has_visible_contrast(rgba):
    # Reject alpha-only differences or arbitrary RGB beneath fully transparent pixels.
    # Compare visible RGB composited on black, without changing published pixels.
    def visible(i):
        a = rgba[i+3]
        return tuple((rgba[i+c]*a+127)//255 for c in range(3))
    seed = visible(0)
    return any(visible(i) != seed for i in range(4,len(rgba),4))


def gate(args):
    report = {"verified":False,"status":"invalid_evidence_input"}
    try:
        data = regular(args.log,MAX_LOG)
        # A torn final line from a killed process cannot complete an evidence record.
        lines = [line.removesuffix(b"\r").decode("utf-8","replace")
                 for line in data[:data.rfind(b"\n")+1].split(b"\n")]
        report, shape, reason = markers(lines,args.status,args.before,args.after)
        if reason:
            raise Invalid(reason)
        w,h,n = shape
        if not args.raw.exists():
            raise Invalid("missing_scanout_file")
        rgba = regular(args.raw,n,exact=n)
        if not has_visible_contrast(rgba):
            raise Invalid("no_visible_color_variation")
        out = png(w,h,rgba)
        with args.png.open("xb") as fp:
            fp.write(out)
        report.update(verified=True,status="stock_nonuniform_frame_captured",width=w,height=h,
                      encoding="tightly packed RGBA8888 in device scanout row order",rgba_bytes=n,
                      rgba_sha256=hashlib.sha256(rgba).hexdigest(),png_sha256=hashlib.sha256(out).hexdigest())
    except Invalid as exc:
        report.update(verified=False,status=str(exc))
    except (OSError,ValueError,OverflowError):
        report.update(verified=False,status="evidence_io_or_format_error")
    with args.output.open("x",encoding="utf8") as fp:
        json.dump(report,fp,indent=2,sort_keys=True)
        fp.write("\n")
    return 0 if report["verified"] else 1


def main():
    p=argparse.ArgumentParser(description=__doc__)
    for opt in ("log","raw","png","output"):
        p.add_argument("--"+opt,required=True,type=Path)
    p.add_argument("--status",required=True,type=int)
    p.add_argument("--before",required=True)
    p.add_argument("--after",required=True)
    return gate(p.parse_args())


if __name__=="__main__":
    sys.exit(main())
