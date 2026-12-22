#!/usr/bin/env python3
"""Synthetic verifier regressions only, never proof of a real guest run."""
from pathlib import Path
import runpy,unittest
t=Path(__file__).parent
V=runpy.run_path(str(t/"native-vmm-address-space-evidence.py"));C=V["C"];SHA=C["STOCK_SHA"]
RAW=runpy.run_path(str(t/"native-vmm-aosp-host-context-tests.py"))["RAW"]
L=[V["LCOUNTS"],V["LRECEIPT"],V["LPASS"]]
A=[C["HOST"],"AOSP stock EGL driver ES1 pbuffer: verified=true",*RAW,V["CONFIG"],V["REGISTER"],*C["SUMMARY"],V["SPASS"]]
def linux(rows,status=0):return V["inspect"](rows,status,"linux")[0]
def stock(rows,status=0,before=SHA,after=SHA):return V["inspect"](rows,status,"stock",before,after)[0]
class Witness(unittest.TestCase):
    def test_linux_requires_guest_and_host(self):
        self.assertTrue(linux(L))
        for i in range(len(L)):
            self.assertFalse(linux(L[:i]+L[i+1:]));self.assertFalse(linux(L+[L[i]]))
        self.assertFalse(linux(L,status=124));self.assertFalse(linux(L[::-1]));self.assertFalse(linux(L+[V["SPASS"]]))
        self.assertFalse(linux(["AOSP guest COM1 diagnostic: "+x for x in L]))
    def test_stock_requires_driver_and_protected_guest(self):
        self.assertTrue(stock(A))
        for i,row in enumerate(A):
            with self.subTest(row=row):self.assertFalse(stock(A[:i]+A[i+1:]))
        self.assertFalse(stock(A,status=1));self.assertFalse(stock(A,after="00"*32))
        self.assertFalse(stock(A+[V["LPASS"]]));self.assertFalse(stock(A+[V["REGISTER"]]))
        self.assertFalse(stock([V["REGISTER"] if r==V["CONFIG"] else V["CONFIG"] if r==V["REGISTER"] else r for r in A]))
    def test_register_telemetry_diagnostic_only(self):
        line="Goldfish address-space diagnostic: mapped=true page=true phys=false allocations=3 frees=3 zeroed-bytes=24576 status-reads=6 handles=1 ping-registrations=0 handle-echoes=1 ping-echoes=0 unsupported-pings=0 failed-ops=1"
        ok,d=V["inspect"]([line],1,"stock",SHA,SHA);self.assertFalse(ok)
        self.assertEqual(d["last_typed_register_state"]["handles"],1);self.assertFalse(d["last_typed_register_state"]["phys"])
        self.assertIsNone(V["progress"](["AOSP guest COM1 diagnostic: "+line,line+" private"]))
    def test_partial_is_not_verified(self):
        stop=A[:A.index(V["REGISTER"])]
        ok,d=V["inspect"](stop,1,"stock",SHA,SHA)
        self.assertFalse(ok);self.assertTrue(d["driver_aperture_configured"]);self.assertFalse(d["guest_read_validated_ping_page_echo"])
        self.assertFalse(stock(L));self.assertFalse(linux(A))
if __name__=="__main__":unittest.main()
