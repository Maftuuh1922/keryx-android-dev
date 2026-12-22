#!/usr/bin/env python3
"""Publish a stock scanout only on a verified run. A frame is not Android Home proof."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import runpy
import stat
import struct
import sys
import zlib

GPU = runpy.run_path(str(Path(__file__).with_name("native-vmm-aosp-gpu-evidence.py")))
EGL = runpy.run_path(str(Path(__file__).with_name("native-vmm-aosp-egl-bootstrap-evidence.py")))
STOCK_SHA = "9ff93858f8162f25ba9b087ccd867a9332763ae9c6ac189eebc0068eec76e759"
CAPTURE = re.compile(r"AOSP visual frame evidence: complete guest transfer and flush; "
                     r"width=([1-9][0-9]{0,3}) height=([1-9][0-9]{0,3}) bytes=([1-9][0-9]{0,7})")
PASS = "AOSP_VISUAL_PROBE=PASS"
NO_FRAME = "AOSP visual diagnostic: no guest-rendered scanout after bounded observation"
HOST_NO_FRAME = "AOSP host visual diagnostic: no guest-rendered scanout after bounded observation"
FRAME_OBS = "AOSP visual observation: real nonuniform stock guest scanout, Home unverified"
GLES = runpy.run_path(str(Path(__file__).with_name("native-vmm-aosp-host-gles-evidence.py")))
MAX_LOG = 4 << 20
MAX_W, MAX_H = 1920, 1080

SURFACE_BIND = "AOSP stock surface color: actual shared buffer attached to a real surface"
SURFACE_FLUSH = "AOSP stock surface color: actual Mesa pixels copied into the attached buffer"
SURFACE_PREFIX = "AOSP stock surface-color diagnostic: "
SURFACE_KEYS = ("bind-requests","binds","bind-rejections","flush-requests","flushes","flush-rejections","flushed-bytes")
SURFACE_RE = re.compile(re.escape(SURFACE_PREFIX)+" ".join(key+r"=(0|[1-9][0-9]{0,19})" for key in SURFACE_KEYS))

def surface_diagnostic(lines):
    """Report native completion separately from requests. Neither async operation is a scanout."""
    candidates=[line for line in lines if line.startswith(SURFACE_PREFIX)]
    snapshots=[SURFACE_RE.fullmatch(line) for line in candidates]
    values=tuple(map(int,snapshots[0].groups())) if len(snapshots)==1 and snapshots[0] else ()
    counters=None
    if values and max(values)<1<<64:
        br,b,be,fr,f,fe,n=values
        if br==b+be and fr==f+fe and (n==0 if f==0 else b>0 and n>=4*f and n%4==0):
            counters=dict(zip(SURFACE_KEYS,values))
    bind=bool(counters and counters["binds"] and lines.count(SURFACE_BIND)==1)
    flush=bool(bind and counters["flushes"] and lines.count(SURFACE_FLUSH)==1
               and lines.index(SURFACE_BIND)<lines.index(SURFACE_FLUSH))
    return dict(stock_surface_color_counters=counters,
                stock_surface_color_counter_status=("valid" if counters is not None else "invalid_or_ambiguous" if candidates else "absent"),
                stock_surface_color_attachment_observed=bind,stock_surface_color_mesa_copy_observed=flush)

ALIAS_PREFIX="AOSP stock color image diagnostic: "
ALIAS_ERR="AOSP stock color image error receipt: "
ALIAS_KEYS=("bind-requests","binds","bind-rejections","imported-reads","imported-writes","imported-read-bytes","imported-write-bytes")
ALIAS_NUM=r"(0|[1-9][0-9]{0,19})"
ALIAS_RE=re.compile(re.escape(ALIAS_PREFIX)+" ".join(k+"="+ALIAS_NUM for k in ALIAS_KEYS))
ALIAS_ERROR_RE=re.compile(re.escape(ALIAS_ERR)+"reads="+ALIAS_NUM+" zero="+ALIAS_NUM)

def image_alias_diagnostic(lines):
    """A 10020 binding is void; later glGetError receipts and actual mutable pixel transfers are distinct."""
    def parse(prefix,regex):
        rows=[regex.fullmatch(line) for line in lines if line.startswith(prefix)]
        v=tuple(map(int,rows[0].groups())) if len(rows)==1 and rows[0] else ()
        return bool(rows),v if v and max(v)<1<<64 else ()
    present,counts=parse(ALIAS_PREFIX,ALIAS_RE)
    errs,receipts=parse(ALIAS_ERR,ALIAS_ERROR_RE)
    ok=False
    if counts:
        n,b,r,reads,writes,rb,wb=counts
        def rgba(ops,size): return (ops==size==0 or ops>0 and size>=4*ops and size%4==0)
        ok=(n==b+r and (b>0 or reads==writes==0) and rgba(reads,rb) and rgba(writes,wb))
    receipt_ok=bool(ok and receipts and receipts[1]<=receipts[0]<=counts[1])
    return dict(stock_color_image_counters=dict(zip(ALIAS_KEYS,counts)) if ok else None,
                stock_color_image_diagnostic_status="valid" if ok else "invalid_or_ambiguous" if present else "absent",
                stock_color_image_error_receipt=dict(zip(("reads","zero"),receipts)) if receipt_ok else None,
                stock_color_image_error_receipt_status="valid" if receipt_ok else "invalid_or_ambiguous" if errs else "absent")

RASTER_PREFIX="AOSP stock raster state diagnostic: "
RASTER_KEYS=("depth-mask","other-state","boolean-queries")
RASTER_RE=re.compile(re.escape(RASTER_PREFIX)+" ".join(k+r"=(0|[1-9][0-9]{0,19})" for k in RASTER_KEYS))
def raster_diagnostic(lines):
    rows=[RASTER_RE.fullmatch(line) for line in lines if line.startswith(RASTER_PREFIX)]
    vals=tuple(map(int,rows[0].groups())) if len(rows)==1 and rows[0] else ()
    valid=bool(vals) and max(vals)<1<<64
    return dict(stock_raster_commands=dict(zip(RASTER_KEYS,vals)) if valid else None,
                stock_raster_command_status="valid" if valid else "invalid_or_ambiguous" if rows else "absent")

GEOMETRY_PREFIX="AOSP stock geometry diagnostic: "
GEOMETRY_KEYS=("gen-calls","generated-names","binds","allocs","subuploads","upload-bytes","attribs","draws")
GEOMETRY_RE=re.compile(re.escape(GEOMETRY_PREFIX)+" ".join(k+r"=(0|[1-9][0-9]{0,19})" for k in GEOMETRY_KEYS))
def geometry_diagnostic(lines):
    rows=[GEOMETRY_RE.fullmatch(line) for line in lines if line.startswith(GEOMETRY_PREFIX)]
    vals=tuple(map(int,rows[0].groups())) if len(rows)==1 and rows[0] else ()
    valid=(bool(vals) and max(vals)<1<<64 and (vals[1]==0 or vals[0]>0) and
           (vals[5]==0 or vals[3]>0 or vals[4]>0))
    return dict(stock_geometry_commands=dict(zip(GEOMETRY_KEYS,vals)) if valid else None,
                stock_geometry_command_status="valid" if valid else "invalid_or_ambiguous" if rows else "absent")

QUERY_PREFIX="AOSP stock GLES state query diagnostic: "
QUERY_KEYS=("integer","boolean","float")
QUERY_RE=re.compile(re.escape(QUERY_PREFIX)+" ".join(k+r"=(0|[1-9][0-9]{0,19})" for k in QUERY_KEYS))
REFUSE_QUERY_PREFIX="AOSP stock GLES refused query: "
REFUSE_QUERY_RE=re.compile(re.escape(REFUSE_QUERY_PREFIX)+r"opcode=(2106|2109|2111) name=(0|[1-9][0-9]{0,9}) bytes=(0|[1-9][0-9]{0,9})")
FBO_RECEIPT_PREFIX="AOSP stock GLES framebuffer query receipt: "
FBO_RECEIPT_RE=re.compile(re.escape(FBO_RECEIPT_PREFIX)+r"name=([1-9][0-9]{0,9}) value=(0|[1-9][0-9]{0,9})")
FBO_RECEIPT_NAMES=set(range(0xd52,0xd58))|{0x80a8,0x80a9,0x8b9a,0x8b9b}
def query_diagnostic(lines):
    rows=[QUERY_RE.fullmatch(line) for line in lines if line.startswith(QUERY_PREFIX)]
    vals=tuple(map(int,rows[0].groups())) if len(rows)==1 and rows[0] else ()
    ok=bool(vals) and max(vals)<1<<64
    refused=[];receipts=[]
    for line in lines:
        if (m:=REFUSE_QUERY_RE.fullmatch(line)) and len(refused)<16:
            op,n,b=map(int,m.groups());row=dict(opcode=op,name=n,bytes=b)
            if max(n,b)<=0xffffffff and row not in refused:refused.append(row)
        if (m:=FBO_RECEIPT_RE.fullmatch(line)) and len(receipts)<16:
            n,v=map(int,m.groups());row=dict(name=n,value=v)
            if n in FBO_RECEIPT_NAMES and v<=0xffffffff and row not in receipts:receipts.append(row)
    return dict(stock_state_query_commands=dict(zip(QUERY_KEYS,vals)) if ok else None,
                stock_state_query_command_status="valid" if ok else "invalid_or_ambiguous" if rows else "absent",
                stock_refused_queries_first_16=refused,stock_framebuffer_query_receipts_first_16=receipts)

COPY_PREFIX="AOSP stock GLES copy diagnostic: "
COPY_KEYS=("copies","noops","errors","pixels","known-pixels")
COPY_RE=re.compile(re.escape(COPY_PREFIX)+" ".join(k+r"=(0|[1-9][0-9]{0,19})" for k in COPY_KEYS))
def copy_diagnostic(lines):
    rows=[COPY_RE.fullmatch(line) for line in lines if line.startswith(COPY_PREFIX)]
    vals=tuple(map(int,rows[0].groups())) if len(rows)==1 and rows[0] else ()
    valid=(bool(vals) and max(vals)<1<<64 and vals[4]<=vals[3] and
           ((vals[0]==vals[3]==0) or 0<vals[0]<=vals[3]<=vals[0]*1024*1024))
    return dict(stock_copy_commands=dict(zip(COPY_KEYS,vals)) if valid else None,
                stock_copy_command_status="valid" if valid else "invalid_or_ambiguous" if rows else "absent")

FB_PREFIX="AOSP stock framebuffer diagnostic: "
FB_REPLY_PREFIX="AOSP stock framebuffer param reply: "
FB_NUM=r"(0|[1-9][0-9]{0,9})"
FB_KEYS=("width","height","xdpi","ydpi")
FB_SUMMARY=re.compile(re.escape(FB_PREFIX)+" ".join(k+"="+FB_NUM for k in (*FB_KEYS,"guest-param-reads","guest-param-mask")))
FB_REPLY=re.compile(re.escape(FB_REPLY_PREFIX)+"selector=([1-4]) value="+FB_NUM)

def framebuffer_diagnostic(lines):
    """Configuration alone is not a guest read. Neither is a presented framebuffer."""
    sums=[(i,FB_SUMMARY.fullmatch(x)) for i,x in enumerate(lines) if x.startswith(FB_PREFIX)]
    replies=[(i,FB_REPLY.fullmatch(x)) for i,x in enumerate(lines) if x.startswith(FB_REPLY_PREFIX)]
    valid=len(sums)==1 and sums[0][1] is not None and len(replies)<=4
    values=tuple(map(int,sums[0][1].groups())) if valid else ()
    seen={}
    if valid:
        w,h,xd,yd,count,mask=values
        valid=(0<w<=4096 and 0<h<=4096 and 4*w*h<=32*1024*1024 and 0<xd<=4096 and 0<yd<=4096 and
               count<=0xffffffff and mask<16 and mask.bit_count()<=count and (mask!=0)==(count!=0))
        for i,m in replies:
            if not m or i>=sums[0][0]:valid=False;break
            k,v=map(int,m.groups())
            if k in seen or values[k-1]!=v:valid=False;break
            seen[k]=v
        valid=valid and mask==sum(1<<(k-1) for k in seen)
    return dict(stock_framebuffer_diagnostic_status=("valid" if valid else "invalid_or_ambiguous" if sums or replies else "absent"),
                stock_framebuffer_profile=dict(zip(FB_KEYS,values[:4])) if valid else None,
                stock_framebuffer_guest_param_reads=values[4] if valid else None,
                stock_framebuffer_guest_param_mask=values[5] if valid else None,
                stock_framebuffer_guest_read_parameters={FB_KEYS[k-1]:v for k,v in sorted(seen.items())} if valid else None)

PRIMARY_PREFIX="AOSP stock primary display diagnostic: "
PRIMARY_KEYS=("create-requests","created-replies","pose-requests","pose-replies","guest-create-reads","guest-pose-reads")
PRIMARY_RE=re.compile(re.escape(PRIMARY_PREFIX)+" ".join(k+"="+FB_NUM for k in PRIMARY_KEYS)+r" created=(true|false) posed=(true|false)")

def primary_diagnostic(lines):
    candidates=[PRIMARY_RE.fullmatch(x) for x in lines if x.startswith(PRIMARY_PREFIX)]
    m=candidates[0] if len(candidates)==1 else None
    valid=False;data=None
    if m:
        nums=tuple(map(int,m.groups()[:6]));creq,cok,preq,pok,cr,pr=nums
        created,posed=(v=="true" for v in m.groups()[6:])
        valid=(max(nums)<=0xffffffff and cr<=cok<=creq and pr<=pok<=preq and (not posed or created))
        if valid:
            data=dict(zip(PRIMARY_KEYS,nums),created=created,posed=posed)
    return dict(stock_primary_display_diagnostic_status=("valid" if valid else "invalid_or_ambiguous" if candidates else "absent"),
                stock_primary_display_diagnostic=data)

LOG_PREFIX="AOSP stock graphics log diagnostic: "
LOG_KEYS=("hvc-bytes","hvc-lines","parsed","selected","overlong","com1-lines")
LOG_RE=re.compile(re.escape(LOG_PREFIX)+" ".join(k+r"=(0|[1-9][0-9]{0,19})" for k in LOG_KEYS))

def graphics_log_health(lines):
    """Native reader's bounded counters; never expose logcat or guest identifiers."""
    rows=[LOG_RE.fullmatch(x) for x in lines if x.startswith(LOG_PREFIX)]
    vals=tuple(map(int,rows[0].groups())) if len(rows)==1 and rows[0] else ()
    valid=False
    if vals and max(vals)<=0xffffffffffffffff:
        n,total,parsed,selected,overlong,_=vals
        valid=selected<=parsed and parsed+overlong<=total<=n
    milestone_prefix="AOSP stock graphics milestone: "
    milestones=[label for label in ("renderengine_gl_info","hwc_primary_config") if milestone_prefix+label in lines]
    return dict(stock_graphics_milestones=milestones,stock_graphics_log_diagnostic_status=("valid" if valid else "invalid_or_ambiguous" if rows else "absent"),
                stock_graphics_log_counts=dict(zip(LOG_KEYS,vals)) if valid else None)

CLOSE_PREFIX="AOSP stock render lifecycle diagnostic: "
CLOSE_KEYS=("guest-render-closes","guest-process-closes","revoked-render-leases","host-render-rejections")
CLOSE_SUM=re.compile(re.escape(CLOSE_PREFIX)+" ".join(k+r"=(0|[1-9][0-9]{0,9})" for k in CLOSE_KEYS))
POINT_PREFIX="AOSP stock render close checkpoint: "
POINT_RE=re.compile(re.escape(POINT_PREFIX)+r"reason=(guest-close|lease-revoked|host-rejected) accepted=([1-9][0-9]{0,9}) recent=(none|[1-9][0-9]{0,4}(?:,[1-9][0-9]{0,4}){0,3})")

def render_lifecycle(lines):
    records=[CLOSE_SUM.fullmatch(x) for x in lines if x.startswith(CLOSE_PREFIX)]
    points=[POINT_RE.fullmatch(x) for x in lines if x.startswith(POINT_PREFIX)]
    vals=tuple(map(int,records[0].groups())) if len(records)==1 and records[0] else ()
    valid=bool(vals) and max(vals)<=0xffffffff and len(points)<=16
    kept=[]
    if valid:
        for m in points:
            if not m:valid=False;break
            reason,n,ops=m.groups();n=int(n)
            ops=[] if ops=="none" else [int(k) for k in ops.split(",")]
            if n>0xffffffff or n<len(ops) or any(not (1000<=k<4000 or 10000<=k<11000) for k in ops):
                valid=False;break
            kept.append(dict(reason=reason,accepted=n,recent_opcodes=ops))
    return dict(stock_render_lifecycle_status=("valid" if valid else "invalid_or_ambiguous" if records or points else "absent"),
                stock_render_lifecycle_counters=dict(zip(CLOSE_KEYS,vals)) if valid else None,
                stock_render_close_checkpoints_first_16=kept if valid else None)

GLES_VALUE_PREFIX="AOSP stock GLES limit value: "
GLES_VALUE=re.compile(re.escape(GLES_VALUE_PREFIX)+r"name=([1-9][0-9]{0,9}) first=(0|[1-9][0-9]{0,9}) second=(0|[1-9][0-9]{0,9})")
LIMIT_SHAPES={**GLES["INTEGER_SHAPES"],0x8872:4,0x8dfb:4,0x8dfc:4,0x8dfd:4}
TEXFAIL_PREFIX="AOSP stock Skia texture failure: "
TEXFAIL=re.compile(re.escape(TEXFAIL_PREFIX)+r"width=([1-9][0-9]{0,4}) height=([1-9][0-9]{0,4}) protected=([01]) writable=([01]) format=(0|[1-9][0-9]{0,9})")

def skia_observations(lines):
    """Only bounded scalar/vector capability names and structured texture dimensions, never pointers."""
    limits=[]; fail=[]
    for i,line in enumerate(lines):
        if m:=GLES_VALUE.fullmatch(line):
            name,a,b=map(int,m.groups());shape=LIMIT_SHAPES.get(name)
            if (len(limits)<16 and shape and a<=0x7fffffff and b<=0x7fffffff and
                (shape==8 or b==0) and i>0 and lines[i-1]==GLES["INTEGER_PREFIX"]+str(name)+" bytes="+str(shape)):
                limits.append({"name":name,"values":[a,b] if shape==8 else [a]})
        elif m:=TEXFAIL.fullmatch(line):
            w,h,pr,wr,fmt=map(int,m.groups())
            if max(w,h)>65535 or fmt>0xffffffff:continue
            point={"width":w,"height":h,"protected":bool(pr),"writable":bool(wr),"format":fmt}
            if len(fail)<16 and point not in fail:fail.append(point)
    return dict(stock_gles_guest_limit_values_first_16=limits,stock_skia_texture_failures_first_16=fail)


class Invalid(Exception):
    """Only fixed public diagnostic codes may be passed to this exception."""


def regular(path, max_bytes, exact=None):
    # Private fresh directory + no symlinks, FIFOs, devices, directories or hardlink aliases.
    fd = os.open(path, os.O_RDONLY | os.O_NONBLOCK | os.O_NOFOLLOW | os.O_CLOEXEC)
    with os.fdopen(fd, "rb") as fp:
        st = os.fstat(fp.fileno())
        if (not stat.S_ISREG(st.st_mode) or st.st_nlink != 1 or st.st_size > max_bytes
                or (exact is not None and st.st_size != exact)):
            raise Invalid("unsafe_file_or_invalid_length")
        data = fp.read(max_bytes + 1)
        if len(data) != st.st_size:
            raise Invalid("capture_changed_during_read")
        return data


def markers(lines, status, before, after):
    # Convert both inherited proof streams into booleans. Never echo any guest text,
    # arbitrary path, process ID, command line, or raw initialization/error string.
    _, gpu = GPU["inspect"](lines, status)
    _, egl = EGL["inspect"](lines, status)
    fields = {
        "first_stage_init": bool(gpu["first_init"]), "second_stage_init": bool(gpu["second_init"]),
        "userdata_disk_read": bool(gpu["userdata_read"]),
        "encrypted_userdata_mount_hvc_vold": bool(gpu["stock_vold_hvc1_mount"]),
        "gpu_get_display_info": bool(gpu["gpu_control_queue"]),
    }
    caps = [(i, CAPTURE.fullmatch(line)) for i, line in enumerate(lines)
            if line.startswith("AOSP visual frame evidence:")]
    end = [i for i, line in enumerate(lines) if line == PASS]
    stock_ok = before == after == STOCK_SHA
    report = dict(schema=1, product="Android Agent for Linux", source="stock Android 17 AOSP API 37.2 x86_64 r08",
                  scope="stock VirtIO 2D scanout only; no identification of launcher or boot-complete",
                  probe_exit=status, stock_disk_unchanged=stock_ok, expected_stock_disk_sha256=STOCK_SHA,
                  stock_egl_unavailable_consumed=(bool(egl["stock_egl_unavailable_guest_read"]) or
                      "AOSP visual diagnostic: stock EGL unavailable reply read" in lines),
                  stock_graphics_hard_failure_observed=(
                      "AOSP visual diagnostic: stock graphics hard failure observed" in lines),
                  stock_opengles_request=bool(egl["stock_opengles_pipe_request"]),
                  guest_scanout_marker_seen=bool(caps), bounded_no_frame_marker=NO_FRAME in lines,
                  timeout_observed=status in (124,137,142), **fields)
    # Typed optional diagnostics, never sufficient for positive frame proof.
    color_fields=("creates","create-failures","guest-id-reads","ref-binds","ref-closes","ref-rejections","live-buffers","storage-bytes")
    color_prefix="AOSP stock color-buffer diagnostic: "
    pat=re.compile(re.escape(color_prefix)+" ".join(k+r"=(0|[1-9][0-9]{0,19})" for k in color_fields))
    snapshots=[pat.fullmatch(line) for line in lines if line.startswith(color_prefix)]
    numbers=tuple(map(int,snapshots[0].groups())) if len(snapshots)==1 and snapshots[0] else ()
    report.update(
        stock_allocator_open_observed="AOSP Goldfish host allocator: guest selector5 opened with actual mailbox reply" in lines,
        stock_allocator_map_observed="AOSP Goldfish host allocator: guest mapped an exclusive BAR1 allocation with actual mailbox reply" in lines,
        stock_allocator_guest_write_observed="AOSP Goldfish host allocator: guest wrote initialized mapped BAR1 storage" in lines,
        stock_color_id_read_observed="AOSP stock color buffer: guest read a real allocated handle" in lines,
        stock_color_ref_binding_observed="AOSP stock color buffer: guest bound the same handle on a separate refcount pipe" in lines,
        stock_color_buffer_counters=dict(zip(color_fields,numbers)) if numbers and max(numbers)<=0xffffffffffffffff else None)
    report.update(surface_diagnostic(lines), **image_alias_diagnostic(lines), **raster_diagnostic(lines), **geometry_diagnostic(lines), **query_diagnostic(lines), **copy_diagnostic(lines), **framebuffer_diagnostic(lines), **primary_diagnostic(lines), **graphics_log_health(lines), **render_lifecycle(lines))
    reason = None
    if not stock_ok:
        reason = "stock_image_integrity_not_verified"
    elif report["bounded_no_frame_marker"]:
        reason = "no_guest_scanout_observed"
    elif report["timeout_observed"]:
        reason = "capture_timeout"
    elif status != 0:
        reason = "probe_failed_before_verified_scanout"
    elif not all(fields.values()):
        reason = "stock_boot_or_gpu_evidence_incomplete"
    elif len(caps) != 1 or caps[0][1] is None or len(end) != 1 or end[0] <= caps[0][0]:
        reason = "missing_ambiguous_or_unordered_capture"
    if reason:
        return report, None, reason
    width, height, n = map(int, caps[0][1].groups())
    if width > MAX_W or height > MAX_H or n != 4 * width * height:
        return report, None, "invalid_scanout_dimensions"
    return report, (width,height,n), None


def png(w,h,rgba):
    def chunk(tag,data):
        return struct.pack(">I",len(data)) + tag + data + struct.pack(">I",zlib.crc32(tag+data))
    stride = 4*w
    raster = b"".join(b"\x00"+rgba[i:i+stride] for i in range(0,len(rgba),stride))
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR",struct.pack(">IIBBBBB",w,h,8,6,0,0,0))
            + chunk(b"IDAT",zlib.compress(raster,6)) + chunk(b"IEND",b""))


def has_visible_contrast(rgba):
    # Reject alpha-only differences or arbitrary RGB beneath fully transparent pixels.
    # Compare visible RGB composited on black, without changing published pixels.
    def visible(i):
        a = rgba[i+3]
        return tuple((rgba[i+c]*a+127)//255 for c in range(3))
    seed = visible(0)
    return any(visible(i) != seed for i in range(4,len(rgba),4))


def gate(args):
    report = {"verified":False,"status":"invalid_evidence_input"}
    try:
        data = regular(args.log,MAX_LOG)
        # A torn final line from a killed process cannot complete an evidence record.
        lines = [line.removesuffix(b"\r").decode("utf-8","replace")
                 for line in data[:data.rfind(b"\n")+1].split(b"\n")]
        report, shape, reason = markers(lines,args.status,args.before,args.after)
        mode = getattr(args,"mode","scanout")
        if mode=="legacy-negative":
            _, egl=EGL["inspect"](lines,args.status)
            endmsg="android-agent-native-vmm: stock visual capture did not observe a real guest scanout"
            unavailable="AOSP visual diagnostic: stock EGL unavailable reply read"
            checkpoints=(EGL["EGL_READ"],unavailable,NO_FRAME,endmsg)
            ordered=(all(lines.count(m)==1 for m in checkpoints) and
                     all(lines.index(a)<lines.index(b) for a,b in zip(checkpoints,checkpoints[1:])))
            correct=(ordered and args.status==1 and all(report[k] for k in ("stock_disk_unchanged","first_stage_init",
                     "second_stage_init","userdata_disk_read","encrypted_userdata_mount_hvc_vold","gpu_get_display_info"))
                     and egl["egl_unavailable_bytes_consumed"]==12 and not report["guest_scanout_marker_seen"]
                     and not any(m in lines for m in (PASS,FRAME_OBS,HOST_NO_FRAME,GLES["C"]["HOST"],GLES["OBS"]))
                     and not os.path.lexists(args.raw) and not os.path.lexists(args.png))
            report.update(verified=False,negative_control_verified=bool(correct),status=(
                "legacy_egl_unavailable_negative_verified_no_display" if correct else "unexpected_legacy_control_result"))
            with args.output.open("x",encoding="utf8") as fp:json.dump(report,fp,indent=2,sort_keys=True);fp.write("\n")
            return 0 if correct else 1
        if mode=="host-positive":
            live,detail=GLES["inspect"](lines,args.status,args.before,args.after,visual=True)
            report["driver_path"]="real_system_mesa"
            report["actual_guest_error_replies"]=detail["stock_error_reply_count"]
            report["actual_guest_integer_replies"]=detail["integer_reply_count"]
            report["guest_gl_error_codes_first_16"]=detail["stock_error_codes_first_16"]
            report["guest_gl_integer_receipts_first_16"]=detail["integer_replies_first_16"]
            report.update(skia_observations(lines))
            report["guest_gl_string_receipts"]=detail["stock_gles_string_replies_first_16"]
            report["make_current_read"]=detail["stock_driver_make_current_read"]
            report["guest_gles_observation"]=detail["stock_gles_observation"]
            report["host_es1_pbuffer_verified"]=detail["selection_diagnostics"]["host_es1_pbuffer_verified"]
            report["refused_wire_opcodes_first_16"]=detail["refused_wire_opcodes_first_16"]
            report["observed_stock_graphics_categories"]=detail["selection_diagnostics"]["observed_stock_graphics_categories"]
            report["host_driver_bounded_no_frame"]=HOST_NO_FRAME in lines
            report["stock_graphics_hard_failure_observed"] |= "AOSP host visual diagnostic: stock graphics hard failure observed" in lines
            caps=[i for i,line in enumerate(lines) if CAPTURE.fullmatch(line)]
            if report["stock_egl_unavailable_consumed"] or NO_FRAME in lines:
                raise Invalid("legacy_unavailable_evidence_in_real_driver_lane")
            if args.before==args.after==STOCK_SHA and report["host_driver_bounded_no_frame"]:
                raise Invalid("real_driver_no_guest_scanout_observed")
            if reason:raise Invalid(reason)
            if not live:raise Invalid("real_driver_gles_receipts_not_verified")
            if not (len(caps)==1 and lines.count(FRAME_OBS)==1 and lines.index(GLES["OBS"])<caps[0]<lines.index(FRAME_OBS)<lines.index(PASS)):
                raise Invalid("real_scanout_observation_missing_or_out_of_order")
        if reason:
            raise Invalid(reason)
        w,h,n = shape
        if not args.raw.exists():
            raise Invalid("missing_scanout_file")
        rgba = regular(args.raw,n,exact=n)
        if not has_visible_contrast(rgba):
            raise Invalid("no_visible_color_variation")
        out = png(w,h,rgba)
        with args.png.open("xb") as fp:
            fp.write(out)
        report.update(verified=True,status="stock_nonuniform_frame_captured",width=w,height=h,
                      encoding="tightly packed RGBA8888 in device scanout row order",rgba_bytes=n,
                      rgba_sha256=hashlib.sha256(rgba).hexdigest(),png_sha256=hashlib.sha256(out).hexdigest())
    except Invalid as exc:
        report.update(verified=False,status=str(exc))
    except (OSError,ValueError,OverflowError):
        report.update(verified=False,status="evidence_io_or_format_error")
    with args.output.open("x",encoding="utf8") as fp:
        json.dump(report,fp,indent=2,sort_keys=True)
        fp.write("\n")
    return 0 if report["verified"] else 1


def main():
    p=argparse.ArgumentParser(description=__doc__)
    for opt in ("log","raw","png","output"):
        p.add_argument("--"+opt,required=True,type=Path)
    p.add_argument("--mode",required=True,choices=("legacy-negative","host-positive"))
    p.add_argument("--status",required=True,type=int)
    p.add_argument("--before",required=True)
    p.add_argument("--after",required=True)
    return gate(p.parse_args())


if __name__=="__main__":
    sys.exit(main())
