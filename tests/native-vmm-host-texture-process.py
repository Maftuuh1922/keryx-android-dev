#!/usr/bin/env python3
"""Independent QPR2 process interoperability test, not a KVM or stock Android screenshot.

Uses the same live Rust bootstrap::Session as the stock VMM. Only an eight-byte
rectangle is uploaded per positive scene; the rest must come from a Mesa clear.
Run: python3 -IB tests/native-vmm-host-texture-process.py
"""
import hashlib
import json
import os
from pathlib import Path
import signal
import struct
import subprocess
import tempfile

ROOT=Path(__file__).resolve().parents[1]
TEXTURE,FBO,COLOR,RGBA,U8=0x0de1,0x8d40,0x8ce0,0x1908,0x1401
W,H=4,3
words=lambda *a:struct.pack("<"+"I"*len(a),*a)
def frame(op,body):return words(op,8+len(body))+body
class Peer:
    def __init__(self,exe,positive=False):
        self.p=subprocess.Popen([exe]+(["--positive"] if positive else []),stdin=subprocess.PIPE,stdout=subprocess.PIPE)
    def call(self,side,op,*args,data=b"",rejection=False):
        raw=frame(op,words(*args)+data)
        self.p.stdin.write(struct.pack("<BH",side,len(raw))+raw);self.p.stdin.flush()
        ack=self.p.stdout.read(3)
        assert len(ack)==3,("unexpected adapter exit",op,self.p.poll())
        status,n=struct.unpack("<BH",ack);out=self.p.stdout.read(n)
        assert n==len(out)
        if rejection:
            assert status in (1,2) and not out,("invalid request accepted",op,status,out)
        else:
            assert status==0,("real adapter rejected",side,op,status)
        return out
    def scalar(self,side,op,*args):
        [value]=struct.unpack("<I",self.call(side,op,*args));return value
    def empty(self,side,op,*args,**kw):assert self.call(side,op,*args,**kw)==b""
    def close(self):
        self.p.stdin.close()
        try: assert self.p.wait(timeout=6)==0
        finally:
            if self.p.poll() is None:self.p.kill();self.p.wait()
            self.p.stdout.close()
    def __enter__(self):return self
    def __exit__(self,t,e,tb):
        if t:
            self.p.kill();self.p.wait();self.p.stdin.close();self.p.stdout.close()
        else:self.close()

def current(p,side):
    ctx=p.scalar(side,10008,0,0,2);surf=p.scalar(side,10010,0,W,H)
    assert ctx and surf and p.scalar(side,10017,ctx,surf,surf)==1
    assert p.scalar(side,2108)==0
def allocate(p,side):
    tex=p.scalar(side,2101,1,4);assert tex
    p.empty(side,2054,TEXTURE,tex)
    # No input raster. Never inspect contents before an actual clear.
    p.empty(side,2153,TEXTURE,0,RGBA,W,H,0,RGBA,U8,0)
    fbo=p.scalar(side,2099,1,4);assert fbo
    p.empty(side,2052,FBO,fbo)
    assert p.scalar(side,2062,FBO)==0x8cd7
    p.empty(side,2095,FBO,COLOR,TEXTURE,tex,0)
    assert p.scalar(side,2062,FBO)==0x8cd5 and p.scalar(side,2108)==0
    return tex,fbo
def readback(p,side):
    out=p.call(side,2140,0,0,W,H,RGBA,U8,W*H*4)
    assert len(out)==48
    return out
def scene(exe,kind,holdout=False):
    base=bytes((255,0,0,255) if kind=="A" else (0,0,255,255))
    # Deliberately distinct R, G, B and alpha in both offset texels.
    patch=(bytes([12,170,55,31, 222,75,111,254]) if kind=="A"
           else bytes([13,31,222,250, 90,215,30,99]))
    with Peer(exe,positive=True) as p:
        current(p,0);tex,fb=allocate(p,0)
        p.empty(0,2064,data=struct.pack("<4f",*(z/255 for z in base)))
        p.empty(0,2063,0x4000)
        assert readback(p,0)==base*(W*H),"full real FBO clear differed"
        p.empty(0,2158,TEXTURE,0,1,1,2,1,RGBA,U8,len(patch),data=patch)
        actual=readback(p,0)
        assert p.scalar(0,2108)==0
        expected=b"".join(patch[(x-1)*4:x*4] if y==1 and 1<=x<=2 else base for y in range(H) for x in range(W))
        assert actual==expected,"offset upload or untouched surrounding pixels differ"
        if holdout:
            wrong=bytearray(expected);wrong[-3]^=1
            assert actual!=wrong and sum(a!=b for a,b in zip(actual,wrong))==1
        p.empty(0,2052,FBO,0);p.empty(0,2077,1,4,fb)
        p.empty(0,2054,TEXTURE,0);p.empty(0,2081,1,4,tex);assert p.scalar(0,2108)==0
    return hashlib.sha256(actual).hexdigest()

def negative(exe,case):
    with Peer(exe) as p:
        current(p,0);tex,fb=allocate(p,0);current(p,1)
        if case in ("foreign-texture","foreign-fbo"):
            # B is genuinely current but has never generated either GL name.
            op,target,name=(2054,TEXTURE,tex) if case=="foreign-texture" else (2052,FBO,fb)
            p.empty(1,op,target,name,rejection=True)
            assert p.scalar(0,2062,FBO)==0x8cd5 and p.scalar(0,2108)==0,"owner lost its resource"
        elif case in ("uninitialized-neighbor","reallocated-null"):
            patch=bytes([61,45,12,255, 198,6,45,253])
            p.empty(0,2158,TEXTURE,0,1,1,2,1,RGBA,U8,8,data=patch)
            assert p.call(0,2140,1,1,2,1,RGBA,U8,8)==patch
            if case=="reallocated-null":
                p.empty(0,2153,TEXTURE,0,RGBA,W,H,0,RGBA,U8,0)
                assert p.scalar(0,2062,FBO)==0x8cd5 # complete does not imply initialized
                p.empty(0,2140,1,1,2,1,RGBA,U8,8,rejection=True)
            else:
                p.empty(0,2140,0,1,3,1,RGBA,U8,12,rejection=True)
            assert p.scalar(1,2108)==0
        elif case=="short-readback":
            p.empty(0,2140,0,0,W,H,RGBA,U8,47,rejection=True);assert p.scalar(1,2108)==0
        else:
            x,span=(W-1,8) if case=="offset-oob" else (1,7)
            # Complete QPR2 packet, but either a rectangle outside the texture
            # or one byte short of the two RGBA pixels. Never read unallocated memory.
            p.empty(0,2158,TEXTURE,0,x,1,2,1,RGBA,U8,span,data=bytes(range(span)),rejection=True)
            assert p.scalar(1,2108)==0,"other owner's valid channel must survive"

def main():
    if not __debug__:raise RuntimeError("Python -O disables the independent assertions")
    signal.alarm(240)
    os.environ.update(LIBGL_ALWAYS_SOFTWARE="1",EGL_PLATFORM="surfaceless",MESA_SHADER_CACHE_DISABLE="true")
    with tempfile.TemporaryDirectory(prefix="keryx-host-texture-") as d:
        d=Path(d);target=d/"target"
        subprocess.run(["cargo","build","--quiet","--locked","--offline","--release","--lib",
                        "--manifest-path",ROOT/"render-rust/Cargo.toml","--target-dir",target],check=True,timeout=120)
        exe=d/"wire"
        subprocess.run(["rustc","--edition=2021","--extern","keryx_render_rust="+str(target/"release/libkeryx_render_rust.rlib"),
                        ROOT/"tests/native-vmm-host-texture-wire.rs","-o",exe],check=True,timeout=40)
        a=scene(exe,"A");b=scene(exe,"B");hold=scene(exe,"A",True);assert a!=b and a==hold
        controls=["foreign-texture","foreign-fbo","offset-oob","short-upload","short-readback","uninitialized-neighbor","reallocated-null"]
        for kind in controls:negative(exe,kind)
        print(json.dumps({"actual_system_Mesa":True,"transport":"stock Rust router, host process only","KVM":False,
                          "android_home":False,"dimensions":[W,H],"source_bytes_per_scene":8,
                          "clear_plus_subimage_readback_bytes_per_scene":96,"sha256_A":a,"sha256_B":b,
                          "incorrect_single_byte_rejected":True,"negative_controls":controls}))
if __name__=="__main__":main()
