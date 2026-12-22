// A guest name never is a GL name. One bounded namespace per unshared
// context; global name allocation prevents stale or cross-lease ID collisions.
// The byte mirror is used only for validation of initialized vertex/index
// ranges. Actual uploads and every draw go to the current Mesa GLES2 driver.
const ARRAY:u32=0x8892; const ELEMENT:u32=0x8893;
const INLINE_LIMIT:usize=1<<20; const STORE_LIMIT:usize=16<<20;const TOTAL_LIMIT:usize=32<<20;
const CALL_NAMES:usize=64;const LIVE_NAMES:usize=128;const DRAW_LIMIT:usize=65536;
#[derive(Default)]struct GlBuffer{native:u32,bytes:Vec<u8>,known:Vec<u64>}
impl GlBuffer{
    fn has(&self,off:usize,len:usize)->bool{
        off.checked_add(len).is_some_and(|e| e<=self.bytes.len()&&(off..e).all(|i|self.known[i/64]&(1u64<<(i%64))!=0))
    }
    fn set_known(&mut self,off:usize,n:usize){
        if n==0{return;}
        let end=off+n;
        for word in off/64..=(end-1)/64 {
            let begin=off.saturating_sub(word*64);
            let stop=(end-word*64).min(64);
            self.known[word]|=(u64::MAX<<begin)&(u64::MAX>>(64-stop));
        }
    }
}
#[derive(Clone,Copy)]struct Attr{buffer:u32,off:usize,size:usize,stride:usize}
#[derive(Default)]struct GlBuffers{
    names:BTreeMap<u32,GlBuffer>,array:u32,element:u32,attrib:Option<Attr>,
    // Some drivers retain a deleted vertex array buffer until the pointer is
    // replaced. Charge that storage conservatively; it cannot be accessed.
    retained:usize,
}
impl GlBuffers{
    fn binding(&self,target:u32)->R<u32>{match target{ARRAY=>Ok(self.array),ELEMENT=>Ok(self.element),_=>Err(fail("unsupported GLES2 buffer target"))}}
    fn native(&self,id:u32)->R<u32>{if id==0{Ok(0)}else{self.names.get(&id).map(|b|b.native).ok_or_else(||fail("unowned buffer name"))}}
    fn vertex(&self,index:usize)->R<()>{
        let a=self.attrib.ok_or_else(||fail("missing vertex array buffer"))?;
        let off=index.checked_mul(a.stride).and_then(|x|a.off.checked_add(x)).ok_or_else(||fail("vertex arithmetic range"))?;
        if self.names.get(&a.buffer).is_some_and(|b|b.has(off,a.size)){Ok(())}else{Err(fail("vertex fetch outside initialized storage"))}
    }
}
// Ensure an offset can never reach a driver that would interpret it as a CPU
// pointer, including after private adapter activity or an unexpected bind error.
fn verify_bound(gl:&Lib,target:u32,native:u32)->R<()>{
    if native==0{return Err(fail("nonzero native buffer required"));}
    let pn=match target{ARRAY=>0x8894,ELEMENT=>0x8895,_=>return Err(fail("invalid buffer binding"))};
    let mut v=0;call!(gl,"glGetIntegerv",fn(u32,*mut i32)->();pn,&mut v);actual_ok(gl)?;
    if v as u32==native{Ok(())}else{Err(fail("native GL buffer binding disagrees with lease"))}
}
fn is_buffer_op(op:u32)->bool{matches!(op,2051|2060|2061|2076|2097|2107|2129|2250)}
fn buffer_op(gl:&Lib,r:&mut Resources,op:u32,p:&[u8])->R<Vec<u8>>{
    let v=|i|w(p,i);let b=&mut r.bufs;let mut out=Vec::new();
    match op{
        2097 if p.len()==8=>{
            let n=v(0)as usize;
            if n>CALL_NAMES||v(1)as usize!=4*n||b.names.len()+n>LIVE_NAMES{return Err(fail("buffer name quota or reply span"));}
            static NEXT:std::sync::atomic::AtomicU32=std::sync::atomic::AtomicU32::new(0x4000_0000);
            use std::sync::atomic::Ordering::Relaxed;
            let mut start=NEXT.load(Relaxed);
            loop{let end=start.checked_add(n as u32).ok_or_else(||fail("buffer name exhaustion"))?;
                match NEXT.compare_exchange_weak(start,end,Relaxed,Relaxed){Ok(_)=>break,Err(v)=>start=v}
            }
            let mut ids=[0u32;CALL_NAMES];call!(gl,"glGenBuffers",fn(i32,*mut u32)->();n as i32,ids.as_mut_ptr());actual_ok(gl)?;
            if ids[..n].contains(&0){return Err(fail("Mesa returned zero generated name"));}
            for (i,&native) in ids[..n].iter().enumerate(){let name=start+i as u32;b.names.insert(name,GlBuffer{native,..Default::default()});out.extend(name.to_le_bytes());}
        }
        2051 if p.len()==8=>{
            let(t,id)=(v(0),v(1));b.binding(t)?;let native=b.native(id)?;
            call!(gl,"glBindBuffer",fn(u32,u32)->();t,native);actual_ok(gl)?;
            if t==ARRAY{b.array=id}else{b.element=id}
        }
        2060 if p.len()>=16=>{
            let(t,n,k)=(v(0),v(1)as usize,v(2)as usize);
            if n>STORE_LIMIT||k>INLINE_LIMIT||(k!=0&&k!=n)||p.len()!=16+k{return Err(fail("invalid allocation/upload span"));}
            let usage=u32::from_le_bytes(p[12+k..16+k].try_into().unwrap());
            if !matches!(usage,0x88e0|0x88e4|0x88e8){return Err(fail("unsupported ES2 buffer usage"));}
            let id=b.binding(t)?;verify_bound(gl,t,b.native(id)?)?;
            let used=b.retained+b.names.iter().filter(|(name,_)|**name!=id).map(|(_,x)|x.bytes.len()).sum::<usize>();
            if used+n>TOTAL_LIMIT{return Err(fail("lease buffer storage budget"));}
            let a=b.names.get_mut(&id).unwrap();
            let data=if k==0{ptr::null()}else{p[12..12+k].as_ptr().cast()};
            call!(gl,"glBufferData",fn(u32,isize,*const c_void,u32)->();t,n as isize,data,usage);actual_ok(gl)?;
            a.bytes=if k==0{vec![0;n]}else{p[12..12+k].to_vec()};
            a.known=vec![if k==0{0}else{u64::MAX};n.div_ceil(64)];
        }
        2061 if p.len()>=16=>{
            let(t,off,n,k)=(v(0),v(1)as usize,v(2)as usize,v(3)as usize);
            if n!=k||k>INLINE_LIMIT||p.len()!=16+k{return Err(fail("invalid subdata payload"));}
            let id=b.binding(t)?;verify_bound(gl,t,b.native(id)?)?;
            let a=b.names.get_mut(&id).unwrap();
            if off.checked_add(n).map_or(true,|e|e>a.bytes.len()){return Err(fail("buffer subdata outside storage"));}
            call!(gl,"glBufferSubData",fn(u32,isize,isize,*const c_void)->();t,off as isize,n as isize,p[16..].as_ptr().cast());actual_ok(gl)?;
            a.bytes[off..off+n].copy_from_slice(&p[16..]);a.set_known(off,n);
        }
        2076 if p.len()>=8=>{
            let n=v(0)as usize;if n>CALL_NAMES||v(1)as usize!=4*n||p.len()!=8+4*n{return Err(fail("invalid delete names"));}
            for i in 0..n{let id=v(2+i);if let Some(a)=b.names.get(&id){
                call!(gl,"glDeleteBuffers",fn(i32,*const u32)->();1,&a.native);actual_ok(gl)?;
                if b.attrib.is_some_and(|a|a.buffer==id){b.retained=a.bytes.len();b.attrib=None;r.vertices=false;}
                b.names.remove(&id);if b.array==id{b.array=0}if b.element==id{b.element=0}
            }}
        }
        2129 if p.len()==4=>{
            let native=b.names.get(&v(0)).map_or(0,|a|a.native);
            out.push(call!(gl,"glIsBuffer",fn(u32)->u8;native));actual_ok(gl)?;
        }
        2107 if p.len()==12&&v(2)==4&&matches!(v(1),0x8764|0x8765)=>{
            let t=v(0);verify_bound(gl,t,b.native(b.binding(t)?)?)?;let mut value=0;
            call!(gl,"glGetBufferParameteriv",fn(u32,u32,*mut i32)->();t,v(1),&mut value);actual_ok(gl)?;out=scalar(value as u32);
        }
        2250 if p.len()==21&&v(0)==0&&(1..=4).contains(&v(1))&&p[12]<=1=>{
            let element=match v(2){0x1400|0x1401=>1,0x1402|0x1403=>2,0x1406|0x140c=>4,_=>return Err(fail("unsupported vertex component type"))};
            let stride=u32::from_le_bytes(p[13..17].try_into().unwrap())as usize;let off=u32::from_le_bytes(p[17..21].try_into().unwrap())as usize;
            let a=b.names.get(&b.array).ok_or_else(||fail("vertex offset requires an owned bound VBO"))?;
            let size=v(1)as usize*element;
            if stride>2048||stride%element!=0||off%element!=0||off>a.bytes.len(){return Err(fail("unsupported vertex offset/stride"));}
            verify_bound(gl,ARRAY,a.native)?;
            call!(gl,"glVertexAttribPointer",fn(u32,i32,u32,u8,i32,*const c_void)->();0,v(1)as i32,v(2),p[12],stride as i32,off as *const c_void);actual_ok(gl)?;
            b.attrib=Some(Attr{buffer:b.array,off,size,stride:if stride==0{size}else{stride}});b.retained=0;r.vertices=true;
        }
        _=>return Err(fail("malformed or unsupported buffer command")),
    } Ok(out)
}

fn submit_draw(gl:&Lib,r:&mut Resources,op:u32,p:&[u8])->R<()>{
    if !matches!((op,p.len()),(2088,12)|(2251,16)){return Err(fail("invalid draw shape"));}
    if !r.enabled||!r.vertices||r.program==0{return Err(fail("draw requires owned vertex state and program"));}
    if r.compiler.samplers.contains_key(&r.program){
        let tex=r.objects.textures.get(&r.objects.tex).ok_or_else(||fail("sampler needs owned texture"))?;
        let cov=tex.storage.lock().unwrap();let(w,h)=cov.dim;
        if !cov.ready(0,0,w,h)||r.objects.fbos.get(&r.objects.fb).and_then(|f|f.color.as_ref()).is_some_and(|(_,s)|std::sync::Arc::ptr_eq(s,&tex.storage)){return Err(fail("invalid sample source or feedback"));}
    }
    let mode=w(p,0);if mode>6{return Err(fail("unsupported GLES2 draw mode"));}
    let b=&r.bufs;
    let check=|i:usize|->R<()>{if b.attrib.is_some(){b.vertex(i)}else if i<3{Ok(())}else{Err(fail("private three-vertex input exceeded"))}};
    match op{
        2088 if p.len()==12=>{
            let(first,count)=(w(p,1)as usize,w(p,2)as usize);if first>i32::MAX as usize||count>DRAW_LIMIT{return Err(fail("array draw bound"));}
            let end=first.checked_add(count).ok_or_else(||fail("vertex index overflow"))?;for i in first..end{check(i)?}
            call!(gl,"glDrawArrays",fn(u32,i32,i32)->();mode,first as i32,count as i32);
        }
        2251 if p.len()==16=>{
            let(count,kind,off)=(w(p,1)as usize,w(p,2),w(p,3)as usize);
            let elem=match kind{0x1401=>1,0x1403=>2,_=>return Err(fail("unsupported element type"))};
            if count>DRAW_LIMIT||off%elem!=0{return Err(fail("element draw bound"));}
            let e=b.names.get(&b.element).ok_or_else(||fail("offset draw requires bound element storage"))?;
            let n=count*elem;if !e.has(off,n){return Err(fail("index span outside initialized storage"));}
            for index in e.bytes[off..off+n].chunks_exact(elem){let i=if elem==1{index[0]as usize}else{u16::from_le_bytes([index[0],index[1]])as usize};check(i)?}
            verify_bound(gl,ELEMENT,e.native)?;
            call!(gl,"glDrawElements",fn(u32,i32,u32,*const c_void)->();mode,count as i32,kind,off as *const c_void);
        }
        _=>return Err(fail("invalid draw shape")),
    }
    let err=call!(gl,"glGetError",fn()->u32;);
    if err!=0{r.pending_guest_errors.insert(err);return Ok(());}
    let count=if op==2088{w(p,2)}else{w(p,1)};
    if count>0 && r.objects.fb==0{r.dirty=true;}
    r.progress.draws+=1;r.progress.driver_draws+=1;Ok(())
}

#[cfg(test)]mod buffer_provenance_tests{
    use super::*;
    #[test]fn buffer_ranges_validate_only_fetched_bytes_not_interleaved_padding(){
        let mut a=GlBuffer{native:1,bytes:vec![0;129],known:vec![0;3]};
        a.set_known(59,8);a.set_known(71,8);
        assert!(a.has(59,8)&&a.has(71,8));assert!(!a.has(59,9));
        assert!(!a.has(usize::MAX,2));assert!(!a.has(129,1));assert!(a.has(129,0));
        let mut b=GlBuffers::default();b.names.insert(9,a);
        b.attrib=Some(Attr{buffer:9,off:59,size:8,stride:12});
        assert!(b.vertex(0).is_ok()&&b.vertex(1).is_ok());
        assert!(b.vertex(2).is_err()&&b.vertex(usize::MAX).is_err());
        b.names.remove(&9);assert!(b.vertex(0).is_err());
    }
}
