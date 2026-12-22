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
    // Up to 64 initialized texels starting at (x,y), including edges;
    // coordinates outside the read framebuffer have no known value. Mask
    // tail padding even if storage was originally marked wholly initialized.
    fn row_bits(&self,x:i64,y:i64)->u64{
        if y<0||y>=i64::from(self.dim.1)||x<=-64||x>=i64::from(self.dim.0){return 0;}
        if x<0{return self.row_bits(0,y)<<(-x as u32);}
        let x=x as usize;let col=x/64;let shift=x%64;
        let base=y as usize*self.stride;let mut bits=self.rows[base+col]>>shift;
        if shift!=0 && col+1<self.stride{bits|=self.rows[base+col+1]<<(64-shift);}
        let available=(self.dim.0 as usize-x).min(64);
        bits&(u64::MAX>>(64-available))
    }
    // Snapshot only the small observed-coverage bitset, never the GPU pixels.
    // Caller validated that w*h fits the already allocated destination level.
    pub(crate) fn copied_rect(&self,x:i32,y:i32,w:u32,h:u32)->Self{
        let mut copy=Self::default();copy.alloc((w,h),false);
        for row in 0..h as usize{for col in 0..copy.stride{
            copy.rows[row*copy.stride+col]=self.row_bits(i64::from(x)+(64*col)as i64,i64::from(y)+row as i64);
        }}
        copy
    }
    pub(crate) fn replace_rect(&mut self,x:u32,y:u32,src:&Self)->u64{
        let(w,h)=src.dim;
        debug_assert!(w>0&&h>0&&contains_rect(Some(self.dim),x,y,w,h));
        let mut known=0;let end=x+w;
        for row in 0..h{for t in x/64..=(end-1)/64{
            let mask=Self::tile_mask(x,end,t);
            let bits=src.row_bits(i64::from(64*t)-i64::from(x),i64::from(row))&mask;
            let slot=&mut self.rows[(y+row)as usize*self.stride+t as usize];
            *slot=(*slot&!mask)|bits;known+=u64::from(bits.count_ones());
        }}
        known
    }
    pub(crate) fn invalidate(&mut self){self.rows.fill(0);}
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

#[cfg(test)]mod copied_coverage_test{
    use super::*;
    #[test]fn copy2072_bitmap_matches_scalar_at_word_edges_and_source_clipping(){
        let mut src=Coverage::default();src.alloc((131,4),false);
        for y in 0..4{for x in 0..131{if (x*7+y*11)%13<5{src.cover(x,y,1,1);}}}
        // Nonzero/negative origin, unaligned row and result, out-of-bounds
        // edges, displaced known/unknown overwrites, and an i32 edge origin.
        for &(sx,sy,dx,dy,w,h) in &[(-3,-1,5,1,125,4),(1,0,63,0,65,3),(127,2,1,1,100,3),
            (-70,0,12,0,128,1),(2,-6,1,0,130,4),(i32::MAX,1,64,1,64,1)]{
            let snap=src.copied_rect(sx,sy,w,h);
            let mut dst=Coverage::default();dst.alloc((141,5),true);
            let known=dst.replace_rect(dx,dy,&snap);let mut count=0;
            for y in 0..5{for x in 0..141{
                let inside=x>=dx&&y>=dy&&x<dx+w&&y<dy+h;
                let (px,py)=(i64::from(sx)+i64::from(x)-i64::from(dx),i64::from(sy)+i64::from(y)-i64::from(dy));
                let defined=(0..131).contains(&px)&&(0..4).contains(&py)&&(px*7+py*11)%13<5;
                count+=u64::from(inside&&defined);
                assert_eq!(dst.ready(x,y,1,1),!inside||defined);
            }}
            assert_eq!(known,count);
        }
    }
}
