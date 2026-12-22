#!/usr/bin/env python3
"""Synthetic positive/negative routing tests; never publish any generated frame."""
import json
from pathlib import Path
import runpy
import tempfile
from types import SimpleNamespace
import unittest

HERE=Path(__file__).parent
VIS=runpy.run_path(str(HERE/"native-vmm-aosp-visual-tests.py")); V=VIS["V"]
GLES=runpy.run_path(str(HERE/"native-vmm-aosp-host-gles-tests.py")); G=GLES["V"];C=G["C"]
classify=runpy.run_path(str(HERE/"native-vmm-aosp-host-context-provider.py"))["classify"]
SHA=V["STOCK_SHA"]; CAP=VIS["LINES"][5]; PASS=V["PASS"]
positive=GLES["ROWS"][:];positive[positive.index(G["OBS"])+1:positive.index(G["OBS"])+1]=[CAP,V["FRAME_OBS"]];positive[-1]=PASS
E=V["EGL"]
legacy=VIS["LINES"][:5]+[E[k] for k in ("DRIVER","OPENGL","EXTENSION","EXTENSION_READ","PUID_READ","VERSION_READ","BIND","EGL_READ")]+[
    "AOSP visual diagnostic: stock EGL unavailable reply read",V["NO_FRAME"],"android-agent-native-vmm: stock visual capture did not observe a real guest scanout"]

def run(rows,mode,status,pixels=None):
    with tempfile.TemporaryDirectory() as d:
        p=Path(d);log=p/"log";log.write_text("\n".join(rows)+"\n")
        a=SimpleNamespace(mode=mode,log=log,output=p/"out",raw=p/"raw",png=p/"png",status=status,before=SHA,after=SHA)
        if pixels is not None:a.raw.write_bytes(pixels)
        code=V["gate"](a);return code,a.png.exists(),json.loads(a.output.read_text())

class VisualControls(unittest.TestCase):
    def test_real_visual_requires_pixels_and_driver_receipts(self):
        rc,png,rep=run(positive,"host-positive",0,VIS["DATA"]);self.assertEqual((rc,png,rep["verified"]),(0,True,True))
        for marker in (G["OBS"],C["CURRENT"],C["TABLE"],GLES["ERR"]+"0",GLES["LIMIT"],CAP,V["FRAME_OBS"],PASS):
            result=run([m for m in positive if m!=marker],"host-positive",0,VIS["DATA"])
            self.assertEqual(result[:2],(1,False),marker)
        for rows,status,pixels in ((positive,0,None),(positive,0,bytes(16)),(positive,1,VIS["DATA"]),
                (legacy,1,None),(positive+[V["HOST_NO_FRAME"]],0,VIS["DATA"]),(positive+[E["EGL_READ"]],0,VIS["DATA"])):
            self.assertEqual(run(rows,"host-positive",status,pixels)[:2],(1,False))
    def test_host_no_frame_remains_failure_even_after_gles_receipts(self):
        res=run([m for m in positive if m not in (CAP,V["FRAME_OBS"],PASS)]+[V["HOST_NO_FRAME"]],"host-positive",1)
        self.assertEqual(res[:2],(1,False));self.assertEqual(res[2]["status"],"real_driver_no_guest_scanout_observed")
        self.assertTrue(res[2]["make_current_read"]);self.assertGreater(res[2]["actual_guest_error_replies"],0)
    def test_legacy_control_is_not_an_image_and_does_not_mask_failures(self):
        rc,png,r=run(legacy,"legacy-negative",1)
        self.assertEqual((rc,png,r["negative_control_verified"],r["verified"]),(0,False,True,False))
        for rows,status,pixels in ((legacy,0,None),(legacy,124,None),(legacy+[CAP],1,None),(legacy+[PASS],1,None),
                (legacy,1,VIS["DATA"]),(legacy[:-1],1,None),(positive,0,VIS["DATA"])):
            self.assertEqual(run(rows,"legacy-negative",status,pixels)[:2],(1,False))
        for marker in legacy:self.assertEqual(run([m for m in legacy if m!=marker],"legacy-negative",1)[:2],(1,False),marker)
    def test_ubuntu_signature_not_a_generic_failure_or_debian_pass(self):
        base=GLES["OLD"]["POSITIVE"]
        rows=base[:base.index(C["CONTEXT"])]+["AOSP stock EGL driver ES1 pbuffer: verified=false",
            "AOSP stock EGL driver ES1 error: code=12291",
            "AOSP stock EGL chooser counts: requests=7 matched=0 zero=7 rejected=0 output_matches=0",
            "AOSP stock EGL chooser attempt: pairs=0 surface=0 api=1 flags=0 status=0 output=true",
            next(iter(C["TERMINATIONS"]))]
        def state(r,provider="ubuntu",status=1):
            return classify(C["inspect"](r,status,SHA,SHA)[1],provider)
        self.assertEqual(state(rows),"verified_negative_es1_unavailable_no_context")
        self.assertIsNone(state(rows,"debian-es1"));self.assertIsNone(state(rows,status=124))
        for m in rows:self.assertIsNone(state([r for r in rows if r!=m]),m)
        self.assertIsNone(state(rows+["AOSP stock EGL decoder refused channel: opcode=Some(2108)"]))
        self.assertIsNone(state(rows+[C["CURRENT"]]))
        for provider in ("ubuntu","debian-es1"):
            self.assertEqual(state(base+[GLES["ES1"]],provider,0),"verified_positive_context")
if __name__=="__main__":unittest.main()
