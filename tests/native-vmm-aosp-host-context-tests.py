#!/usr/bin/env python3
"""Verifier regressions with synthetic text only; not evidence of any stock guest boot."""
import json
from pathlib import Path
import runpy
import tempfile
from types import SimpleNamespace
import unittest

V=runpy.run_path(str(Path(__file__).with_name("native-vmm-aosp-host-context-evidence.py")))
SHA=V["STOCK_SHA"]
RAW=["AOSP guest COM1 first-stage evidence: boot init: init first stage started!",
     "AOSP guest COM1 second-stage evidence: boot init: init second stage started!",
     "AOSP guest HVC1 /data mount evidence: 12-22 03:02:59.123 12 13 I vold: [libfs_mgr] __mount(source=/dev/block/dm-3,target=/data,type=ext4)=0: Success",
     V["GPU"]["DATA"]["USERDATA_IO"],V["GPU"]["GPU"]]
POSITIVE=[V["HOST"],*RAW,*[V[k] for k in ("DRIVER","OPENGL","PUID_READ","EXTENSION","EXTENSION_READ",
         "VERSION_READ","BIND","VERSION","COUNT","TABLE","CONTEXT","SURFACE","CURRENT","OBS")],
         *V["SUMMARY"],V["PASS"]]

def swapped(a,b):
    rows=POSITIVE.copy();i=rows.index(V[a]);j=rows.index(V[b]);rows[i],rows[j]=rows[j],rows[i]
    return rows

def test(rows,status=0,before=SHA,after=SHA):
    return V["inspect"](rows,status,before,after)[0]

class StockContext(unittest.TestCase):
    def test_valid_either_resource_order_optional_choose(self):
        for sample in (POSITIVE,swapped("CONTEXT","SURFACE")):
            self.assertTrue(test(sample));s=sample.copy()
            s.insert(s.index(V["TABLE"])+1,V["CHOOSE"]);self.assertTrue(test(s))
    def test_each_marker_and_direct_guest_evidence_required(self):
        for item in POSITIVE:
            with self.subTest(item=item):self.assertFalse(test([line for line in POSITIVE if line!=item]))
    def test_duplicate_contradiction_order_and_config_only_fail(self):
        for name in ("HOST","VERSION","CONTEXT","SURFACE","CURRENT","OBS","PASS"):
            self.assertFalse(test(POSITIVE+[V[name]]))
        self.assertFalse(test(POSITIVE+[V["CONFIG"]["BOOT"]["EGL_READ"]]))
        self.assertFalse(test(POSITIVE+[V["CONFIG"]["PASS"]]))
        self.assertFalse(test(POSITIVE+[V["CHOOSE"]]))
        for a,b in (("CONTEXT","CURRENT"),("SURFACE","CURRENT"),("CONTEXT","TABLE"),
                    ("OBS","PASS"),("PUID_READ","BIND"),("TABLE","COUNT")):
            self.assertFalse(test(swapped(a,b)))
    def test_numeric_decoder_failure_is_a_bounded_diagnostic_only(self):
        no_context=POSITIVE[:POSITIVE.index(V["CONTEXT"])]
        extra=["AOSP stock EGL decoder refused channel: opcode=Some(10008)",
               "AOSP guest COM1 graphics diagnostic: AOSP stock EGL decoder refused channel: opcode=Some(255)",
               "AOSP stock EGL decoder refused channel: opcode=Some(9999999999)",
               "AOSP stock EGL decoder refused channel: opcode=None"]
        ok,report=V["inspect"](no_context+extra,1,SHA,SHA)
        self.assertFalse(ok);self.assertEqual(report["refused_wire_opcodes_not_a_pass_criterion"],[10008])
        _,report=V["inspect"](no_context+[extra[0]]*30,1,SHA,SHA)
        self.assertEqual(len(report["refused_wire_opcodes_not_a_pass_criterion"]),16)
    def test_success_exit_and_stock_integrity(self):
        for status in (1,124,137,142):self.assertFalse(test(POSITIVE,status=status))
        self.assertFalse(test(POSITIVE,before=""));self.assertFalse(test(POSITIVE,after="00"*32))
    def test_untrusted_console_cannot_supply_receipt(self):
        sample=POSITIVE.copy()
        i=sample.index(V["CONTEXT"]);sample[i]="AOSP guest COM1 graphics diagnostic: "+V["CONTEXT"]
        self.assertFalse(test(sample))
    def test_file_bounds_absence_torn_record_and_sanitized_report(self):
        with tempfile.TemporaryDirectory() as d:
            p=Path(d)
            def run(log,n):
                o=SimpleNamespace(log=log,status=0,before=SHA,after=SHA,output=p/str(n))
                self.assertEqual(V["report_file"](o),1)
                result=o.output.read_text();self.assertNotIn("UNTRUSTED_TEST_TOKEN",result)
                self.assertFalse(json.loads(result)["verified"])
            run(p/'missing',0)
            raw=p/'raw';raw.write_bytes(b'UNTRUSTED_TEST_TOKEN\n'+'\n'.join(POSITIVE).encode());run(raw,1)
            raw.write_bytes(b'X'*(V["MAX_LOG"]+1));run(raw,2)
            link=p/'link';link.symlink_to(raw);run(link,3)

if __name__=="__main__":unittest.main()
