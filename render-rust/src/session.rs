//! Offscreen render-resource and current-context management, independent of EGL wire transport.
use super::{dimensions, invalid, Rgba, Surface, Texture, Vertex, DrawStats};
use std::{collections::BTreeMap, io::Result};

const MAX_CONTEXTS: usize=8;
const MAX_SURFACES: usize=8;
const SESSION_PIXELS: usize=4*1024*1024;
pub type Handle=u32;

#[derive(Clone, Copy)]
struct Binding {
    draw: Handle,
    read: Handle,
}

#[derive(Default)]
pub struct Device {
    next: Handle,
    pixels: usize,
    surfaces: BTreeMap<Handle,Surface>,
    contexts: BTreeMap<Handle,Option<Binding>>,
    current: Option<Handle>,
}
impl Device {
    fn handle(&mut self)->Result<Handle> {
        let h=self.next.checked_add(1).ok_or_else(||invalid("renderer handle space exhausted"))?;
        self.next=h;
        Ok(h)
    }
    pub fn create_surface(&mut self,w:u32,h:u32)->Result<Handle>{
        let n=dimensions(w,h)?;
        if self.surfaces.len()>=MAX_SURFACES || self.pixels.checked_add(n).map_or(true,|v|v>SESSION_PIXELS) {
            return Err(invalid("renderer surface budget exhausted"));
        }
        let s=Surface::new(w,h)?;
        let id=self.handle()?;
        self.surfaces.insert(id,s);
        self.pixels+=n;
        Ok(id)
    }
    pub fn create_context(&mut self)->Result<Handle>{
        if self.contexts.len()>=MAX_CONTEXTS{return Err(invalid("renderer context budget exhausted"));}
        let id=self.handle()?;
        self.contexts.insert(id,None);
        Ok(id)
    }
    pub fn bind(&mut self,context:Handle,surface:Handle)->Result<()> {
        self.bind_surfaces(context,surface,surface)
    }

    /// Real offscreen draw/read binding for this CPU device only. This is
    /// not exposed to the stock EGL protocol and does not imply EGL support.
    pub fn bind_surfaces(&mut self,context:Handle,draw:Handle,read:Handle)->Result<()> {
        if !self.contexts.contains_key(&context) ||
            !self.surfaces.contains_key(&draw) || !self.surfaces.contains_key(&read)
        {
            return Err(invalid("unknown offscreen context or draw/read resource"));
        }
        // Validate all three handles before mutating previously current state.
        self.contexts.insert(context,Some(Binding {draw,read}));
        self.current=Some(context);
        Ok(())
    }

    /// Detach both offscreen targets, permitting reclamation of resources
    /// that have no other associations. Do not destroy the context itself.
    pub fn unbind_context(&mut self,context:Handle)->Result<()> {
        let binding=self.contexts.get_mut(&context).ok_or_else(||invalid("unknown render context"))?;
        *binding=None;
        if self.current==Some(context) {self.current=None;}
        Ok(())
    }
    pub fn release_current(&mut self){self.current=None;}
    pub fn destroy_context(&mut self,context:Handle)->Result<()> {
        if self.contexts.remove(&context).is_none(){return Err(invalid("unknown render context"));}
        if self.current==Some(context){self.current=None;}
        Ok(())
    }
    pub fn destroy_surface(&mut self,surface:Handle)->Result<()>{
        self.take_surface(surface).map(|_|())
    }
    pub(crate) fn take_surface(&mut self,surface:Handle)->Result<Surface>{
        if self.contexts.values().any(|v|v.is_some_and(|targets|targets.draw==surface || targets.read==surface)){return Err(invalid("render surface still bound"));}
        let old=self.surfaces.remove(&surface).ok_or_else(||invalid("unknown render surface"))?;
        self.pixels-=old.pixels().len();
        Ok(old)
    }
    fn current_binding(&self)->Result<Binding> {
        let context=self.current.ok_or_else(||invalid("no current render context"))?;
        self.contexts.get(&context).copied().flatten().ok_or_else(||invalid("context has no active target binding"))
    }

    fn current_surface(&mut self)->Result<&mut Surface> {
        let draw=self.current_binding()?.draw;
        self.surfaces.get_mut(&draw).ok_or_else(||invalid("unknown draw surface"))
    }
    pub fn clear(&mut self,color:Rgba,depth:u16)->Result<()>{
        self.current_surface()?.clear(color,depth); Ok(())
    }
    pub fn triangle(&mut self,v:[Vertex;3],texture:Option<&Texture>)->Result<DrawStats>{
        self.current_surface()?.triangle(v,texture)
    }
    pub fn read_pixels(&mut self,x:u32,y:u32,w:u32,h:u32,out:&mut [Rgba])->Result<()> {
        let read=self.current_binding()?.read;
        let s=self.surfaces.get(&read).ok_or_else(||invalid("unknown read surface"))?;
        let n=dimensions(w,h)?;
        let (x,y,w,h)=(x as usize,y as usize,w as usize,h as usize);
        if out.len()!=n || x.checked_add(w).map_or(true,|v|v>s.width) ||
            y.checked_add(h).map_or(true,|v|v>s.height) {return Err(invalid("readback extent or length outside read surface"));}
        for row in 0..h{
            let start=(y+row)*s.width+x;
            out[row*w..(row+1)*w].copy_from_slice(&s.rgba[start..start+w]);
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test] fn two_contexts_bind_read_and_preserve_pixels(){
        let mut d=Device::default();
        assert!(d.clear([1,2,3,4],65535).is_err());
        let a=d.create_context().unwrap(); let b=d.create_context().unwrap();
        let x=d.create_surface(8,8).unwrap(); let y=d.create_surface(8,8).unwrap();
        d.bind(a,x).unwrap();d.clear([10,20,30,255],65535).unwrap();
        d.bind(b,y).unwrap();d.clear([9,8,7,255],65535).unwrap();
        let mut out=[[0;4];6];
        d.read_pixels(2,3,2,3,&mut out).unwrap();
        assert_eq!(out,[[9,8,7,255];6]);
        assert!(d.bind(a,99).is_err());
        d.read_pixels(2,3,2,3,&mut out).unwrap();assert_eq!(out,[[9,8,7,255];6]);
        d.bind(a,x).unwrap();
        d.read_pixels(2,3,2,3,&mut out).unwrap();assert_eq!(out,[[10,20,30,255];6]);
        assert!(d.read_pixels(7,7,2,3,&mut out).is_err());
        assert_eq!(out,[[10,20,30,255];6]);
    }
    #[test] fn split_targets_read_existing_pixels_without_mutating_draw_target() {
        let mut d=Device::default();
        let context=d.create_context().unwrap();
        let draw=d.create_surface(8,8).unwrap();
        let read=d.create_surface(4,4).unwrap();
        d.bind(context,read).unwrap();
        d.clear([14,45,225,255],65535).unwrap();
        d.bind_surfaces(context,draw,read).unwrap();
        d.clear([0,0,0,255],65535).unwrap();
        let make=|x,y|Vertex::new(x,y,100,[249,11,7,255],[0,0]);
        assert!(d.triangle([make(0,0),make(8,0),make(0,8)],None).unwrap().written>0);
        assert!(d.bind_surfaces(context,draw,999).is_err());
        let mut pixel=[[0;4];1];
        d.read_pixels(0,0,1,1,&mut pixel).unwrap();
        assert_eq!(pixel,[[14,45,225,255]]);
        assert!(d.read_pixels(7,0,1,1,&mut pixel).is_err());
        assert!(d.destroy_surface(read).is_err()); // read association is live
        d.bind(context,draw).unwrap();
        d.read_pixels(0,0,1,1,&mut pixel).unwrap();
        assert_eq!(pixel,[[249,11,7,255]]);
        d.destroy_surface(read).unwrap();
        d.unbind_context(context).unwrap();
        assert!(d.clear([0;4],0).is_err());
        d.destroy_surface(draw).unwrap();
        assert_eq!(d.pixels,0);
    }
    #[test] fn lifetime_and_budget(){
        let mut d=Device::default();
        let c=d.create_context().unwrap();
        let s=d.create_surface(4,4).unwrap();
        d.bind(c,s).unwrap();
        assert!(d.destroy_surface(s).is_err());
        d.destroy_context(c).unwrap();
        d.destroy_surface(s).unwrap();
        assert!(d.bind(c,s).is_err());
        assert_eq!(d.pixels,0);
        for _ in 0..MAX_SURFACES{d.create_surface(1,1).unwrap();}
        assert!(d.create_surface(1,1).is_err());
    }
    #[test] fn real_draw_through_context(){
        let mut d=Device::default();let c=d.create_context().unwrap();let s=d.create_surface(8,8).unwrap();
        d.bind(c,s).unwrap();d.clear([0,0,0,255],65535).unwrap();
        let v=|x,y|Vertex::new(x,y,100,[255,0,0,255],[0,0]);
        assert!(d.triangle([v(0,0),v(8,0),v(0,8)],None).unwrap().written>0);
        let mut out=[[0;4];1];
        d.read_pixels(0,0,1,1,&mut out).unwrap();assert_eq!(out,[[255,0,0,255]]);
        d.release_current();assert!(d.read_pixels(0,0,1,1,&mut out).is_err());
    }
}
