#!/usr/bin/env python3
"""Gate the actual stock selector-5 open and map responses, not a generic console string."""
import argparse,json,os,re,runpy,stat
from pathlib import Path
A=runpy.run_path(str(Path(__file__).with_name("native-vmm-address-space-evidence.py")))
C=A["C"];SHA=A["SHA"]
OPEN="AOSP Goldfish host allocator: guest selector5 opened with actual mailbox reply"
MAP="AOSP Goldfish host allocator: guest mapped an exclusive BAR1 allocation with actual mailbox reply"
PASS="AOSP_ADDRESS_SERVICE=PASS"
WROTE="AOSP Goldfish host allocator: guest wrote initialized mapped BAR1 storage"
FIELDS=("opens","maps","frees","mailbox-replies")
PREFIX="AOSP Goldfish host allocator counters: "
COUNTS=re.compile(re.escape(PREFIX)+" ".join(k+r"=(0|[1-9][0-9]{0,19})" for k in FIELDS))
def inspect(rows,status,before,after):
    rows=list(rows)
    _,base=A["inspect"](rows,status,"stock",before,after)
    def order(*items):
        return all(rows.count(m)==1 for m in items) and all(rows.index(a)<rows.index(b) for a,b in zip(items,items[1:]))
    # Preserve the old native registration evidence but never manufacture its
    # terminal status. All required readings are from the *same* unaltered run.
    window=rows[:rows.index(PASS)+1] if PASS in rows else rows
    _,legacy=A["GPU"]["inspect"](window,status)
    inherited={k:bool(legacy[k]) for k in base["inherited"]}
    entries=[];invalid=False
    for i,line in enumerate(rows):
        if not line.startswith(PREFIX):continue
        m=COUNTS.fullmatch(line)
        if m is None:
            invalid=True;continue
        vals=tuple(map(int,m.groups()))
        if max(vals)>0xffffffffffffffff:
            invalid=True;continue
        entries.append((i,vals))
    state=dict(zip(FIELDS,entries[-1][1])) if entries else None
    counts_ok=bool(state and not invalid and state["opens"]>0 and state["maps"]>0 and
                   state["frees"]<=state["maps"] and state["mailbox-replies"]>=state["opens"]+state["maps"]+state["frees"])
    ambiguity=len(entries)!=1
    conflict=base["conflicting_gate"] or A["SPASS"] in rows
    required=(A["CONFIG"],A["REGISTER"],OPEN,MAP,PASS)
    ok=bool(status==0 and before==after==SHA and all(inherited.values()) and not conflict and not ambiguity
            and order(*required) and all(order(m,PASS) for m in C["SUMMARY"]) and order(C["HOST"],PASS)
            and base["actual_es1_pbuffer_verified"] is True and counts_ok
            and rows.index(MAP)<entries[-1][0]<rows.index(PASS))
    return ok,dict(verified=ok,scope="Stock Android selector-5 mailbox opened and mapped exclusive BAR1 backing; no Android frame, public display, or Home claim",
        probe_exit=status,stock_system_unchanged=(before==after==SHA),inherited=inherited,
        actual_es1_pbuffer_verified=base["actual_es1_pbuffer_verified"],driver_aperture_configured=base["driver_aperture_configured"],
        guest_read_validated_ping_page_echo=base["guest_read_validated_ping_page_echo"],actual_open_reply=rows.count(OPEN)==1,
        actual_map_reply=rows.count(MAP)==1,guest_mapped_storage_write_observed=rows.count(WROTE)==1,actual_allocator_counters=state,invalid_or_duplicate_counters=invalid or len(entries)>1,
        completed_mailbox_counts_verified=counts_ok and not ambiguity,terminal_seen=rows.count(PASS)==1,conflicting_goal=conflict,
        last_typed_register_state=base["last_typed_register_state"],last_bounded_ping_selector=base["last_bounded_ping_selector"],
        stock_graphics_categories=base["stock_graphics_categories"])
def main():
    p=argparse.ArgumentParser(description=__doc__)
    for name in ("log","output"):p.add_argument("--"+name,type=Path,required=True)
    p.add_argument("--status",type=int,required=True);p.add_argument("--before",required=True);p.add_argument("--after",required=True);a=p.parse_args()
    result={"verified":False,"status":"missing_or_invalid_private_log"}
    try:
        fd=os.open(a.log,os.O_RDONLY|os.O_NONBLOCK|os.O_NOFOLLOW|os.O_CLOEXEC)
        with os.fdopen(fd,"rb") as f:
            st=os.fstat(f.fileno())
            if not stat.S_ISREG(st.st_mode) or st.st_nlink!=1 or st.st_size>4<<20:raise ValueError("invalid log")
            raw=f.read((4<<20)+1)
        if st.st_size!=len(raw):raise ValueError("invalid log")
        rows=[r.removesuffix(b"\r").decode("utf-8","replace") for r in raw[:raw.rfind(b"\n")+1].split(b"\n")]
        _,result=inspect(rows,a.status,a.before,a.after)
    except (OSError,ValueError):pass
    with a.output.open("x") as f:json.dump(result,f,indent=2,sort_keys=True);f.write("\n")
    return 0 if result["verified"] else 1
if __name__=="__main__":raise SystemExit(main())
