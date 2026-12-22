#!/usr/bin/env python3
"""Linux fixture and stock-driver proofs are distinct; no pixels, services or Home claims."""
import argparse,json,os,re,runpy,stat
from pathlib import Path
ROOT=Path(__file__).parent
G=runpy.run_path(str(ROOT/"native-vmm-aosp-host-gles-evidence.py"))
C=G["C"]; GPU=C["GPU"]; SHA=C["STOCK_SHA"]
LCOUNTS="Goldfish address-space Linux proof: configured; allocations=3 frees=3 zeroed-bytes=24576 status-reads=6"
LRECEIPT="Goldfish address-space Linux guest receipt: NATIVE_GOLDFISH_ADDRESS_SPACE=1"
LPASS="GOLDFISH_ADDRESS_SPACE_SMOKE=PASS"
CONFIG="AOSP Goldfish address-space driver: page and physical aperture configured"
REGISTER="AOSP Goldfish address-space driver: guest handle and validated ping page echoed"
SPASS="AOSP_ADDRESS_SPACE_DRIVER=PASS"
UNSUPPORTED="android-agent-native-vmm: Goldfish address-space guest operation refused: UnsupportedPing"
WORKER_EXIT="android-agent-native-vmm: native KVM worker failed (exit status: 1)"
COUNTER_PREFIX="Goldfish address-space diagnostic: "
SELECTOR_PREFIX="Goldfish address-space ping selector: "

COUNTER_KEYS="mapped page phys allocations frees zeroed-bytes status-reads handles ping-registrations handle-echoes ping-echoes unsupported-pings failed-ops".split()
COUNTER=re.compile("Goldfish address-space diagnostic: "+" ".join(re.escape(k)+"="+
                   ("(true|false)" if i<3 else "([0-9]{1,20})") for i,k in enumerate(COUNTER_KEYS)))
def progress(rows):
    out=None
    for line in rows:
        if m:=COUNTER.fullmatch(line):
            values=[(v=="true" if i<3 else int(v)) for i,v in enumerate(m.groups())]
            if max(values[3:])<(1<<64):out=dict(zip(COUNTER_KEYS,values))
    return out

def inspect(rows,status,role,before=None,after=None):
    rows=list(rows)
    failures=[m.group(1) for line in rows if (m:=re.fullmatch(r"android-agent-native-vmm: Goldfish address-space Linux fixture failed: ([A-Za-z0-9_-]{1,64})",line))]
    tags=[int(m.group(1)) for line in rows if (m:=re.fullmatch(r"Goldfish address-space ping selector: ([0-9]{1,3})",line)) and int(m.group(1))<=255]
    def one(x):return rows.count(x)==1
    def order(*items):return all(one(x) for x in items) and all(rows.index(x)<rows.index(y) for x,y in zip(items,items[1:]))
    if role=="linux":
        conflicting=any(x.startswith("Goldfish address-space Linux proof:") and x!=LCOUNTS for x in rows)
        ok=status==0 and order(LCOUNTS,LRECEIPT,LPASS) and not conflicting and SPASS not in rows
        return ok,dict(verified=ok,scope="Disposable Linux PCI fixture; not the Android driver, graphics service or scanout",
                       fixture_failure_label=failures[-1] if failures else None,last_typed_register_state=progress(rows),linux_host_progress=one(LCOUNTS),independent_guest_page_validation=one(LRECEIPT),probe_exit=status,terminal_seen=one(LPASS))
    if role not in ("stock","disabled-service-control"):raise ValueError("unrecognized role")
    win=rows[:rows.index(SPASS)+1] if SPASS in rows else rows
    _,legacy=GPU["inspect"](win,status)
    inherited={x:bool(legacy[x]) for x in ("first_init","second_init","userdata_read","stock_vold_hvc1_mount","gpu_control_queue")}
    stock_ok=(before==after==SHA)
    diags=C["selection_diagnostics"](win)
    conflicting=any(x in rows for x in (LPASS,C["PASS"],G["PASS"],"AOSP_VISUAL_PROBE=PASS",C["CONFIG"]["BOOT"]["EGL_READ"]))
    if role=="disabled-service-control":
        # This CI role is not a successful registration, service, mount, or display gate.
        # Require the exact disabled-mode signature, not an arbitrary nonzero exit or
        # merely a guest message mentioning PCI or an unsupported selector.
        counters=[x for x in rows if x.startswith(COUNTER_PREFIX)]
        selectors=[x for x in rows if x.startswith(SELECTOR_PREFIX)]
        expected=dict(zip(COUNTER_KEYS,(True,True,True,0,0,0,2,1,1,1,1,1,1)))
        actual=progress(counters)
        probe_errors=[x for x in rows if x.startswith("android-agent-native-vmm: ")]
        exact_exit=(probe_errors==[UNSUPPORTED,WORKER_EXIT] and
                    [x for x in rows if x][-1:]==[WORKER_EXIT])
        wrong_lane=conflicting or any(
            x in (*C["SUMMARY"],SPASS,"AOSP_ADDRESS_SERVICE=PASS") or
            x.startswith(("AOSP Goldfish host allocator:","AOSP Goldfish host allocator counters:",
                          "Goldfish host allocator diagnostic:"))
            for x in rows)
        driver_ready=(all(order(C[k],C["CURRENT"],UNSUPPORTED) for k in ("CONTEXT","SURFACE"))
                      and order(C["HOST"],C["CURRENT"],UNSUPPORTED)
                      and diags["host_es1_pbuffer_verified"] is True)
        expected_registration=(len(counters)==1 and actual==expected and selectors==[SELECTOR_PREFIX+"5"]
                               and order(CONFIG,REGISTER,counters[0],selectors[0],UNSUPPORTED,WORKER_EXIT))
        guest_partial=(all(inherited[key] for key in ("first_init","second_init","userdata_read","gpu_control_queue"))
                       and not inherited["stock_vold_hvc1_mount"])
        ok=bool(status==1 and stock_ok and driver_ready and guest_partial and exact_exit and
                expected_registration and not wrong_lane)
        return ok,dict(verified=ok,scope="Negative control only: stock driver registered its ping page and the deliberately disabled allocator refused selector 5; no successful service, encrypted /data mount, frame or Home claimed.",
                       control="selector5_disabled",expected_failure_verified=ok,service_success=False,
                       native_exit_is_exact_unsupported_ping=exact_exit,stock_system_unchanged=stock_ok,
                       probe_exit=status,inherited=inherited,actual_es1_pbuffer_verified=diags["host_es1_pbuffer_verified"],
                       stock_current_context_observed=one(C["CURRENT"]),driver_aperture_configured=one(CONFIG),
                       guest_read_validated_ping_page_echo=one(REGISTER),last_typed_register_state=actual,
                       last_bounded_ping_selector=tags[-1] if tags else None,conflicting_gate=wrong_lane)
    ok=bool(status==0 and stock_ok and all(inherited.values()) and order(CONFIG,REGISTER,SPASS)
            and all(order(m,SPASS) for m in C["SUMMARY"]) and order(C["HOST"],SPASS)
            and diags["host_es1_pbuffer_verified"] is True and not conflicting)
    return ok,dict(verified=ok,probe_exit=status,scope="Stock AOSP PCI driver programmed aperture, handle and validated ping page; not a completed service ping, rendered frame, or Home",
                   last_typed_register_state=progress(rows),last_bounded_ping_selector=tags[-1] if tags else None,stock_system_unchanged=stock_ok,inherited=inherited,actual_es1_pbuffer_verified=diags["host_es1_pbuffer_verified"],
                   stock_current_context_observed=one(C["CURRENT"]),driver_aperture_configured=one(CONFIG),
                   guest_read_validated_ping_page_echo=one(REGISTER),terminal_seen=one(SPASS),conflicting_gate=conflicting,
                   stock_graphics_categories=diags["observed_stock_graphics_categories"])

def main():
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("--role",choices=("linux","stock","disabled-service-control"),required=True)
    for name in ("log","output"):p.add_argument("--"+name,type=Path,required=True)
    p.add_argument("--status",type=int,required=True);p.add_argument("--before");p.add_argument("--after");a=p.parse_args()
    report={"verified":False,"status":"unreadable_or_torn_private_log"}
    try:
        fd=os.open(a.log,os.O_RDONLY|os.O_NOFOLLOW|os.O_NONBLOCK|os.O_CLOEXEC)
        with os.fdopen(fd,"rb") as f:
            st=os.fstat(f.fileno())
            if not stat.S_ISREG(st.st_mode) or st.st_nlink!=1 or st.st_size>4<<20:raise ValueError("invalid")
            raw=f.read((4<<20)+1)
        if len(raw)!=st.st_size or not raw.endswith(b"\n"):raise ValueError("invalid")
        rows=[v.removesuffix(b"\r").decode("utf8","replace") for v in raw[:raw.rfind(b"\n")+1].split(b"\n")]
        _,report=inspect(rows,a.status,a.role,a.before,a.after)
    except (OSError,ValueError):pass
    with a.output.open("x") as f:json.dump(report,f,indent=2,sort_keys=True);f.write("\n")
    return 0 if report["verified"] else 1
if __name__=="__main__":raise SystemExit(main())
