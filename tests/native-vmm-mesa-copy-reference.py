"""Independent surfaceless ES2 oracle. stdout is the exact expected reply stream."""
import ctypes as c
import struct
import sys
E,G = c.CDLL("libEGL.so.1"),c.CDLL("libGLESv2.so.2")
P,I,U = c.c_void_p,c.c_int,c.c_uint
def egl(name,result,types,*args):
    f=getattr(E,"egl"+name)
    f.restype,f.argtypes=result,types
    r=f(*args)
    if not r: raise RuntimeError(name)
    return r
def attrs(*v): return (I*(len(v)+1))(*v,0x3038)
d=egl("GetPlatformDisplay",P,[U,P,P],0x31dd,None,None)
egl("Initialize",U,[P,P,P],d,None,None)
egl("BindAPI",U,[U],0x30a0)
cfg,n=P(),I()
egl("ChooseConfig",U,[P,P,P,I,P],d,attrs(0x3033,1,0x3040,4,0x3024,8,0x3023,8,0x3022,8,0x3021,8),c.byref(cfg),1,c.byref(n))
if n.value!=1: raise RuntimeError("RGBA8 config")
s=egl("CreatePbufferSurface",P,[P,P,P],d,cfg,attrs(0x3057,4,0x3056,2))
ctx=egl("CreateContext",P,[P,P,P,P],d,cfg,None,attrs(0x3098,2))
egl("MakeCurrent",U,[P,P,P,P],d,s,s,ctx)
G.glGetString.restype=c.c_char_p
print(G.glGetString(0x1f01),G.glGetString(0x1f02),file=sys.stderr)
T,F,A,R,B=0xde1,0x8d40,0x8ce0,0x1908,0x1401
def check():
    e=G.glGetError()
    if e: raise RuntimeError(hex(e))
def texture(data):
    t=U()
    G.glGenTextures(1,c.byref(t))
    G.glBindTexture(T,t)
    G.glTexImage2D(T,0,R,4,2,0,R,B,c.c_char_p(data))
    check()
    return t
def attach(t):
    G.glFramebufferTexture2D(F,A,T,t,0)
    if G.glCheckFramebufferStatus(F)!=0x8cd5: raise RuntimeError("FBO")
    check()
f=U()
G.glGenFramebuffers(1,c.byref(f))
G.glBindFramebuffer(F,f)
src=bytes(range(32))
a=texture(src)
attach(a)
b=texture(bytes([211])*32)
G.glCopyTexSubImage2D(T,0,0,0,1,1,2,1)
check()
out=bytearray()
for dx,width in [(3,2),(0,-1),(0,0)]:
    G.glCopyTexSubImage2D(T,0,dx,0,0,0,width,1)
    out+=struct.pack("<I",G.glGetError())
check()
G.glDeleteTextures(1,c.byref(a))
attach(b)
pix=(c.c_ubyte*32)()
G.glReadPixels(0,0,4,2,R,B,pix)
check()
out+=bytes(pix)
if out!=struct.pack("<III",0x501,0x501,0)+src[20:28]+bytes([211])*24:
    raise RuntimeError(out.hex())
G.glDeleteTextures(1,c.byref(b))
G.glDeleteFramebuffers(1,c.byref(f))
egl("MakeCurrent",U,[P,P,P,P],d,None,None,None)
egl("DestroyContext",U,[P,P],d,ctx)
egl("DestroySurface",U,[P,P],d,s)
egl("Terminate",U,[P],d)
sys.stdout.buffer.write(out)
