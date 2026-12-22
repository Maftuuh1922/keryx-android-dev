//! Real, bounded RGBA color storage shared across render threads of one VM.
//! Creating storage does not initialize guest pixels or post to any display.
//! Handles are guest tokens only, not GL names, GPAs, or host pointers.
use std::collections::BTreeMap;
use crate::bootstrap::Fault;
const COUNT:usize=32;const MAX_SIDE:usize=4096;
const IMAGE_BYTES:usize=32*1024*1024;const VM_BYTES:usize=96*1024*1024;
const MAX_INLINE:usize=16*1024;
const RGBA:u32=0x1908;const RGBA8:u32=0x8058;const BYTE:u32=0x1401;
#[derive(Debug,Clone,Copy,Default,PartialEq,Eq)]
pub struct ColorBufferProgress{
    pub creates:u32,pub create_failures:u32,pub ref_binds:u32,pub ref_closes:u32,pub ref_rejections:u32,
    pub live_buffers:u32,pub storage_bytes:u64,pub last_created:u32,pub last_bound:u32,pub last_closed:u32,
    pub surface_bind_requests:u32,pub surface_binds:u32,pub surface_bind_rejections:u32,
    pub surface_flush_requests:u32,pub surface_flushes:u32,pub surface_flush_rejections:u32,pub driver_bytes:u64,
    pub writes:u32,pub written_bytes:u64,pub reads:u32,pub read_bytes:u64,pub orphan_releases:u32,
    pub image_bind_requests:u32,pub image_binds:u32,pub image_bind_rejections:u32,
    pub imported_reads:u32,pub imported_writes:u32,pub imported_read_bytes:u64,pub imported_write_bytes:u64,
}
struct Color{w:usize,h:usize,creator:u64,retired:bool,reference:Option<u32>,bytes:Vec<u8>,defined:Vec<u64>,imported:bool}
#[derive(Default)]pub(crate) struct Registry{
    last:u32,pub(crate) collection_epoch:u64,colors:BTreeMap<u32,Color>,refs:BTreeMap<u32,u32>,surfaces:BTreeMap<(u64,u32),u32>,pub(crate) progress:ColorBufferProgress,
}
pub(crate) fn surface_size(w:u32,h:u32)->bool{w>0&&h>0&&w<=MAX_SIDE as u32&&h<=MAX_SIDE as u32&&u64::from(w)*u64::from(h)*4<=IMAGE_BYTES as u64}
fn checked_vec<T:Default+Clone>(n:usize)->Option<Vec<T>>{let mut v=Vec::new();v.try_reserve_exact(n).ok()?;v.resize(n,T::default());Some(v)}
fn word(b:&[u8],i:usize)->u32{u32::from_le_bytes(b[4*i..4*i+4].try_into().unwrap())}
impl Registry{
    pub(crate) fn live(&self,id:u32)->bool{self.colors.contains_key(&id)}
    fn create(&mut self,puid:u64,w:u32,h:u32,fmt:u32,fw:u32)->Option<u32>{
        let(w,h)=(w as usize,h as usize);if !(1..=MAX_SIDE).contains(&w)||!(1..=MAX_SIDE).contains(&h)||
            !matches!(fmt,RGBA|RGBA8)||fw!=0||self.colors.len()>=COUNT{return None;}
        let px=w.checked_mul(h)?;let n=px.checked_mul(4)?;
        if n>IMAGE_BYTES||(self.progress.storage_bytes as usize).checked_add(n)?>VM_BYTES{return None;}
        let seq=self.last.checked_add(1)?.min(0x3fff_ffff);if seq==self.last{return None;}
        let id=0x4000_0000|seq;let bytes=checked_vec(n)?;let defined=checked_vec(px.div_ceil(64))?;
        self.colors.insert(id,Color{w,h,creator:puid,retired:false,reference:None,bytes,defined,imported:false});self.last=seq;
        self.progress.creates=self.progress.creates.saturating_add(1);self.progress.live_buffers+=1;
        self.progress.storage_bytes+=n as u64;self.progress.last_created=id;Some(id)
    }
    pub(crate) fn bind(&mut self,pipe:u32,id:u32)->Result<(),Fault>{
        if self.refs.contains_key(&pipe)||self.colors.get(&id).map_or(true,|c|c.reference.is_some()||c.retired){
            self.progress.ref_rejections=self.progress.ref_rejections.saturating_add(1);return Err(Fault::Unsupported);
        }
        self.colors.get_mut(&id).unwrap().reference=Some(pipe);self.refs.insert(pipe,id);
        self.progress.ref_binds=self.progress.ref_binds.saturating_add(1);self.progress.last_bound=id;Ok(())
    }
    pub(crate) fn close(&mut self,pipe:u32)->bool{
        let Some(id)=self.refs.remove(&pipe)else{return false;};debug_assert_eq!(self.colors[&id].reference,Some(pipe));
        let c=self.colors.get_mut(&id).unwrap();c.reference=None;c.retired=true;self.collect(id);self.progress.ref_closes=self.progress.ref_closes.saturating_add(1);self.progress.last_closed=id;true
    }
    fn collect(&mut self,id:u32){
        if self.colors.get(&id).is_some_and(|c|c.retired&&c.reference.is_none())&&!self.surfaces.values().any(|&v|v==id){self.remove(id);}
    }
    pub(crate) fn detach(&mut self,puid:u64,surface:u32){
        if let Some(id)=self.surfaces.remove(&(puid,surface)){self.collect(id);}
    }
    // The renderer lease validates the actual EGL surface before committing a new pin.
    // Surface ownership keeps the target alive even after the transferred native fd closes.
    pub(crate) fn surface_op(&mut self,host:&mut crate::host_context::Host,puid:u64,pipe:crate::bootstrap::PipeId,op:u32,b:&[u8])->Result<Vec<u8>,Fault>{
        let fail=||Fault::RendererOpcode{opcode:op};let surf=word(b,0);let key=(puid,surf);
        if op==10015{
            self.progress.surface_bind_requests=self.progress.surface_bind_requests.saturating_add(1);
            let cb=word(b,1);
            let bound=(||{
                let c=self.colors.get(&cb).ok_or_else(fail)?;
                if self.surfaces.get(&key)!=Some(&cb)&&(c.retired||c.creator!=puid&&c.reference.is_none()){return Err(fail());}
                host.shared_surface(puid,pipe,surf,Some((c.w as u32,c.h as u32))).map_err(|_|fail())?;
                if let Some(old)=self.surfaces.insert(key,cb){self.collect(old);}
                Ok(Vec::new())
            })();
            if bound.is_ok(){self.progress.surface_binds=self.progress.surface_binds.saturating_add(1);}
            else{self.progress.surface_bind_rejections=self.progress.surface_bind_rejections.saturating_add(1);}
            return bound;
        }
        self.progress.surface_flush_requests=self.progress.surface_flush_requests.saturating_add(1);
        let written=(||{
            let id=*self.surfaces.get(&key).ok_or_else(fail)?;
            let c=self.colors.get_mut(&id).ok_or_else(fail)?;
            let rgba=host.shared_surface(puid,pipe,surf,None).map_err(|_|fail())?;
            if rgba.len()!=c.w*c.h*4{return Err(fail());}
            // Same GL bottom-up row convention as rcReadColorBuffer; no orientation flip.
            if c.imported{
                host.write_color(id,0,0,c.w as u32,c.h as u32,&rgba).map_err(|_|fail())?;
                self.progress.imported_writes=self.progress.imported_writes.saturating_add(1);
                self.progress.imported_write_bytes=self.progress.imported_write_bytes.saturating_add(rgba.len() as u64);
                Ok(rgba.len())
            }else{c.bytes=rgba;c.defined.fill(u64::MAX);Ok(c.bytes.len())}
        })();
        match written{
            Ok(n)=>{self.progress.surface_flushes=self.progress.surface_flushes.saturating_add(1);self.progress.driver_bytes=self.progress.driver_bytes.saturating_add(n as u64);
                Ok(if op==10016{0i32.to_le_bytes().to_vec()}else{Vec::new()})}
            Err(e)=>{self.progress.surface_flush_rejections=self.progress.surface_flush_rejections.saturating_add(1);
                if op==10016{Ok((-1i32).to_le_bytes().to_vec())}else{Err(e)}}
        }
    }
    fn remove(&mut self,id:u32){
        if let Some(c)=self.colors.remove(&id){self.collection_epoch=self.collection_epoch.saturating_add(1);self.progress.live_buffers-=1;self.progress.storage_bytes-=(c.w*c.h*4) as u64;}
    }
    pub(crate) fn release_creator(&mut self,puid:u64){
        // A transferred native fd can survive exit of its creating process.
        let surfaces:Vec<_>=self.surfaces.keys().filter(|(p,_)|*p==puid).copied().collect();for(p,s)in surfaces{self.detach(p,s);}
        let dead:Vec<_>=self.colors.iter().filter(|(_,c)|c.creator==puid&&c.reference.is_none()).map(|(&id,_)|id).collect();
        for id in dead{self.colors.get_mut(&id).unwrap().retired=true;self.collect(id);self.progress.orphan_releases=self.progress.orphan_releases.saturating_add(1);}
    }
    /// EGLImage sibling, not a one-shot texture upload. From the first
    /// successful import the keeper's actual image is authoritative for all
    /// explicit color-buffer IO. A retained sibling may outlive the wire ID.
    pub(crate) fn texture_op(&mut self,host:&mut crate::host_context::Host,puid:u64,pipe:crate::bootstrap::PipeId,op:u32,b:&[u8])->Result<Vec<u8>,Fault>{
        self.progress.image_bind_requests=self.progress.image_bind_requests.saturating_add(1);
        let fail=||Fault::RendererOpcode{opcode:op};
        let result=(||{
            if op!=10020||b.len()!=4{return Err(fail());}
            let id=word(b,0);
            let c=self.colors.get_mut(&id).ok_or_else(fail)?;
            if c.retired||c.creator!=puid&&c.reference.is_none(){return Err(fail());}
            let initial=if c.imported{
                None
            }else if c.defined.iter().all(|&mask|mask==0){
                // Native allocation is undefined: never manufacture pixels.
                None
            }else if (0..c.w*c.h).all(|i|c.defined[i/64]&(1<<(i%64))!=0){
                Some(c.bytes.as_slice())
            }else{
                // Do not silently discard partially initialized CPU data.
                return Err(fail());
            };
            host.bind_color_texture(puid,pipe,id,c.w as u32,c.h as u32,initial).map_err(|_|fail())?;
            c.imported=true;
            // Avoid retaining a stale duplicate CPU image after real GPU
            // storage takes ownership; logical quota remains until ID dies.
            c.bytes=Vec::new();c.defined=Vec::new();
            Ok(Vec::new()) // upstream void command
        })();
        if result.is_ok(){self.progress.image_binds=self.progress.image_binds.saturating_add(1);}
        else{self.progress.image_bind_rejections=self.progress.image_bind_rejections.saturating_add(1);}
        result
    }
    pub(crate) fn execute_host(&mut self,host:&mut crate::host_context::Host,puid:u64,op:u32,b:&[u8])->Result<Vec<u8>,Fault>{
        // Only imported live IDs take the new path; legacy CPU-only color
        // operations retain their existing byte/coverage behavior.
        if !matches!(op,10023|10024)||b.len()<32||!self.colors.get(&word(b,0)).is_some_and(|c|c.imported){
            return self.execute(puid,op,b);
        }
        let fault=||Fault::RendererOpcode{opcode:op};let a=|i|word(b,i);
        let n=a(7) as usize;
        if n>MAX_INLINE||a(5)!=RGBA||a(6)!=BYTE||b.len()!=32+if op==10024{n}else{0}{return Err(fault());}
        let (id,x,y,w,h)=(a(0),a(1),a(2),a(3),a(4));
        let c=self.colors.get(&id).ok_or_else(fault)?;
        if c.creator!=puid&&c.reference.is_none(){return Err(fault());}
        if w==0||h==0||x.checked_add(w).is_none_or(|v|v as usize>c.w)||y.checked_add(h).is_none_or(|v|v as usize>c.h)||
            (w as usize).checked_mul(h as usize).and_then(|v|v.checked_mul(4))!=Some(n){return Err(fault());}
        if op==10024{
            host.write_color(id,x,y,w,h,&b[32..]).map_err(|_|fault())?;
            self.progress.writes=self.progress.writes.saturating_add(1);self.progress.written_bytes=self.progress.written_bytes.saturating_add(n as u64);
            self.progress.imported_writes=self.progress.imported_writes.saturating_add(1);
            self.progress.imported_write_bytes=self.progress.imported_write_bytes.saturating_add(n as u64);
            Ok(0i32.to_le_bytes().to_vec())
        }else{
            let out=host.read_color(id,x,y,w,h).map_err(|_|fault())?;
            if out.len()!=n{return Err(fault());}
            self.progress.reads=self.progress.reads.saturating_add(1);self.progress.read_bytes=self.progress.read_bytes.saturating_add(n as u64);
            self.progress.imported_reads=self.progress.imported_reads.saturating_add(1);
            self.progress.imported_read_bytes=self.progress.imported_read_bytes.saturating_add(n as u64);
            Ok(out)
        }
    }
    pub(crate) fn execute(&mut self,puid:u64,op:u32,b:&[u8])->Result<Vec<u8>,Fault>{
        let fault=||Fault::RendererOpcode{opcode:op};let a=|i|word(b,i);
        match op{
            10012|10035=>{
                if b.len()!=if op==10012{12}else{16}{return Err(fault());}
                let res=self.create(puid,a(0),a(1),a(2),if op==10035{a(3)}else{0});
                if res.is_none(){self.progress.create_failures=self.progress.create_failures.saturating_add(1);}
                Ok(res.unwrap_or(0).to_le_bytes().to_vec())
            }
            10023|10024=>{
                if b.len()<32{return Err(fault());}let n=a(7) as usize;
                if n>MAX_INLINE||a(5)!=RGBA||a(6)!=BYTE||b.len()!=32+if op==10024{n}else{0}{return Err(fault());}
                let c=self.colors.get_mut(&a(0)).ok_or_else(fault)?;
                if c.imported||c.creator!=puid&&c.reference.is_none(){return Err(fault());}
                let(x,y,w,h)=(a(1)as usize,a(2)as usize,a(3)as usize,a(4)as usize);
                if w==0||h==0||x.checked_add(w).map_or(true,|e|e>c.w)||y.checked_add(h).map_or(true,|e|e>c.h)||
                    w.checked_mul(h).and_then(|n|n.checked_mul(4))!=Some(n){return Err(fault());}
                let mut out=Vec::new();
                // Guest-visible readback is possible only after actual writes to
                // EVERY requested pixel. Fresh zeroed host memory is not a frame.
                for row in 0..h{
                    let p=(y+row)*c.w+x;let end=p+w;let region=4*p..4*end;
                    if op==10024{
                        c.bytes[region].copy_from_slice(&b[32+row*w*4..32+(row+1)*w*4]);
                        for i in p..end{c.defined[i/64]|=1<<(i%64);}
                    }else{
                        if !(p..end).all(|i|c.defined[i/64]&(1<<(i%64))!=0){return Err(fault());}
                        out.extend(&c.bytes[region]);
                    }
                }
                if op==10024{self.progress.writes=self.progress.writes.saturating_add(1);self.progress.written_bytes=self.progress.written_bytes.saturating_add(n as u64);out.extend(0i32.to_le_bytes());}
                else{self.progress.reads=self.progress.reads.saturating_add(1);self.progress.read_bytes=self.progress.read_bytes.saturating_add(n as u64);}
                Ok(out)
            }
            _=>Err(fault())
        }
    }
}
#[cfg(test)]mod tests{
    use super::*;
    fn words(v:&[u32])->Vec<u8>{v.iter().flat_map(|n|n.to_le_bytes()).collect()}
    fn create(r:&mut Registry,who:u64,w:u32,h:u32)->u32{
        u32::from_le_bytes(r.execute(who,10035,&words(&[w,h,RGBA8,0])).unwrap().try_into().unwrap())
    }
    #[test]fn vm_color_ids_real_storage_survive_creator_only_if_ref_fd_stays_live(){
        let mut r=Registry::default();let unbound=create(&mut r,1,2,2);let id=create(&mut r,1,2,2);assert!(id>unbound);
        let rect=words(&[id,0,0,2,1,RGBA,BYTE,8]);let expected=[2,1,8,255,34,10,45,7];let mut wr=rect.clone();wr.extend(expected);
        assert!(r.execute(2,10024,&wr).is_err(),"other PUID cannot update pre-transfer");
        assert!(r.execute(1,10023,&rect).is_err(),"zeroed allocation not initialized pixels");
        assert_eq!(r.execute(1,10024,&wr).unwrap(),0i32.to_le_bytes());
        assert!(r.bind(6,id+1).is_err());r.bind(6,id).unwrap();assert!(r.bind(9,id).is_err());assert!(r.bind(6,unbound).is_err());
        r.release_creator(1);assert_eq!((r.progress.orphan_releases,r.progress.live_buffers,r.progress.storage_bytes),(1,1,16));
        assert_eq!(r.execute(2,10023,&rect).unwrap(),expected);
        let full=words(&[id,0,0,2,2,RGBA,BYTE,16]);assert!(r.execute(2,10023,&full).is_err(),"reject partial definition");
        assert!(!r.close(9));assert!(r.close(6));assert!(!r.close(6));assert!(r.execute(1,10023,&rect).is_err());
        assert!(r.bind(6,id).is_err(),"stale IDs never resurrect");let next=create(&mut r,2,2,2);assert!(next>id);
        assert_eq!((r.progress.ref_binds,r.progress.ref_closes,r.progress.writes,r.progress.reads),(1,1,1,1));
    }
    #[test]fn reject_oversized_color_and_spans_without_changing_pixels(){
        let mut r=Registry::default();assert_eq!(create(&mut r,4,u32::MAX,7),0);assert_eq!(create(&mut r,4,4096,4096),0);
        assert_eq!(r.execute(4,10035,&words(&[1,1,RGBA,2])).unwrap(),[0;4]);
        let id=create(&mut r,4,2,1);let pixel=[44,55,66,77];let region=words(&[id,0,0,1,1,RGBA,BYTE,4]);
        for bad in [vec![id,0,0,1,1,RGBA,BYTE,8],vec![id,2,0,1,1,RGBA,BYTE,4],vec![id,u32::MAX,0,1,1,RGBA,BYTE,4]]{
            let mut wr=words(&bad);wr.extend(pixel);assert!(r.execute(4,10024,&wr).is_err());
        }
        assert!(r.execute(4,10023,&region).is_err());let mut wr=region.clone();wr.extend(pixel);
        assert_eq!(r.execute(4,10024,&wr).unwrap(),[0;4]);assert_eq!(r.execute(4,10023,&region).unwrap(),pixel);
        assert_eq!(r.progress.create_failures,3);assert_eq!(r.progress.storage_bytes,8);
    }
}
