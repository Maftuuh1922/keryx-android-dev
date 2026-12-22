#!/usr/bin/env python3
"""Independent native EGL/GLES2 and RenderControl wire oracle. These are HOST-only pixels."""
import argparse
import ctypes as C
import hashlib
import json
import os
from pathlib import Path
import struct
import subprocess

I=C.c_int; U=C.c_uint; P=C.c_void_p; PI=C.POINTER(I); PU=C.POINTER(U); S=C.c_char_p
NONE=0x3038; VENDOR=0x3053; VERSION=0x3054; EXTENSIONS=0x3055; CLIENT_APIS=0x308d
SURFACE=0x3033; RENDERABLE=0x3040; ID=0x3028; CONFORMANT=0x3042; PBUFFER=1
RGBA8=(0x3024,0x3023,0x3022,0x3021)

def require(truth,message):
    if not truth: raise RuntimeError(message)

def ints(*values):
    return (I*len(values))(*values)

class Oracle:
    def __init__(self):
        self.egl=C.CDLL("libEGL.so.1"); self.gl=C.CDLL("libGLESv2.so.2")
        def sig(lib,name,ret,*args):
            f=getattr(lib,name); f.restype=ret; f.argtypes=list(args); setattr(self,name,f)
        for name,ret,args in [
            ("eglGetPlatformDisplay",P,[U,P,P]),("eglInitialize",U,[P,PI,PI]),("eglTerminate",U,[P]),
            ("eglQueryString",S,[P,I]),("eglGetConfigs",U,[P,C.POINTER(P),I,PI]),
            ("eglGetConfigAttrib",U,[P,P,I,PI]),("eglBindAPI",U,[U]),
            ("eglCreateContext",P,[P,P,P,PI]),("eglDestroyContext",U,[P,P]),
            ("eglCreatePbufferSurface",P,[P,P,PI]),("eglDestroySurface",U,[P,P]),
            ("eglMakeCurrent",U,[P,P,P,P])]:
            sig(self.egl,name,ret,*args)
        for name,ret,args in [
            ("glCreateShader",U,[U]),("glShaderSource",None,[U,I,C.POINTER(S),PI]),
            ("glCompileShader",None,[U]),("glGetShaderiv",None,[U,U,PI]),("glCreateProgram",U,[]),
            ("glAttachShader",None,[U,U]),("glBindAttribLocation",None,[U,U,S]),
            ("glLinkProgram",None,[U]),("glGetProgramiv",None,[U,U,PI]),("glUseProgram",None,[U]),
            ("glGenBuffers",None,[I,PU]),("glBindBuffer",None,[U,U]),("glBufferData",None,[U,C.c_ssize_t,P,U]),
            ("glVertexAttribPointer",None,[U,I,U,C.c_ubyte,I,P]),("glEnableVertexAttribArray",None,[U]),
            ("glDrawArrays",None,[U,I,I]),("glViewport",None,[I,I,I,I]),
            ("glReadPixels",None,[I,I,I,I,U,U,P]),("glGetError",U,[]),("glGetString",S,[U]),
            ("glDeleteShader",None,[U]),("glDeleteProgram",None,[U]),("glDeleteBuffers",None,[I,PU])]:
            sig(self.gl,name,ret,*args)
        self.display=self.eglGetPlatformDisplay(0x31dd,None,None) # EGL_PLATFORM_SURFACELESS_MESA
        self.major=I(); self.minor=I(); self.config=None; self.surface=None; self.context=None
        require(self.display and self.eglInitialize(self.display,C.byref(self.major),C.byref(self.minor)),
                "could not initialize the independent EGL display")
        self.vendor=self.eglQueryString(self.display,VENDOR); self.version=self.eglQueryString(self.display,VERSION)
        require(self.vendor and self.version,"independent driver did not return EGL strings")
        count=I()
        require(self.eglGetConfigs(self.display,None,0,C.byref(count)) and 0 < count.value <= 4096,"EGL config count")
        configs=(P*count.value)()
        require(self.eglGetConfigs(self.display,configs,count.value,C.byref(count)),"EGL config enumeration")
        self.configs=list(configs)[:count.value]

    def attr(self,c,k):
        v=I();require(self.eglGetConfigAttrib(self.display,c,k,C.byref(v)),"eglGetConfigAttrib failed")
        return v.value

    def activate(self,cid):
        cs=[c for c in self.configs if self.attr(c,ID)==cid]
        require(len(cs)==1,"Rust-selected config ID missing or ambiguous on independent EGL display")
        self.config=cs[0]
        require(all(self.attr(self.config,k)==8 for k in RGBA8),"not a genuine 8/8/8/8 config")
        require(self.attr(self.config,SURFACE)&PBUFFER and self.attr(self.config,RENDERABLE)&4,"no pbuffer/ES2")
        require(self.eglBindAPI(0x30a0),"could not bind GLES")
        self.context=self.eglCreateContext(self.display,self.config,None,ints(0x3098,2,NONE))
        self.surface=self.eglCreatePbufferSurface(self.display,self.config,ints(0x3057,2,0x3056,2,NONE))
        require(self.context and self.surface and self.eglMakeCurrent(self.display,self.surface,self.surface,self.context),
                "independent EGL pbuffer/current context failed")
        self.renderer=self.glGetString(0x1f01);require(self.renderer,"no native GL renderer")

    def shader(self,kind,text):
        sh=self.glCreateShader(kind);require(sh,"create shader failed")
        self.glShaderSource(sh,1,(S*1)(text),None);self.glCompileShader(sh)
        status=I();self.glGetShaderiv(sh,0x8b81,C.byref(status));require(status.value==1,"ES2 shader did not compile")
        return sh

    def pixels(self,b):
        # Deliberately use a compiled fragment shader + full-screen triangle, NOT
        # the Rust backend's clear and scissor code, for an independent oracle.
        vs=self.shader(0x8b31,b"attribute vec2 p; void main(){gl_Position=vec4(p,0.0,1.0);}")
        condition=(b"gl_FragCoord.x>1.0&&gl_FragCoord.y>1.0" if b else b"gl_FragCoord.x<1.0&&gl_FragCoord.y<1.0")
        colors=(b"vec4(0.,1.,0.,1.):vec4(1.,0.,1.,1.)" if b else b"vec4(1.,0.,0.,1.):vec4(0.,0.,1.,1.)")
        fs=self.shader(0x8b30,b"precision mediump float;void main(){gl_FragColor=("+condition+b")?"+colors+b";}")
        pg=self.glCreateProgram();self.glAttachShader(pg,vs);self.glAttachShader(pg,fs)
        self.glBindAttribLocation(pg,0,b"p");self.glLinkProgram(pg)
        st=I();self.glGetProgramiv(pg,0x8b82,C.byref(st));require(st.value==1,"ES2 link failed")
        self.glUseProgram(pg);self.glViewport(0,0,2,2)
        buf=U();self.glGenBuffers(1,C.byref(buf));self.glBindBuffer(0x8892,buf)
        coords=(C.c_float*6)(-1,-1,3,-1,-1,3)
        self.glBufferData(0x8892,C.sizeof(coords),coords,0x88e4)
        self.glVertexAttribPointer(0,2,0x1406,0,0,None);self.glEnableVertexAttribArray(0)
        self.glDrawArrays(4,0,3)
        out=(C.c_ubyte*16)();self.glReadPixels(0,0,2,2,0x1908,0x1401,out)
        require(self.glGetError()==0,"GL shader draw/readback returned error")
        self.glUseProgram(0);self.glDeleteProgram(pg);self.glDeleteShader(vs);self.glDeleteShader(fs)
        self.glDeleteBuffers(1,C.byref(buf))
        return bytes(out)

    def close(self):
        self.eglMakeCurrent(self.display,None,None,None)
        if self.surface:self.eglDestroySurface(self.display,self.surface)
        if self.context:self.eglDestroyContext(self.display,self.context)
        self.eglTerminate(self.display)


def sub(binary,mode,payload=b"",env=None,ok=True):
    p=subprocess.run([binary,mode],input=payload,stdout=subprocess.PIPE,stderr=subprocess.PIPE,env=env,timeout=15)
    require((p.returncode==0)==ok,"fixture process returned unexpected status")
    if not ok:
        require(not p.stdout,"failed backend returned a synthetic result")
    return p.stdout

def scene(binary,name):
    pairs=sub(binary,"scene-"+name).decode("ascii").splitlines()
    fields=dict(pair.split("=",1) for pair in pairs)
    require(len(fields)==len(pairs)==7,"ambiguous proof record")
    return fields

def u32(*xs):
    return struct.pack("<"+"I"*len(xs),*xs)

def pkt(op,*args):
    return u32(op,8+len(args)*4,*args)

def wires(binary,req):
    blob=sub(binary,"control",b"".join(req));pos=0;out=[]
    for _ in req:
        require(pos+4<=len(blob),"truncated reply envelope")
        n,=struct.unpack_from("<I",blob,pos);pos+=4
        require(pos+n<=len(blob),"truncated reply payload");out.append(blob[pos:pos+n]);pos+=n
    require(pos==len(blob),"unaccounted-for reply bytes")
    return out

def choose(surface):
    # Both output byte span and API slot count, as generated in QPR2.
    pairs=(SURFACE,surface,RENDERABLE,0,0x3024,8,0x3025,0,NONE)
    n=len(pairs)*4
    return pkt(10006,n,*pairs,n,4,1)

def expected(b):
    colors=([(255,0,255,255)]*3+[(0,255,0,255)]) if b else ([(255,0,0,255)]+[(0,0,255,255)]*3)
    return bytes(ch for col in colors for ch in col)

def main(binary):
    o=Oracle()
    try:
        a=scene(binary,"a"); bb=scene(binary,"b");o.activate(int(a["config_id"]))
        for is_b,f in ((False,a),(True,bb)):
            require(int(f["major"])==o.major.value and int(f["minor"])==o.minor.value,"real eglInitialize version mismatch")
            require(int(f["config_id"])==o.attr(o.config,ID),"driver config changed between processes")
            for key,actual in (("vendor_hex",o.vendor),("version_hex",o.version),("renderer_hex",o.renderer)):
                require(bytes.fromhex(f[key])==actual,"independent driver metadata mismatch")
            rust=bytes.fromhex(f["pixels"]);gpu=o.pixels(is_b)
            require(expected(is_b)==rust==gpu,"Rust pixel output differed from independent GLES shader or golden oracle")
        wrong=bytearray(expected(False));wrong[8]^=1
        require(sum(x!=y for x,y in zip(bytes.fromhex(a["pixels"]),wrong))==1,"wrong-byte holdout not detected")

        ver,count=wires(binary,[pkt(10001,4,4),pkt(10004,4)])
        require(ver==u32(o.major.value,o.minor.value,1),"QPR2 rcGetEGLVersion not real")
        require(len(count)==8,"invalid rcGetNumConfigs response")
        attrs,rows=struct.unpack("<ii",count)
        require(1<=attrs<=128 and rows==1,"expected one bounded host-backed description")
        cap=4*(rows+1)*attrs
        replies=wires(binary,[pkt(10005,cap,cap),pkt(10005,0,0),choose(1),choose(4)]+
            [pkt(10002,key,512,512) for key in (VENDOR,VERSION,EXTENSIONS,CLIENT_APIS)])
        tab,short,matched,rejected=replies[:4]
        require(len(tab)==cap+4 and tab[-4:]==u32(1) and short==struct.pack("<i",-cap),"invalid packed config response")
        raw=struct.unpack("<"+"i"*(attrs*2),tab[:-4]); cfg=dict(zip(raw[:attrs],raw[attrs:]))
        require(len(cfg)==attrs,"duplicate attribute in projected matrix")
        require(cfg[SURFACE]==PBUFFER and cfg[RENDERABLE]==cfg[CONFORMANT]==0,"over-advertised guest API")
        keys=(0x3020,0x3021,0x3022,0x3023,0x3024,0x3025,0x3026,0x3027,0x3028,0x302a,
              0x302b,0x302c,0x302d,0x302e,0x302f,0x3031,0x3032,0x3033,0x3034,0x3035,
              0x3036,0x3037,0x3039,0x303a,0x303b,0x303c,0x303d,0x303e,0x303f,0x3040,0x3042)
        require(set(cfg)==set(keys),"missing required EGL attributes")
        masked={SURFACE:1,0x3027:0x3051,0x302d:0,0x302e:0,0x302f:0,0x3039:0,0x303a:0,RENDERABLE:0,CONFORMANT:0}
        for key in keys:
            want=masked[key] if key in masked else o.attr(o.config,key)
            require(cfg[key]==want,"unbacked or incorrectly projected host config attribute")
        require(matched==u32(0,1) and rejected==u32(0,0),"unsupported window or wrong config index")
        for response,expected_str in zip(replies[4:],(o.vendor,o.version,b"",b"")):
            expected_c=expected_str+b"\0"; cap_s=512
            require(response==expected_c.ljust(cap_s,b"\0")+u32(len(expected_c) if expected_str else 0),"QPR2 string content or result length mismatch")
        tiny=wires(binary,[pkt(10002,VENDOR,2,2)])[0]
        require(tiny==bytes(2)+struct.pack("<i",-(len(o.vendor)+1)),"wrong insufficient-buffer status")
        denied={**os.environ,"__EGL_VENDOR_LIBRARY_FILENAMES":"/nonexistent/keryx-no-egl-provider.json"}
        sub(binary,"scene-a",env=denied,ok=False)
        sub(binary,"control",pkt(10001,4,4),env=denied,ok=False)
        sub(binary,"control",pkt(10001,8,4),ok=False)
        print(json.dumps({"scope":"host system driver pbuffer and bounded QPR2 queries only; not Android scanout",
            "egl_version":[o.major.value,o.minor.value],"driver_vendor":o.vendor.decode("ascii"),
            "driver_renderer":o.renderer.decode("ascii"),"host_config_id":int(a["config_id"]),"wire_attribute_count":attrs,
            "independent_gles_shader_roundtrips":2,"wrong_byte_count":1,"no_provider_failed_closed":True,
            "scene_a_rgba_sha256":hashlib.sha256(expected(False)).hexdigest(),
            "scene_b_rgba_sha256":hashlib.sha256(expected(True)).hexdigest()},sort_keys=True))
    finally: o.close()

if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("binary",type=Path)
    opts=p.parse_args();main(str(opts.binary.resolve(strict=True)))
