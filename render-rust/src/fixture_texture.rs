//! Bounded Linux-fixture 2D sampling and straight-alpha source-over.
//! No external graphics, texture I/O, mip levels, or stock EGL claims.
use crate::{fixture_gl::Image, fixture_triangle as tri, invalid};
use std::{collections::BTreeMap, io::Result, sync::Arc};

const MAX_SIDE: usize = 64;
const MAX_TEXTURES: usize = 4;
const TEXTURE_2D:u32=0x0de1;
pub(super) const MAX_PACKET:usize=44+MAX_SIDE*MAX_SIDE*4;
pub(super) const BLEND:u32=0x0be2;
pub(super) fn packet_size(op:u32,n:usize)->Option<usize>{
    (match op {
        2048=>n==12,
        2054|2101|2161=>n==16,
        2081|2156=>n==20,
        2059=>n==24,
        2124=>(18..=40).contains(&n),
        2153=>(48..=MAX_PACKET).contains(&n)&&n%4==0,
        _=>false,
    }).then_some(n)
}
impl Image {
    fn sample(&self,[u,v]:[f64;2])->[u8;4] {
        let index=|t:f64,n:usize|((t.clamp(0.0,1.0)*n as f64).floor() as usize).min(n-1);
        let i=4*(index(v,self.h)*self.w+index(u,self.w));
        self.pixels[i..i+4].try_into().unwrap()
    }
}
#[derive(Default)]
struct Texture { created:bool, sampling:u8, image:Option<Arc<Image>> }
#[derive(Default)]
pub(super) struct State {
    names:BTreeMap<u32,Texture>,
    retired:BTreeMap<u32,Texture>,
    next:u32,
    bound:Option<u32>,
    blend_enabled:bool,
    source_over:bool,
}
impl State {
    pub(super) fn bound_name(&self)->u32 {self.bound.unwrap_or(0)}
    pub(super) fn created(&self,id:u32)->bool {self.names.get(&id).is_some_and(|t|t.created)}
    pub(super) fn image(&self,id:u32)->Option<&Image> {
        self.names.get(&id).or_else(||self.retired.get(&id))?.image.as_deref()
    }
    pub(super) fn image_mut(&mut self,id:u32)->Option<&mut Image> {
        self.names.get_mut(&id).or_else(||self.retired.get_mut(&id))?.image.as_mut().map(Arc::make_mut)
    }
    pub(super) fn allocate_empty(&mut self,w:u32,h:u32)->Result<()> {
        self.texture()?.image=Some(Arc::new(Image::new(w,h)?)); Ok(())
    }
    pub(super) fn delete_with_attachment(&mut self,id:u32,retained:bool) {
        if let Some(t)=self.names.remove(&id) {if retained {self.retired.insert(id,t);}}
        if self.bound==Some(id){self.bound=None;}
    }
    pub(super) fn collect_retired(&mut self,keep:impl Fn(u32)->bool) {
        self.retired.retain(|&id,_|keep(id));
    }
    fn texture(&mut self)->Result<&mut Texture>{
        self.bound.and_then(|id|self.names.get_mut(&id)).ok_or_else(||invalid("fixture needs a bound 2D texture"))
    }
    pub(super) fn execute(&mut self,op:u32,p:&[u8])->Result<(Vec<u8>,bool)> {
        let arg=|i:usize|u32::from_le_bytes(p[4*i..4*i+4].try_into().unwrap());
        match op {
            2048 if arg(0)==0x84c0=>{}, // Only texture unit 0 exists in this fixture.
            2101 if arg(0)==1&&arg(1)==4&&self.names.len()+self.retired.len()<MAX_TEXTURES=>{
                self.next=self.next.checked_add(1).ok_or_else(||invalid("fixture texture handle exhausted"))?;
                self.names.insert(self.next,Texture::default());
                return Ok((self.next.to_le_bytes().to_vec(),false));
            }
            2054 if arg(0)==TEXTURE_2D=>{
                let name=arg(1);
                if name!=0&&!self.names.contains_key(&name){return Err(invalid("unknown fixture texture handle"));}
                if let Some(t)=self.names.get_mut(&name){t.created=true;}
                self.bound=(name!=0).then_some(name);
            }
            2081 if arg(0)==1&&arg(1)==4=>{
                let name=arg(2);
                if name!=0&&self.names.remove(&name).is_none(){return Err(invalid("unknown fixture texture deletion"));}
                if self.bound==Some(name){self.bound=None;}
            }
            2156 if arg(0)==TEXTURE_2D=>{
                let flag=match (arg(1),arg(2)) {
                    (0x2800,0x2600)=>1, // MAG / MIN NEAREST
                    (0x2801,0x2600)=>2,
                    (0x2802,0x812f)=>4, // S / T CLAMP_TO_EDGE
                    (0x2803,0x812f)=>8,
                    _=>return Err(invalid("fixture supports only nearest/clamp-to-edge sampling")),
                };
                self.texture()?.sampling|=flag;
            }
            2153 if arg(0)==TEXTURE_2D&&arg(1)==0&&arg(2)==0x1908
                &&arg(5)==0&&arg(6)==0x1908&&arg(7)==0x1401=>{
                let (w,h)=(arg(3) as usize,arg(4) as usize);
                if !(1..=MAX_SIDE).contains(&w)||!(1..=MAX_SIDE).contains(&h) {
                    return Err(invalid("fixture texture dimensions out of range"));
                }
                let expected=4*w*h;
                if arg(8) as usize!=expected||p.len()!=36+expected {
                    return Err(invalid("fixture texture RGBA byte count mismatch"));
                }
                self.texture()?.image=Some(Arc::new(Image {w,h,pixels:p[36..].to_vec()}));
                return Ok((Vec::new(),true));
            }
            2086|2090 if arg(0)==BLEND=>self.blend_enabled=op==2090,
            2059 if arg(0)==0x0302&&arg(1)==0x0303&&arg(2)==1&&arg(3)==0x0303=>self.source_over=true,
            _=>return Err(invalid("unsupported fixture texture operation, format, or limits")),
        }
        Ok((Vec::new(),false))
    }
    pub(super) fn draw(&self,positions:Vec<[i64;2]>,uv:Vec<[f32;2]>)->Result<Draw>{
        let image=self.bound.and_then(|id|self.names.get(&id)).filter(|t|t.sampling==15)
            .and_then(|t|t.image.clone()).ok_or_else(||invalid("fixture draw needs complete nearest-clamped RGBA texture"))?;
        if positions.len()!=uv.len()||!matches!(positions.len(),3|6){
            return Err(invalid("fixture texture draw requires aligned position and UV arrays"));
        }
        if self.blend_enabled&&!self.source_over{return Err(invalid("fixture blend mode must be source-over"));}
        Ok(Draw {positions,uv,image,blend:self.blend_enabled})
    }
}
pub(super) struct Draw {
    positions:Vec<[i64;2]>,
    uv:Vec<[f32;2]>,
    image:Arc<Image>,
    blend:bool,
}
fn source_over(src:[u8;4],dst:&[u8])->[u8;4]{
    let a=u32::from(src[3]); let inv=255-a;
    let mut out=[0;4];
    for i in 0..3 {out[i]=((u32::from(src[i])*a+u32::from(dst[i])*inv+127)/255) as u8;}
    out[3]=(a+(u32::from(dst[3])*inv+127)/255) as u8;
    out
}
impl Draw {
    pub(super) fn rasterize(&self,pixels:&mut[u8],w:usize,h:usize,scissor:Option<[i32;4]>)->usize {
        let mut coverage=0;
        for (position,uv) in self.positions.chunks_exact(3).zip(self.uv.chunks_exact(3)) {
            coverage+=tri::raster_triangle(position.try_into().unwrap(),w,h,scissor,|i,weight,area| {
                let interp=|axis:usize| {
                    (0..3).map(|vertex|weight[vertex] as f64*f64::from(uv[vertex][axis])).sum::<f64>()/area as f64
                };
                let src=self.image.sample([interp(0),interp(1)]);
                let dst=&mut pixels[i..i+4];
                let out=if self.blend {source_over(src,dst)} else {src};
                dst.copy_from_slice(&out);
            });
        }
        coverage
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn exact_straight_alpha_blend_respects_transparent_and_nonopaque_targets(){
        assert_eq!(source_over([200,80,40,0],&[1,2,3,100]),[1,2,3,100]);
        assert_eq!(source_over([50,100,150,255],&[9,8,7,6]),[50,100,150,255]);
        assert_eq!(source_over([200,80,40,128],&[10,20,30,100]),[105,50,35,178]);
    }
}

