#!/usr/bin/env python3
"""Independent EGL/GLES oracle on the CI system driver, without any project decoder.
Outputs the query results and real 4x2 pixels to stdout, not an Android screenshot."""
import ctypes as c
import struct
import sys

egl=c.CDLL("libEGL.so.1"); gl=c.CDLL("libGLESv2.so.2")
P,U,I,F,B=c.c_void_p,c.c_uint,c.c_int,c.c_float,c.c_ubyte
PI=c.POINTER(I)
def fn(lib,name,ret,*params):
    f=getattr(lib,name);f.restype=ret;f.argtypes=list(params);return f
def check(x):
    if not x:raise RuntimeError("EGL operation failed")
def ints(*v):return (I*len(v))(*v)
def main(mutate):
    display=fn(egl,"eglGetPlatformDisplay",P,U,P,P)(0x31dd,None,None) # EGL_PLATFORM_SURFACELESS_MESA
    check(display);check(fn(egl,"eglInitialize",U,P,PI,PI)(display,None,None))
    check(fn(egl,"eglBindAPI",U,U)(0x30a0))
    try:
        cfg=P(); n=I()
        attrs=ints(0x3033,1,0x3040,4,0x3024,8,0x3023,8,0x3022,8,0x3021,8,0x3031,0,0x3038)
        check(fn(egl,"eglChooseConfig",U,P,PI,c.POINTER(P),I,PI)(display,attrs,c.byref(cfg),1,c.byref(n)));check(n.value==1)
        surf=fn(egl,"eglCreatePbufferSurface",P,P,P,PI)(display,cfg,ints(0x3057,4,0x3056,2,0x3038));check(surf)
        ctx=fn(egl,"eglCreateContext",P,P,P,P,PI)(display,cfg,None,ints(0x3098,2,0x3038));check(ctx)
        check(fn(egl,"eglMakeCurrent",U,P,P,P,P)(display,surf,surf,ctx))
        def call(name,params,*args):return fn(gl,name,None,*params)(*args)
        def query(key,n):
            buf=(B*n)();call("glGetBooleanv",(U,c.POINTER(B)),key,buf);return bytes(buf)
        call("glClearColor",(F,)*4,0,0,1,1);call("glClear",(U,),0x4000)
        # Same exact reset-family prefix as QPR2 Skia GrGLGpu, then vary CW deliberately.
        call("glDisable",(U,),0x0b71);call("glDepthMask",(B,),0);call("glDisable",(U,),0x0b44)
        call("glFrontFace",(U,),0x0901);call("glLineWidth",(F,),1);call("glDisable",(U,),0x0bd0)
        call("glDisable",(U,),0x0b71);call("glFrontFace",(U,),0x0900);call("glLineWidth",(F,),1)
        call("glBlendColor",(F,)*4,0,0,0,0);call("glBlendEquation",(U,),0x8006)
        call("glBlendEquationSeparate",(U,U),0x8006,0x8006);call("glBlendFunc",(U,U),1,0)
        call("glBlendFuncSeparate",(U,)*4,1,0,1,0);call("glClearDepthf",(F,),1);call("glClearStencil",(I,),3)
        call("glCullFace",(U,),0x0405);call("glDepthFunc",(U,),0x0203);call("glDepthRangef",(F,F),0,1)
        call("glStencilFunc",(U,I,U),0x0207,0,0xff);call("glStencilFuncSeparate",(U,U,I,U),0x0408,0x0207,0,0xff)
        call("glStencilMask",(U,),0xff);call("glStencilMaskSeparate",(U,U),0x0408,0xff)
        call("glStencilOp",(U,)*3,0x1e00,0x1e00,0x1e00);call("glStencilOpSeparate",(U,)*4,0x0408,0x1e00,0x1e00,0x1e00)
        mask=(0,1,1,0) if mutate else (1,0,1,0)
        call("glEnable",(U,),0x0c11);call("glScissor",(I,)*4,1,0,2,1);call("glColorMask",(B,)*4,*mask)
        call("glClearColor",(F,)*4,1,1,0,0);call("glClear",(U,),0x4000)
        out=query(0x0b72,1)+query(0x0c23,4)
        err=fn(gl,"glGetError",U);before=err()
        call("glFrontFace",(U,),0);out+=struct.pack("<III",before,err(),err())
        rgba=(B*32)();call("glReadPixels",(I,I,I,I,U,U,P),0,0,4,2,0x1908,0x1401,rgba)
        check(err()==0);return out+bytes(rgba)
    finally: fn(egl,"eglTerminate",U,P)(display)
if __name__=="__main__":
    if len(sys.argv)!=2 or sys.argv[1] not in ("0","1"):raise SystemExit(2)
    sys.stdout.buffer.write(main(sys.argv[1]=="1"))
