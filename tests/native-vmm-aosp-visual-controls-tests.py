#!/usr/bin/env python3
"""Synthetic positive/negative routing tests; never publish any generated frame."""
import json
from pathlib import Path
import runpy
import tempfile
from types import SimpleNamespace
import unittest

HERE=Path(__file__).parent
VIS=runpy.run_path(str(HERE/"native-vmm-aosp-visual-tests.py")); V=VIS["V"]
GLES=runpy.run_path(str(HERE/"native-vmm-aosp-host-gles-tests.py")); G=GLES["V"];C=G["C"]
classify=runpy.run_path(str(HERE/"native-vmm-aosp-host-context-provider.py"))["classify"]
SHA=V["STOCK_SHA"]; CAP=VIS["LINES"][5]; PASS=V["PASS"]
positive=GLES["ROWS"][:];positive[positive.index(G["OBS"])+1:positive.index(G["OBS"])+1]=[CAP,V["FRAME_OBS"]];positive[-1]=PASS
E=V["EGL"]
legacy=VIS["LINES"][:5]+[E[k] for k in ("DRIVER","OPENGL","EXTENSION","EXTENSION_READ","PUID_READ","VERSION_READ","BIND","EGL_READ")]+[
    "AOSP visual diagnostic: stock EGL unavailable reply read",V["NO_FRAME"],"android-agent-native-vmm: stock visual capture did not observe a real guest scanout"]

def run(rows,mode,status,pixels=None):
    with tempfile.TemporaryDirectory() as d:
        p=Path(d);log=p/"log";log.write_text("\n".join(rows)+"\n")
        a=SimpleNamespace(mode=mode,log=log,output=p/"out",raw=p/"raw",png=p/"png",status=status,before=SHA,after=SHA)
        if pixels is not None:a.raw.write_bytes(pixels)
        code=V["gate"](a);return code,a.png.exists(),json.loads(a.output.read_text())

class VisualControls(unittest.TestCase):
    def test_real_visual_requires_pixels_and_driver_receipts(self):
        rc,png,rep=run(positive,"host-positive",0,VIS["DATA"]);self.assertEqual((rc,png,rep["verified"]),(0,True,True))
        for marker in (G["OBS"],C["CURRENT"],C["TABLE"],GLES["ERR"]+"0",GLES["LIMIT"],CAP,V["FRAME_OBS"],PASS):
            result=run([m for m in positive if m!=marker],"host-positive",0,VIS["DATA"])
            self.assertEqual(result[:2],(1,False),marker)
        for rows,status,pixels in ((positive,0,None),(positive,0,bytes(16)),(positive,1,VIS["DATA"]),
                (legacy,1,None),(positive+[V["HOST_NO_FRAME"]],0,VIS["DATA"]),(positive+[E["EGL_READ"]],0,VIS["DATA"])):
            self.assertEqual(run(rows,"host-positive",status,pixels)[:2],(1,False))
    def test_host_no_frame_remains_failure_even_after_gles_receipts(self):
        res=run([m for m in positive if m not in (CAP,V["FRAME_OBS"],PASS)]+[V["HOST_NO_FRAME"]],"host-positive",1)
        self.assertEqual(res[:2],(1,False));self.assertEqual(res[2]["status"],"real_driver_no_guest_scanout_observed")
        self.assertTrue(res[2]["make_current_read"]);self.assertGreater(res[2]["actual_guest_error_replies"],0)
    def test_surface_attachment_and_copy_are_never_screen_evidence(self):
        nobuf=[m for m in positive if m not in (CAP,V["FRAME_OBS"],PASS)]+[V["HOST_NO_FRAME"]]
        # Prior real run 50978164916 had 21 shared-ID deliveries/ref-pipe lifetimes
        # and refusals on 10015. They prove neither a surface attachment nor a flush.
        prior="AOSP stock color-buffer diagnostic: creates=21 create-failures=0 guest-id-reads=21 ref-binds=21 ref-closes=21 ref-rejections=0 live-buffers=0 storage-bytes=0"
        receipt="AOSP stock EGL decoder refused channel: opcode=Some(10015)"
        bind,flush,pre=V["SURFACE_BIND"],V["SURFACE_FLUSH"],V["SURFACE_PREFIX"]
        bound=pre+"bind-requests=3 binds=2 bind-rejections=1 flush-requests=0 flushes=0 flush-rejections=0 flushed-bytes=0"
        copied=bound.replace("flush-requests=0 flushes=0","flush-requests=1 flushes=1").replace("flushed-bytes=0","flushed-bytes=1228800")
        for extra,b,f,st in (([prior,receipt],False,False,"absent"),([bind,bound],True,False,"valid"),
                            ([bind,flush,copied],True,True,"valid"),([flush,bind,copied],True,False,"valid"),
                            ([bind,copied],True,False,"valid"),([copied],False,False,"valid")):
            rc,png,report=run(nobuf+extra,"host-positive",1)
            self.assertEqual((rc,png,report["verified"]),(1,False,False))
            self.assertEqual((report["stock_surface_color_attachment_observed"],report["stock_surface_color_mesa_copy_observed"],
                              report["stock_surface_color_counter_status"]),(b,f,st))
        for bad in ([copied,copied],[copied+" private"],[copied.replace("1228800","3")],
                    [copied.replace("binds=2","binds=3")],[copied.replace("1228800","18446744073709551616")]):
            diag=V["surface_diagnostic"]([bind,flush]+bad)
            self.assertEqual(diag["stock_surface_color_counter_status"],"invalid_or_ambiguous")
            self.assertIsNone(diag["stock_surface_color_counters"]);self.assertFalse(diag["stock_surface_color_mesa_copy_observed"])
        self.assertEqual(V["surface_diagnostic"](["AOSP guest COM1 diagnostic: "+copied])["stock_surface_color_counter_status"],"absent")
    def test_driver_queries_and_guest_dma_receipts_without_frame(self):
        a=V["QUERY_PREFIX"]+"integer=16 boolean=2 float=1"
        b=V["REFUSE_QUERY_PREFIX"]+"opcode=2111 name=35739 bytes=4"
        c=V["FBO_RECEIPT_PREFIX"]+"name=35739 value=6408"
        no=[m for m in positive if m not in (CAP,V["FRAME_OBS"],PASS)]
        rc,png,rep=run(no+[a,b,c,V["HOST_NO_FRAME"]],"host-positive",1)
        self.assertEqual((rc,png,rep["verified"]),(1,False,False))
        self.assertEqual(rep["stock_state_query_commands"]["integer"],16)
        self.assertEqual(rep["stock_refused_queries_first_16"],[dict(opcode=2111,name=35739,bytes=4)])
        self.assertEqual(rep["stock_framebuffer_query_receipts_first_16"],[dict(name=35739,value=6408)])
        d=V["query_diagnostic"]
        self.assertIsNone(d([a,a])["stock_state_query_commands"])
        self.assertEqual(d([b+" private",b.replace("2111","2000"),"AOSP guest log: "+b])["stock_refused_queries_first_16"],[])
        self.assertEqual(d([c.replace("35739","1"),c.replace("=6408","=4294967296")])["stock_framebuffer_query_receipts_first_16"],[])
        self.assertEqual(len(d([c.replace("=6408","="+str(i)) for i in range(90)])["stock_framebuffer_query_receipts_first_16"]),16)
    def test_gpu_copy_coverage_is_not_guest_scanout(self):
        row=V["COPY_PREFIX"]+"copies=2 noops=1 errors=3 pixels=32 known-pixels=11"
        rows=[m for m in positive if m not in (CAP,V["FRAME_OBS"],PASS)]
        rc,png,rep=run(rows+[row,V["HOST_NO_FRAME"]],"host-positive",1)
        self.assertEqual((rc,png,rep["verified"],rep["stock_copy_commands"]["known-pixels"]),(1,False,False,11))
        d=V["copy_diagnostic"]
        for bad in ([row,row],[row+" extra"],[row.replace("known-pixels=11","known-pixels=33")],
                    [row.replace("copies=2","copies=0")],[row.replace("pixels=32","pixels=99999999")]):
            self.assertIsNone(d(bad)["stock_copy_commands"])
        self.assertEqual(d(["AOSP guest log: "+row])["stock_copy_command_status"],"absent")
        self.assertEqual(d([V["COPY_PREFIX"]+"copies=0 noops=0 errors=0 pixels=0 known-pixels=0"])["stock_copy_command_status"],"valid")
    def test_guest_buffer_commands_are_not_a_screen(self):
        pre=V["GEOMETRY_PREFIX"];row=pre+"gen-calls=1 generated-names=2 binds=3 allocs=1 subuploads=0 upload-bytes=8 attribs=1 draws=1"
        rows=[m for m in positive if m not in (CAP,V["FRAME_OBS"],PASS)]
        rc,png,rep=run(rows+[row,V["HOST_NO_FRAME"]],"host-positive",1)
        self.assertEqual((rc,png,rep["verified"],rep["stock_geometry_commands"]["draws"]),(1,False,False,1))
        d=V["geometry_diagnostic"]
        for bad in ([row,row],[row+" private"],[row.replace("gen-calls=1","gen-calls=0")],
                     [row.replace("allocs=1","allocs=0")],[row.replace("draws=1","draws=18446744073709551616")]):
            self.assertIsNone(d(bad)["stock_geometry_commands"])
        self.assertEqual(d(["AOSP guest log: "+row])["stock_geometry_command_status"],"absent")
    def test_raster_state_acceptance_without_frame_or_error_receipt(self):
        pre=V["RASTER_PREFIX"];row=pre+"depth-mask=2 other-state=3 boolean-queries=0"
        noframe=[m for m in positive if m not in (CAP,V["FRAME_OBS"],PASS)]
        rc,png,rep=run(noframe+[row,V["HOST_NO_FRAME"]],"host-positive",1)
        self.assertEqual((rc,png,rep["verified"]),(1,False,False))
        self.assertEqual(rep["stock_raster_commands"],{"depth-mask":2,"other-state":3,"boolean-queries":0})
        d=V["raster_diagnostic"]
        for rows in ([row,row],[row+" private"],[row.replace("depth-mask=2","depth-mask=-1")],
                     [row.replace("other-state=3","other-state=18446744073709551616")]):
            self.assertIsNone(d(rows)["stock_raster_commands"])
        self.assertEqual(d(["AOSP guest log: "+row])["stock_raster_command_status"],"absent")
    def test_shared_image_import_never_proves_a_frame(self):
        d=V["image_alias_diagnostic"];base=V["ALIAS_PREFIX"];err=V["ALIAS_ERR"]
        row=base+"bind-requests=3 binds=2 bind-rejections=1 imported-reads=3 imported-writes=1 imported-read-bytes=20 imported-write-bytes=4"
        receipt=err+"reads=2 zero=1"
        nobuf=[m for m in positive if m not in (CAP,V["FRAME_OBS"],PASS)]
        rc,png,rep=run(nobuf+[row,receipt,V["HOST_NO_FRAME"]],"host-positive",1)
        self.assertEqual((rc,png,rep["verified"]),(1,False,False))
        self.assertEqual(rep["stock_color_image_counters"]["binds"],2)
        self.assertEqual(rep["stock_color_image_error_receipt"],dict(reads=2,zero=1))
        for rows in ([row,row],[row+" private"],[row.replace("binds=2","binds=3")],
                     [row.replace("read-bytes=20","read-bytes=8")],[row.replace("read-bytes=20","read-bytes=19")],
                     [row.replace("read-bytes=20","read-bytes=18446744073709551616")]):
            self.assertIsNone(d(rows)["stock_color_image_counters"])
        for rows in ([row,receipt,receipt],[row,err+"reads=4 zero=0"],[row,err+"reads=1 zero=2"],[receipt]):
            self.assertIsNone(d(rows)["stock_color_image_error_receipt"])
        self.assertEqual(d(["AOSP guest log: "+row])["stock_color_image_diagnostic_status"],"absent")
    def test_fb_query_config_and_guest_receipts_do_not_imply_pixels(self):
        d=V["framebuffer_diagnostic"];pre=V["FB_PREFIX"];reply=V["FB_REPLY_PREFIX"]
        profile=pre+"width=640 height=480 xdpi=160 ydpi=160 "
        end=profile+"guest-param-reads=3 guest-param-mask=3"
        rs=[reply+"selector=1 value=640",reply+"selector=2 value=480"]
        self.assertEqual(d([profile+"guest-param-reads=0 guest-param-mask=0"])["stock_framebuffer_guest_read_parameters"],{})
        self.assertEqual(d(rs+[end])["stock_framebuffer_guest_read_parameters"],{"width":640,"height":480})
        nobuf=[m for m in positive if m not in (CAP,V["FRAME_OBS"],PASS)]
        rc,png,r=run(nobuf+rs+[end,V["HOST_NO_FRAME"]],"host-positive",1)
        self.assertEqual((rc,png,r["verified"],r["stock_framebuffer_guest_param_reads"]),(1,False,False,3))
        for log in ([rs[0],end],rs+[end,end],[end,*rs],rs+[rs[0],end],
                    [rs[0].replace("640","1"),rs[1],end],rs+[end.replace("reads=3","reads=1")],
                    rs+[end.replace("mask=3","mask=19")],rs+[end.replace("reads=3","reads=4294967296")],
                    [reply+"selector=0 value=640",end],rs+["AOSP guest COM1 diagnostic: "+end]):
            self.assertIsNone(d(log)["stock_framebuffer_guest_param_reads"])
        self.assertEqual(d(["AOSP guest COM1 diagnostic: "+end,"AOSP stock EGL decoder refused channel: opcode=Some(10007)"])["stock_framebuffer_diagnostic_status"],"absent")
    def test_primary_create_and_pose_are_not_frames(self):
        prefix=V["PRIMARY_PREFIX"]
        row=prefix+"create-requests=1 created-replies=1 pose-requests=2 pose-replies=2 guest-create-reads=1 guest-pose-reads=2 created=true posed=true"
        nobuf=[m for m in positive if m not in (CAP,V["FRAME_OBS"],PASS)]
        rc,png,r=run(nobuf+[row,V["HOST_NO_FRAME"]],"host-positive",1)
        self.assertEqual((rc,png,r["verified"],r["stock_primary_display_diagnostic"]["guest-pose-reads"]),(1,False,False,2))
        for rows in ([row,row],[row+" private"],[row.replace("guest-pose-reads=2","guest-pose-reads=3")],[row.replace("created=true","created=false")]):
            self.assertIsNone(V["primary_diagnostic"](rows)["stock_primary_display_diagnostic"])
    def test_graphics_log_health_private_and_not_scanout(self):
        pre=V["LOG_PREFIX"]
        good=pre+"hvc-bytes=500 hvc-lines=4 parsed=3 selected=1 overlong=1 com1-lines=18"
        noframe=[x for x in positive if x not in (CAP,V["FRAME_OBS"],PASS)]+[V["HOST_NO_FRAME"]]
        rc,png,r=run(noframe+[good,"AOSP guest HVC1 graphics diagnostic: secret arbitrary guest payload"],"host-positive",1)
        self.assertEqual((rc,png,r["verified"],r["stock_graphics_log_counts"]["selected"]),(1,False,False,1))
        self.assertNotIn("secret",json.dumps(r))
        prefix="AOSP stock graphics milestone: "
        rc,png,r=run(noframe+[prefix+"renderengine_gl_info",prefix+"hwc_primary_config",prefix+"private app"],"host-positive",1)
        self.assertEqual((rc,png,r["verified"],r["stock_graphics_milestones"]),(1,False,False,["renderengine_gl_info","hwc_primary_config"]))
        self.assertNotIn("private app",json.dumps(r))
        labels=("hwc_hotplug_missing","hwc_swapchain","hwc_display_create","hwc_pose","gralloc_allocate",
                "gralloc_import","egl_native_window","egl_image_import","hwc_service_exit",
                "allocator_service_exit","graphics_abort","skia_gl_interface","skia_direct_context","skia_texture",
                "primary_display_config","primary_display_disconnected","skia_import_target","skia_import_egl_image",
                "skia_import_bind_texture","skia_import_image_target")
        pref="AOSP stock graphics failure category: "
        rc,png,r=run(noframe+[good,*[pref+x for x in labels],pref+labels[0],
            pref+"unpublished secret label","AOSP guest COM1 diagnostic: "+pref+"context_create"],"host-positive",1)
        self.assertEqual((rc,png,r["verified"],r["observed_stock_graphics_categories"]),(1,False,False,list(labels)))
        self.assertNotIn("secret",json.dumps(r))
        h=V["graphics_log_health"]
        self.assertEqual(h(["AOSP guest COM1 diagnostic: "+good])["stock_graphics_log_diagnostic_status"],"absent")
        for bad in ([good,good],[good+" raw"],[good.replace("selected=1","selected=4")],
                    [good.replace("overlong=1","overlong=2")],[good.replace("hvc-bytes=500","hvc-bytes=3")],
                    [good.replace("500","18446744073709551616")]):
            self.assertIsNone(h(bad)["stock_graphics_log_counts"])
        zero=pre+"hvc-bytes=0 hvc-lines=0 parsed=0 selected=0 overlong=0 com1-lines=0"
        self.assertEqual(h([zero])["stock_graphics_log_counts"]["hvc-lines"],0)
    def test_render_close_is_a_lifecycle_observation_not_an_exit_cause(self):
        n=V["CLOSE_PREFIX"]+"guest-render-closes=20 guest-process-closes=3 revoked-render-leases=1 host-render-rejections=0"
        pt=V["POINT_PREFIX"]+"reason=guest-close accepted=19 recent=10007,10062,10063,10015"
        rc,png,r=run([x for x in positive if x not in (CAP,V["FRAME_OBS"],PASS)]+[pt,n,V["HOST_NO_FRAME"]],"host-positive",1)
        self.assertEqual((rc,png,r["verified"],r["stock_render_close_checkpoints_first_16"][0]["recent_opcodes"]),(1,False,False,[10007,10062,10063,10015]))
        for bad in ([n,n,pt],[n]+[pt]*17,[n,pt+" private"],[n,pt.replace("10007","94915")],
                    [n,pt.replace("accepted=19","accepted=2")],[n.replace("closes=20","closes=4294967296"),pt]):
            self.assertIsNone(V["render_lifecycle"](bad)["stock_render_lifecycle_counters"])
    def test_skia_texture_args_and_gles_cap_values_are_diagnostic_only(self):
        fp=V["TEXFAIL_PREFIX"];vp=V["GLES_VALUE_PREFIX"];ip=G["INTEGER_PREFIX"]
        entry=fp+"width=384 height=384 protected=0 writable=1 format=1"
        w=vp+"name=3379 first=1024 second=0";xy=vp+"name=3386 first=640 second=480"
        extras=[ip+"3379 bytes=4",w,ip+"3386 bytes=8",xy,entry,entry]
        noframe=[x for x in positive if x not in (CAP,V["FRAME_OBS"],PASS)]+extras+[V["HOST_NO_FRAME"]]
        rc,png,rep=run(noframe,"host-positive",1)
        self.assertEqual((rc,png,rep["verified"]),(1,False,False))
        self.assertTrue(rep["guest_gl_error_codes_first_16"]);self.assertTrue(rep["guest_gl_integer_receipts_first_16"])
        self.assertEqual(rep["stock_gles_guest_limit_values_first_16"],[{"name":3379,"values":[1024]},{"name":3386,"values":[640,480]}])
        self.assertEqual(rep["stock_skia_texture_failures_first_16"],[dict(width=384,height=384,protected=False,writable=True,format=1)])
        obs=V["skia_observations"]
        self.assertFalse(obs([w,ip+"3379 bytes=4","foreign",w,ip+"3379 bytes=4",w.replace("second=0","second=12"),
                             ip+"3379 bytes=4",w.replace("3379","1234")])["stock_gles_guest_limit_values_first_16"])
        for bad in ("private address "+entry,entry+" ptr=0xabcd",entry.replace("384","99999"),entry.replace("=1","=4294967296")):
            self.assertFalse(obs([bad])["stock_skia_texture_failures_first_16"])
    def test_legacy_control_is_not_an_image_and_does_not_mask_failures(self):
        rc,png,r=run(legacy,"legacy-negative",1)
        self.assertEqual((rc,png,r["negative_control_verified"],r["verified"]),(0,False,True,False))
        for rows,status,pixels in ((legacy,0,None),(legacy,124,None),(legacy+[CAP],1,None),(legacy+[PASS],1,None),
                (legacy,1,VIS["DATA"]),(legacy[:-1],1,None),(positive,0,VIS["DATA"])):
            self.assertEqual(run(rows,"legacy-negative",status,pixels)[:2],(1,False))
        for marker in legacy:self.assertEqual(run([m for m in legacy if m!=marker],"legacy-negative",1)[:2],(1,False),marker)
    def test_ubuntu_signature_not_a_generic_failure_or_debian_pass(self):
        base=GLES["OLD"]["POSITIVE"]
        rows=base[:base.index(C["CONTEXT"])]+["AOSP stock EGL driver ES1 pbuffer: verified=false",
            "AOSP stock EGL driver ES1 error: code=12291",
            "AOSP stock EGL chooser counts: requests=7 matched=0 zero=7 rejected=0 output_matches=0",
            "AOSP stock EGL chooser attempt: pairs=0 surface=0 api=1 flags=0 status=0 output=true",
            next(iter(C["TERMINATIONS"]))]
        def state(r,provider="ubuntu",status=1):
            return classify(C["inspect"](r,status,SHA,SHA)[1],provider)
        self.assertEqual(state(rows),"verified_negative_es1_unavailable_no_context")
        self.assertIsNone(state(rows,"debian-es1"));self.assertIsNone(state(rows,status=124))
        for m in rows:self.assertIsNone(state([r for r in rows if r!=m]),m)
        self.assertIsNone(state(rows+["AOSP stock EGL decoder refused channel: opcode=Some(2108)"]))
        self.assertIsNone(state(rows+[C["CURRENT"]]))
        for provider in ("ubuntu","debian-es1"):
            self.assertEqual(state(base+[GLES["ES1"]],provider,0),"verified_positive_context")
if __name__=="__main__":unittest.main()
