#!/usr/bin/env python3
"""Independent 4x2 native Mesa reference: no guest wire code, no emulator or mock pixels."""
import ctypes as c
from pathlib import Path
import runpy
import struct
import sys
api=runpy.run_path(str(Path(__file__).with_name("native-vmm-mesa-state-reference.py")))
egl,gl,fn,check,ints=(api[k] for k in ("egl","gl","fn","check","ints"))
P,U,I,F,B,PI=(api[k] for k in ("P","U","I","F","B","PI"))
AB,EB,DYNAMIC,STATIC=0x8892,0x8893,0x88e8,0x88e4
def render(mutate):
    display=fn(egl,"eglGetPlatformDisplay",P,U,P,P)(0x31dd,None,None)
    check(display);check(fn(egl,"eglInitialize",U,P,PI,PI)(display,None,None));check(fn(egl,"eglBindAPI",U,U)(0x30a0))
    try:
        cfg=P();n=I()
        attrs=ints(0x3033,1,0x3040,4,0x3024,8,0x3023,8,0x3022,8,0x3021,8,0x3031,0,0x3038)
        check(fn(egl,"eglChooseConfig",U,P,PI,c.POINTER(P),I,PI)(display,attrs,c.byref(cfg),1,c.byref(n)));check(n.value==1)
        surface=fn(egl,"eglCreatePbufferSurface",P,P,P,PI)(display,cfg,ints(0x3057,4,0x3056,2,0x3038));check(surface)
        ctx=fn(egl,"eglCreateContext",P,P,P,P,PI)(display,cfg,None,ints(0x3098,2,0x3038));check(ctx)
        check(fn(egl,"eglMakeCurrent",U,P,P,P,P)(display,surface,surface,ctx))
        def call(name,params,*args):return fn(gl,name,None,*params)(*args)
        def shader(stage,source):
            sh=fn(gl,"glCreateShader",U,U)(stage);s=c.c_char_p(source)
            call("glShaderSource",(U,I,c.POINTER(c.c_char_p),PI),sh,1,c.byref(s),None)
            call("glCompileShader",(U,),sh);v=I();call("glGetShaderiv",(U,U,PI),sh,0x8b81,c.byref(v));check(v.value);return sh
        p=fn(gl,"glCreateProgram",U)();vs=shader(0x8b31,b"attribute vec2 pos; void main(){gl_Position=vec4(pos,0.,1.);}")
        fs=shader(0x8b30,b"precision mediump float; void main(){gl_FragColor=vec4(1.,0.,0.,1.);}")
        for sh in (vs,fs):call("glAttachShader",(U,U),p,sh)
        call("glBindAttribLocation",(U,U,c.c_char_p),p,0,b"pos")
        call("glLinkProgram",(U,),p);v=I();call("glGetProgramiv",(U,U,PI),p,0x8b82,c.byref(v));check(v.value);call("glUseProgram",(U,),p)
        ids=(U*2)();call("glGenBuffers",(I,c.POINTER(U)),2,ids);isbuf=fn(gl,"glIsBuffer",B,U)
        out=bytes([isbuf(ids[0])]);call("glBindBuffer",(U,U),AB,ids[0]);out+=bytes([isbuf(ids[0])])
        call("glBufferData",(U,c.c_ssize_t,P,U),AB,32,None,DYNAMIC)
        pt=(F*6)(-1,-1,3,-1,-1,3);call("glBufferSubData",(U,c.c_ssize_t,c.c_ssize_t,P),AB,8,24,pt)
        call("glEnableVertexAttribArray",(U,),0);call("glVertexAttribPointer",(U,I,U,B,I,P),0,2,0x1406,0,0,P(8))
        call("glBindBuffer",(U,U),EB,ids[1]);ix=(B*5)(71,0,1,2,99);call("glBufferData",(U,c.c_ssize_t,P,U),EB,5,ix,STATIC)
        def param(target,name):
            v=I();call("glGetBufferParameteriv",(U,U,PI),target,name,c.byref(v));return struct.pack("<I",v.value)
        out+=param(AB,0x8764)+param(AB,0x8765)+param(EB,0x8764)
        if mutate:
            changed=(B*1)(1);call("glBufferSubData",(U,c.c_ssize_t,c.c_ssize_t,P),EB,3,1,changed)
        call("glClearColor",(F,)*4,0,0,1,1);call("glClear",(U,),0x4000)
        call("glDrawElements",(U,I,U,P),4,3,0x1401,P(1))
        rgba=(B*32)();call("glReadPixels",(I,I,I,I,U,U,P),0,0,4,2,0x1908,0x1401,rgba)
        out+=bytes(rgba);call("glDeleteBuffers",(I,c.POINTER(U)),2,ids)
        out+=bytes([isbuf(ids[0]),isbuf(ids[1])]);err=fn(gl,"glGetError",U)();check(err==0)
        return out+struct.pack("<I",err)
    finally:fn(egl,"eglTerminate",U,P)(display)
if __name__=="__main__":
    if len(sys.argv)!=2 or sys.argv[1] not in ("0","1"):raise SystemExit(2)
    sys.stdout.buffer.write(render(sys.argv[1]=="1"))
