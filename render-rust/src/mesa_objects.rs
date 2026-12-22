// Included within the Mesa FFI boundary, exclusively owned by its EGL worker.
// Framebuffer attachment references retain dimensions even after a guest texture
// name is deleted while that FBO is unbound; driver storage has the same lifetime.
use crate::gl_objects::{self as obj,Command as Obj,Kind};
type Dim=(u32,u32);
// NULL allocation does not initialize GL pixels. Keep provenance per texel:
// no readback of uninitialized storage, including retained/deleted attachments.
#[derive(Clone,Default)]struct Coverage{dim:Dim,stride:usize,rows:Vec<u64>}
impl Coverage{
    fn alloc(&mut self,dim:Dim,known:bool){
        debug_assert!(crate::color_registry::surface_size(dim.0,dim.1));
        self.dim=dim;self.stride=dim.0.div_ceil(64) as usize;
        self.rows=vec![if known{u64::MAX}else{0};self.stride*dim.1 as usize];
    }
    fn tile_mask(x:u32,end:u32,t:u32)->u64{
        let l=x.saturating_sub(64*t);let r=(end-64*t).min(64);
        (u64::MAX<<l)&(u64::MAX>>(64-r))
    }
    fn cover(&mut self,x:u32,y:u32,w:u32,h:u32){
        if w==0||h==0||!contains_rect(Some(self.dim),x,y,w,h){return;}
        for row in y..y+h{for t in x/64..=(x+w-1)/64{
            self.rows[row as usize*self.stride+t as usize]|=Self::tile_mask(x,x+w,t);
        }}
    }
    fn ready(&self,x:u32,y:u32,w:u32,h:u32)->bool{
        if !contains_rect(Some(self.dim),x,y,w,h)||w==0||h==0{return false;}
        (y..y+h).all(|row|(x/64..=(x+w-1)/64).all(|t|{
            let m=Self::tile_mask(x,x+w,t);self.rows[row as usize*self.stride+t as usize]&m==m}))
    }
    fn clear_box(&mut self,b:Option<[i32;4]>){
        let (w,h)=(self.dim.0 as i64,self.dim.1 as i64);
        let [x,y,cw,ch]=b.map(|a|a.map(i64::from)).unwrap_or([0,0,w,h]);
        let (l,b,r,t)=(x.clamp(0,w),y.clamp(0,h),(x+cw).clamp(0,w),(y+ch).clamp(0,h));
        if r>l&&t>b{self.cover(l as u32,b as u32,(r-l) as u32,(t-b) as u32);}
    }
}
type Storage=std::rc::Rc<std::cell::RefCell<Coverage>>;
struct Tex{native:u32,storage:Storage,created:bool}
struct Fb{native:u32,color:Option<(u32,Storage)>,depth:Option<(u32,Storage)>,stencil:Option<(u32,Storage)>}
#[derive(Default)]struct Objects{
    buffers:BTreeMap<u32,Tex>,rb:u32,textures:BTreeMap<u32,Tex>,fbos:BTreeMap<u32,Fb>,tex:u32,fb:u32,
}
impl Objects{
    fn rb_id(&self,name:u32)->R<u32>{
        if name==0{Ok(0)}else{self.buffers.get(&name).map(|t|t.native).ok_or_else(||fail("unowned renderbuffer name"))}
    }
    // Count each distinct live physical store once, including deleted names
    // still retained by an unbound FBO. Charge four bytes/pixel conservatively.
    fn check_budget(&self,replaced:&Storage,w:u32,h:u32)->R<()>{
        let mut seen=BTreeSet::new();let mut bytes=u64::from(w)*u64::from(h)*4;
        let mut count=|s:&Storage|{let addr=std::rc::Rc::as_ptr(s);if !std::rc::Rc::ptr_eq(replaced,s)&&seen.insert(addr){let(w,h)=s.borrow().dim;bytes+=u64::from(w)*u64::from(h)*4;}};
        for obj in self.textures.values().chain(self.buffers.values()){count(&obj.storage);}
        for f in self.fbos.values(){for a in [&f.color,&f.depth,&f.stencil].into_iter().flatten(){count(&a.1);}}
        if bytes>16*1024*1024{Err(fail("per-context GPU object budget"))}else{Ok(())}
    }
    fn tex_id(&self,name:u32)->R<u32>{
        if name==0{Ok(0)}else{self.textures.get(&name).map(|t|t.native).ok_or_else(||fail("unowned texture name"))}
    }
    fn fb_id(&self,name:u32)->R<u32>{
        if name==0{Ok(0)}else{self.fbos.get(&name).map(|f|f.native).ok_or_else(||fail("unowned framebuffer name"))}
    }
}
fn contains_rect(dim:Option<Dim>,x:u32,y:u32,w:u32,h:u32)->bool{
    dim.is_some_and(|(tw,th)|x.checked_add(w).is_some_and(|v|v<=tw)&&y.checked_add(h).is_some_and(|v|v<=th))
}
fn actual_ok(gl:&Lib)->R<()>{
    let e=call!(gl,"glGetError",fn()->u32;);
    if e==0{Ok(())}else{Err(fail(&format!("Mesa object operation failed: {e:#x}")))}
}
fn object_op(gl:&Lib,r:&mut Resources,c:Obj<'_>)->R<Vec<u8>>{
    use obj::{TEX,FBO,COLOR,RGBA,BYTE};
    let mut out=Vec::new();let o=&mut r.objects;
    match c{
        Obj::Gen(k,n)=>{
            let live=match k{Kind::Texture=>o.textures.len(),Kind::Renderbuffer=>o.buffers.len(),Kind::Framebuffer=>o.fbos.len()};
            if live+n>obj::NAMES{return Err(fail("guest name quota exceeded"));}
            let end=r.next.checked_add(n as u32).ok_or_else(||fail("guest name exhaustion"))?;
            let mut ids=[0u32;obj::NAMES];
            if k==Kind::Texture{call!(gl,"glGenTextures",fn(i32,*mut u32)->();n as i32,ids.as_mut_ptr());}
            else if k==Kind::Renderbuffer{call!(gl,"glGenRenderbuffers",fn(i32,*mut u32)->();n as i32,ids.as_mut_ptr());}
            else{call!(gl,"glGenFramebuffers",fn(i32,*mut u32)->();n as i32,ids.as_mut_ptr());}
            actual_ok(gl)?;
            for &native in &ids[..n]{
                if native==0{return Err(fail("Mesa returned zero generated name"));}
                r.next+=1;let guest=r.next;
                if k==Kind::Texture{o.textures.insert(guest,Tex{native,storage:Default::default(),created:false});}
                else if k==Kind::Renderbuffer{o.buffers.insert(guest,Tex{native,storage:Default::default(),created:false});}
                else{o.fbos.insert(guest,Fb{native,color:None,depth:None,stencil:None});}
                out.extend(guest.to_le_bytes());
            }
            debug_assert_eq!(r.next,end);
        }
        Obj::Delete(k,names)=>{
            for name in names{
                if k==Kind::Texture{
                    if let Some(t)=o.textures.get(&name){
                        call!(gl,"glDeleteTextures",fn(i32,*const u32)->();1,&t.native);
                        actual_ok(gl)?;o.textures.remove(&name);
                        if o.tex==name{o.tex=0;}
                        if let Some(f)=o.fbos.get_mut(&o.fb){
                            if f.color.as_ref().is_some_and(|(n,_)|*n==name){f.color=None;}
                        }
                    }
                }else if k==Kind::Renderbuffer{
                    if let Some(b)=o.buffers.get(&name){
                        call!(gl,"glDeleteRenderbuffers",fn(i32,*const u32)->();1,&b.native);actual_ok(gl)?;
                        o.buffers.remove(&name);if o.rb==name{o.rb=0;}
                        if let Some(f)=o.fbos.get_mut(&o.fb){for a in [&mut f.color,&mut f.depth,&mut f.stencil]{if a.as_ref().is_some_and(|(i,_)|*i==name){*a=None;}}}
                    }
                }else if let Some(f)=o.fbos.get(&name){
                    call!(gl,"glDeleteFramebuffers",fn(i32,*const u32)->();1,&f.native);
                    actual_ok(gl)?;o.fbos.remove(&name);
                    if o.fb==name{o.fb=0;}
                }
            } // GLES ignores zero, duplicate and nonexistent names.
        }
        Obj::Active=>{call!(gl,"glActiveTexture",fn(u32)->();0x84c0);actual_ok(gl)?;}
        Obj::Bind(Kind::Texture,name)=>{
            let id=o.tex_id(name)?;call!(gl,"glBindTexture",fn(u32,u32)->();TEX,id);actual_ok(gl)?;
            o.tex=name;if let Some(t)=o.textures.get_mut(&name){t.created=true;}
        }
        Obj::Bind(Kind::Framebuffer,name)=>{
            let id=o.fb_id(name)?;call!(gl,"glBindFramebuffer",fn(u32,u32)->();FBO,id);actual_ok(gl)?;o.fb=name;
        }
        Obj::Bind(Kind::Renderbuffer,name)=>{
            let id=o.rb_id(name)?;call!(gl,"glBindRenderbuffer",fn(u32,u32)->();0x8d41,id);actual_ok(gl)?;
            o.rb=name;if let Some(b)=o.buffers.get_mut(&name){b.created=true;}
        }
        Obj::IsRb(name)=>{
            let v=if let Some(b)=o.buffers.get(&name){call!(gl,"glIsRenderbuffer",fn(u32)->u8;b.native)}else{0};
            actual_ok(gl)?;out.push(v);
        }
        Obj::RbStorage(fmt,w,h)=>{
            let b=o.buffers.get(&o.rb).ok_or_else(||fail("requires bound renderbuffer"))?;
            o.check_budget(&b.storage,w,h)?;
            call!(gl,"glRenderbufferStorage",fn(u32,u32,i32,i32)->();0x8d41,fmt,w as i32,h as i32);actual_ok(gl)?;
            b.storage.borrow_mut().alloc((w,h),false);
        }
        Obj::RbQuery(pname)=>{
            if o.rb==0{return Err(fail("requires bound renderbuffer for query"));}
            let mut v=0i32;call!(gl,"glGetRenderbufferParameteriv",fn(u32,u32,*mut i32)->();0x8d41,pname,&mut v);
            actual_ok(gl)?;out.extend(v.to_le_bytes());
        }
        Obj::RbAttach(at,name)=>{
            let native=o.rb_id(name)?;let storage=o.buffers.get(&name).map(|b|(name,b.storage.clone()));
            if name!=0&&!o.buffers[&name].created{return Err(fail("unbound renderbuffer name"));}
            let f=o.fbos.get_mut(&o.fb).ok_or_else(||fail("cannot edit default framebuffer"))?;
            call!(gl,"glFramebufferRenderbuffer",fn(u32,u32,u32,u32)->();FBO,at,0x8d41,native);
            actual_ok(gl)?;match at{COLOR=>f.color=storage,0x8d00=>f.depth=storage,0x8d20=>f.stencil=storage,_=>unreachable!()}
        }
        Obj::Parameter(n,v)=>{
            if o.tex==0{return Err(fail("requires bound owned texture"));}
            call!(gl,"glTexParameteri",fn(u32,u32,i32)->();TEX,n,v as i32);actual_ok(gl)?;
        }
        Obj::Image(w,h,bytes)=>{
            let t=o.textures.get(&o.tex).ok_or_else(||fail("requires bound owned texture"))?;o.check_budget(&t.storage,w,h)?;
            let src=bytes.map_or(ptr::null(),|s|s.as_ptr().cast());
            call!(gl,"glTexImage2D",fn(u32,i32,i32,i32,i32,i32,u32,u32,*const c_void)->();TEX,0,RGBA as i32,w as i32,h as i32,0,RGBA,BYTE,src);
            actual_ok(gl)?;t.storage.borrow_mut().alloc((w,h),bytes.is_some());
            if let Some(bytes)=bytes{r.progress.texture_uploads+=1;r.progress.texture_upload_bytes+=bytes.len() as u32;}
            else{r.progress.fbo_texture_allocations+=1;}
        }
        Obj::Sub(x,y,w,h,bytes)=>{
            if !contains_rect(o.textures.get(&o.tex).map(|t|t.storage.borrow().dim),x,y,w,h){return Err(fail("subimage outside owned allocated texture"));}
            call!(gl,"glTexSubImage2D",fn(u32,i32,i32,i32,i32,i32,u32,u32,*const c_void)->();TEX,0,x as i32,y as i32,w as i32,h as i32,RGBA,BYTE,bytes.as_ptr().cast());
            actual_ok(gl)?;o.textures[&o.tex].storage.borrow_mut().cover(x,y,w,h);r.progress.texture_uploads+=1;r.progress.texture_upload_bytes+=bytes.len() as u32;
        }
        Obj::Attach(name)=>{
            let id=o.tex_id(name)?;let storage=o.textures.get(&name).map(|t|(name,t.storage.clone()));
            if name!=0&&!o.textures[&name].created{return Err(fail("texture object has not been bound"));}
            let f=o.fbos.get_mut(&o.fb).ok_or_else(||fail("cannot change default framebuffer attachment"))?;
            call!(gl,"glFramebufferTexture2D",fn(u32,u32,u32,u32,i32)->();FBO,COLOR,TEX,id,0);
            actual_ok(gl)?;f.color=storage;
        }
        Obj::Status=>{
            let status=call!(gl,"glCheckFramebufferStatus",fn(u32)->u32;FBO);actual_ok(gl)?;
            if o.fb!=0{if status==0x8cd5{r.progress.fbo_complete_checks+=1;}else{r.progress.fbo_incomplete_checks+=1;}}
            out=scalar(status);
        }
        Obj::Read(x,y,w,h)=>{
            let ready=if o.fb==0{r.back.ready(x,y,w,h)}else{o.fbos[&o.fb].color.as_ref().is_some_and(|(_,s)|s.borrow().ready(x,y,w,h))};
            if !ready{return Err(fail("uninitialized or outside actual color target"));}
            out.resize((w*h*4) as usize,0);
            call!(gl,"glReadPixels",fn(i32,i32,i32,i32,u32,u32,P)->();x as i32,y as i32,w as i32,h as i32,RGBA,BYTE,out.as_mut_ptr().cast());
            actual_ok(gl)?;if o.fb!=0{r.progress.fbo_readbacks+=1;r.progress.fbo_readback_bytes+=out.len() as u32;}
        }
    }
    Ok(out)
}
