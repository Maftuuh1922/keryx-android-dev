//! Deterministic, bounded CPU rasterization. Not an EGL/GLES implementation.
#![deny(unsafe_code)] // The sole allow is the opt-in system EGL ABI module.

pub mod host_egl;
mod host_draw;
mod host_context;
mod gl_objects;
mod color_registry;
mod shader_wire;

pub mod bootstrap;
pub mod fixture_gl;
mod fixture_triangle;
mod fixture_texture;
pub mod session;
pub mod service;
pub mod wire;

use std::io::{Error, ErrorKind, Result};

const MAX_PIXELS: usize = 1920 * 1080;
const MAX_COORD: i32 = 4096;
pub type Rgba = [u8; 4];

fn invalid(msg: &'static str) -> Error { Error::new(ErrorKind::InvalidInput, msg) }
fn dimensions(w: u32, h: u32) -> Result<usize> {
    if w == 0 || h == 0 || w > 1920 || h > 1080 { return Err(invalid("dimensions outside renderer limit")); }
    (w as usize).checked_mul(h as usize).filter(|&n| n <= MAX_PIXELS)
        .ok_or_else(|| invalid("surface pixel budget exceeded"))
}
fn filled<T: Clone>(n: usize, value: T) -> Result<Vec<T>> {
    let mut result = Vec::new();
    result.try_reserve_exact(n).map_err(|_| Error::new(ErrorKind::OutOfMemory, "surface allocation failed"))?;
    result.resize(n, value);
    Ok(result)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Vertex {
    pub x: i32, pub y: i32, pub depth: u16, pub rgba: Rgba, pub uv: [u16; 2],
}
impl Vertex {
    pub const fn new(x: i32, y: i32, depth: u16, rgba: Rgba, uv: [u16; 2]) -> Self {
        Self { x,y,depth,rgba,uv }
    }
}

pub struct Texture { width: usize, height: usize, pixels: Vec<Rgba> }
impl Texture {
    pub fn new(w: u32, h: u32, pixels: Vec<Rgba>) -> Result<Self> {
        if dimensions(w,h)? != pixels.len() { return Err(invalid("texture length mismatch")); }
        Ok(Self { width: w as usize, height: h as usize, pixels })
    }
    fn nearest(&self, uv: [u16; 2]) -> Rgba {
        let x = ((uv[0] as usize) * (self.width-1) + 32767) / 65535;
        let y = ((uv[1] as usize) * (self.height-1) + 32767) / 65535;
        self.pixels[y*self.width+x]
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct DrawStats { pub covered: usize, pub written: usize }

pub struct Surface {
    width: usize, height: usize, rgba: Vec<Rgba>, depth: Vec<u16>,
}

fn edge(a: Vertex, b: Vertex, px: i64, py: i64) -> i64 {
    // Twice-pixel sample coordinates; the vertex range prevents overflow even
    // before clipping. All edges share the same exact integer arithmetic.
    let dx = 2*(i64::from(b.x)-i64::from(a.x));
    let dy = 2*(i64::from(b.y)-i64::from(a.y));
    dx*(py-2*i64::from(a.y)) - dy*(px-2*i64::from(a.x))
}
fn included(w: i64, a: Vertex, b: Vertex) -> bool {
    w > 0 || (w == 0 && (b.y < a.y || (b.y == a.y && b.x > a.x)))
}
fn interpolate(a: [i64; 3], w: [i64; 3], area: i64) -> i64 {
    (a[0]*w[0]+a[1]*w[1]+a[2]*w[2]+area/2)/area
}
fn modulate(a: Rgba, b: Rgba) -> Rgba {
    std::array::from_fn(|i| ((u32::from(a[i])*u32::from(b[i])+127)/255) as u8)
}
fn over(src: Rgba, dst: Rgba) -> Rgba {
    let sa=u32::from(src[3]); let da=u32::from(dst[3]);
    let d=sa*255+da*(255-sa);
    if d==0 { return [0;4]; }
    let mut out=[0;4];
    for channel in 0..3 {
        let m=u32::from(src[channel])*sa*255+u32::from(dst[channel])*da*(255-sa);
        out[channel]=((m+d/2)/d) as u8;
    }
    out[3]=((d+127)/255) as u8;
    out
}

impl Surface {
    pub fn new(w: u32,h: u32) -> Result<Self> {
        let n=dimensions(w,h)?;
        Ok(Self{width:w as usize,height:h as usize,rgba:filled(n,[0;4])?,depth:filled(n,u16::MAX)?})
    }
    pub fn clear(&mut self,color:Rgba,depth:u16) { self.rgba.fill(color); self.depth.fill(depth); }
    pub fn pixels(&self)-> &[Rgba] { &self.rgba }
    pub fn triangle(&mut self,mut v:[Vertex;3],texture:Option<&Texture>)->Result<DrawStats> {
        if v.iter().any(|p| !(-MAX_COORD..=MAX_COORD).contains(&p.x)||!(-MAX_COORD..=MAX_COORD).contains(&p.y)) {
            return Err(invalid("vertex outside bounded coordinate range"));
        }
        let mut area=edge(v[0],v[1],i64::from(v[2].x)*2,i64::from(v[2].y)*2);
        if area == 0 {return Ok(DrawStats::default());}
        if area < 0 { v.swap(1,2); area = -area; }
        let bounds=|coord:fn(Vertex)->i32,limit:usize| {
            let a=v.iter().map(|p|coord(*p)).min().unwrap();
            let b=v.iter().map(|p|coord(*p)).max().unwrap();
            (a.max(0).min(limit as i32) as usize,b.max(0).min(limit as i32) as usize)
        };
        let (x0,x1)=bounds(|p|p.x,self.width); let (y0,y1)=bounds(|p|p.y,self.height);
        let mut stats=DrawStats::default();
        for y in y0..y1 {
            for x in x0..x1 {
                let px=2*x as i64+1; let py=2*y as i64+1;
                let w=[edge(v[1],v[2],px,py),edge(v[2],v[0],px,py),edge(v[0],v[1],px,py)];
                if !included(w[0],v[1],v[2]) || !included(w[1],v[2],v[0]) || !included(w[2],v[0],v[1]) {continue;}
                stats.covered+=1;
                let idx=y*self.width+x;
                let z=interpolate(v.map(|p|i64::from(p.depth)),w,area) as u16;
                if z>=self.depth[idx] {continue;}
                let mut src=std::array::from_fn(|i|interpolate(v.map(|p|i64::from(p.rgba[i])),w,area) as u8);
                if let Some(t)=texture {
                    let uv=std::array::from_fn(|i|interpolate(v.map(|p|i64::from(p.uv[i])),w,area) as u16);
                    src=modulate(src,t.nearest(uv));
                }
                if src[3]==0 { continue; }
                self.depth[idx]=z;
                self.rgba[idx]=over(src,self.rgba[idx]);
                stats.written+=1;
            }
        }
        Ok(stats)
    }
}

pub fn fixture(holdout:bool)->Result<Surface> {
    let mut s=session::Device::default();
    let context=s.create_context()?;
    let surface=s.create_surface(64,48)?;
    s.bind(context,surface)?;
    s.clear([12,18,28,255],u16::MAX)?;
    let t1=[
        Vertex::new(4,4,400,[if holdout{254}else{255},30,30,255],[0,0]),
        Vertex::new(56,4,400,[30,255,30,255],[0,0]),
        Vertex::new(4,44,400,[30,30,255,255],[0,0]),
    ];
    let _=s.triangle(t1,None)?;
    let tex=Texture::new(2,2,vec![[240,160,32,255],[32,192,240,255],[180,40,220,255],[240,240,240,255]])?;
    let t2=[
        Vertex::new(24,10,100,[255,255,255,192],[0,0]),
        Vertex::new(60,10,100,[255,255,255,192],[65535,0]),
        Vertex::new(60,42,100,[255,255,255,192],[65535,65535]),
    ];
    let _=s.triangle(t2,Some(&tex))?;
    let t3=t2.map(|mut p|{p.depth=300;p.rgba=[255,0,0,255];p});
    let stats=s.triangle(t3,None)?;
    if stats.covered==0 || stats.written!=0 {return Err(invalid("fixture depth rejection did not occur"));}
    s.destroy_context(context)?;
    s.take_surface(surface)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn v(x:i32,y:i32)->Vertex {Vertex::new(x,y,100,[255,0,0,255],[0,0])}
    #[test] fn bounded_invalid_geometry_no_mutation(){
        assert!(Surface::new(0,10).is_err());
        assert!(Surface::new(u32::MAX,10).is_err());
        assert!(Texture::new(2,2,vec![[0;4]]).is_err());
        let mut s=Surface::new(8,8).unwrap();
        let before=s.pixels().to_vec();
        assert!(s.triangle([v(i32::MAX,0),v(8,0),v(0,8)],None).is_err());
        assert_eq!(s.pixels(),before);
    }
    #[test] fn shared_edge_has_no_overdraw_or_hole(){
        let mut s=Surface::new(8,8).unwrap();
        let a=s.triangle([v(0,0),v(8,0),v(0,8)],None).unwrap();
        let b=s.triangle([v(8,0),v(8,8),v(0,8)],None).unwrap();
        assert_eq!(a.covered+b.covered,64);
        assert_eq!(a.written+b.written,64);
        assert!(s.pixels().iter().all(|p|*p==[255,0,0,255]));
    }
    #[test] fn both_windings_match_and_offscreen_clips(){
        let a=[v(-2,-2),v(7,0),v(0,7)];
        let mut p=Surface::new(8,8).unwrap(); let mut q=Surface::new(8,8).unwrap();
        assert_eq!(p.triangle(a,None).unwrap(),q.triangle([a[1],a[0],a[2]],None).unwrap());
        assert_eq!(p.pixels(),q.pixels());
        assert_eq!(q.triangle([v(-2,-2);3],None).unwrap(),DrawStats::default());
    }
    #[test] fn real_blending_and_depth(){
        assert_eq!(over([255,0,0,128],[0,0,255,255]),[128,0,127,255]);
        assert_eq!(over([255,0,0,128],[0,0,0,0]),[255,0,0,128]);
        let mut s=Surface::new(8,8).unwrap();
        let t=[v(0,0),v(8,0),v(0,8)];
        let first=s.triangle(t,None).unwrap();
        let t=t.map(|mut p|{p.depth=101;p.rgba=[0,255,0,255];p});
        assert_eq!(s.triangle(t,None).unwrap().written,0);
        assert!(first.written>0);
    }
    #[test] fn fixture_has_real_variation_and_holdout(){
        let f=fixture(false).unwrap();let h=fixture(true).unwrap();
        assert_eq!(f.pixels().len(),64*48);
        assert_eq!(f.pixels()[0],[12,18,28,255]);
        assert_ne!(f.pixels(),h.pixels());
        assert!(f.pixels().iter().all(|p|p[3]==255));
    }
}
