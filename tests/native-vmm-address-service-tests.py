#!/usr/bin/env python3
"""Synthetic verifier controls, not evidence of an Android boot or allocator reply."""
import json,runpy,unittest
from pathlib import Path
t=Path(__file__).parent;V=runpy.run_path(str(t/"native-vmm-address-service-evidence.py"))
OLD=runpy.run_path(str(t/"native-vmm-address-space-tests.py"))
A=V["A"];SHA=V["SHA"];counters=V["PREFIX"]+"opens=2 maps=3 frees=1 mailbox-replies=6"
rows=OLD["A"].copy();i=rows.index(A["REGISTER"])+1;rows[i:i]=[V["OPEN"],V["MAP"],counters];rows[-1]=V["PASS"]
def verify(x,status=0,before=SHA,after=SHA):return V["inspect"](x,status,before,after)
class Mailbox(unittest.TestCase):
    def test_same_stock_prerequisites_plus_real_replies(self):
        self.assertTrue(verify(rows)[0])
        for i,r in enumerate(rows):
            with self.subTest(r=r):self.assertFalse(verify(rows[:i]+rows[i+1:])[0])
        for r in (V["OPEN"],V["MAP"],A["SPASS"],V["PASS"],counters):self.assertFalse(verify(rows+[r])[0])
        self.assertFalse(verify(rows,status=124)[0]);self.assertFalse(verify(rows,after="00"*32)[0])
    def test_optional_mapped_write_does_not_substitute_for_map_reply(self):
        ok,report=verify(rows);self.assertTrue(ok);self.assertFalse(report["guest_mapped_storage_write_observed"])
        j=rows.index(counters);s=rows[:j]+[V["WROTE"]]+rows[j:]
        ok,report=verify(s);self.assertTrue(ok);self.assertTrue(report["guest_mapped_storage_write_observed"])
        self.assertFalse(verify([r for r in s if r!=V["MAP"]])[0])
    def test_order_partial_and_wrong_scope(self):
        for a,b in ((V["OPEN"],A["REGISTER"]),(V["OPEN"],V["MAP"]),(V["MAP"],counters),(counters,V["PASS"])):
            s=rows.copy();i=s.index(a);j=s.index(b);s[i],s[j]=s[j],s[i];self.assertFalse(verify(s)[0])
        self.assertFalse(verify(OLD["A"])[0])
        partial=rows[:rows.index(V["MAP"])]+[V["PREFIX"]+"opens=1 maps=0 frees=0 mailbox-replies=1"]
        ok,rept=verify(partial,1);self.assertFalse(ok);self.assertTrue(rept["actual_open_reply"]);self.assertFalse(rept["actual_map_reply"])
    def test_recorded_guest_traffic_or_invalid_counters_cannot_supply_a_pass(self):
        for fake in ("AOSP guest HVC1 graphics diagnostic: "+counters,V["PREFIX"]+"opens=1 maps=1 frees=0 mailbox-replies=1",
            V["PREFIX"]+"opens=0 maps=3 frees=1 mailbox-replies=6",V["PREFIX"]+"opens=2 maps=1 frees=3 mailbox-replies=8",
            V["PREFIX"]+"opens=18446744073709551616 maps=1 frees=0 mailbox-replies=0",counters+" PRIVATE-DATA"):
            s=[fake if r==counters else r for r in rows];ok,rep=verify(s)
            self.assertFalse(ok);self.assertNotIn("PRIVATE-DATA",json.dumps(rep))
if __name__=="__main__":unittest.main()
