// Shared only within this VM's trusted renderer workers. This is initialization
// provenance, not a copy of GPU pixels; all bytes come from actual Mesa storage.
pub(crate) type Storage=std::sync::Arc<std::sync::Mutex<Coverage>>;
pub(crate) type Dim=(u32,u32);
// NULL allocation does not initialize GL pixels. Keep provenance per texel:
// no readback of uninitialized storage, including retained/deleted attachments.
#[derive(Clone,Default)]pub(crate) struct Coverage{pub(crate) dim:Dim,stride:usize,rows:Vec<u64>}
impl Coverage{
    pub(crate) fn alloc(&mut self,dim:Dim,known:bool){
        debug_assert!(crate::color_registry::surface_size(dim.0,dim.1));
        self.dim=dim;self.stride=dim.0.div_ceil(64) as usize;
        self.rows=vec![if known{u64::MAX}else{0};self.stride*dim.1 as usize];
    }
    fn tile_mask(x:u32,end:u32,t:u32)->u64{
        let l=x.saturating_sub(64*t);let r=(end-64*t).min(64);
        (u64::MAX<<l)&(u64::MAX>>(64-r))
    }
    pub(crate) fn cover(&mut self,x:u32,y:u32,w:u32,h:u32){
        if w==0||h==0||!contains_rect(Some(self.dim),x,y,w,h){return;}
        for row in y..y+h{for t in x/64..=(x+w-1)/64{
            self.rows[row as usize*self.stride+t as usize]|=Self::tile_mask(x,x+w,t);
        }}
    }
    pub(crate) fn ready(&self,x:u32,y:u32,w:u32,h:u32)->bool{
        if !contains_rect(Some(self.dim),x,y,w,h)||w==0||h==0{return false;}
        (y..y+h).all(|row|(x/64..=(x+w-1)/64).all(|t|{
            let m=Self::tile_mask(x,x+w,t);self.rows[row as usize*self.stride+t as usize]&m==m}))
    }
    pub(crate) fn clear_box(&mut self,b:Option<[i32;4]>){
        let (w,h)=(self.dim.0 as i64,self.dim.1 as i64);
        let [x,y,cw,ch]=b.map(|a|a.map(i64::from)).unwrap_or([0,0,w,h]);
        let (l,b,r,t)=(x.clamp(0,w),y.clamp(0,h),(x+cw).clamp(0,w),(y+ch).clamp(0,h));
        if r>l&&t>b{self.cover(l as u32,b as u32,(r-l) as u32,(t-b) as u32);}
    }
}
pub(crate) fn contains_rect(dim:Option<Dim>,x:u32,y:u32,w:u32,h:u32)->bool{
    dim.is_some_and(|(tw,th)|x.checked_add(w).is_some_and(|v|v<=tw)&&y.checked_add(h).is_some_and(|v|v<=th))
}

#[derive(Clone)]
pub(crate) struct SharedImage {
    // Opaque EGL handles (not host pixel pointers). Created only on the keeper
    // worker; never serializable, guest-visible, or derived from the wire.
    pub(crate) egl:usize,pub(crate) display:usize,pub(crate) coverage:Storage,
    pub(crate) width:u32,pub(crate) height:u32,
}
