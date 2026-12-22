// VM-private image keeper. The keeper and render workers have independent,
// nonsharing GLES contexts on the same reference-counted EGLDisplay. Only a
// trusted opaque EGLImageKHR handle and initialized-texel metadata cross them.
use crate::host_draw::SharedImage;
struct KeeperImage{
    image:P,tex:u32,fb:u32,view:SharedImage,
    destroy:unsafe extern "C" fn(P,P)->B,
}
fn has_token(raw:*const c_char,want:&[u8])->bool{
    !raw.is_null()&&unsafe{std::ffi::CStr::from_ptr(raw)}.to_bytes().split(|b|*b==b' ').any(|s|s==want)
}
impl Driver{
    pub(crate) fn create_image(&mut self,id:u32,width:u32,height:u32,initial:Option<&[u8]>)->R<SharedImage>{
        if self.images.contains_key(&id)||self.images.len()>=32||!(1..=obj::PANEL).contains(&width)||!(1..=obj::PANEL).contains(&height)||
            initial.is_some_and(|s|s.len()!=(width*height*4)as usize){return Err(fail("invalid keeper allocation"));}
        if !self.r.current{
            let pack=|v:&[u32]|v.iter().flat_map(|x|x.to_le_bytes()).collect::<Vec<_>>();
            let c=self.run(10008,&pack(&[0,0,2]))?;let s=self.run(10010,&pack(&[0,1,1]))?;
            let surface=w(&s,0);self.run(10017,&pack(&[w(&c,0),surface,surface]))?;
        }
        let d=&self.d;let egl=&self.egl;let gl=&self.gl;
        let exts=call!(egl,"eglQueryString",fn(P,i32)->*const c_char;d.display,0x3055);
        if !has_token(exts,b"EGL_KHR_image_base")||!has_token(exts,b"EGL_KHR_gl_texture_2D_image"){
            return Err(fail("system EGL texture-image export unsupported"));
        }
        let create=legacy_symbol!(egl,"eglCreateImageKHR",fn(P,P,u32,P,*const i32)->P);
        let destroy=legacy_symbol!(egl,"eglDestroyImageKHR",fn(P,P)->B);
        let del_t=symbol!(gl,"glDeleteTextures",fn(i32,*const u32)->());
        let del_f=symbol!(gl,"glDeleteFramebuffers",fn(i32,*const u32)->());
        let(mut t,mut f,mut img)=(0,0,ptr::null_mut());
        let result=(||->R<()>{
            call!(gl,"glGenTextures",fn(i32,*mut u32)->();1,&mut t);
            call!(gl,"glGenFramebuffers",fn(i32,*mut u32)->();1,&mut f);
            actual_ok(gl)?;if t==0||f==0{return Err(fail("keeper objects unavailable"));}
            call!(gl,"glBindTexture",fn(u32,u32)->();obj::TEX,t);
            for p in [0x2800,0x2801]{call!(gl,"glTexParameteri",fn(u32,u32,i32)->();obj::TEX,p,0x2600);}
            for p in [0x2802,0x2803]{call!(gl,"glTexParameteri",fn(u32,u32,i32)->();obj::TEX,p,0x812f);}
            call!(gl,"glTexImage2D",fn(u32,i32,i32,i32,i32,i32,u32,u32,*const c_void)->();
                obj::TEX,0,obj::RGBA as i32,width as i32,height as i32,0,obj::RGBA,obj::BYTE,initial.map_or(ptr::null(),|v|v.as_ptr().cast()));
            call!(gl,"glFinish",fn()->(););actual_ok(gl)?;
            // EGL_GL_TEXTURE_2D_KHR, mip level zero; retain previously defined guest data.
            let attrs=[0x30bc,0,0x30d2,1,END];
            img=unsafe{create(d.display,d.context,0x30b1,t as usize as P,attrs.as_ptr())};
            if img.is_null(){return Err(fail("eglCreateImageKHR did not export the color storage"));}
            call!(gl,"glBindFramebuffer",fn(u32,u32)->();obj::FBO,f);
            call!(gl,"glFramebufferTexture2D",fn(u32,u32,u32,u32,i32)->();obj::FBO,obj::COLOR,obj::TEX,t,0);
            if call!(gl,"glCheckFramebufferStatus",fn(u32)->u32;obj::FBO)!=0x8cd5{return Err(fail("incomplete keeper readback framebuffer"));}
            actual_ok(gl)
        })();
        if let Err(e)=result{unsafe{if !img.is_null(){destroy(d.display,img);}del_f(1,&f);del_t(1,&t);}return Err(e);}
        let coverage=Storage::default();coverage.lock().unwrap().alloc((width,height),initial.is_some());
        let view=SharedImage{egl:img as usize,display:d.display as usize,width,height,coverage};
        self.images.insert(id,KeeperImage{image:img,tex:t,fb:f,view:view.clone(),destroy});Ok(view)
    }
    pub(crate) fn import_image(&mut self,img:&SharedImage)->R<()>{
        let r=&mut self.r;let gl=&self.gl;
        if !self.panel||!r.current||r.api!=2||img.display!=self.d.display as usize||img.egl==0||
            r.objects.tex==0||!r.objects.textures.get(&r.objects.tex).is_some_and(|t|t.created){
            return Err(fail("image import needs a current owned 2D texture"));
        }
        if !has_token(call!(gl,"glGetString",fn(u32)->*const c_char;0x1f03),b"GL_OES_EGL_image"){return Err(fail("no EGL image target in this current driver"));}
        let name=r.objects.tex;r.objects.check_budget(name,img.width,img.height)?;
        let target=legacy_symbol!(self.egl,"glEGLImageTargetTexture2DOES",fn(u32,P)->());
        unsafe{target(obj::TEX,img.egl as P);}actual_ok(gl)?;
        r.objects.replace_texture_storage(name,img.coverage.clone());
        r.has_siblings=true;Ok(())
    }
    pub(crate) fn image_pixels(&mut self,id:u32,rect:[u32;4],data:Option<&[u8]>)->R<Vec<u8>>{
        let im=self.images.get(&id).ok_or_else(||fail("unknown keeper buffer"))?;let gl=&self.gl;
        let [x,y,w,h]=rect;
        if !contains_rect(Some((im.view.width,im.view.height)),x,y,w,h)||w==0||h==0{return Err(fail("invalid image access dimensions"));}
        let n=(w*h*4)as usize;
        if let Some(data)=data{
            if data.len()!=n{return Err(fail("invalid image write span"));}
            call!(gl,"glBindTexture",fn(u32,u32)->();obj::TEX,im.tex);
            call!(gl,"glTexSubImage2D",fn(u32,i32,i32,i32,i32,i32,u32,u32,*const c_void)->();
                obj::TEX,0,x as i32,y as i32,w as i32,h as i32,obj::RGBA,obj::BYTE,data.as_ptr().cast());
            call!(gl,"glFinish",fn()->(););actual_ok(gl)?;im.view.coverage.lock().unwrap().cover(x,y,w,h);Ok(Vec::new())
        }else{
            if !im.view.coverage.lock().unwrap().ready(x,y,w,h){return Err(fail("refused read of unknown image texels"));}
            let mut out=vec![0;n];
            call!(gl,"glBindFramebuffer",fn(u32,u32)->();obj::FBO,0);
            call!(gl,"glBindFramebuffer",fn(u32,u32)->();obj::FBO,im.fb);
            call!(gl,"glFramebufferTexture2D",fn(u32,u32,u32,u32,i32)->();obj::FBO,obj::COLOR,obj::TEX,im.tex,0);
            call!(gl,"glReadPixels",fn(i32,i32,i32,i32,u32,u32,P)->();x as i32,y as i32,w as i32,h as i32,obj::RGBA,obj::BYTE,out.as_mut_ptr().cast());
            actual_ok(gl)?;Ok(out)
        }
    }
    pub(crate) fn drop_image(&mut self,id:u32){
        if let Some(im)=self.images.remove(&id){
            unsafe{(im.destroy)(self.d.display,im.image);}
            let cleanup=||->R<()>{let gl=&self.gl;
                call!(gl,"glDeleteFramebuffers",fn(i32,*const u32)->();1,&im.fb);
                call!(gl,"glDeleteTextures",fn(i32,*const u32)->();1,&im.tex);Ok(())};
            let _=cleanup(); // context teardown releases objects even if the loader/device has gone away
        }
    }
    pub(crate) fn drop_all_images(&mut self){for id in self.images.keys().copied().collect::<Vec<_>>(){self.drop_image(id);}}
}
