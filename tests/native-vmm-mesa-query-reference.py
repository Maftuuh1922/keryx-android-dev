#!/usr/bin/env python3
"""Read a real FBO's GLES2 query values and preferred pixel format from native EGL."""
import ctypes as c
from pathlib import Path
import runpy
import struct
import sys
api=runpy.run_path(str(Path(__file__).with_name("native-vmm-mesa-state-reference.py")))
egl,gl,fn,check,ints=(api[k] for k in ("egl","gl","fn","check","ints"))
P,U,I,F,B,PI=(api[k] for k in ("P","U","I","F","B","PI"))
FB,RB,TEX=0x8d40,0x8d41,0x0de1
def render(case):
    display=fn(egl,"eglGetPlatformDisplay",P,U,P,P)(0x31dd,None,None);check(display)
    check(fn(egl,"eglInitialize",U,P,PI,PI)(display,None,None));check(fn(egl,"eglBindAPI",U,U)(0x30a0))
    try:
        cfg=P();n=I()
        attrs=ints(0x3033,1,0x3040,4,0x3024,8,0x3023,8,0x3022,8,0x3021,8,0x3031,0,0x3038)
        check(fn(egl,"eglChooseConfig",U,P,PI,c.POINTER(P),I,PI)(display,attrs,c.byref(cfg),1,c.byref(n)));check(n.value==1)
        surface=fn(egl,"eglCreatePbufferSurface",P,P,P,PI)(display,cfg,ints(0x3057,4,0x3056,2,0x3038));check(surface)
        ctx=fn(egl,"eglCreateContext",P,P,P,P,PI)(display,cfg,None,ints(0x3098,2,0x3038));check(ctx)
        check(fn(egl,"eglMakeCurrent",U,P,P,P,P)(display,surface,surface,ctx))
        def call(name,params,*args):return fn(gl,name,None,*params)(*args)
        def gen(name):id=U();call(name,(I,c.POINTER(U)),1,c.byref(id));check(id.value);return id.value
        def integer(pname,n=1):
            a=(I*n)();call("glGetIntegerv",(U,PI),pname,a);return list(a)
        bind=lambda name,t,x:call(name,(U,U),t,x)
        f=gen("glGenFramebuffers");bind("glBindFramebuffer",FB,f)
        t=gen("glGenTextures");bind("glBindTexture",TEX,t)
        call("glTexParameteri",(U,U,I),TEX,0x2801,0x2600)
        call("glTexImage2D",(U,I,I,I,I,I,U,U,P),TEX,0,0x1908,4,2,0,0x1908,0x1401,None)
        call("glFramebufferTexture2D",(U,U,U,U,I),FB,0x8ce0,TEX,t,0)
        rb=0
        if case:
            rb=gen("glGenRenderbuffers");bind("glBindRenderbuffer",RB,rb)
            fmt,at=[(0x81a5,0x8d00),(0x8d48,0x8d20),(0x8d62,0x8ce0)][case-1]
            call("glRenderbufferStorage",(U,U,I,I),RB,fmt,4,2)
            call("glFramebufferRenderbuffer",(U,U,U,U),FB,at,RB,rb)
        check(fn(gl,"glCheckFramebufferStatus",U,U)(FB)==0x8cd5)
        check(integer(0x8ca6)[0]==f and integer(0x8069)[0]==t and integer(0x8ca7)[0]==rb)
        call("glClearColor",(F,)*4,1,0,0,1);call("glClear",(U,),0x4000)
        call("glViewport",(I,)*4,-2,1,3,2);call("glScissor",(I,)*4,1,-2,2,1)
        call("glDepthRangef",(F,F),0.25,0.75);call("glColorMask",(B,)*4,1,0,1,0)
        vals=[]
        for pname in [0x0d52,0x0d53,0x0d54,0x0d55,0x0d56,0x0d57,0x80a9,0x80a8]:vals+=integer(pname)
        vals+=integer(0xba2,4)+integer(0xc10,4)
        out=struct.pack("<"+"i"*len(vals),*vals)
        dep=(F*2)();call("glGetFloatv",(U,c.POINTER(F)),0x0b70,dep)
        mask=(B*4)();call("glGetBooleanv",(U,c.POINTER(B)),0xc23,mask);out+=struct.pack("<ff",*dep)+bytes(mask)
        fmt,typ=integer(0x8b9b)[0],integer(0x8b9a)[0]
        def pixel(f,t):
            a=(B*32)();call("glReadPixels",(I,I,I,I,U,U,P),0,0,1,1,f,t,a);check(fn(gl,"glGetError",U)()==0);return bytes(a[:4])
        preferred=pixel(fmt,typ); mandatory=pixel(0x1908,0x1401);check(mandatory==bytes((255,0,0,255)))
        if (fmt,typ)==(0x1907,0x8363):check(int.from_bytes(preferred[:2],sys.byteorder)==0xf800)
        if (fmt,typ)==(0x1908,0x1401):check(preferred==mandatory)
        if (fmt,typ)==(0x80e1,0x1401):check(preferred==bytes((0,0,255,255)))
        return out+struct.pack("<II",fmt,typ)+preferred+mandatory
    finally:fn(egl,"eglTerminate",U,P)(display)
if __name__=="__main__":
    if len(sys.argv)!=2 or sys.argv[1] not in ("0","1","2","3"):raise SystemExit(2)
    sys.stdout.buffer.write(render(int(sys.argv[1])))
