// Included inside the system EGL FFI boundary. Only the worker thread owns
// these driver objects. No guest pointers ever become host pointers.
use super::*;
use crate::{fixture_gl::Progress,shader_wire::named};
use std::collections::{BTreeMap,BTreeSet};
type R<T>=io::Result<T>;
fn w(p:&[u8],i:usize)->u32 {u32::from_le_bytes(p[4*i..4*i+4].try_into().unwrap())}
fn scalar(v:u32)->Vec<u8>{v.to_le_bytes().to_vec()}
fn sizes(w:u32,h:u32)->bool{(1..=64).contains(&w)&&(1..=64).contains(&h)}
// EGL_KHR_get_all_proc_addresses/core dispatch. Fixed shared GLES1 symbols
// fetched from EGL, not from an ES2 client library or any guest symbol name.
macro_rules! legacy_symbol {
    ($lib:expr,$n:literal,fn($($t:ty),*)->$o:ty)=>{{
        let lookup=symbol!($lib,"eglGetProcAddress",fn(*const c_char)->P);
        let p=unsafe{lookup(concat!($n,"\0").as_ptr().cast())};
        if p.is_null(){return Err(fail("missing ES1 core entry point"));}
        unsafe{std::mem::transmute::<P,unsafe extern "C" fn($($t),*)->$o>(p)}
    }}
}
macro_rules! call{
    ($lib:expr,$n:literal,fn($($t:ty),*)->$o:ty; $($x:expr),*)=>{{
        let f=symbol!($lib,$n,fn($($t),*)->$o); unsafe{f($($x),*)}
    }}
}
include!("mesa_state.rs");
include!("mesa_objects.rs");
include!("mesa_compiler.rs");
include!("mesa_images.rs");
#[derive(Default)]
struct Resources{
    has_siblings:bool,objects:Objects,back:Coverage,compiler:Compiler,
    api:u32,ctx:u32,surf:u32,buf:u32,w:u32,h:u32,bw:u32,bh:u32,attached:bool,current:bool,
    next:u32,dirty:bool,flushed:Option<Vec<u8>>,shaders:BTreeMap<u32,u32>,programs:BTreeSet<u32>,
    // Error flags sampled from this guest context's real GLES driver. Multiple
    // occurrences of the same enum coalesce until consumed, as in GLES.
    pending_guest_errors:BTreeSet<u32>,
    program:u32,vbo:u32,enabled:bool,vertices:bool, progress:Progress,
}
impl Resources {fn id(&mut self)->R<u32>{
    self.next=self.next.checked_add(1).ok_or_else(||fail("guest handle exhaustion"))?;Ok(self.next)
}}
pub(crate) struct Driver{
    // Drop Owned first: EGL symbols are still backed by the open libraries.
    d:Owned,cfg:P,egl:Lib,gl:Lib,images:BTreeMap<u32,KeeperImage>,r:Resources,panel:bool,es1:bool,pub(crate) es1_egl_error:u32,
}
impl Driver{
    pub(crate) fn open()->R<Self>{
        let egl=Lib::open(b"libEGL.so.1\0")?;let gl=Lib::open(b"libGLESv2.so.2\0")?;
        let disp=call!(egl,"eglGetPlatformDisplay",fn(u32,P,*const isize)->P;0x31dd,ptr::null_mut(),ptr::null());
        if disp.is_null(){return Err(fail("no surfaceless display"));}
        let mut d=Owned{display:disp,surface:ptr::null_mut(),context:ptr::null_mut(),initialized:false,
            term:symbol!(egl,"eglTerminate",fn(P)->B),unbind:symbol!(egl,"eglMakeCurrent",fn(P,P,P,P)->B),
            del_surface:symbol!(egl,"eglDestroySurface",fn(P,P)->B),del_context:symbol!(egl,"eglDestroyContext",fn(P,P)->B)};
        let init=symbol!(egl,"eglInitialize",fn(P,*mut i32,*mut i32)->B);
        unsafe{initialize_display(disp,init,&mut 0,&mut 0)?;} d.initialized=true;
        if call!(egl,"eglBindAPI",fn(u32)->B;0x30a0)==0{return Err(fail("GLES API unavailable"));}
        let desired=[0x3033,1,0x3040,4,0x3024,8,0x3023,8,0x3022,8,0x3021,8,END];
        let(mut cfg,mut n)=(ptr::null_mut(),0);
        if call!(egl,"eglChooseConfig",fn(P,*const i32,*mut P,i32,*mut i32)->B;disp,desired.as_ptr(),&mut cfg,1,&mut n)==0 || n!=1 || cfg.is_null(){return Err(fail("no GLES2 pbuffer config"));}
        for attr in [0x3021,0x3022,0x3023,0x3024,0x3031]{
            let mut v=0;
            if call!(egl,"eglGetConfigAttrib",fn(P,P,i32,*mut i32)->B;disp,cfg,attr,&mut v)==0 || v!=if attr==0x3031 {0}else{8} {
                return Err(fail("requires true non-multisampled RGBA8 backing"));
            }
        }
        Ok(Self{d,cfg,egl,gl,images:BTreeMap::new(),r:Default::default(),panel:false,es1:false,es1_egl_error:0})
    }
    // Other system loaders may omit ES1. Do not expose its bit without a
    // genuine ES1 context, exact version, and verified readback on this config.
    pub(crate) fn prove_es1(&mut self)->bool{
        let error_code=|egl:&Lib|->R<u32>{Ok(call!(egl,"eglGetError",fn()->u32;))};
        let _=error_code(&self.egl); // discard older, unrelated EGL errors
        self.es1_egl_error=0;
        let result=(||->R<()>{
            let mut mask=0;
            if call!(self.egl,"eglGetConfigAttrib",fn(P,P,i32,*mut i32)->B;self.d.display,self.cfg,0x3040,&mut mask)==0 || mask&1==0{return Err(fail("no ES1 driver bit"));}
            self.es1=true;
            let pack=|v:&[u32]|v.iter().flat_map(|x|x.to_le_bytes()).collect::<Vec<_>>();
            let c=self.run(10008,&pack(&[0,0,1]))?;let s=self.run(10010,&pack(&[0,2,2]))?;
            self.run(10017,&pack(&[w(&c,0),w(&s,0),w(&s,0)]))?;
            let mut ver=0;
            if call!(self.egl,"eglQueryContext",fn(P,P,i32,*mut i32)->B;self.d.display,self.d.context,0x3098,&mut ver)==0 || ver!=1{return Err(fail("wrong EGL client version"));}
            let get=legacy_symbol!(self.egl,"glGetString",fn(u32)->*const c_char);
            let version=unsafe{text(get(0x1f02))?};
            if !version.starts_with("OpenGL ES-CM 1.") && !version.starts_with("OpenGL ES 1."){return Err(fail("driver did not bind ES1"));}
            self.run(1025,&pack(&[1f32.to_bits(),0,0,1f32.to_bits()]))?;self.run(1069,&pack(&[0x4000]))?;
            let got=self.run(1143,&pack(&[0,0,2,2,0x1908,0x1401,16]))?;
            if got!=[255,0,0,255].repeat(4){return Err(fail("ES1 framebuffer mismatch"));}
            Ok(())
        })();
        if result.is_err(){
            self.es1_egl_error=error_code(&self.egl).ok().filter(|&n|n!=0x3000).unwrap_or(0);
        }
        #[cfg(test)] if let Err(e)=&result {eprintln!("Optional driver ES1 proof: {e}");}
        self.reset();self.es1=result.is_ok();self.es1
    }
    // Run only on a fresh isolated worker, before a guest has any resources.
    // A system extension string alone is not a transport capability. Exercise BOTH
    // sized formats via our own guest-facing name/storage/attach/read operations.
    pub(crate) fn prove_panel(&mut self)->bool{
        let pack=|v:&[u32]|v.iter().flat_map(|x|x.to_le_bytes()).collect::<Vec<_>>();
        self.panel=true;
        let result=(||->R<()>{
            let c=self.run(10008,&pack(&[0,0,2]))?;let f=self.run(10010,&pack(&[0,2,2]))?;
            self.run(10017,&pack(&[w(&c,0),w(&f,0),w(&f,0)]))?;
            let ext=call!(self.gl,"glGetString",fn(u32)->*const c_char;0x1f03);
            if ext.is_null()||!unsafe{std::ffi::CStr::from_ptr(ext)}.to_bytes().split(|b|*b==b' ').any(|n|n==b"GL_OES_rgb8_rgba8"){return Err(fail("missing system RGB8/RGBA8 extension"));}
            for pname in [0x0d33,0x84e8]{let mut n=0;call!(self.gl,"glGetIntegerv",fn(u32,*mut i32)->();pname,&mut n);actual_ok(&self.gl)?;
                if n<obj::PANEL as i32{return Err(fail("system GLES limits below panel profile"));}}
            let fbo=self.run(2099,&pack(&[1,4]))?;self.run(2052,&pack(&[obj::FBO,w(&fbo,0)]))?;
            let rb=self.run(2100,&pack(&[1,4]))?;let rb=w(&rb,0);self.run(2053,&pack(&[0x8d41,rb]))?;
            for fmt in [0x8051,0x8058]{
                self.run(2142,&pack(&[0x8d41,fmt,384,384]))?;
                self.run(2094,&pack(&[obj::FBO,obj::COLOR,0x8d41,rb]))?;
                if self.run(2062,&pack(&[obj::FBO]))?!=scalar(0x8cd5){return Err(fail("incomplete sized RBO proof"));}
                for (pn,v) in [(0x8d50,8),(0x8d51,8),(0x8d52,8),(0x8d53,if fmt==0x8058{8}else{0})]{
                    if self.run(2114,&pack(&[0x8d41,pn,4]))?!=scalar(v){return Err(fail("incorrect component sizes"));}}
                self.run(2064,&pack(&[0,1f32.to_bits(),0,0]))?;self.run(2063,&pack(&[0x4000]))?;
                let pixel=self.run(2140,&pack(&[383,383,1,1,obj::RGBA,obj::BYTE,4]))?;
                if pixel!=[0,255,0,if fmt==0x8058{0}else{255}]{return Err(fail("sized color renderbuffer proof failed"));}
            }
            Ok(())
        })();self.reset();self.panel=result.is_ok();
        #[cfg(test)]if let Err(e)=&result{eprintln!("Optional panel driver proof unavailable: {e}");}
        self.panel
    }
    pub(crate) fn config_id(&self)->R<i32>{
        let mut id=0;
        if call!(self.egl,"eglGetConfigAttrib",fn(P,P,i32,*mut i32)->B;self.d.display,self.cfg,0x3028,&mut id)==0{
            return Err(fail("cannot verify persistent config ID"));
        }
        Ok(id)
    }
    pub(crate) fn reset(&mut self){
        let z=ptr::null_mut();
        unsafe{
            (self.d.unbind)(self.d.display,z,z,z);
            if !self.d.surface.is_null(){(self.d.del_surface)(self.d.display,self.d.surface);self.d.surface=z;}
            if !self.d.context.is_null(){(self.d.del_context)(self.d.display,self.d.context);self.d.context=z;}
        }
        self.r=Default::default();
    }
    // Called only across a typed, lease-checked host channel, never by private wire opcodes.
    pub(crate) fn shared_surface(&mut self,surf:u32,new_dim:Option<(u32,u32)>)->R<Vec<u8>>{
        let(egl,gl,d,r)=(&self.egl,&self.gl,&mut self.d,&mut self.r);
        if surf==0||r.surf!=surf||d.surface.is_null(){return Err(fail("unknown owned EGL surface"));}
        if let Some((w,h))=new_dim{
            if !crate::color_registry::surface_size(w,h){return Err(fail("pbuffer backing size quota"));}
            if (w,h)!=(r.w,r.h){
                let attrs=[0x3057,w as i32,0x3056,h as i32,END];
                let next=call!(egl,"eglCreatePbufferSurface",fn(P,P,*const i32)->P;d.display,self.cfg,attrs.as_ptr());
                if next.is_null(){return Err(fail("driver rejected pbuffer resize"));}
                for(name,size)in [(0x3057,w),(0x3056,h)]{let mut got=0;
                    if call!(egl,"eglQuerySurface",fn(P,P,i32,*mut i32)->B;d.display,next,name,&mut got)==0||got!=size as i32{
                        unsafe{(d.del_surface)(d.display,next);}return Err(fail("driver pbuffer size mismatch"));
                    }
                }
                if r.current&&unsafe{(d.unbind)(d.display,next,next,d.context)}==0{
                    unsafe{(d.del_surface)(d.display,next);}return Err(fail("driver refused resized current target"));
                }
                let old=std::mem::replace(&mut d.surface,next);unsafe{(d.del_surface)(d.display,old);}
                r.w=w;r.h=h;r.back.alloc((w,h),false);r.dirty=false;
            }
            return Ok(Vec::new());
        }
        if !r.current||!r.dirty||!r.back.ready(0,0,r.w,r.h){
            return Err(fail("flush needs actual current draw surface with fully defined pixels"));
        }
        let mut pixels=vec![0u8;(r.w*r.h*4) as usize];
        if r.api==1{
            let rd=legacy_symbol!(egl,"glReadPixels",fn(i32,i32,i32,i32,u32,u32,P)->());
            let err=legacy_symbol!(egl,"glGetError",fn()->u32);
            unsafe{rd(0,0,r.w as i32,r.h as i32,0x1908,0x1401,pixels.as_mut_ptr().cast());if err()!=0{return Err(fail("driver ES1 capture failed"));}}
        }else{
            let bind=symbol!(gl,"glBindFramebuffer",fn(u32,u32)->());
            let read=symbol!(gl,"glReadPixels",fn(i32,i32,i32,i32,u32,u32,P)->());
            let err=symbol!(gl,"glGetError",fn()->u32);
            let previous=r.objects.fb_id(r.objects.fb)?;
            unsafe{
                if previous!=0{bind(0x8d40,0);}
                let bind_err=err();
                if bind_err==0{read(0,0,r.w as i32,r.h as i32,0x1908,0x1401,pixels.as_mut_ptr().cast());}
                let read_err=err();if previous!=0{bind(0x8d40,previous);}
                if bind_err!=0||read_err!=0||err()!=0{return Err(fail("driver default framebuffer capture failed"));}
            }
        }
        Ok(pixels)
    }
    pub(crate) fn execute(&mut self,op:u32,p:&[u8])->R<(Vec<u8>,Progress)>{
        // EGLImage siblings in separate contexts are synchronized with glFinish;
        // rebind using guest-selected names for visibility without changing tracked state.
        if self.r.has_siblings&&self.r.current&&matches!(op,2063|2088|2140){
            let o=&self.r.objects;let tex=o.tex_id(o.tex)?;let fb=o.fb_id(o.fb)?;
            call!(self.gl,"glBindTexture",fn(u32,u32)->();obj::TEX,tex);
            call!(self.gl,"glBindFramebuffer",fn(u32,u32)->();obj::FBO,fb);actual_ok(&self.gl)?;
        }
        let answer=self.run(op,p)?;
        // Requests are serialized across the VM. Finish physical writes before
        // returning to the coordinator so a different non-shared context's next
        // operation cannot race them. Never drain guest GL errors on glGetError.
        if self.r.has_siblings&&self.r.current&&matches!(op,2063|2088|2153|2158){
            call!(self.gl,"glFinish",fn()->(););actual_ok(&self.gl)?;
        }
        Ok((answer,self.r.progress))
    }
    fn run(&mut self,op:u32,p:&[u8])->R<Vec<u8>>{
        let a=|i|w(p,i);
        let side=if self.panel{obj::PANEL}else{obj::SIDE};
        let (egl,gl,d,r)=(&self.egl,&self.gl,&mut self.d,&mut self.r);
        let mut out=Vec::new();
        let z=ptr::null_mut();
        match op{
            10008 if r.ctx==0 && a(0)==0 && a(1)==0 && (a(2)==2 || self.es1&&a(2)==1)=>{
                let attrs=[0x3098,a(2) as i32,END]; let ctx=call!(egl,"eglCreateContext",fn(P,P,P,*const i32)->P;d.display,self.cfg,z,attrs.as_ptr());
                if ctx.is_null(){return Err(fail("actual guest EGL context creation failed"));}
                d.context=ctx;r.api=a(2);r.ctx=r.id()?;return Ok(scalar(r.ctx));
            }
            10010 if r.surf==0 && a(0)==0 && crate::color_registry::surface_size(a(1),a(2))=>{
                let attrs=[0x3057,a(1) as i32,0x3056,a(2) as i32,END];
                let surf=call!(egl,"eglCreatePbufferSurface",fn(P,P,*const i32)->P;d.display,self.cfg,attrs.as_ptr());
                if surf.is_null(){return Err(fail("actual guest pbuffer creation failed"));}
                d.surface=surf;r.surf=r.id()?;r.w=a(1);r.h=a(2);r.back.alloc((r.w,r.h),false);return Ok(scalar(r.surf));
            }
            10012 if r.buf==0 && sizes(a(0),a(1)) && matches!(a(2),0x1908|0x8058)=>{
                r.bw=a(0);r.bh=a(1);r.buf=r.id()?;return Ok(scalar(r.buf));
            }
            10015 if r.surf!=0 && a(0)==r.surf && r.buf!=0 && a(1)==r.buf && r.w==r.bw&&r.h==r.bh=>{
                r.attached=true;return Ok(out);
            }
            10017 if p==[0;12]=>{
                if unsafe{(d.unbind)(d.display,z,z,z)}==0{return Err(fail("egl unbind failed"));}
                r.current=false;return Ok(scalar(1));
            }
            10017 if r.ctx!=0 && r.surf!=0 && a(0)==r.ctx && a(1)==r.surf && a(2)==r.surf=>{
                if unsafe{(d.unbind)(d.display,d.surface,d.surface,d.context)}==0{return Err(fail("eglMakeCurrent failed"));}
                r.current=true;return Ok(scalar(1));
            }
            10009 if !r.current && r.ctx!=0 && a(0)==r.ctx=>{
                if unsafe{(d.del_context)(d.display,d.context)}==0{return Err(fail("eglDestroyContext failed"));}
                d.context=z;r.ctx=0;r.pending_guest_errors.clear();r.objects=Objects::default();r.compiler=Compiler::default();r.program=0;r.vbo=0;r.vertices=false;r.enabled=false;r.shaders.clear();r.programs.clear();return Ok(out);
            }
            10011 if !r.current && r.surf!=0 && a(0)==r.surf=>{
                if unsafe{(d.del_surface)(d.display,d.surface)}==0{return Err(fail("eglDestroySurface failed"));}
                d.surface=z;r.surf=0;r.dirty=false;r.attached=false;return Ok(out);
            }
            10014 if !r.attached && r.buf!=0 && a(0)==r.buf=>{r.flushed=None;r.buf=0;return Ok(out);}
            10023 if r.buf!=0&&a(0)==r.buf&&a(5)==0x1908&&a(6)==0x1401=>{
                let (x,y,w,h)=(a(1),a(2),a(3),a(4));
                if !sizes(w,h)||x.checked_add(w).map_or(true,|e|e>r.bw)||y.checked_add(h).map_or(true,|e|e>r.bh)||a(7)!=4*w*h{return Err(fail("driver color buffer read bounds"));}
                let bytes=r.flushed.as_ref().ok_or_else(||fail("guest needs actual flushed color data"))?;
                for row in y..y+h{let begin=(4*(row*r.bw+x)) as usize;out.extend(&bytes[begin..begin+4*w as usize]);}
                r.progress.readbacks+=1;return Ok(out);
            }
            _ if !r.current=>return Err(fail("driver command needs current guest context")),
            1025 if r.api==1=>{
                let c=[0,1,2,3].map(|i|f32::from_bits(a(i)));if !c.iter().all(|n|n.is_finite()){return Err(fail("ES1 color"));}
                let f=legacy_symbol!(egl,"glClearColor",fn(f32,f32,f32,f32)->());unsafe{f(c[0],c[1],c[2],c[3]);}
            }
            1069 if r.api==1&&a(0)==0x4000=>{
                let f=legacy_symbol!(egl,"glClear",fn(u32)->());unsafe{f(0x4000);}r.back.clear_box(None);r.dirty=true;r.progress.driver_clears+=1;r.progress.clears+=1;
            }
            1143 if r.api==1&&a(4)==0x1908&&a(5)==0x1401 && sizes(a(2),a(3)) && a(6)==4*a(2)*a(3)
                && a(0).checked_add(a(2)).is_some_and(|v|v<=r.w)&&a(1).checked_add(a(3)).is_some_and(|v|v<=r.h)=>{
                out.resize(a(6) as usize,0);let f=legacy_symbol!(egl,"glReadPixels",fn(i32,i32,i32,i32,u32,u32,P)->());
                unsafe{f(a(0) as i32,a(1) as i32,a(2) as i32,a(3) as i32,a(4),a(5),out.as_mut_ptr().cast());}
            }
            _ if op<10000 && r.api!=2=>return Err(fail("unsupported opcode for this context API")),
            _ if raster_body_size(op).is_some()=>out=raster_state(gl,op,p)?,
            _ if obj::size(op,p.len()+8).is_some()=>return object_op(gl,r,obj::decode_with_side(op,p,side)?),
            10016 if a(0)==r.surf&&r.attached&&r.dirty&&r.objects.fb==0=>{
                let mut rgba=vec![0u8;(r.w*r.h*4) as usize];
                if !r.back.ready(0,0,r.w,r.h){return Err(fail("guest buffer has uninitialized pixels"));}
                if r.api==1{let f=legacy_symbol!(egl,"glReadPixels",fn(i32,i32,i32,i32,u32,u32,P)->());unsafe{f(0,0,r.w as i32,r.h as i32,0x1908,0x1401,rgba.as_mut_ptr().cast());}}
                else{call!(gl,"glReadPixels",fn(i32,i32,i32,i32,u32,u32,P)->();0,0,r.w as i32,r.h as i32,0x1908,0x1401,rgba.as_mut_ptr().cast());}
                r.progress.driver_readback_bytes+=rgba.len() as u32;
                r.flushed=Some(rgba);r.dirty=false;r.progress.flushes+=1;out=scalar(0);
            }
            2108 if p.is_empty()=>{
                // The current worker owns exactly this guest context. Do not
                // run the adapter's trailing error check a second time.
                let e=call!(gl,"glGetError",fn()->u32;);
                if e!=0{r.pending_guest_errors.insert(e);}
                return Ok(scalar(r.pending_guest_errors.pop_first().unwrap_or(e)));
            }
            2111 if p.len()==8 && a(1)==4 && matches!(a(0),0x8869|0x8b4d|0x0d33|0x851c|0x84e8|0x8dfb|0x8dfc|0x8dfd|0x8872)=>{
                let mut value=0;
                call!(gl,"glGetIntegerv",fn(u32,*mut i32)->();a(0),&mut value);
                // Bounded by actual driver and first-party tested transport: one
                // sampled unit/position input, mat4 VS / four FS vectors, no cubes.
                out=scalar(value.clamp(0,match a(0){0x8869|0x8b4d|0x8872=>1,0x8dfb|0x8dfd=>4,0x0d33=>side as i32,0x84e8 if self.panel=>side as i32,_=>0}) as u32);
            }
            2111 if p.len()==8=>{
                // Query only names with known return arity; never let a driver
                // write guest-selected data length or a vector into a scalar.
                let count=match a(0){
                    0x8ca7 if self.panel=>1,0x8ca6|0x8069|0x84e0=>1, // guest-name bindings and active texture
                    0x0d3a=>2, // maximum viewport dimensions
                    0x0ba2|0x0c10=>4, // viewport / scissor box
                    0x0c11|0x0be2|0x0d05|0x0cf5=>1, // enabled state and pixel alignments
                    _=>return Err(fail("unsupported integer state pname")),
                };
                if a(1)!=count*4{return Err(fail("wrong integer state output span"));}
                let mut values=[0i32;4];call!(gl,"glGetIntegerv",fn(u32,*mut i32)->();a(0),values.as_mut_ptr());
                if matches!(a(0),0x8ca6|0x8069|0x8ca7){
                    let (guest,real)=if a(0)==0x8ca6{(r.objects.fb,r.objects.fb_id(r.objects.fb)?)}else if a(0)==0x8ca7{(r.objects.rb,r.objects.rb_id(r.objects.rb)?)}else{(r.objects.tex,r.objects.tex_id(r.objects.tex)?)};
                    if values[0] as u32!=real{return Err(fail("driver and guest object binding diverged"));}
                    values[0]=guest as i32;
                }
                for &v in &values[..count as usize]{let n=if a(0)==0x0d3a{v.clamp(0,side as i32)}else{v};out.extend(n.to_le_bytes());}
            }
            2117 if p.len()==16 && matches!(a(0),0x8b30|0x8b31) && (0x8df0..=0x8df5).contains(&a(1)) && a(2)==8 && a(3)==4=>{
                // Fixed QPR2 spans: two GLint range entries then one precision.
                let mut range=[0i32;2];let mut precision=0i32;
                call!(gl,"glGetShaderPrecisionFormat",fn(u32,u32,*mut i32,*mut i32)->();a(0),a(1),range.as_mut_ptr(),&mut precision);
                for n in [range[0],range[1],precision]{out.extend(n.to_le_bytes());}
            }
            10003 if p.len()==12 && a(1)==a(2) && a(1)<=65536=>{
                let cap=a(1) as usize; let name=a(0);
                let value=match name {
                    0x1f00|0x1f01=>{let raw=if r.api==1{let f=legacy_symbol!(egl,"glGetString",fn(u32)->*const c_char);unsafe{f(name)}}else{call!(gl,"glGetString",fn(u32)->*const c_char;name)};unsafe{text(raw)?}},
                    0x1f02 if r.api==1=>{let f=legacy_symbol!(egl,"glGetString",fn(u32)->*const c_char);
                        let v=unsafe{text(f(name))?};if !v.starts_with("OpenGL ES-CM 1.")&&!v.starts_with("OpenGL ES 1."){return Err(fail("bad current ES1 version"));}v}
                    0x1f02|0x8b8c if r.api==2=>version_ceiling(gl,&mut r.compiler,name)?,
                    // QPR2 egl.cpp:getExtStringArray commits tokens only on a trailing space.
                    0x1f03 if r.api==2&&self.panel=>"GL_OES_rgb8_rgba8 ".to_owned(),
                    // Host-only extension entry points are deliberately not exposed.
                    _=>String::new(),
                };
                let n=value.len()+1; let status=if value.is_empty()&&name!=0x1f03{0}else if cap<n{-(n as i32)}else{n as i32};
                out.resize(cap,0);if status>0{out[..value.len()].copy_from_slice(value.as_bytes());}
                out.extend(status.to_le_bytes());
            }
            2064=>{
                let c=[0,1,2,3].map(|i|f32::from_bits(a(i)));
                if !c.iter().all(|x|x.is_finite()){return Err(fail("nonfinite clear color"));}
                call!(gl,"glClearColor",fn(f32,f32,f32,f32)->();c[0],c[1],c[2],c[3]);
            }
            2063 if p.len()==4=>{
                let mask=a(0);
                call!(gl,"glClear",fn(u32)->();mask);
                let e=call!(gl,"glGetError",fn()->u32;);
                if e!=0{r.pending_guest_errors.insert(e);return Ok(out);}
                // A successful depth/stencil-only clear (or mask=0) cannot
                // initialize color; a partial color clear cannot initialize
                // previously undefined channels. Prior known texels remain known.
                if mask&0x4000==0{return Ok(out);}
                let mut channels=[0u8;4];
                call!(gl,"glGetBooleanv",fn(u32,*mut u8)->();0x0c23,channels.as_mut_ptr());
                let full=channels.iter().all(|&v|v!=0);
                let any=channels.iter().any(|&v|v!=0);
                let mut rect=[0i32;4];
                let scissor=if call!(gl,"glIsEnabled",fn(u32)->u8;0x0c11)!=0{
                    call!(gl,"glGetIntegerv",fn(u32,*mut i32)->();0x0c10,rect.as_mut_ptr());Some(rect)
                }else{None};
                actual_ok(gl)?;
                if r.objects.fb==0{r.dirty|=any;if full{r.back.clear_box(scissor);}}
                else if let Some((_,storage))=&r.objects.fbos[&r.objects.fb].color{if full{storage.lock().unwrap().clear_box(scissor);}r.progress.fbo_clears+=1;}
                r.progress.clears+=1;r.progress.driver_clears+=1;
            }
            2086|2090 if a(0)!=0x8c89=>{ // do not activate ES3 rasterizer discard on an ES2 wire
                // Scalar GLES2 entry points are safe for all GLenum inputs:
                // the current actual driver decides validity and sets its flag.
                // No capability or extension is implied merely by parsing it.
                if op==2090{call!(gl,"glEnable",fn(u32)->();a(0));}else{call!(gl,"glDisable",fn(u32)->();a(0));}
            }
            2144|2189 if a(2)<=side && a(3)<=side && (-(2*side as i32)..=2*side as i32).contains(&(a(0) as i32)) && (-(2*side as i32)..=2*side as i32).contains(&(a(1) as i32))=>{
                if op==2144{call!(gl,"glScissor",fn(i32,i32,i32,i32)->();a(0) as i32,a(1) as i32,a(2) as i32,a(3) as i32);}
                else{call!(gl,"glViewport",fn(i32,i32,i32,i32)->();a(0) as i32,a(1) as i32,a(2) as i32,a(3) as i32);}
            }
            2074 if matches!(a(0),0x8b31|0x8b30)&&r.shaders.len()<8=>{
                let id=call!(gl,"glCreateShader",fn(u32)->u32;a(0));if id==0{return Err(fail("glCreateShader failed"));}
                r.shaders.insert(id,a(0));out=scalar(id);
            }
            2254 if r.shaders.contains_key(&a(0))=>{
                let body=crate::shader_wire::source(p)?;
                let src=body.as_ptr().cast();let len=body.len() as i32;
                call!(gl,"glShaderSource",fn(u32,i32,*const *const c_char,*const i32)->();a(0),1,&src,&len);
            }
            2068 if r.shaders.contains_key(&a(0))=>{
                call!(gl,"glCompileShader",fn(u32)->();a(0));
                let mut status=0;call!(gl,"glGetShaderiv",fn(u32,u32,*mut i32)->();a(0),0x8b81,&mut status);
                if status!=0{r.progress.compiled_shaders+=1;}
            }
            2115 if matches!(a(1),0x8b4f|0x8b80|0x8b81|0x8b84|0x8b88)&&a(2)==4&&r.shaders.contains_key(&a(0))=>{
                let mut status=0;call!(gl,"glGetShaderiv",fn(u32,u32,*mut i32)->();a(0),a(1),&mut status);out=scalar(status as u32);
            }
            2073 if r.programs.len()<4=>{
                let id=call!(gl,"glCreateProgram",fn()->u32;);if id==0{return Err(fail("glCreateProgram failed"));}
                r.programs.insert(id);out=scalar(id);
            }
            2049 if r.programs.contains(&a(0))&&r.shaders.contains_key(&a(1))=>{
                call!(gl,"glAttachShader",fn(u32,u32)->();a(0),a(1));
            }
            2050 if r.programs.contains(&a(0))&&a(1)==0=>{
                let name=named(p,2)?;call!(gl,"glBindAttribLocation",fn(u32,u32,*const c_char)->();a(0),0,name.as_ptr());
            }
            2137 if r.programs.contains(&a(0))=>{
                call!(gl,"glLinkProgram",fn(u32)->();a(0));
                let mut status=0;call!(gl,"glGetProgramiv",fn(u32,u32,*mut i32)->();a(0),0x8b82,&mut status);
                r.compiler.locations.remove(&a(0));r.compiler.samplers.remove(&a(0));
                if status!=0{let samplers=inspect_samplers(gl,a(0))?;if !samplers.is_empty(){r.compiler.samplers.insert(a(0),samplers);}r.progress.linked_programs+=1;}
            }
            2112 if r.programs.contains(&a(0))&&matches!(a(1),0x8b80|0x8b82..=0x8b87|0x8b89|0x8b8a)&&a(2)==4=>{
                let mut status=0;call!(gl,"glGetProgramiv",fn(u32,u32,*mut i32)->();a(0),a(1),&mut status);out=scalar(status as u32);
            }
            2102|2103 if p.len()==28=>out=reflection(gl,r,op,p)?,
            2124 if r.programs.contains(&a(0))=>{
                let name=named(p,1)?;let loc=call!(gl,"glGetUniformLocation",fn(u32,*const c_char)->i32;a(0),name.as_ptr());
                if loc>=0{let set=r.compiler.locations.entry(a(0)).or_default();if set.len()>=256&&!set.contains(&loc){return Err(fail("uniform location quota"));}set.insert(loc);}
                out=scalar(loc as u32);
            }
            2159|2161|2171|2177 if r.program!=0 && (a(0)==u32::MAX||r.compiler.locations.get(&r.program).is_some_and(|s|s.contains(&(a(0) as i32))))=>{
                let loc=a(0) as i32;match op{
                    2161=>{if a(1)!=0 && r.compiler.samplers.get(&r.program).is_some_and(|v|v.contains(&loc)){return Err(fail("only texture unit zero is implemented"));}call!(gl,"glUniform1i",fn(i32,i32)->();loc,a(1) as i32);},
                    2159=>{call!(gl,"glUniform1f",fn(i32,f32)->();loc,f32::from_bits(a(1)));},
                    2171=>{call!(gl,"glUniform4f",fn(i32,f32,f32,f32,f32)->();loc,f32::from_bits(a(1)),f32::from_bits(a(2)),f32::from_bits(a(3)),f32::from_bits(a(4)));},
                    _=>{let n=a(1) as usize;if n>16||p[8]!=0||p.len()!=13+n*64||u32::from_le_bytes(p[9..13].try_into().unwrap()) as usize!=n*64{return Err(fail("bad GLES2 matrix output span"));}
                        let vals:Vec<_>=p[13..].chunks_exact(4).map(|x|f32::from_le_bytes(x.try_into().unwrap())).collect();
                        call!(gl,"glUniformMatrix4fv",fn(i32,i32,u8,*const f32)->();loc,n as i32,0,vals.as_ptr());
                    }
                }
            }
            2105 if r.programs.contains(&a(0))=>{
                let name=named(p,1)?;out=scalar(call!(gl,"glGetAttribLocation",fn(u32,*const c_char)->i32;a(0),name.as_ptr()) as u32);
            }
            2178 if a(0)==0||r.programs.contains(&a(0))=>{
                call!(gl,"glUseProgram",fn(u32)->();a(0));
                let e=call!(gl,"glGetError",fn()->u32;);if e==0{r.program=a(0);}else{r.pending_guest_errors.insert(e);}
            }
            2087|2091 if a(0)==0=>{
                r.enabled=op==2091;
                if r.enabled{call!(gl,"glEnableVertexAttribArray",fn(u32)->();0);}else{call!(gl,"glDisableVertexAttribArray",fn(u32)->();0);}
            }
            2249 if p.len()==49 && a(0)==0 && a(1)==2 && a(2)==0x1406 && p[12]==0=>{
                let packed=|off:usize|u32::from_le_bytes(p[off..off+4].try_into().unwrap());
                if packed(13)!=0||packed(17)!=24||packed(45)!=24{return Err(fail("vertex buffer length/stride mismatch"));}
                let v=[21,25,29,33,37,41].map(|off|f32::from_bits(packed(off)));
                if !v.iter().all(|x|(-1.0..=1.0).contains(x)){return Err(fail("out of range guest vertex"));}
                if r.vbo==0{call!(gl,"glGenBuffers",fn(i32,*mut u32)->();1,&mut r.vbo);}
                if r.vbo==0{return Err(fail("missing host vertex buffer"));}
                call!(gl,"glBindBuffer",fn(u32,u32)->();0x8892,r.vbo);
                call!(gl,"glBufferData",fn(u32,isize,*const c_void,u32)->();0x8892,24,v.as_ptr().cast(),0x88e4);
                // Offset zero in an actual host VBO, never an address from guest.
                call!(gl,"glVertexAttribPointer",fn(u32,i32,u32,u8,i32,*const c_void)->();0,2,0x1406,0,0,ptr::null());
                r.vertices=true;
            }
            2088 if a(0)==4 && a(1)==0 && a(2)==3 && r.enabled&&r.vertices&&r.program!=0=>{
                if r.compiler.samplers.contains_key(&r.program){
                    let tex=r.objects.textures.get(&r.objects.tex).ok_or_else(||fail("sampler requires allocated owned texture"))?;
                    let cov=tex.storage.lock().unwrap();let (width,height)=cov.dim;
                    if !cov.ready(0,0,width,height)||r.objects.fbos.get(&r.objects.fb).and_then(|f|f.color.as_ref()).is_some_and(|(_,s)|std::sync::Arc::ptr_eq(s,&tex.storage)){return Err(fail("sampler requires initialized non-feedback source"));}
                }
                call!(gl,"glDrawArrays",fn(u32,i32,i32)->();4,0,3);
                if r.objects.fb==0{r.dirty=true;}r.progress.draws+=1;r.progress.driver_draws+=1;
            }
            2078 if a(0)!=r.program&&r.programs.remove(&a(0))=>{r.compiler.locations.remove(&a(0));r.compiler.samplers.remove(&a(0));call!(gl,"glDeleteProgram",fn(u32)->();a(0));}
            2080 if r.shaders.remove(&a(0)).is_some()=>{call!(gl,"glDeleteShader",fn(u32)->();a(0));}
            _=>return Err(fail("unsupported guest driver command or invalid resource binding")),
        }
        let err=if r.api==1{let f=legacy_symbol!(egl,"glGetError",fn()->u32);unsafe{f()}}else{call!(gl,"glGetError",fn()->u32;)};
        if err!=0{
            // Internal adapter actions (e.g. color-buffer copy, temporary VBO,
            // shader status cross-check) must fail rather than leaking a stale
            // success to the guest. Ordinary guest GLES flags survive subsequent
            // good calls and are returned by 2108 on this context only.
            if r.api!=2 || op>=10000 || matches!(op,2249|2068|2137){
                return Err(fail(&format!("GLES adapter operation {op} failed with {err:#x}")));
            }
            r.pending_guest_errors.insert(err);
        }
        Ok(out)
    }
}
