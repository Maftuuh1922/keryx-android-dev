#!/usr/bin/env python3
"""Synthetic log regressions only: these are not evidence of any actual VM run."""
import json
from pathlib import Path
import runpy
import tempfile
from types import SimpleNamespace
import unittest

HERE=Path(__file__).parent
OLD=runpy.run_path(str(HERE/"native-vmm-aosp-host-context-tests.py"))
V=runpy.run_path(str(HERE/"native-vmm-aosp-host-gles-evidence.py"))
C=V["C"]; SHA=C["STOCK_SHA"]
ERR=V["PREFIX"]
LIMIT=V["INTEGER_PREFIX"]+"34921 bytes=4"
ES1="AOSP stock EGL driver ES1 pbuffer: verified=true"
ROWS=[ES1]+OLD["POSITIVE"][:-1]
split=ROWS.index(C["OBS"])
ROWS[split:split+1]=[ERR+"0",LIMIT,C["OBS"],V["OBS"]]
ROWS.append(V["PASS"])
def check(rows,status=0,before=SHA,after=SHA): return V["inspect"](rows,status,before,after)[0]

class GlesEvidence(unittest.TestCase):
    def test_all_required_receipts_and_raw_evidence(self):
        self.assertTrue(check(ROWS))
        for n,row in enumerate(ROWS):
            with self.subTest(row=row): self.assertFalse(check(ROWS[:n]+ROWS[n+1:]))
        for a,b in ((C["CONTEXT"],C["SURFACE"]),(C["OBS"],LIMIT)):
            x=ROWS.copy(); i,j=x.index(a),x.index(b);x[i],x[j]=x[j],x[i];self.assertTrue(check(x))
    def test_true_error_then_cleared_and_nonzero_alone_are_unsynthesized(self):
        i=ROWS.index(ERR+"0");x=ROWS[:i]+[ERR+"1280",ERR+"0"]+ROWS[i+1:]
        ok,r=V["inspect"](x,0,SHA,SHA)
        self.assertTrue(ok);self.assertEqual(r["stock_error_codes_first_16"],[1280,0])
        self.assertTrue(check([ERR+"1280" if y==ERR+"0" else y for y in ROWS]))
    def test_reject_wrong_gate_order_spoof_and_unsupported_values(self):
        for i in (0,ROWS.index(V["OBS"])+1,len(ROWS)):
            x=ROWS.copy();x.remove(ERR+"0");x.insert(i,ERR+"0");self.assertFalse(check(x))
        for fake in ("AOSP guest HVC1 graphics diagnostic: "+ERR+"0",ERR+"",ERR+"4294967295",
                     ERR+"-1",ERR+"1280 private",ERR+"00","AOSP stock GLES error reply: queued"):
            self.assertFalse(check([fake if r==ERR+"0" else r for r in ROWS]))
        for extra in V["FORBIDDEN"]:self.assertFalse(check(ROWS+[extra]))
        self.assertFalse(check(ROWS+[C["CURRENT"]]));self.assertFalse(check(OLD["POSITIVE"]))
        self.assertFalse(check(ROWS,status=124));self.assertFalse(check(ROWS,after="00"*32))
        self.assertFalse(check(ROWS+[ES1]));self.assertFalse(check([ES1.replace("true","false") if x==ES1 else x for x in ROWS]))
    def test_integer_shape_order_and_partial_progress(self):
        i=ROWS.index(LIMIT)
        for name,size in V["INTEGER_SHAPES"].items():
            row=V["INTEGER_PREFIX"]+f"{name} bytes={size}"
            self.assertTrue(check(ROWS[:i]+[row]+ROWS[i+1:]))
            self.assertFalse(check(ROWS[:i]+[row+" PRIVATE"]+ROWS[i+1:]))
            self.assertFalse(check(ROWS[:i]+[row.rsplit("=",1)[0]+"="+str(12-size)]+ROWS[i+1:]))
        partial=ROWS[:i]+ROWS[i+1:]
        ok,r=V["inspect"](partial,0,SHA,SHA)
        self.assertFalse(ok);self.assertTrue(r["stock_driver_error_read_after_current"]);self.assertTrue(r["error_receipts_in_order"]);self.assertFalse(r["integer_reply_after_error"])
        self.assertFalse(check(partial[:i-1]+[LIMIT]+partial[i-1:]))
        self.assertFalse(check(partial+[LIMIT]))
        self.assertFalse(check(partial[:i]+[V["INTEGER_PREFIX"]+"99999 bytes=4"]+partial[i:]))
    def test_additional_safe_strings_and_exact_grace_never_establish_gate(self):
        pre="AOSP stock GLES string reply: "
        inputs=[pre+"name=7939 capacity=0 status=-30",pre+"name=7939 capacity=30 status=30",
                pre+"name=99 capacity=0 status=0",pre+"name=7939 capacity=0 status=1",
                pre+"name=7939 capacity=65537 status=0",pre+"name=7939 capacity=50 status=10 PRIVATE-TEST",
                "AOSP guest HVC1 graphics diagnostic: "+pre+"name=7939 capacity=0 status=0"]
        ok,r=V["inspect"](inputs+[V["GRACE_END"]],1,SHA,SHA);self.assertFalse(ok)
        self.assertEqual([x["signed_result"] for x in r["stock_gles_string_replies_first_16"]],[-30,30])
        self.assertEqual(r["native_gles_time_budget"],"post_data_gpu_grace_expired")
        self.assertNotIn("PRIVATE-TEST",json.dumps(r))
        i=ROWS.index(V["PASS"])
        self.assertTrue(check(ROWS[:i]+[V["INTEGER_PREFIX"]+"32937 bytes=4"]+inputs+ROWS[i:]))
        _,r=V["inspect"](inputs*30+[V["GRACE_END"]+" PRIVATE-TEST"],1,SHA,SHA)
        self.assertEqual(len(r["stock_gles_string_replies_first_16"]),16);self.assertIsNone(r["native_gles_time_budget"])
    def test_log_bounds_privacy_and_torn_final_marker(self):
        with tempfile.TemporaryDirectory() as d:
            path=Path(d);log=path/"raw";link=path/"link";link.symlink_to(log)
            def run(source,n,want):
                out=path/str(n);args=SimpleNamespace(log=source,status=0,before=SHA,after=SHA,output=out)
                self.assertEqual(V["report_file"](args),want)
                self.assertNotIn("PRIVATE-TEST",out.read_text())
                return json.loads(out.read_text())
            rows=["PRIVATE-TEST"]+ROWS
            log.write_text("\n".join(rows));run(log,1,1)
            log.write_text("\n".join(rows)+"\n");self.assertTrue(run(log,2,0)["verified"])
            run(link,3,1);log.write_bytes(b"X"*(C["MAX_LOG"]+1));run(log,4,1)
    def test_partial_progress_and_failure_opcodes_are_not_stock_success(self):
        x=ROWS[:ROWS.index(ERR+"0")]+["AOSP stock EGL decoder refused channel: opcode=Some(2108)"]
        ok,r=V["inspect"](x,1,SHA,SHA);self.assertFalse(ok);self.assertTrue(r["stock_driver_make_current_read"])
        self.assertEqual(r["stock_error_reply_count"],0);self.assertEqual(r["refused_wire_opcodes_first_16"],[2108])
if __name__=="__main__":unittest.main()
