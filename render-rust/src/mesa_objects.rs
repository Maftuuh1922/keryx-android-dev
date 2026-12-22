// Included within the Mesa FFI boundary, exclusively owned by its EGL worker.
// Framebuffer attachment references retain dimensions even after a guest texture
// name is deleted while that FBO is unbound; driver storage has the same lifetime.
use crate::gl_objects::{self as obj,Command as Obj,Kind};
use crate::host_draw::{Coverage,Storage,contains_rect};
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
    fn check_budget(&self,replaced:u32,w:u32,h:u32)->R<()>{
        let mut seen=BTreeSet::new();let mut bytes=u64::from(w)*u64::from(h)*4;
        let mut count=|s:&Storage|{let addr=std::sync::Arc::as_ptr(s);if seen.insert(addr){let(w,h)=s.lock().unwrap().dim;bytes+=u64::from(w)*u64::from(h)*4;}};
        for (&name,obj) in self.textures.iter().chain(self.buffers.iter()){if name!=replaced{count(&obj.storage);}}
        for f in self.fbos.values(){for a in [&f.color,&f.depth,&f.stencil].into_iter().flatten(){if a.0!=replaced{count(&a.1);}}}
        if bytes>16*1024*1024{Err(fail("per-context GPU object budget"))}else{Ok(())}
    }
    fn replace_texture_storage(&mut self,name:u32,storage:Storage){
        self.textures.get_mut(&name).unwrap().storage=storage.clone();
        for f in self.fbos.values_mut(){if let Some((n,v))=&mut f.color{if *n==name{*v=storage.clone();}}}
    }
    fn tex_id(&self,name:u32)->R<u32>{
        if name==0{Ok(0)}else{self.textures.get(&name).map(|t|t.native).ok_or_else(||fail("unowned texture name"))}
    }
    fn fb_id(&self,name:u32)->R<u32>{
        if name==0{Ok(0)}else{self.fbos.get(&name).map(|f|f.native).ok_or_else(||fail("unowned framebuffer name"))}
    }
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
            o.check_budget(o.rb,w,h)?;
            call!(gl,"glRenderbufferStorage",fn(u32,u32,i32,i32)->();0x8d41,fmt,w as i32,h as i32);actual_ok(gl)?;
            b.storage.lock().unwrap().alloc((w,h),false);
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
            if !o.textures.contains_key(&o.tex){return Err(fail("requires bound owned texture"));}o.check_budget(o.tex,w,h)?;
            let src=bytes.map_or(ptr::null(),|s|s.as_ptr().cast());
            call!(gl,"glTexImage2D",fn(u32,i32,i32,i32,i32,i32,u32,u32,*const c_void)->();TEX,0,RGBA as i32,w as i32,h as i32,0,RGBA,BYTE,src);
            actual_ok(gl)?;
            // glTexImage2D re-specifies this texture; any EGLImage siblings remain
            // on the old physical storage. FBOs that reference this texture follow it.
            let next=Storage::default();next.lock().unwrap().alloc((w,h),bytes.is_some());
            o.replace_texture_storage(o.tex,next);
            if let Some(bytes)=bytes{r.progress.texture_uploads+=1;r.progress.texture_upload_bytes+=bytes.len() as u32;}
            else{r.progress.fbo_texture_allocations+=1;}
        }
        Obj::Copy2D([target,level,dx,dy,x,y,width,height])=>{
            r.progress.copy_last_outcome=0;r.progress.copy_last_pixels=0;r.progress.copy_last_known_pixels=0;
            if target!=TEX || level!=0{return Err(fail("copy outside 2D level-zero profile"));}
            let tex=o.textures.get(&o.tex).filter(|t|t.created)
                .ok_or_else(||fail("copy needs an owned bound texture"))?;
            let dst=tex.storage.clone();let dim=dst.lock().unwrap().dim;
            if dim.0==0||dim.1==0{return Err(fail("copy needs allocated destination storage"));}
            // A physical binding mismatch must never authorize writing or
            // updating coverage for the wrong guest texture, unit or read FBO.
            let(mut native_tex,mut native_fb,mut unit)=(0,0,0);
            call!(gl,"glGetIntegerv",fn(u32,*mut i32)->();0x8069,&mut native_tex);
            call!(gl,"glGetIntegerv",fn(u32,*mut i32)->();0x8ca6,&mut native_fb);
            call!(gl,"glGetIntegerv",fn(u32,*mut i32)->();0x84e0,&mut unit);
            actual_ok(gl)?;
            if native_tex as u32!=tex.native||native_fb as u32!=o.fb_id(o.fb)?||unit!=0x84c0{
                return Err(fail("physical and guest copy bindings differ"));
            }
            let (sx,sy,dxi,dyi,wi,hi)=(x as i32,y as i32,dx as i32,dy as i32,width as i32,height as i32);
            // Reject only geometry which would overflow a signed coordinate
            // inside a native driver. Modest invalid sizes/offsets still run
            // the original GL call and preserve its *actual* error.
            if [dxi.checked_add(wi),dyi.checked_add(hi),sx.checked_add(wi),sy.checked_add(hi)].contains(&None){
                return Err(fail("copy exceeds signed coordinate arithmetic"));
            }
            let nonempty=wi>0&&hi>0;
            let valid=wi>=0&&hi>=0&&dxi>=0&&dyi>=0&&contains_rect(Some(dim),dx,dy,width,height);
            let status=call!(gl,"glCheckFramebufferStatus",fn(u32)->u32;FBO);actual_ok(gl)?;
            let copy=if valid&&nonempty&&status==0x8cd5{
                Some(if o.fb==0{
                    r.back.copied_rect(sx,sy,width,height)
                }else{
                    let (_,src)=o.fbos.get(&o.fb).and_then(|f|f.color.as_ref())
                        .ok_or_else(||fail("copy lacks tracked color attachment"))?;
                    if std::sync::Arc::ptr_eq(src,&dst){return Err(fail("copy storage feedback"));}
                    src.lock().unwrap().copied_rect(sx,sy,width,height)
                })
            }else{None};
            call!(gl,"glCopyTexSubImage2D",fn(u32,i32,i32,i32,i32,i32,i32,i32)->();target,0,dxi,dyi,sx,sy,wi,hi);
            let e=call!(gl,"glGetError",fn()->u32;);
            if e!=0{
                // OUT_OF_MEMORY/context loss do not guarantee previously defined data.
                if matches!(e,0x0505|0x0507){dst.lock().unwrap().invalidate();}
                r.pending_guest_errors.insert(e);r.progress.copy_last_outcome=3;return Ok(out);
            }
            if !valid||status!=0x8cd5{
                // Unexpected native success where a mutation was not validated.
                // Revoke previous provenance; never let a surviving sibling
                // export the destination using a stale "initialized" bit.
                dst.lock().unwrap().invalidate();return Err(fail("native copy disagrees with validated geometry/target"));
            }
            if let Some(copy)=copy{
                if r.has_siblings{
                    call!(gl,"glFinish",fn()->(););
                    if let Err(e)=actual_ok(gl){dst.lock().unwrap().invalidate();return Err(e);}
                }
                // Unknown source data is legal input to a GPU copy, but is
                // never a license to read it later. Replace, don't OR, so only
                // the corresponding defined texels become observable.
                r.progress.copy_last_known_pixels=dst.lock().unwrap().replace_rect(dx,dy,&copy);
                r.progress.copy_last_pixels=u64::from(width)*u64::from(height);r.progress.copy_last_outcome=1;
            }else{r.progress.copy_last_outcome=2;}
        }
        Obj::Sub(x,y,w,h,bytes)=>{
            if !contains_rect(o.textures.get(&o.tex).map(|t|t.storage.lock().unwrap().dim),x,y,w,h){return Err(fail("subimage outside owned allocated texture"));}
            call!(gl,"glTexSubImage2D",fn(u32,i32,i32,i32,i32,i32,u32,u32,*const c_void)->();TEX,0,x as i32,y as i32,w as i32,h as i32,RGBA,BYTE,bytes.as_ptr().cast());
            actual_ok(gl)?;o.textures[&o.tex].storage.lock().unwrap().cover(x,y,w,h);r.progress.texture_uploads+=1;r.progress.texture_upload_bytes+=bytes.len() as u32;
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
            let ready=if o.fb==0{r.back.ready(x,y,w,h)}else{o.fbos[&o.fb].color.as_ref().is_some_and(|(_,s)|s.lock().unwrap().ready(x,y,w,h))};
            if !ready{return Err(fail("uninitialized or outside actual color target"));}
            out.resize((w*h*4) as usize,0);
            call!(gl,"glReadPixels",fn(i32,i32,i32,i32,u32,u32,P)->();x as i32,y as i32,w as i32,h as i32,RGBA,BYTE,out.as_mut_ptr().cast());
            actual_ok(gl)?;if o.fb!=0{r.progress.fbo_readbacks+=1;r.progress.fbo_readback_bytes+=out.len() as u32;}
        }
    }
    Ok(out)
}
