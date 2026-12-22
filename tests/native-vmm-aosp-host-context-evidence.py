#!/usr/bin/env python3
"""Accept only consumed stock-guest replies from the live system-EGL context lane."""
import argparse
import json
import os
import re
from pathlib import Path
import runpy
import stat
import sys

CONFIG=runpy.run_path(str(Path(__file__).with_name("native-vmm-aosp-host-egl-evidence.py")))
GPU=CONFIG["BASE"]
HOST,DRIVER,OPENGL,EXTENSION,EXTENSION_READ,PUID_READ,VERSION_READ,BIND,VERSION,COUNT,TABLE=[
    CONFIG[k] for k in ("HOST","DRIVER","OPENGL","EXTENSION","EXTENSION_READ","PUID_READ",
                        "VERSION_READ","BIND","VERSION","COUNT","TABLE")]
CHOOSE="AOSP stock EGL choose reply: guest read matching driver configuration"
CONTEXT="AOSP stock EGL context reply: guest read nonzero driver-backed context handle"
SURFACE="AOSP stock EGL surface reply: guest read nonzero driver-backed pbuffer handle"
CURRENT="AOSP stock EGL current reply: guest read successful driver binding"
OBS="AOSP stock EGL context observation: guest consumed real driver-backed context, pbuffer and make-current replies; Android UI unverified"
PASS="AOSP_HOST_EGL_CONTEXT_READ=PASS"
SUMMARY=tuple(m for m in GPU["MARKERS"] if m!="AOSP_GPU_PROBE=PASS")
REQUIRED=(*SUMMARY,HOST,DRIVER,OPENGL,EXTENSION,EXTENSION_READ,PUID_READ,VERSION_READ,BIND,
          VERSION,COUNT,TABLE,CONTEXT,SURFACE,CURRENT,OBS,PASS)
# Strict native prefix and u32 bounds. No arbitrary decoder strings, arguments or identities.
REFUSED=re.compile(r"AOSP stock EGL decoder refused channel: opcode=Some\(([0-9]{1,10})\)")
MAX_LOG=4<<20
STOCK_SHA="9ff93858f8162f25ba9b087ccd867a9332763ae9c6ac189eebc0068eec76e759"

def inspect(lines,status,before,after):
    all_lines=list(lines)
    seen={};duplicate=set(); watched=set(REQUIRED)|{CHOOSE}
    refused=[]
    for i,line in enumerate(all_lines):
        match=REFUSED.fullmatch(line)
        if match and len(refused)<16:
            value=int(match.group(1))
            if value<=0xffffffff:refused.append(value)
        if line in watched:
            if line in seen:duplicate.add(line)
            else:seen[line]=i
    ok_disk=before==after==STOCK_SHA
    conflict=any(m in all_lines for m in (CONFIG["BOOT"]["EGL_READ"],CONFIG["BOOT"]["PASS"],CONFIG["PASS"]))
    # An observation over a different goal, queued output, preflight readback,
    # guest stamp or config-only gate never substitutes for an actual context.
    window=all_lines[:seen[PASS]+1] if PASS in seen else all_lines
    _,legacy=GPU["inspect"](window,status)
    inherited={k:bool(legacy[k]) for k in ("first_init","second_init","userdata_read",
                                            "stock_vold_hvc1_mount","gpu_control_queue")}
    def follows(*seq):
        return all(x in seen for x in seq) and all(seen[x]<seen[y] for x,y in zip(seq,seq[1:]))
    ordered=(follows(DRIVER,OPENGL,EXTENSION,EXTENSION_READ,VERSION_READ,BIND,VERSION,COUNT,TABLE)
             and follows(HOST,VERSION) and follows(DRIVER,PUID_READ,BIND)
             and follows(TABLE,CONTEXT,CURRENT,OBS,PASS) and follows(TABLE,SURFACE,CURRENT)
             and all(follows(m,PASS) for m in SUMMARY))
    # EGLConfig can be chosen by the stock guest using already returned rows.
    # If the guest did invoke rcChooseConfig and got a matching reply, it is
    # a separate observed fact; a count-only or negative reply earns no receipt.
    choose=CHOOSE in seen
    if choose: ordered = ordered and follows(TABLE,CHOOSE,PASS)
    missing=[k for k in REQUIRED if k not in seen]
    passed=(status==0 and ok_disk and all(inherited.values()) and not missing and not duplicate and ordered and not conflict)
    if not ok_disk: state="stock_image_integrity_unverified"
    elif status in (124,137,142):state="observation_timed_out"
    elif conflict:state="contradictory_egl_or_config_only_proof"
    elif passed:state="stock_guest_consumed_real_context_surface_and_make_current"
    elif CURRENT not in seen:state="stock_guest_did_not_verify_a_current_driver_context"
    else:state="incomplete_or_out_of_order_evidence"
    return passed,dict(
        schema=1,verified=passed,status=state,probe_exit=status,stock_disk_unchanged=ok_disk,
        scope="stock Android 17 AOSP, real driver context/pbuffer/current replies; not a displayed frame, launcher, or boot-complete",
        stock_system_sha256_expected=STOCK_SHA,inherited=inherited,required_markers_missing=missing,
        refused_wire_opcodes_not_a_pass_criterion=refused,
        duplicate_markers=sorted(duplicate),valid_evidence_order=ordered,contradictory_egl_status=conflict,
        stock_driver_backed_table_read=TABLE in seen,stock_wire_choose_match_read=choose,
        stock_driver_context_handle_read=CONTEXT in seen,stock_driver_pbuffer_handle_read=SURFACE in seen,
        stock_driver_make_current_read=CURRENT in seen,driver_observation=OBS in seen,terminal_seen=PASS in seen)

def report_file(opts):
    result={"schema":1,"verified":False,"status":"unreadable_or_invalid_evidence"}
    try:
        fd=os.open(opts.log,os.O_RDONLY|os.O_NONBLOCK|os.O_NOFOLLOW|os.O_CLOEXEC)
        with os.fdopen(fd,"rb") as fp:
            meta=os.fstat(fp.fileno())
            if not stat.S_ISREG(meta.st_mode) or meta.st_nlink!=1 or meta.st_size>MAX_LOG:
                raise ValueError("invalid private log")
            data=fp.read(MAX_LOG+1)
            if len(data)!=meta.st_size:raise ValueError("incomplete private log")
        # Ignore a torn last record; never promote a prefix to a completed receipt.
        lines=[v.removesuffix(b"\r").decode("utf-8","replace") for v in
               data[:data.rfind(b"\n")+1].split(b"\n")]
        _,result=inspect(lines,opts.status,opts.before,opts.after)
    except (OSError,ValueError):
        pass
    with opts.output.open("x",encoding="utf-8") as fp:
        json.dump(result,fp,indent=2,sort_keys=True);fp.write("\n")
    return 0 if result["verified"] else 1

def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--log",type=Path,required=True);p.add_argument("--output",type=Path,required=True)
    p.add_argument("--status",type=int,required=True);p.add_argument("--before",required=True);p.add_argument("--after",required=True)
    return report_file(p.parse_args())

if __name__=="__main__":sys.exit(main())
