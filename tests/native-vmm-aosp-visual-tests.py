#!/usr/bin/env python3
"""Isolated verifier unit tests only. No test-generated file is a guest screenshot."""
import hashlib
import json
import os
from pathlib import Path
import runpy
import struct
import tempfile
from types import SimpleNamespace
import unittest
import zlib

V = runpy.run_path(str(Path(__file__).with_name("native-vmm-aosp-visual-evidence.py")))
SHA = V["STOCK_SHA"]
LINES = [
    "AOSP guest COM1 first-stage evidence: boot init: init first stage started!",
    "AOSP guest COM1 second-stage evidence: boot init: init second stage started!",
    "AOSP guest HVC1 /data mount evidence: 12-22 03:02:59.123 12 13 I vold: [libfs_mgr] __mount(source=/dev/block/dm-3,target=/data,type=ext4)=0: Success",
    V["GPU"]["DATA"]["USERDATA_IO"], V["GPU"]["GPU"],
    "AOSP visual frame evidence: complete guest transfer and flush; width=2 height=2 bytes=16",
    V["PASS"],
]
DATA=bytes((0,0,0,255, 255,32,70,255, 30,60,127,255, 10,0,0,255))


class Gate(unittest.TestCase):
    def check(self, expected, lines=None, pixels=DATA, status=0, before=SHA, after=SHA,
              tail=b"\n", link=None):
        with tempfile.TemporaryDirectory() as directory:
            p=Path(directory)
            (p/"log").write_bytes("\n".join(LINES if lines is None else lines).encode()+tail)
            if pixels is not None:
                if link:
                    (p/"target").write_bytes(pixels)
                    if link=="symlink":
                        (p/"raw").symlink_to(p/"target")
                    else:
                        os.link(p/"target",p/"raw")
                else:
                    (p/"raw").write_bytes(pixels)
            opt=SimpleNamespace(log=p/"log",png=p/"png",raw=p/"raw",status=status,
                                before=before,after=after,output=p/"report")
            rc=V["gate"](opt)
            data=json.loads(opt.output.read_text())
            self.assertEqual(data["status"],expected)
            if expected!="stock_nonuniform_frame_captured":
                self.assertFalse(data["verified"])
                self.assertEqual(rc,1)
                self.assertFalse(opt.png.exists())
            else:
                self.assertEqual(rc,0)
                self.assertTrue(data["verified"])
                self.assertEqual(data["rgba_sha256"],hashlib.sha256(pixels).hexdigest())
                png=opt.png.read_bytes()
                self.assertEqual(png[:8],b"\x89PNG\r\n\x1a\n")
                chunks={}
                i=8
                while i<len(png):
                    n,t=struct.unpack_from(">I4s",png,i)
                    body=png[i+8:i+8+n]
                    self.assertEqual(zlib.crc32(t+body),struct.unpack_from(">I",png,i+8+n)[0])
                    chunks[t]=body
                    i+=12+n
                self.assertEqual(zlib.decompress(chunks[b"IDAT"]),b"\x00"+pixels[:8]+b"\x00"+pixels[8:])
            return data

    def test_positive_png_roundtrip(self):
        self.check("stock_nonuniform_frame_captured")

    def test_egl_blocker_no_frame(self):
        d=self.check("no_guest_scanout_observed",LINES[:5]+[
            "AOSP visual diagnostic: stock EGL unavailable reply read",
            "AOSP visual diagnostic: stock graphics hard failure observed",V["NO_FRAME"]],None,1)
        self.assertTrue(d["stock_egl_unavailable_consumed"])
        self.assertTrue(d["stock_graphics_hard_failure_observed"])

    def test_marker_gate(self):
        for lines in [LINES[:-1],LINES[:5]+[LINES[6],LINES[5]],LINES+[LINES[6]],LINES+[LINES[5]]]:
            self.check("missing_ambiguous_or_unordered_capture",lines)
        self.check("missing_ambiguous_or_unordered_capture",tail=b"")
        self.check("stock_boot_or_gpu_evidence_incomplete",LINES[:2]+LINES[3:])
        self.check("invalid_scanout_dimensions",LINES[:5]+[LINES[5].replace("bytes=16","bytes=8"),LINES[6]])

    def test_nonuniform_visible_rgb_not_alpha_or_transparent_garbage(self):
        self.check("no_visible_color_variation",pixels=bytes([5,5,5,255])*4)
        self.check("no_visible_color_variation",pixels=bytes([0,0,0,255,3,7,0,0])*2)

    def test_private_input_must_be_exact_safe_file(self):
        self.check("missing_scanout_file",pixels=None)
        self.check("unsafe_file_or_invalid_length",pixels=DATA[:-1])
        self.check("unsafe_file_or_invalid_length",link="hard")
        self.check("evidence_io_or_format_error",link="symlink")

    def test_disk_and_exit(self):
        self.check("stock_image_integrity_not_verified",after='0'*64)
        self.check("capture_timeout",status=124)
        self.check("probe_failed_before_verified_scanout",status=1)
        self.check("no_guest_scanout_observed",LINES+[V["NO_FRAME"]],status=0)


if __name__=="__main__":
    unittest.main()
