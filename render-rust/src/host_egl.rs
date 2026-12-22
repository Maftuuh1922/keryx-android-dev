//! Opt-in surfaceless host EGL/GLES diagnostics. No guest code, shaders or
//! dynamic symbol names enter the driver. Guest EGL/GLES window handling is
//! not implemented by this bootstrap and host extensions are not passed on.
use std::io;

pub const ATTRIBUTES:&[i32]=&[
    0x3020,0x3021,0x3022,0x3023,0x3024,0x3025,0x3026,0x3027,0x3028,
    0x302a,0x302b,0x302c,0x302d,0x302e,0x302f,0x3031,0x3032,0x3033,
    0x3034,0x3035,0x3036,0x3037,0x3039,0x303a,0x303b,0x303c,0x303d,
    0x303e,0x303f,0x3040,0x3042
];

/// Immutable host observations; the isolated probe releases all foreign resources.
#[derive(Debug)]
pub struct HostEgl {
    pub major:i32, pub minor:i32,
    pub vendor:String, pub version:String, pub renderer:String, pub config_id:i32,
    pub probe_rgba:[u8;16],
    // A single actual driver config backs this constrained enumeration.
    row:Vec<i32>,
}
impl HostEgl {
    pub fn probe()->io::Result<Self> { Self::probe_scene(false) }
    pub fn probe_scene(b:bool)->io::Result<Self> {
        #[cfg(target_os="linux")] {
            // New thread: never displace an application's current context.
            // Serialize our probes to avoid terminating a concurrent probe.
            static LOCK:std::sync::Mutex<()>=std::sync::Mutex::new(());
            let _guard=LOCK.lock().map_err(|_|io::Error::other("host graphics lock poisoned"))?;
            std::thread::Builder::new().name("host-egl-probe".into()).spawn(move||ffi::probe(b))?
                .join().map_err(|_|io::Error::other("system graphics probe failed"))?
        }
        #[cfg(not(target_os="linux"))] {let _=b;Err(io::Error::other("host EGL probe requires Linux"))}
    }
    pub(crate) fn enable_live_es2_row(&mut self,es1:bool) {
        // EGL_RENDERABLE_TYPE describes context creation; EGL_CONFORMANT stays
        // zero. Only used after opening a real lane for this same driver row.
        for (key,val) in [(0x3040,if es1 {5}else{4}),(0x302a,64),(0x302b,4096),(0x302c,64)]{
            let v=&mut self.row[ATTRIBUTES.iter().position(|&a|a==key).unwrap()];
            *v=if key==0x3040 {val}else{(*v).min(val)};
        }
    }
    pub(crate) fn egl_string(&self,name:u32)->Option<&str>{match name{
        0x3053=>Some(&self.vendor),0x3054=>Some(&self.version),
        // No guest-side extension dispatch or general client API in this lane.
        0x3055|0x308d=>Some(""),_=>None,
    }}
    pub(crate) fn config_words(&self)->impl Iterator<Item=i32>+'_ {
        ATTRIBUTES.iter().chain(self.row.iter()).copied()
    }
    pub(crate) fn choose_live(&self,attrs:&[u32])->i32 {
        let mut normalized=Vec::with_capacity(attrs.len()+4);
        let(mut surface,mut api,mut recordable,mut fb_target)=(false,false,false,false);
        let mut android_matches=true;
        let mut requested_id=None;
        for pair in attrs.chunks_exact(2){
            let(k,v)=(pair[0],pair[1]);
            if matches!(k,0x3142|0x3147){
                let slot=if k==0x3142{&mut recordable}else{&mut fb_target};
                if *slot || !matches!(v,0|1|u32::MAX){return -0x3004;} *slot=true;
                android_matches &= v!=1; // unsupported, but later malformed keys still error
                continue;
            }
            if k==0x3028 && v!=u32::MAX{requested_id=Some(v);}
            surface|=k==0x3033;api|=k==0x3040;normalized.extend(pair);
        }
        // Upstream rcChooseConfig uses a zero mask when SURFACE_TYPE is
        // omitted. The independent default client filter is still ES1.
        if !surface{normalized.extend([0x3033,0]);}
        if !api{normalized.extend([0x3040,1]);}
        let matched=self.choose(&normalized);
        if matched<0{return matched;}
        // EGL_CONFIG_ID addresses a particular existing config, independent
        // of implied selection requirements. This grants no SURFACE_TYPE bits.
        if let Some(id)=requested_id{return i32::from(id==self.config_id as u32);}
        i32::from(matched==1 && android_matches)
    }
    /// Match only explicit storage constraints. Defaults for surface/client
    /// API are native window/ES1, neither promised by this guest wire path.
    pub(crate) fn choose(&self,attr:&[u32])->i32 {
        let(mut seen,mut ok,mut surf,mut render)=(0u32,true,false,false);
        for pair in attr.chunks_exact(2) {
            let (k,v)=(pair[0] as i32,pair[1] as i32);
            let Some(i)=ATTRIBUTES.iter().position(|&a|a==k) else {return -0x3004;};
            if seen&(1<<i)!=0 || v< -1 || matches!(k,0x302a..=0x302c|0x302e) {return -0x3004;}
            seen|=1<<i;
            if k==0x3033 {surf=true;} if k==0x3040 {render=true;}
            let have=self.row[i];
            if v== -1 {continue;}
            ok &= match k {
                0x3020..=0x3026|0x3031|0x3032|0x303d|0x303e=>have>=v,
                0x3033|0x3040|0x3042=>have&v==v,
                _=>have==v,
            };
        }
        i32::from(ok && surf && render)
    }
}

// Audited ABI boundary: fixed library and symbol names; typed C calls with
// in-bounds stack buffers; no foreign pointers or function pointers escape.
#[cfg(target_os="linux")]
#[allow(unsafe_code)]
pub(crate) mod ffi {
    use super::{HostEgl,ATTRIBUTES,io};
    use std::{ffi::{c_char,c_void,CStr},ptr};
    type P=*mut c_void;
    type B=u32;
    const END:i32=0x3038;
    fn fail(s:&str)->io::Error{io::Error::other(format!("host EGL: {s}"))}
    #[link(name="dl")]
    extern "C" {fn dlopen(name:*const c_char,flags:i32)->P;fn dlsym(h:P,name:*const c_char)->P;fn dlclose(h:P)->i32;}
    struct Lib(P);
    impl Lib{
        fn open(name:&'static [u8])->io::Result<Self>{
            let p=unsafe{dlopen(name.as_ptr().cast(),2)}; // RTLD_NOW|LOCAL
            if p.is_null(){Err(fail("required system graphics library unavailable"))}else{Ok(Self(p))}
        }
        fn sym(&self,name:&'static [u8])->io::Result<P>{
            let p=unsafe{dlsym(self.0,name.as_ptr().cast())};
            if p.is_null(){Err(fail("required system graphics symbol missing"))}else{Ok(p)}
        }
    }
    impl Drop for Lib{fn drop(&mut self){unsafe{dlclose(self.0);}}}
    macro_rules! symbol {
        ($lib:expr,$name:literal,fn($($arg:ty),*)->$out:ty)=>{{
            let p=$lib.sym(concat!($name,"\0").as_bytes())?;
            // POSIX dlsym function-pointer conversion; signature must match EGL/GLES header.
            unsafe{std::mem::transmute::<P,unsafe extern "C" fn($($arg),*)->$out>(p)}
        }};
    }
    // Multiple opt-in clients can receive the same process-wide EGLDisplay.
    // EGL is not reference-counted for callers; do not terminate live peers.
    static DISPLAYS:std::sync::Mutex<std::collections::BTreeMap<usize,usize>> =
        std::sync::Mutex::new(std::collections::BTreeMap::new());
    unsafe fn initialize_display(d:P,init:unsafe extern "C" fn(P,*mut i32,*mut i32)->B,maj:&mut i32,min:&mut i32)->io::Result<()>{
        let mut users=DISPLAYS.lock().map_err(|_|fail("display registry unavailable"))?;
        if init(d,maj,min)==0{return Err(fail("eglInitialize failed"));}
        *users.entry(d as usize).or_default()+=1;
        Ok(())
    }
    unsafe fn release_display(d:P,term:unsafe extern "C" fn(P)->B){
        let mut users=DISPLAYS.lock().unwrap_or_else(|p|p.into_inner());
        if let Some(n)=users.get_mut(&(d as usize)){*n-=1;if *n==0{users.remove(&(d as usize));term(d);}}
    }
    pub(crate) mod live {include!("host_draw_driver.rs");}
    struct Owned{
        display:P,surface:P,context:P,initialized:bool,
        term:unsafe extern "C" fn(P)->B,unbind:unsafe extern "C" fn(P,P,P,P)->B,
        del_surface:unsafe extern "C" fn(P,P)->B,del_context:unsafe extern "C" fn(P,P)->B,
    }
    impl Drop for Owned{
        fn drop(&mut self){unsafe{
            if self.initialized{
                let z=ptr::null_mut();
                (self.unbind)(self.display,z,z,z);
                if !self.context.is_null(){(self.del_context)(self.display,self.context);}
                if !self.surface.is_null(){(self.del_surface)(self.display,self.surface);}
                release_display(self.display,self.term);
            }
        }}
    }
    unsafe fn text(p:*const c_char)->io::Result<String>{
        if p.is_null(){return Err(fail("driver string missing"));}
        // eglQueryString/glGetString promise terminated static driver strings.
        let bytes=CStr::from_ptr(p).to_bytes();
        if bytes.is_empty()||bytes.len()>4095 || bytes.iter().any(|&c|c<32||c>126){return Err(fail("invalid driver string"));}
        Ok(String::from_utf8_lossy(bytes).into_owned())
    }
    pub(super) fn probe(b:bool)->io::Result<HostEgl>{
        let egl=Lib::open(b"libEGL.so.1\0")?;let gl=Lib::open(b"libGLESv2.so.2\0")?;
        let display=symbol!(egl,"eglGetPlatformDisplay",fn(u32,P,*const isize)->P);
        let init=symbol!(egl,"eglInitialize",fn(P,*mut i32,*mut i32)->B);
        let bind=symbol!(egl,"eglBindAPI",fn(u32)->B);
        let choose=symbol!(egl,"eglChooseConfig",fn(P,*const i32,*mut P,i32,*mut i32)->B);
        let attr=symbol!(egl,"eglGetConfigAttrib",fn(P,P,i32,*mut i32)->B);
        let ps=symbol!(egl,"eglCreatePbufferSurface",fn(P,P,*const i32)->P);
        let cc=symbol!(egl,"eglCreateContext",fn(P,P,P,*const i32)->P);
        let query=symbol!(egl,"eglQueryString",fn(P,i32)->*const c_char);
        let get_string=symbol!(gl,"glGetString",fn(u32)->*const c_char);
        let color=symbol!(gl,"glClearColor",fn(f32,f32,f32,f32)->());
        let clear=symbol!(gl,"glClear",fn(u32)->());
        let enable=symbol!(gl,"glEnable",fn(u32)->());
        let scissor=symbol!(gl,"glScissor",fn(i32,i32,i32,i32)->());
        let read=symbol!(gl,"glReadPixels",fn(i32,i32,i32,i32,u32,u32,P)->());
        let gl_err=symbol!(gl,"glGetError",fn()->u32);
        let term=symbol!(egl,"eglTerminate",fn(P)->B);
        let current=symbol!(egl,"eglMakeCurrent",fn(P,P,P,P)->B);
        let del_surface=symbol!(egl,"eglDestroySurface",fn(P,P)->B);
        let del_context=symbol!(egl,"eglDestroyContext",fn(P,P)->B);
        let z=ptr::null_mut();
        // EGL_PLATFORM_SURFACELESS_MESA, no native window or X/Wayland fallback.
        let disp=unsafe{display(0x31dd,z,ptr::null())};
        if disp.is_null(){return Err(fail("surfaceless platform unavailable"));}
        let mut d=Owned{display:disp,surface:z,context:z,initialized:false,term,unbind:current,del_context,del_surface};
        let (mut major,mut minor)=(0,0);
        unsafe{
            initialize_display(disp,init,&mut major,&mut minor)?;
            d.initialized=true;
            if bind(0x30a0)==0{return Err(fail("cannot bind OpenGL ES"));}
            let desired=[0x3033,1,0x3040,4,0x3024,8,0x3023,8,0x3022,8,0x3021,8,END];
            let(mut cfg,mut count)=(z,0);
            if choose(disp,desired.as_ptr(),&mut cfg,1,&mut count)==0||count!=1||cfg.is_null(){return Err(fail("no usable RGBA8 ES2 pbuffer config"));}
            let mut row=Vec::new();
            for &a in ATTRIBUTES{
                let mut v=0;
                if attr(disp,cfg,a,&mut v)==0{return Err(fail("actual eglGetConfigAttrib failed"));}
                if matches!(a,0x3021..=0x3024) && v!=8{return Err(fail("selected config is not RGBA8888"));}
                if a==0x3033 && v&1!=1 || a==0x3040 && v&4!=4{return Err(fail("driver lacks ES2 pbuffer"));}
                // Project host values onto only the wire path implemented:
                // no native window, native visual, API/extension conformance or texture-binding API.
                row.push(match a {0x3027=>0x3051,0x3033=>v&1,0x302d|0x302e|0x302f|0x3039|0x303a|0x3040|0x3042=>0,_=>v});
            }
            let sizes=[0x3057,2,0x3056,2,END]; d.surface=ps(disp,cfg,sizes.as_ptr());
            if d.surface.is_null(){return Err(fail("pbuffer creation failed"));}
            let ctx=[0x3098,2,END];d.context=cc(disp,cfg,z,ctx.as_ptr());
            if d.context.is_null()||current(disp,d.surface,d.surface,d.context)==0{return Err(fail("ES context creation/binding failed"));}
            let vendor=text(query(disp,0x3053))?; let version=text(query(disp,0x3054))?;
            let renderer=text(get_string(0x1f01))?;
            let bg=if b {[1.,0.,1.,1.]}else{[0.,0.,1.,1.]};
            let fg=if b {[0.,1.,0.,1.]}else{[1.,0.,0.,1.]};
            color(bg[0],bg[1],bg[2],bg[3]);clear(0x4000);
            enable(0x0c11);scissor(i32::from(b),i32::from(b),1,1);
            color(fg[0],fg[1],fg[2],fg[3]);clear(0x4000);
            let mut rgba=[0;16];read(0,0,2,2,0x1908,0x1401,rgba.as_mut_ptr().cast());
            let matches=rgba.chunks_exact(4).enumerate().all(|(i,p)|p==if i==if b {3}else{0} {fg}else{bg}.map(|f|(255.*f) as u8));
            if gl_err()!=0 || !matches {return Err(fail("driver render/readback verification failed"));}
            let config_id=row[ATTRIBUTES.iter().position(|&x|x==0x3028).unwrap()];
            Ok(HostEgl{major,minor,vendor,version,renderer,config_id,probe_rgba:rgba,row})
        }
    }
}

#[cfg(all(test,target_os="linux"))]
mod tests {
    use super::*;
    #[test]
    #[ignore="needs host EGL+GLES; run explicitly in driver CI, no fallback"]
    fn live_driver_exact_a_b_pixels() {
        let a=HostEgl::probe_scene(false).unwrap();
        let b=HostEgl::probe_scene(true).unwrap();
        assert_eq!(a.probe_rgba,[255,0,0,255,0,0,255,255,0,0,255,255,0,0,255,255]);
        assert_eq!(b.probe_rgba,[255,0,255,255,255,0,255,255,255,0,255,255,0,255,0,255]);
        assert!(a.config_id>0 && a.major>=1 && !a.renderer.is_empty());
        eprintln!("Actual EGL {}.{} {} / {} ; cfg {} ; A/B {} actual bytes",a.major,a.minor,a.vendor,a.renderer,a.config_id,a.probe_rgba.len()+b.probe_rgba.len());
    }
}
