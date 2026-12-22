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
# Shape taken from actual disabled-control run 50974978377. Synthetic data checks
# the verifier, not the driver; only the raw stock VM run can verify the control.
DISABLED_COUNTERS="Goldfish address-space diagnostic: mapped=true page=true phys=true allocations=0 frees=0 zeroed-bytes=0 status-reads=2 handles=1 ping-registrations=1 handle-echoes=1 ping-echoes=1 unsupported-pings=1 failed-ops=1"
DISABLED=[C["HOST"],"AOSP stock EGL driver ES1 pbuffer: verified=true",*[x for x in RAW if x!=RAW[2]],
          C["CONTEXT"],C["SURFACE"],C["CURRENT"],V["CONFIG"],V["REGISTER"],DISABLED_COUNTERS,
          V["SELECTOR_PREFIX"]+"5",V["UNSUPPORTED"],V["WORKER_EXIT"]]
def control(rows,status=1,before=SHA,after=SHA):
    return V["inspect"](rows,status,"disabled-service-control",before,after)[0]
class DisabledAllocator(unittest.TestCase):
    def test_requires_all_actual_checkpoints_and_expected_termination(self):
        self.assertTrue(control(DISABLED));self.assertFalse(stock(DISABLED,status=1))
        self.assertFalse(control(A,status=0));self.assertFalse(control(DISABLED,status=0))
        for row in DISABLED:
            with self.subTest(row=row):self.assertFalse(control([x for x in DISABLED if x!=row]))
        for status in (124,125,126,127,137,139,143,255):self.assertFalse(control(DISABLED,status))
        self.assertFalse(control(DISABLED,after="00"*32))
    def test_rejects_wrong_state_or_exit_and_positive_service(self):
        for bad in ("page=false","allocations=1","unsupported-pings=0","failed-ops=2","ping-echoes=0"):
            key=bad.split("=")[0]
            import re
            altered=re.sub(r" "+re.escape(key)+r"=[^ ]+"," "+bad,DISABLED_COUNTERS)
            self.assertFalse(control([altered if x==DISABLED_COUNTERS else x for x in DISABLED]))
        for bad in ("android-agent-native-vmm: Goldfish address-space guest operation refused: GuestMemory",
                    "android-agent-native-vmm: timed out","AOSP guest COM1 diagnostic: "+V["UNSUPPORTED"]):
            self.assertFalse(control([bad if x==V["UNSUPPORTED"] else x for x in DISABLED]))
        for extra in (RAW[2],C["SUMMARY"][0],V["SPASS"],"AOSP_ADDRESS_SERVICE=PASS",
                      "AOSP Goldfish host allocator: guest selector5 opened with actual mailbox reply",
                      "Goldfish host allocator diagnostic: opens=0",V["UNSUPPORTED"],DISABLED_COUNTERS,
                      V["SELECTOR_PREFIX"]+"0","android-agent-native-vmm: unrelated crash"):
            self.assertFalse(control(DISABLED[:-2]+[extra]+DISABLED[-2:]))
        self.assertFalse(control(DISABLED[:-2]+DISABLED[-2:][::-1]))
        self.assertFalse(control(DISABLED+["trailing output"]))
        self.assertFalse(control([V["SELECTOR_PREFIX"]+"6" if x==V["SELECTOR_PREFIX"]+"5" else x for x in DISABLED]))
if __name__=="__main__":unittest.main()
