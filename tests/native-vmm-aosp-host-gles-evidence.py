#!/usr/bin/env python3
"""Prove a stock guest *consumed* a real glGetError response, not that it drew a frame."""
import argparse
import json
import os
import re
import runpy
import stat
from pathlib import Path

C = runpy.run_path(str(Path(__file__).with_name("native-vmm-aosp-host-context-evidence.py")))
GPU = C["GPU"]
PASS = "AOSP_HOST_GLES_ERROR_READ=PASS"
OBS = "AOSP stock GLES observation: guest consumed glGetError on its current driver context; Android UI unverified"
PREFIX = "AOSP stock GLES error reply: guest read driver glGetError code="
INTEGER_PREFIX = "AOSP stock GLES integer reply: name="
INTEGER = re.compile(re.escape(INTEGER_PREFIX) + r"([1-9][0-9]{0,9}) bytes=([1-9][0-9]{0,9})")
# The stock guest may serve some limits from its own cache. Never invent those replies.
INTEGER_SHAPES = {0x8869:4,0x8b4d:4,0x0d33:4,0x851c:4,0x84e8:4,0x0d3a:8}
GL_STRING = re.compile(r"AOSP stock GLES string reply: name=([1-9][0-9]{0,9}) capacity=(0|[1-9][0-9]{0,9}) status=(-?[0-9]{1,10})")
GL_STRING_NAMES = {0x1f00:"vendor",0x1f01:"renderer",0x1f02:"version",0x1f03:"extensions",0x8b8c:"shading_language_version"}
GRACE_END = "android-agent-native-vmm: stock /data and GPU control passed, but no complete GLES error and integer replies were read on the current driver context"
ERROR = re.compile(re.escape(PREFIX) + r"(0|[1-9][0-9]{0,9})")
GL_ERRORS = frozenset((0, 0x500, 0x501, 0x502, 0x503, 0x504, 0x505, 0x506, 0x507))
REQUIRED = tuple(line for line in C["REQUIRED"] if line != C["PASS"]) + (OBS, PASS)
FORBIDDEN = (C["PASS"], C["CONFIG"]["PASS"], C["CONFIG"]["BOOT"]["PASS"],
             C["CONFIG"]["BOOT"]["EGL_READ"], "AOSP_GPU_PROBE=PASS", "AOSP_VISUAL_PROBE=PASS")

def inspect(lines, status, before, after, *, visual=False):
    # Same real prerequisite stream and actual terminal from the current goal.
    # Never append a fake context or GLES terminal to a visual observation.
    terminal = "AOSP_VISUAL_PROBE=PASS" if visual else PASS
    required = REQUIRED[:-1] + (terminal,)
    forbidden = tuple(m for m in FORBIDDEN if m != terminal) + ((PASS,) if visual else ())
    rows = list(lines)
    seen, duplicates, ids, codes = {}, set(), [], []
    bad_receipt = False
    integers = []; integer_ids = []; strings = []
    refused = []
    known = set(required) | {C["CHOOSE"]}
    for i, row in enumerate(rows):
        if row in known:
            if row in seen: duplicates.add(row)
            else: seen[row] = i
        if row.startswith(PREFIX):
            m = ERROR.fullmatch(row)
            if m is None or int(m.group(1)) not in GL_ERRORS:
                bad_receipt = True
            else:
                ids.append(i)
                if len(codes) < 16: codes.append(int(m.group(1)))
        if row.startswith(INTEGER_PREFIX):
            m = INTEGER.fullmatch(row)
            if m is None:
                bad_receipt = True
            elif int(m.group(1)) not in INTEGER_SHAPES:
                # Other well-formed limit lookups are not accepted as stock evidence.
                pass
            elif INTEGER_SHAPES[int(m.group(1))] != int(m.group(2)):
                bad_receipt = True
            else:
                integer_ids.append(i)
                if len(integers) < 16:
                    integers.append({"name": int(m.group(1)), "bytes": int(m.group(2))})
        if m := GL_STRING.fullmatch(row):
            name,cap,signed_result = map(int,m.groups())
            if len(strings)<16 and name in GL_STRING_NAMES and cap<=65536 and -65536<=signed_result<=cap:
                strings.append({"name":GL_STRING_NAMES[name],"capacity_bytes":cap,"signed_result":signed_result})
        if m := C["REFUSED"].fullmatch(row):
            code = int(m.group(1))
            if code <= 0xffffffff and len(refused) < 16: refused.append(code)
    def order(*items):
        return all(item in seen for item in items) and all(seen[a] < seen[b] for a,b in zip(items,items[1:]))
    def labels(*names): return tuple(C[name] for name in names)
    window = rows[:seen[terminal]+1] if terminal in seen else rows
    _, detail = GPU["inspect"](window, status)
    inherited = {key: bool(detail[key]) for key in ("first_init","second_init","userdata_read","stock_vold_hvc1_mount","gpu_control_queue")}
    diags = C["selection_diagnostics"](rows)
    # No substitution or synthetic terminal passed to an older verifier. The
    # old context prerequisites are read directly from this same unmodified log.
    current_order = (order(*labels("DRIVER","OPENGL","EXTENSION","EXTENSION_READ","VERSION_READ","BIND","VERSION","COUNT","TABLE"))
                     and order(*labels("DRIVER","PUID_READ","BIND")) and order(*labels("HOST","VERSION"))
                     and order(*labels("TABLE","CONTEXT","CURRENT","OBS"),OBS,terminal)
                     and order(*labels("TABLE","SURFACE","CURRENT"))
                     and all(order(m,terminal) for m in C["SUMMARY"])
                     and (C["CHOOSE"] not in seen or order(*labels("TABLE","CHOOSE"),terminal)))
    receipts_ordered = bool(ids and C["CURRENT"] in seen and OBS in seen and terminal in seen
                            and seen[C["CURRENT"]] < ids[0] < seen[OBS]
                            and ids[-1] < seen[terminal])
    integer_after_error = bool(receipts_ordered and integer_ids
                               and seen[C["CURRENT"]] < integer_ids[0]
                               and any(ids[0] < i < seen[OBS] for i in integer_ids)
                               and integer_ids[-1] < seen[terminal])
    missing = [m for m in required if m not in seen]
    ok_disk = before == after == C["STOCK_SHA"]
    conflict = any(m in rows for m in forbidden)
    verified = (status == 0 and ok_disk and all(inherited.values()) and not duplicates and not missing
                and not conflict and not bad_receipt and current_order and receipts_ordered and integer_after_error
                and diags["host_es1_pbuffer_verified"] is True)
    return bool(verified), dict(
        schema=1, verified=bool(verified), probe_exit=status, stock_disk_unchanged=ok_disk,
        scope="Debian system Mesa and stock Android guest glGetError and glGetIntegerv reads on a live context; not an Android frame, Home, or app launch",
        inherited=inherited, missing_required_native_markers=missing, duplicate_native_markers=sorted(duplicates),
        contradictory_previous_gate=conflict, valid_context_prerequisite_order=current_order,
        stock_driver_context_read=C["CONTEXT"] in seen, stock_driver_pbuffer_read=C["SURFACE"] in seen,
        stock_driver_make_current_read=C["CURRENT"] in seen,
        stock_driver_error_read_after_current=bool(ids and C["CURRENT"] in seen and seen[C["CURRENT"]] < ids[0]),
        error_receipts_in_order=receipts_ordered,
        integer_reply_after_error=integer_after_error, integer_reply_count=len(integer_ids),
        integer_replies_first_16=integers, stock_error_reply_count=len(ids), stock_error_codes_first_16=codes, invalid_error_receipt=bad_receipt,
        refused_wire_opcodes_first_16=refused, stock_gles_observation=OBS in seen, terminal_seen=terminal in seen,
        selection_diagnostics=diags, stock_gles_string_replies_first_16=strings,
        native_gles_time_budget=("post_data_gpu_grace_expired" if GRACE_END in rows else None))

def report_file(args):
    result = {"schema":1, "verified":False, "status":"invalid_or_missing_log"}
    try:
        fd = os.open(args.log,os.O_RDONLY|os.O_NOFOLLOW|os.O_NONBLOCK|os.O_CLOEXEC)
        with os.fdopen(fd,"rb") as src:
            meta = os.fstat(src.fileno())
            if not stat.S_ISREG(meta.st_mode) or meta.st_nlink != 1 or meta.st_size > C["MAX_LOG"]:
                raise ValueError("invalid bounded regular log")
            data = src.read(C["MAX_LOG"]+1)
        if len(data) != meta.st_size: raise ValueError("incomplete private log")
        rows = [v.removesuffix(b"\r").decode("utf-8","replace") for v in data[:data.rfind(b"\n")+1].split(b"\n")]
        _, result = inspect(rows,args.status,args.before,args.after)
    except (OSError,ValueError):
        pass
    with args.output.open("x",encoding="utf-8") as stream:
        json.dump(result,stream,indent=2,sort_keys=True); stream.write("\n")
    return 0 if result["verified"] else 1

if __name__ == "__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--log",type=Path,required=True);p.add_argument("--output",type=Path,required=True)
    p.add_argument("--status",type=int,required=True);p.add_argument("--before",required=True);p.add_argument("--after",required=True)
    raise SystemExit(report_file(p.parse_args()))
