//! Bounded per-context GLES2 framebuffer subset, with actual texture-backed storage.
//! Wire layouts: gfxstream guest/GLESv2_enc/gl2_enc.cpp, no checksums or PBOs.
use super::{invalid, scalar, word, Progress, MAX_RESOURCES, MAX_SIDE};
use crate::fixture_texture as tex;
use std::{collections::BTreeMap, io::Result};
const FRAMEBUFFER:u32=0x8d40;
const COLOR_ATTACHMENT0:u32=0x8ce0;
const GL_TEXTURE_2D:u32=0x0de1;
const INVALID_ENUM:u32=0x0500;
const INVALID_VALUE:u32=0x0501;
const INVALID_OPERATION:u32=0x0502;
const OUT_OF_MEMORY:u32=0x0505;
const INVALID_FRAMEBUFFER_OPERATION:u32=0x0506;
const COMPLETE:u32=0x8cd5;
const MISSING_ATTACHMENT:u32=0x8cd7;
const INCOMPLETE_ATTACHMENT:u32=0x8cd6;

pub(super) fn frame_size(op:u32,n:usize)->bool {
    match op {
        2099|2052|2111=>n==16,
        2095=>n==28,
        2062=>n==12,
        2140=>n==36,
        2108=>n==8,
        2153=>n==44,
        2081|2077=>(16..=16+4*MAX_RESOURCES).contains(&n)&&n%4==0,
        _=>false,
    }
}

#[derive(Default)]
pub(super) struct State {
    names:BTreeMap<u32,Option<u32>>,
    next:u32,
    bound:u32,
    errors:u8,
}
impl State {
    pub(super) fn bound(&self)->u32 { self.bound }
    pub(super) fn error(&mut self,err:u32) { self.errors|=1<<(err-INVALID_ENUM); }
    fn status(&self,textures:&tex::State)->u32 {
        if self.bound==0 {return COMPLETE;}
        match self.names[&self.bound] {
            None=>MISSING_ATTACHMENT,
            Some(id) if textures.image(id).is_none()=>INCOMPLETE_ATTACHMENT,
            Some(_)=>COMPLETE,
        }
    }
    pub(super) fn render_attachment(&mut self,textures:&tex::State)->Option<u32> {
        if self.status(textures)!=COMPLETE {self.error(INVALID_FRAMEBUFFER_OPERATION);None}
        else {self.names.get(&self.bound).copied().flatten()}
    }
    fn collect(&self,textures:&mut tex::State) {
        textures.collect_retired(|id| self.names.values().any(|&a|a==Some(id)));
    }
    pub(super) fn execute(&mut self,op:u32,p:&[u8],textures:&mut tex::State,progress:&mut Progress)->Result<Vec<u8>> {
        let a=|i|word(p,i);
        let mut reply=Vec::new();
        match op {
            2108=>{
                let err=if self.errors==0 {0}else {
                    let bit=self.errors.trailing_zeros();
                    self.errors &= !(1u8<<bit); INVALID_ENUM+bit
                };
                return Ok(scalar(err));
            }
            2111=>{
                if a(1)!=4 {return Err(invalid("fixture integer query requires one 32-bit result"));}
                let value=match a(0){
                    0x8ca6=>self.bound, // FRAMEBUFFER_BINDING
                    0x8069=>textures.bound_name(), // TEXTURE_BINDING_2D
                    0x0d33=>MAX_SIDE as u32, // MAX_TEXTURE_SIZE of this profile
                    _=>{self.error(INVALID_ENUM);0}
                };
                return Ok(scalar(value));
            }
            2099=>{
                let n=a(0) as usize;
                if n>MAX_RESOURCES||a(1) as usize!=4*n {
                    return Err(invalid("bounded glGenFramebuffers output mismatch"));
                }
                if self.names.len()+n>MAX_RESOURCES {
                    self.error(OUT_OF_MEMORY);return Ok(vec![0;4*n]);
                }
                for _ in 0..n {
                    self.next=self.next.checked_add(1).ok_or_else(||invalid("fixture framebuffer name exhausted"))?;
                    self.names.insert(self.next,None);
                    reply.extend(self.next.to_le_bytes());
                }
            }
            2052=>{
                if a(0)!=FRAMEBUFFER {self.error(INVALID_ENUM);}
                else if a(1)!=0&&!self.names.contains_key(&a(1)) {self.error(INVALID_OPERATION);}
                else{self.bound=a(1);}
            }
            2095=>{
                if a(0)!=FRAMEBUFFER || a(1)!=COLOR_ATTACHMENT0 || a(2)!=GL_TEXTURE_2D {self.error(INVALID_ENUM);}
                else if self.bound==0 {self.error(INVALID_OPERATION);}
                else if a(4)!=0 {self.error(INVALID_VALUE);}
                else if a(3)!=0 && !textures.created(a(3)) {self.error(INVALID_OPERATION);}
                else {
                    self.names.insert(self.bound,(a(3)!=0).then(||a(3)));
                    self.collect(textures);
                }
            }
            2062=>{
                if a(0)!=FRAMEBUFFER {self.error(INVALID_ENUM);return Ok(scalar(0));}
                let status=self.status(textures);
                if self.bound!=0 {
                    if status==COMPLETE {progress.fbo_complete_checks+=1;}
                    else {progress.fbo_incomplete_checks+=1;}
                }
                return Ok(scalar(status));
            }
            2153=>{
                // glTexImage2D(...,NULL) allocates storage, not an upload.
                // Zero-initialize undefined bytes locally; they are not evidence.
                if a(8)!=0{return Err(invalid("fixture null texture packed byte count"));}
                if a(0)!=GL_TEXTURE_2D || a(2)!=0x1908 || a(6)!=0x1908 || a(7)!=0x1401 {self.error(INVALID_ENUM);}
                else if a(1)!=0 || a(5)!=0 || !(1..=MAX_SIDE as u32).contains(&a(3))
                    || !(1..=MAX_SIDE as u32).contains(&a(4)) {self.error(INVALID_VALUE);}
                else if textures.bound_name()==0 {self.error(INVALID_OPERATION);}
                else{textures.allocate_empty(a(3),a(4))?;progress.fbo_texture_allocations+=1;}
            }
            2077|2081=>{
                let n=a(0) as usize;
                if n>MAX_RESOURCES || a(1) as usize!=4*n || p.len()!=8+4*n {
                    return Err(invalid("bounded fixture object deletion count"));
                }
                for i in 0..n {
                    let id=a(2+i);
                    if id==0 {continue;}
                    if op==2077 {
                        self.names.remove(&id);
                        if self.bound==id {self.bound=0;}
                    }else{
                        // Only detach a deleted texture from the currently bound
                        // framebuffer. Other FBOs retain the object (not its name).
                        if let Some(slot)=self.names.get_mut(&self.bound){
                            if *slot==Some(id){*slot=None;}
                        }
                        textures.delete_with_attachment(id,self.names.values().any(|&a|a==Some(id)));
                    }
                }
                self.collect(textures);
            }
            _=>return Err(invalid("unsupported bounded framebuffer opcode")),
        }
        Ok(reply)
    }
}
