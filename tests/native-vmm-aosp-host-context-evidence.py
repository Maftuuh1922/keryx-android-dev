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

# Only these short tokens or numeric fields can leave the private VM log.
# Absence is unknown, never inferred as a count of zero.
CATEGORIES=frozenset(("egl_init","egl_query","config_retry","config_missing","context_create",
    "pbuffer_create","make_current","gl_string","renderengine","surfaceflinger_exit","gralloc",
    "composer","host_connection","hwc_hotplug_missing","hwc_swapchain","hwc_display_create","hwc_pose",
    "gralloc_allocate","gralloc_import","egl_native_window","egl_image_import","hwc_service_exit",
    "allocator_service_exit","graphics_abort","skia_gl_interface","skia_direct_context","skia_texture",
    "primary_display_config","primary_display_disconnected","skia_import_target","skia_import_egl_image",
    "skia_import_bind_texture","skia_import_image_target"))
U=r"([0-9]{1,10})"; I=r"(-?[0-9]{1,10})"; B=r"(true|false)"
COUNTS=re.compile(r"AOSP stock EGL chooser counts: requests="+U+" matched="+U+" zero="+U+" rejected="+U+" output_matches="+U)
ATTEMPT=re.compile(r"AOSP stock EGL chooser attempt: pairs="+U+" surface="+U+" api="+U+" flags="+U+" status="+I+" output="+B)
ES1=re.compile(r"AOSP stock EGL driver ES1 pbuffer: verified="+B)
ES1_ERROR=re.compile(r"AOSP stock EGL driver ES1 error: code="+U)
STRINGS=re.compile(r"AOSP stock EGL string reply: name="+U+" capacity="+U+" status="+I)
CAT="AOSP stock graphics failure category: "
TERMINATIONS={
    "android-agent-native-vmm: stock /data and GPU control passed, but no complete real EGL context/pbuffer/binding replies were read":"post_data_gpu_grace_expired",
    "android-agent-native-vmm: stock ACPI/Goldfish observation reached its time budget without all real proofs":"total_observation_budget_expired",
}
ENUM={0x3053:"vendor",0x3054:"version",0x3055:"extensions",0x308d:"client_apis"}

def selection_diagnostics(lines):
    snapshot=None; count_records=0; es1=None; es1_records=0
    es1_error=None; es1_error_records=0
    tries=[]; strings=[]; cats=[]; termination=[]
    for line in lines:
        if line in TERMINATIONS:
            name=TERMINATIONS[line]
            if name not in termination:termination.append(name)
            continue
        if line.startswith(CAT):
            label=line[len(CAT):]
            if label in CATEGORIES and label not in cats:cats.append(label)
            continue
        if m:=COUNTS.fullmatch(line):
            count_records+=1
            n,matches,zero,rejected,outputs=map(int,m.groups())
            if max(n,matches,zero,rejected,outputs)<=0xffffffff and n==matches+zero+rejected and outputs<=matches:
                snapshot={"requests":n,"matched_including_count_only":matches,"zero":zero,
                          "rejected":rejected,"output_matches_produced":outputs}
            continue
        if m:=ES1.fullmatch(line):
            es1_records+=1;es1=m.group(1)=="true";continue
        if m:=ES1_ERROR.fullmatch(line):
            es1_error_records+=1;code=int(m.group(1))
            es1_error=code if code<=0xffffffff else None
            continue
        if m:=ATTEMPT.fullmatch(line):
            pairs,surface,api,flags,status=map(int,m.groups()[:-1])
            if (len(tries)<16 and pairs<=32 and max(surface,api,flags)<=0xffffffff
                    and -0x80000000<=status<=0x7fffffff):
                tries.append({"attribute_pairs":pairs,"surface_mask":surface,"client_api_mask":api,
                              "request_flags":flags,"signed_result":status,"has_output_slot":m.group(6)=="true"})
            continue
        if m:=STRINGS.fullmatch(line):
            name,cap,ret=map(int,m.groups())
            if len(strings)<16 and name in ENUM and cap<=65536 and -65536<=ret<=cap:
                strings.append({"name":ENUM[name],"capacity_bytes":cap,"signed_result":ret,
                                "kind":"size_query" if cap==0 else "data_query"})
    if count_records!=1:snapshot=None
    return {"chooser_counts":snapshot,
            "chooser_request_issued":None if snapshot is None else snapshot["requests"]>0,
            "chooser_attempts_first_16":tries,"host_es1_pbuffer_verified":es1 if es1_records==1 else None,
            # Zero means no driver EGL error captured, not proof of ES1.
            "host_es1_egl_error_code":es1_error if es1_error_records==1 else None,
            "stock_egl_string_replies_consumed_first_16":strings,
            "observed_stock_graphics_categories":cats,"native_termination_categories":termination}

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
        selection_diagnostics_not_pass_criteria=selection_diagnostics(all_lines),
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
