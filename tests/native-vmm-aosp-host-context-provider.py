#!/usr/bin/env python3
"""Classify a typed Mesa provider result without turning an unknown regression green."""
import argparse
import json
from pathlib import Path
import runpy

C=runpy.run_path(str(Path(__file__).with_name("native-vmm-aosp-host-context-evidence.py")))
def classify(report,provider):
    d=report.get("selection_diagnostics_not_pass_criteria",{})
    if report.get("verified") is True and d.get("host_es1_pbuffer_verified") is True:
        return "verified_positive_context"
    if provider!="ubuntu":return None
    counts=d.get("chooser_counts") or {}
    n=counts.get("requests")
    attempts=d.get("chooser_attempts_first_16") or []
    inherited=report.get("inherited",{})
    missing=[*C["SUMMARY"],C["CONTEXT"],C["SURFACE"],C["CURRENT"],C["OBS"],C["PASS"]]
    # Requires the actual per-boot negative signature. Generic timeouts, a
    # missing read, renderer refusal, altered disk or any actual positive fail.
    if (report.get("verified") is False and report.get("probe_exit")==1
        and report.get("status")=="stock_guest_did_not_verify_a_current_driver_context"
        and report.get("stock_disk_unchanged") is True and report.get("stock_system_sha256_expected")==C["STOCK_SHA"]
        and set(inherited)=={"first_init","second_init","userdata_read","stock_vold_hvc1_mount","gpu_control_queue"}
        and all(v is True for v in inherited.values())
        and report.get("stock_driver_backed_table_read") is True
        and all(report.get(k) is False for k in ("stock_wire_choose_match_read","stock_driver_context_handle_read",
            "stock_driver_pbuffer_handle_read","stock_driver_make_current_read","driver_observation","terminal_seen","contradictory_egl_status"))
        and report.get("required_markers_missing")==missing
        and report.get("duplicate_markers")==[] and report.get("refused_wire_opcodes_not_a_pass_criterion")==[]
        and d.get("host_es1_pbuffer_verified") is False and d.get("host_es1_egl_error_code")==0x3003
        and d.get("native_termination_categories")==["post_data_gpu_grace_expired"]
        and d.get("chooser_request_issued") is True and type(n) is int and n>0 and counts=={
            "requests":n,"matched_including_count_only":0,"zero":n,"rejected":0,"output_matches_produced":0}
        and all(a.get("signed_result")==0 for a in attempts)
        and any(a.get("attribute_pairs")==0 and a.get("client_api_mask")==1 and a.get("has_output_slot") is True for a in attempts)):
        return "verified_negative_es1_unavailable_no_context"
    return None
if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("provider",choices=("ubuntu","debian-es1"));p.add_argument("report",type=Path)
    a=p.parse_args();state=classify(json.loads(a.report.read_text()),a.provider)
    if not state:raise SystemExit("Unexpected provider result. No expected negative or verified positive proof.")
    print(state)
