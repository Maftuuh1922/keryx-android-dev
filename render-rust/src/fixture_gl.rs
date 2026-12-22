//! Linux-fixture CPU rendering behind selected, real Gfxstream packet shapes.
//! It is not device EGL, a GLES implementation, or a stock Android backend.
//! Config 0 is only the fixture's declared RGBA8 offscreen profile. It is not
//! advertised by the stock host configuration query, which remains unsupported.
//! Packet reference: https://github.com/google/gfxstream/tree/main/guest
use crate::{bootstrap, wire, invalid, fixture_triangle as tri, fixture_texture as tex};
use std::{collections::BTreeMap, io::{self, Result}};

#[path="fixture_config.rs"]
mod config;
#[path="fixture_fbo.rs"]
mod fbo;
pub use bootstrap::{OwnerId, PipeId};
const PROCESS: &[u8]=b"pipe:GLProcessPipe\0";
const RENDER: &[u8]=b"pipe:opengles\0";
const MAX_SIDE:usize=64;
const MAX_RESOURCES:usize=4;
const MAX_COMMANDS:usize=256;
const MAX_REPLY:usize=65536;
const RGBA:u32=0x1908;
const RGBA8:u32=0x8058;
const UNSIGNED_BYTE:u32=0x1401;
const COLOR_BUFFER_BIT:u32=0x4000;
const SCISSOR_TEST:u32=0x0c11;

#[derive(Clone,Copy,Debug,Default,Eq,PartialEq)]
pub struct Progress {
    pub clears:u32,
    pub flushes:u32,
    pub readbacks:u32,
    pub compiled_shaders:u32,
    pub linked_programs:u32,
    pub draws:u32,
    pub texture_uploads:u32,
    pub texture_upload_bytes:u32,
    pub textured_draws:u32,
    pub config_queries:u32,
    pub config_chosen:u32,
    pub config_no_match:u32,
    pub config_clears:u32,
    pub fbo_clears:u32,
    pub fbo_readbacks:u32,
    pub fbo_readback_bytes:u32,
    pub fbo_complete_checks:u32,
    pub fbo_incomplete_checks:u32,
    pub fbo_texture_allocations:u32,
    pub driver_clears:u32,
    pub driver_draws:u32,
    pub driver_readback_bytes:u32,
    // Last completed 2072 call only: 1 copy, 2 no-op, 3 actual GL error.
    pub copy_last_outcome:u8,
    pub copy_last_pixels:u64,
    pub copy_last_known_pixels:u64,
}

#[derive(Clone)]
pub(super) struct Image { pub(super) w:usize, pub(super) h:usize, pub(super) pixels:Vec<u8> }
impl Image {
    pub(super) fn new(w:u32,h:u32)->Result<Self> {
        let (w,h)=(w as usize,h as usize);
        if !(1..=MAX_SIDE).contains(&w)||!(1..=MAX_SIDE).contains(&h) {
            return Err(invalid("fixture surface dimensions out of range"));
        }
        Ok(Self {w,h,pixels:vec![0;4*w*h]})
    }
    fn shape(&self)->(usize,usize) {(self.w,self.h)}
    fn color_clear(&mut self,color:[u8;4],rect:Option<[i32;4]>)->bool {
        let [x,y,w,h]=rect.unwrap_or([0,0,self.w as i32,self.h as i32]);
        let (x,y,w,h)=(i64::from(x),i64::from(y),i64::from(w),i64::from(h));
        let left=x.clamp(0,self.w as i64) as usize;
        let right=(x+w).clamp(0,self.w as i64) as usize;
        let bottom=y.clamp(0,self.h as i64) as usize;
        let top=(y+h).clamp(0,self.h as i64) as usize;
        if left>=right||bottom>=top {return false;}
        // Storage and the protocol both count rows upward from bottom-left.
        for row in bottom..top {
            let base=row*self.w;
            for pixel in self.pixels[4*(base+left)..4*(base+right)].chunks_exact_mut(4) {
                pixel.copy_from_slice(&color);
            }
        }
        true
    }
    fn read(&self, x:u32,y:u32,w:u32,h:u32, declared:u32)->Result<Vec<u8>> {
        let (x,y,w,h)=(x as usize,y as usize,w as usize,h as usize);
        let end_x=x.checked_add(w).filter(|&end|w>0&&end<=self.w).ok_or_else(||invalid("fixture read x extent"))?;
        let end_y=y.checked_add(h).filter(|&end|h>0&&end<=self.h).ok_or_else(||invalid("fixture read y extent"))?;
        let size=w*h*4;
        if size!=declared as usize {return Err(invalid("fixture readback packed byte count mismatch"));}
        let mut out=Vec::with_capacity(size);
        for row in y..end_y {
            let base=row*self.w;
            out.extend_from_slice(&self.pixels[4*(base+x)..4*(base+end_x)]);
        }
        Ok(out)
    }
}
#[derive(Default)]
struct Context {
    color:[u8;4],
    scissor:bool,
    box_px:Option<[i32;4]>,
    pipeline:tri::Pipeline,
    fbo:fbo::State,
}
struct Surface { image:Image, attached:Option<u32>, dirty:bool }
struct ColorBuffer { image:Image, ready:bool }
#[derive(Default)]
struct Cpu {
    next:u32,
    selected:Option<u32>,
    contexts:BTreeMap<u32,Context>,
    surfaces:BTreeMap<u32,Surface>,
    buffers:BTreeMap<u32,ColorBuffer>,
    current:Option<[u32;3]>,
    progress:Progress,
}
fn word(p:&[u8],i:usize)->u32 {u32::from_le_bytes(p[4*i..4*i+4].try_into().unwrap())}
fn scalar(n:u32)->Vec<u8>{n.to_le_bytes().to_vec()}
impl Cpu {
    fn handle(&mut self)->Result<u32>{
        self.next=self.next.checked_add(1).ok_or_else(||invalid("fixture handle overflow"))?;
        Ok(self.next)
    }
    fn binding(&self)->Result<[u32;3]>{self.current.ok_or_else(||invalid("fixture has no bound context"))}
    fn state(&mut self)->Result<&mut Context>{
        let id=self.binding()?[0];
        self.contexts.get_mut(&id).ok_or_else(||invalid("missing fixture context"))
    }
    fn triangle(&mut self,op:u32,p:&[u8],textures:bool)->Result<Vec<u8>> {
        use tri::Effect;
        if op==2088 && self.state()?.fbo.bound()!=0 {
            let ctx=self.state()?;
            let Some(t)=ctx.fbo.render_attachment(&ctx.pipeline.texture) else{return Ok(Vec::new());};
            if ctx.pipeline.texture.bound_name()==t {
                // Read/write feedback is outside this deterministic profile.
                ctx.fbo.error(0x0502);
                return Ok(Vec::new());
            }
        }
        let (reply,effect)=self.state()?.pipeline.execute(op,p,textures)?;
        match effect {
            Effect::None=>{},
            Effect::Compile=>self.progress.compiled_shaders+=1,
            Effect::Link=>self.progress.linked_programs+=1,
            Effect::Upload(n)=>{
                self.progress.texture_uploads+=1;
                self.progress.texture_upload_bytes+=n as u32;
            }
            Effect::TexturedDraw(draw) if self.state()?.fbo.bound()!=0=>{
                let ctx=self.state()?;
                let texture=ctx.fbo.render_attachment(&ctx.pipeline.texture).unwrap();
                let img=ctx.pipeline.texture.image_mut(texture).unwrap();
                if draw.rasterize(&mut img.pixels,img.w,img.h,if ctx.scissor {ctx.box_px}else{None})>0 {
                    self.progress.draws+=1;
                    self.progress.textured_draws+=1;
                }
            }
            Effect::TexturedDraw(draw)=>{
                let [context,surface,_]=self.binding()?;
                let state=&self.contexts[&context];
                let target=self.surfaces.get_mut(&surface).ok_or_else(||invalid("missing fixture textured draw surface"))?;
                let img=&mut target.image;
                if draw.rasterize(&mut img.pixels,img.w,img.h,if state.scissor {state.box_px}else{None})>0 {
                    target.dirty=true;
                    self.progress.draws+=1;
                    self.progress.textured_draws+=1;
                }
            }
            Effect::Draw(draw)=>{
                let [context,surface,_]=self.binding()?;
                let state=&self.contexts[&context];
                let scissor=if state.scissor {state.box_px} else {None};
                let target=self.surfaces.get_mut(&surface).ok_or_else(||invalid("missing fixture triangle draw surface"))?;
                let img=&mut target.image;
                if draw.rasterize(&mut img.pixels,img.w,img.h,scissor)>0 {
                    target.dirty=true;
                    self.progress.draws+=1;
                }
            }
        }
        Ok(reply)
    }
    fn framebuffer(&mut self,op:u32,p:&[u8])->Result<Vec<u8>> {
        let [id,_,read]=self.binding()?;
        let ctx=self.contexts.get_mut(&id).ok_or_else(||invalid("missing fixture context"))?;
        if op==2140 {
            let n=word(p,6) as usize;
            let (w,h)=(word(p,2) as usize,word(p,3) as usize);
            if w>MAX_SIDE || h>MAX_SIDE || n!=4*w*h || word(p,4)!=RGBA || word(p,5)!=UNSIGNED_BYTE {
                return Err(invalid("bounded fixture ReadPixels requires exact RGBA8 dimensions and byte count"));
            }
            let bound=ctx.fbo.bound()!=0;
            let img=if bound {
                let Some(tex)=ctx.fbo.render_attachment(&ctx.pipeline.texture) else{return Ok(vec![0;n]);};
                ctx.pipeline.texture.image(tex).unwrap()
            }else {&self.surfaces[&read].image};
            let bytes=img.read(word(p,0),word(p,1),word(p,2),word(p,3),word(p,6))?;
            if bound {self.progress.fbo_readbacks+=1;self.progress.fbo_readback_bytes+=n as u32;}
            return Ok(bytes);
        }
        ctx.fbo.execute(op,p,&mut ctx.pipeline.texture,&mut self.progress)
    }
    fn execute(&mut self,op:u32,p:&[u8],configs:bool)->Result<Vec<u8>> {
        let at=|i|word(p,i);
        if configs && matches!(op,10004..=10006) {
            let (out,result)=config::query(op,p)?;
            self.progress.config_queries+=1;
            match result {
                config::Selection::Selected(index)=>{self.selected=Some(index);self.progress.config_chosen+=1;}
                config::Selection::NoMatch=>self.progress.config_no_match+=1,
                config::Selection::Unchanged=>{}
            }
            return Ok(out);
        }
        // An index guessed by the guest, a count-only result, or an index
        // obtained on a different pipe does not unlock resource allocation.
        if configs && matches!(op,10008|10010) && self.selected!=Some(at(0)) {
            return Ok(scalar(0));
        }
        match op {
            10008 if at(0)==0&&at(1)==0&&at(2)==2&&self.contexts.len()<MAX_RESOURCES=>{
                let id=self.handle()?;
                self.contexts.insert(id,Context::default());
                return Ok(scalar(id));
            }
            10010 if at(0)==0&&self.surfaces.len()<MAX_RESOURCES=>{
                let image=Image::new(at(1),at(2))?;
                let id=self.handle()?;
                self.surfaces.insert(id,Surface {image,attached:None,dirty:false});
                return Ok(scalar(id));
            }
            10012 if matches!(at(2),RGBA|RGBA8)&&self.buffers.len()<MAX_RESOURCES=>{
                let image=Image::new(at(0),at(1))?;
                let id=self.handle()?;
                self.buffers.insert(id,ColorBuffer {image,ready:false});
                return Ok(scalar(id));
            }
            10015=>{
                let (surface,id)=(at(0),at(1));
                let buffer=self.buffers.get(&id).ok_or_else(||invalid("unknown fixture color buffer"))?;
                if self.surfaces.iter().any(|(&other,s)|other!=surface&&s.attached==Some(id)) {
                    return Err(invalid("fixture color buffer already attached elsewhere"));
                }
                let target=self.surfaces.get_mut(&surface).ok_or_else(||invalid("unknown fixture surface"))?;
                if target.image.shape()!=buffer.image.shape(){return Err(invalid("fixture attachment shape mismatch"));}
                target.attached=Some(id);
            }
            10017=>{
                let [context,draw,read]=[at(0),at(1),at(2)];
                if [context,draw,read]==[0;3] {self.current=None;}
                else {
                    if !self.contexts.contains_key(&context)||!self.surfaces.contains_key(&draw)||!self.surfaces.contains_key(&read) {
                        return Err(invalid("fixture bind has stale resources"));
                    }
                    self.current=Some([context,draw,read]);
                }
                return Ok(scalar(1));
            }
            2064=>{
                let mut color=[0;4];
                for (i,slot) in color.iter_mut().enumerate(){
                    let value=f32::from_bits(at(i));
                    if !value.is_finite(){return Err(invalid("fixture clear color must be finite"));}
                    *slot=(255.0*value.clamp(0.0,1.0)).round() as u8;
                }
                self.state()?.color=color;
            }
            2086|2090 if at(0)==SCISSOR_TEST=>self.state()?.scissor=op==2090,
            2144=>{
                let r=[at(0) as i32,at(1) as i32,at(2) as i32,at(3) as i32];
                if r[2]<0||r[3]<0{return Err(invalid("negative fixture scissor extent"));}
                self.state()?.box_px=Some(r);
            }
            2063 if at(0)==COLOR_BUFFER_BIT && self.state()?.fbo.bound()!=0=>{
                let ctx=self.state()?;
                if let Some(texture)=ctx.fbo.render_attachment(&ctx.pipeline.texture) {
                    let target=ctx.pipeline.texture.image_mut(texture).unwrap();
                    if target.color_clear(ctx.color,if ctx.scissor {ctx.box_px}else{None}) {
                        self.progress.clears+=1;
                        self.progress.fbo_clears+=1;
                    }
                }
            }
            2063 if at(0)==COLOR_BUFFER_BIT=>{
                let [context,draw,_]=self.binding()?;
                let state=self.contexts.get(&context).ok_or_else(||invalid("missing fixture context"))?;
                let target=self.surfaces.get_mut(&draw).ok_or_else(||invalid("missing fixture draw surface"))?;
                if target.image.color_clear(state.color,if state.scissor {state.box_px} else {None}){
                    target.dirty=true;
                    self.progress.clears+=1;
                    if configs {self.progress.config_clears+=1;}
                }
            }
            10016=>{
                let draw=at(0);
                if self.binding()?[1]!=draw {return Err(invalid("flush requires the current draw surface"));}
                let target=self.surfaces.get_mut(&draw).ok_or_else(||invalid("missing fixture draw surface"))?;
                if !target.dirty {return Err(invalid("fixture flush has no new rendered pixels"));}
                let buffer=target.attached.and_then(|id|self.buffers.get_mut(&id)).ok_or_else(||invalid("fixture flush has no attached color buffer"))?;
                buffer.image.pixels.copy_from_slice(&target.image.pixels);
                buffer.ready=true;
                target.dirty=false;
                self.progress.flushes+=1;
                return Ok(scalar(0));
            }
            10023 if at(5)==RGBA&&at(6)==UNSIGNED_BYTE=>{
                let buffer=self.buffers.get(&at(0)).filter(|b|b.ready).ok_or_else(||invalid("fixture read needs genuinely flushed pixels"))?;
                let bytes=buffer.image.read(at(1),at(2),at(3),at(4),at(7))?;
                self.progress.readbacks+=1;
                return Ok(bytes);
            }
            10009=>{
                let id=at(0);
                if self.current.is_some_and(|bind|bind[0]==id)||self.contexts.remove(&id).is_none(){
                    return Err(invalid("unknown or still current fixture context"));
                }
            }
            10011=>{
                let id=at(0);
                if self.current.is_some_and(|bind|bind[1]==id||bind[2]==id)||self.surfaces.remove(&id).is_none(){
                    return Err(invalid("unknown or still bound fixture surface"));
                }
            }
            10014=>{
                let id=at(0);
                if self.surfaces.values().any(|s|s.attached==Some(id))||self.buffers.remove(&id).is_none(){
                    return Err(invalid("unknown or still attached fixture color buffer"));
                }
            }
            _=>return Err(invalid("unsupported fixture operation, enum, or resource count")),
        }
        Ok(Vec::new())
    }
}

#[derive(Clone,Copy)]
enum Stage { Name, Process, Flags(u8), Render }

struct Channel {
    owner:OwnerId,
    stage:Stage,
    buf:Box<[u8]>,
    triangle_packet:bool,
    used:usize,
    packet_len:usize,
    ops:usize,
    scope:Option<u64>,
    cpu:Cpu,
}

#[derive(Clone,Copy,PartialEq,Eq)]
enum Mode { Clear, Triangles, Textures, Configs, Fbos, HostDriver }
impl Mode { fn textures(self)->bool { matches!(self,Self::Textures|Self::Configs|Self::Fbos) } }

pub struct Session {
    host:Option<crate::host_draw::Lane>,
    mode:Mode,
    bootstrap:bootstrap::Session,
    channels:BTreeMap<PipeId,Channel>,
}
impl Default for Session {
    fn default()->Self {Self::new()}
}
impl Session {
    pub fn new()->Self{
        Self {host:None,mode:Mode::Clear,bootstrap:bootstrap::Session::with_mode(bootstrap::BootstrapMode::ControlDiagnostics),channels:BTreeMap::new()}
    }
    /// One active, isolated render pipe per session. Explicit system EGL/GLES
    /// driver; never substitutes the Rust fixture's pixels.
    pub fn with_host_driver()->Result<Self>{
        Ok(Self{mode:Mode::HostDriver,host:Some(crate::host_draw::Lane::new()?),..Self::new()})
    }
    pub fn with_triangles()->Self {
        Self {mode:Mode::Triangles,..Self::new()}
    }
    pub fn with_textures()->Self {
        Self {mode:Mode::Textures,..Self::new()}
    }
    /// Enumerate and select this fixture's offscreen profile. Not a stock EGL backend.
    pub fn with_configs()->Self {
        Self {mode:Mode::Configs,..Self::new()}
    }
    /// Texture-backed framebuffer operations on a selected fixture context only.
    pub fn with_fbos()->Self { Self {mode:Mode::Fbos,..Self::new()} }
    pub fn create_owner(&mut self)->Result<OwnerId>{self.bootstrap.create_owner().map_err(wire_fault)}
    pub fn open_pipe(&mut self,owner:OwnerId)->Result<PipeId>{
        let id=self.bootstrap.open_pipe(owner).map_err(wire_fault)?;
        let capacity=if self.mode.textures() {tex::MAX_PACKET}else{tri::MAX_PACKET};
        self.channels.insert(id,Channel {owner,stage:Stage::Name,buf:vec![0;capacity].into_boxed_slice(),triangle_packet:false,used:0,packet_len:0,ops:0,scope:None,cpu:Cpu::default()});
        Ok(id)
    }
    pub fn close_owner(&mut self,owner:OwnerId)->bool{
        if let Some(host)=&self.host {for (&id,c) in &self.channels {if c.owner==owner{host.close(id);}}}
        self.channels.retain(|_,p|p.owner!=owner);
        self.bootstrap.close_owner(owner)
    }
    pub fn close_pipe(&mut self,id:PipeId)->bool{
        if let Some(host)=&self.host {host.close(id);}
        self.channels.remove(&id);
        self.bootstrap.close_pipe(id)
    }
    pub fn bound_puid(&self,id:PipeId)->Option<u64>{self.bootstrap.bound_puid(id)}
    pub fn diagnostics(&self,id:PipeId)->Option<Progress>{self.channels.get(&id).map(|c|c.cpu.progress)}

    pub fn feed(&mut self,id:PipeId,bytes:&[u8])->Result<Vec<u8>>{
        let mut c=self.channels.remove(&id).ok_or_else(||invalid("fixture pipe is closed"))?;
        let result=self.consume(id,&mut c,bytes);
        if result.is_ok(){self.channels.insert(id,c);}
        else{if let Some(host)=&self.host {host.close(id);}self.bootstrap.close_pipe(id);}
        result
    }
    fn consume(&mut self,id:PipeId,c:&mut Channel,bytes:&[u8])->Result<Vec<u8>>{
        if bytes.len()>wire::MAX_INPUT_CHUNK{return Err(invalid("fixture input over budget"));}
        let mut result=Vec::new();
        for &b in bytes {
            let out=match c.stage {
                Stage::Name=>{
                    c.buf[c.used]=b;c.used+=1;
                    let prefix=&c.buf[..c.used];
                    if prefix==PROCESS {c.stage=Stage::Process;c.used=0;}
                    else if prefix==RENDER {c.stage=Stage::Flags(0);c.used=0;}
                    else if !PROCESS.starts_with(prefix)&&!RENDER.starts_with(prefix){return Err(invalid("unknown fixture service"));}
                    self.bootstrap.feed(id,&[b]).map_err(wire_fault)?
                }
                Stage::Process=>self.bootstrap.feed(id,&[b]).map_err(wire_fault)?,
                Stage::Flags(seen)=>{
                    let out=self.bootstrap.feed(id,&[b]).map_err(wire_fault)?;
                    c.stage=if seen==3 {Stage::Render} else {Stage::Flags(seen+1)};
                    out
                }
                Stage::Render=>{
                    if self.bootstrap.bound_puid(id)!=c.scope&&c.scope.is_some(){
                        return Err(invalid("fixture process lease is no longer live"));
                    }
                    c.buf[c.used]=b;c.used+=1;
                    if c.used==8 {
                        let op=word(&c.buf,0);
                        let n=word(&c.buf,1) as usize;
                        c.triangle_packet=false;
                        c.packet_len=match op {
                            _ if self.mode==Mode::Fbos && fbo::frame_size(op,n) => n,
                            10004 if self.mode==Mode::Configs=>12,
                            10005 if self.mode==Mode::Configs=>16,
                            10006 if self.mode==Mode::Configs && (24..=config::MAX_CHOOSE_FRAME).contains(&n) && n%4==0=>n,
                            10000=>8, 10033|10069|10015=>16,
                            10008|10010|10012|10017=>20,
                            10009|10011|10014|10016|2063|2086|2090=>12,
                            2064|2144=>24, 10023=>40,
                            _ if self.mode!=Mode::Clear=>{
                                c.triangle_packet=true;
                                let size=tri::packet_size(op,n,self.mode.textures());
                                let size=if self.mode.textures() {size.or_else(||tex::packet_size(op,n))}else{size};
                                size.ok_or_else(||invalid("unsupported fixture graphics opcode or length"))?
                            }
                            _=>return Err(invalid("unknown fixture opcode; no pixel upload or EGL support")),
                        };
                        if n!=c.packet_len||n>c.buf.len(){return Err(invalid("invalid fixture packet length"));}
                    }
                    if c.used<8||c.used!=c.packet_len {continue;}
                    if c.ops==MAX_COMMANDS{return Err(invalid("fixture opcode budget exhausted"));}
                    c.ops+=1;
                    let op=word(&c.buf,0);
                    let packet=&c.buf[..c.used];
                    let out=if matches!(op,10000|10033|10069) {
                        let out=self.bootstrap.feed(id,packet).map_err(wire_fault)?;
                        if op==10033 {c.scope=self.bootstrap.bound_puid(id);}
                        out
                    }else{
                        if c.scope.is_none(){return Err(invalid("fixture render resource requires a live process binding"));}
                        let textures=self.mode.textures();
                        if let Some(host)=&self.host {
                            let (out,progress)=host.command(id,op,&packet[8..])?;
                            c.cpu.progress=progress;
                            out
                        }else if self.mode==Mode::Fbos && fbo::frame_size(op,c.packet_len) {
                            c.cpu.framebuffer(op,&packet[8..])?
                        }else if c.triangle_packet||textures&&matches!(op,2086|2090)&&word(packet,2)==tex::BLEND {
                            c.cpu.triangle(op,&packet[8..],textures)?
                        }else {c.cpu.execute(op,&packet[8..],self.mode==Mode::Configs)?}
                    };
                    c.used=0;
                    out
                }
            };
            if result.len()+out.len()>MAX_REPLY{return Err(invalid("fixture reply budget exhausted"));}
            result.extend_from_slice(&out);
        }
        Ok(result)
    }
}
fn wire_fault(f:bootstrap::Fault)->io::Error{
    io::Error::new(io::ErrorKind::InvalidData,format!("fixture bootstrap: {f}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(op:u32,args:&[u32])->Vec<u8> {
        let mut v=op.to_le_bytes().to_vec();
        v.extend_from_slice(&((8+args.len()*4) as u32).to_le_bytes());
        for arg in args {v.extend_from_slice(&arg.to_le_bytes());}
        v
    }
    fn command(s:&mut Session, id:PipeId, op:u32, args:&[u32])->Vec<u8> {
        s.feed(id,&frame(op,args)).unwrap()
    }
    fn val(v:Vec<u8>)->u32 {u32::from_le_bytes(v.try_into().unwrap())}

    fn open(s:&mut Session)->(PipeId,PipeId) {
        let owner=s.create_owner().unwrap();
        let process=s.open_pipe(owner).unwrap();
        let mut answer=Vec::new();
        for &byte in b"pipe:GLProcessPipe\0\x64\0\0\0" {
            answer.extend(s.feed(process,&[byte]).unwrap());
        }
        assert_eq!(answer.len(),8);
        let render=s.open_pipe(owner).unwrap();
        for &byte in b"pipe:opengles\0\0\0\0\0" {
            assert_eq!(s.feed(render,&[byte]).unwrap(),[]);
        }
        assert_eq!(s.feed(render,&[frame(10033,&[])[..4].to_vec(),16u32.to_le_bytes().to_vec(),answer].concat()).unwrap(),[]);
        assert!(s.bound_puid(render).is_some());
        (process,render)
    }

    fn setup(s:&mut Session,pipe:PipeId)->[u32;3] {
        let context=val(command(s,pipe,10008,&[0,0,2]));
        let surface=val(command(s,pipe,10010,&[0,5,3]));
        let color=val(command(s,pipe,10012,&[5,3,0x1908]));
        assert_ne!(context,surface);
        assert_ne!(surface,color);
        assert_eq!(command(s,pipe,10015,&[surface,color]),[]);
        assert_eq!(val(command(s,pipe,10017,&[context,surface,surface])),1);
        [context,surface,color]
    }

    #[test]
    fn actual_cpu_pixels_follow_two_independent_lower_left_scenes() {
        for scene in 0..2 {
            let mut session=Session::new();
            let (process,render)=open(&mut session);
            let [context,surface,buffer]=setup(&mut session,render);
            let one=1f32.to_bits();
            let (bg,fg,rect)=if scene==0 {
                ([one,0,0,one],[0,one,0,one],[1,0,3,2])
            } else {([0,0,one,one],[one,one,one,one],[3,1,2,2])};
            let draw=[
                frame(2086,&[0x0c11]),frame(2064,&bg),frame(2063,&[0x4000]),
                frame(2090,&[0x0c11]),frame(2144,&rect),frame(2064,&fg),frame(2063,&[0x4000]),
                frame(10016,&[surface]),frame(10023,&[buffer,0,0,5,3,0x1908,0x1401,60]),
            ].concat();
            let mut reply=Vec::new();
            for part in draw.chunks(3) {reply.extend(session.feed(render,part).unwrap());}
            assert_eq!(&reply[..4], &[0;4]);
            assert_eq!(reply.len(),64);
            let expected:Vec<_>=(0..3).flat_map(|y|(0..5).flat_map(move|x|{
                if scene==0 {
                    if (1..4).contains(&x)&&y<2 {[0,255,0,255]} else {[255,0,0,255]}
                }else if x>=3&&y>=1 {[255,255,255,255]} else {[0,0,255,255]}
            })).collect();
            assert_eq!(&reply[4..],expected.as_slice());
            assert_eq!(session.diagnostics(render),Some(Progress {clears:2,flushes:1,readbacks:1,..Progress::default()}));
            assert_eq!(val(command(&mut session,render,10017,&[0;3])),1);
            for (op,id) in [(10009,context),(10011,surface),(10014,buffer)] {
                assert!(command(&mut session,render,op,&[id]).is_empty());
            }
            assert_eq!(session.diagnostics(render),Some(Progress {clears:2,flushes:1,readbacks:1,..Progress::default()}));
            assert!(session.close_pipe(process));
            assert!(session.feed(render,&frame(10008,&[0,0,2])).is_err());
        }
    }

    #[test]
    fn no_stale_readbacks_or_pixel_uploads_and_strict_byte_counts() {
        let mut session=Session::new();
        let (_,pipe)=open(&mut session);
        let [_,_,buffer]=setup(&mut session,pipe);
        assert!(session.feed(pipe,&frame(10023,&[buffer,0,0,5,3,RGBA,UNSIGNED_BYTE,60])).is_err());
        assert!(session.diagnostics(pipe).is_none());

        let (_,pipe)=open(&mut session);
        let [_,surface,buffer]=setup(&mut session,pipe);
        command(&mut session,pipe,2064,&[0,0,0,1f32.to_bits()]);
        command(&mut session,pipe,2063,&[COLOR_BUFFER_BIT]);
        command(&mut session,pipe,10016,&[surface]);
        assert!(session.feed(pipe,&frame(10023,&[buffer,0,0,5,3,RGBA,UNSIGNED_BYTE,64])).is_err());

        let (_,pipe)=open(&mut session);
        assert!(session.feed(pipe,&frame(10024,&[])).is_err());
        assert!(session.diagnostics(pipe).is_none());
    }
    fn raw(op:u32,body:&[u8])->Vec<u8>{
        let mut p=op.to_le_bytes().to_vec();
        p.extend_from_slice(&((8+body.len()) as u32).to_le_bytes());
        p.extend_from_slice(body); p
    }

    fn shader(s:&mut Session,id:PipeId,stage:u32,source:&[u8],compiled:bool)->u32{
        let shader=val(command(s,id,2074,&[stage]));
        let n=source.len() as u32;
        let body=[shader.to_le_bytes().as_slice(),&n.to_le_bytes(),source,&n.to_le_bytes()].concat();
        assert!(s.feed(id,&raw(2254,&body)).unwrap().is_empty());
        assert!(command(s,id,2068,&[shader]).is_empty());
        assert_eq!(val(command(s,id,2115,&[shader,0x8b81,4])),u32::from(compiled));
        shader
    }

    #[test]
    fn shader_and_vertices_determine_the_actual_8x6_guest_frame() {triangle_scenes(false);}
    #[test]
    #[cfg(target_os="linux")]
    #[ignore="requires actual host EGL/GLES; no CPU fallback"]
    fn guest_shader_and_vertices_render_via_system_driver() {triangle_scenes(true);}
    fn triangle_scenes(driver:bool) {
        for scene in 0..2 {
            let mut s=if driver{Session::with_host_driver().unwrap()}else{Session::with_triangles()};
            let (_,id)=open(&mut s);
            let ctx=val(command(&mut s,id,10008,&[0,0,2]));
            let surface=val(command(&mut s,id,10010,&[0,8,6]));
            let color=val(command(&mut s,id,10012,&[8,6,RGBA]));
            command(&mut s,id,10015,&[surface,color]);
            assert_eq!(val(command(&mut s,id,10017,&[ctx,surface,surface])),1);
            let frag=if scene==0 {
                b"precision mediump float; void main() {gl_FragColor=vec4(1.0,0.0,0.0,1.0);}\0"
            }else{
                b"precision mediump float; void main() {gl_FragColor=vec4(0.0,1.0,0.0,1.0);}\0"
            };
            let v=shader(&mut s,id,0x8b31,b"attribute vec2 a_pos; void main(){gl_Position=vec4(a_pos,0.0,1.0);}\0",true);
            let f=shader(&mut s,id,0x8b30,frag,true);
            let prog=val(command(&mut s,id,2073,&[]));
            command(&mut s,id,2049,&[prog,v]);
            command(&mut s,id,2049,&[prog,f]);
            let attr=[prog.to_le_bytes().as_slice(),&0u32.to_le_bytes(),&6u32.to_le_bytes(),b"a_pos\0"].concat();
            assert!(s.feed(id,&raw(2050,&attr)).unwrap().is_empty());
            command(&mut s,id,2137,&[prog]);
            assert_eq!(val(command(&mut s,id,2112,&[prog,0x8b82,4])),1);
            let lookup=[prog.to_le_bytes().as_slice(),&6u32.to_le_bytes(),b"a_pos\0"].concat();
            assert_eq!(val(s.feed(id,&raw(2105,&lookup)).unwrap()),0);
            command(&mut s,id,2178,&[prog]);
            command(&mut s,id,2189,&[0,0,8,6]);
            command(&mut s,id,2091,&[0]);
            let coords:[f32;6]=if scene==0 {[-0.75,-1.0,0.5,-1.0,-0.75,1.0]}
                else {[0.75,-1.0,0.75,1.0,-0.5,1.0]};
            let mut attr=Vec::new();
            for value in [0u32,2,0x1406]{attr.extend(value.to_le_bytes());}
            attr.push(0);
            attr.extend(0u32.to_le_bytes());
            attr.extend(24u32.to_le_bytes());
            for coord in coords {attr.extend(coord.to_le_bytes());}
            attr.extend(24u32.to_le_bytes());
            let packed=raw(2249,&attr);
            assert_eq!(packed.len(),57);
            for bytes in packed.chunks(2){assert!(s.feed(id,bytes).unwrap().is_empty());}
            let zero=0f32.to_bits(); let one=1f32.to_bits();
            command(&mut s,id,2064,&[zero,zero,if scene==0 {one}else{zero},one]);
            command(&mut s,id,2063,&[COLOR_BUFFER_BIT]);
            command(&mut s,id,2088,&[4,0,3]);
            assert_eq!(val(command(&mut s,id,10016,&[surface])),0);
            let bytes=command(&mut s,id,10023,&[color,0,0,8,6,RGBA,UNSIGNED_BYTE,192]);
            let expected:Vec<_>=(0..6).flat_map(|y|(0..8).flat_map(move|x|{
                let e=6*(2*x+1)+5*(2*y+1);
                if scene==0 {if x>=1&&e<72 {[255,0,0,255]}else{[0,0,255,255]}}
                else if x<7&&e>84 {[0,255,0,255]}else{[0,0,0,255]}
            })).collect();
            assert_eq!(bytes,expected);
            assert_eq!(s.diagnostics(id),Some(Progress{clears:1,flushes:1,readbacks:1,compiled_shaders:2,linked_programs:1,draws:1,driver_clears:driver as u32,driver_draws:driver as u32,driver_readback_bytes:if driver{192}else{0},..Progress::default()}));
            command(&mut s,id,2178,&[0]);
            command(&mut s,id,2078,&[prog]);
            command(&mut s,id,2080,&[v]);
            command(&mut s,id,2080,&[f]);
        }
    }

    #[test]
    fn unsupported_shader_fails_compile_and_link_and_default_rejects_triangles(){
        let mut s=Session::with_triangles();
        let (_,id)=open(&mut s);
        setup(&mut s,id);
        let v=shader(&mut s,id,0x8b31,b"attribute vec2 a_pos; void main(){gl_Position=vec4(a_pos,0.0,0.5);}\0",false);
        let f=shader(&mut s,id,0x8b30,b"precision mediump float; void main(){gl_FragColor=vec4(0.5,0.25,0.75,1.0);}\0",true);
        let prog=val(command(&mut s,id,2073,&[]));
        command(&mut s,id,2049,&[prog,v]);
        command(&mut s,id,2049,&[prog,f]);
        command(&mut s,id,2137,&[prog]);
        assert_eq!(val(command(&mut s,id,2112,&[prog,0x8b82,4])),0);
        assert_eq!(s.diagnostics(id).unwrap().compiled_shaders,1);
        assert_eq!(s.diagnostics(id).unwrap().linked_programs,0);
        assert!(s.feed(id,&frame(2178,&[prog])).is_err());

        let mut old=Session::new();
        let (_,id)=open(&mut old);
        setup(&mut old,id);
        assert!(old.feed(id,&frame(2074,&[0x8b31])).is_err());
    }

    const TEX_VS:&[u8]=b"attribute vec2 a_pos; attribute vec2 a_uv; varying vec2 v_uv; void main(){gl_Position=vec4(a_pos,0.0,1.0);v_uv=a_uv;}\0";
    const TEX_FS:&[u8]=b"precision mediump float; varying vec2 v_uv; uniform sampler2D u_tex; void main(){gl_FragColor=texture2D(u_tex,v_uv);}\0";
    const TEXELS:[u8;16]=[240,40,100,255,40,220,180,128,110,70,250,64,255,160,10,0];

    fn upload(w:u32,h:u32,data:&[u8])->Vec<u8>{
        let mut p=Vec::new();
        for arg in [0x0de1u32,0,RGBA,w,h,0,RGBA,UNSIGNED_BYTE,data.len() as u32]{p.extend(arg.to_le_bytes());}
        p.extend(data);
        raw(2153,&p)
    }
    fn attribute(index:u32,vertices:&[[f32;2]])->Vec<u8>{
        let mut p=Vec::new();
        for arg in [index,2,0x1406u32]{p.extend(arg.to_le_bytes());}
        p.push(0);
        p.extend(0u32.to_le_bytes());
        let bytes=(8*vertices.len()) as u32;
        p.extend(bytes.to_le_bytes());
        for v in vertices {for x in v {p.extend(x.to_le_bytes());}}
        p.extend(bytes.to_le_bytes());
        raw(2249,&p)
    }
    fn str_arg(prefix:&[u32],name:&[u8])->Vec<u8>{
        let mut p=Vec::new();
        for arg in prefix {p.extend(arg.to_le_bytes());}
        p.extend((name.len() as u32).to_le_bytes());
        p.extend(name);
        p
    }

    #[test]
    fn guest_texture_wire_composites_two_actual_frames_from_uv_and_alpha(){
        for (scene,mode) in [(0,0),(1,0),(0,1),(1,1),(0,2),(1,2)] {
            let (configured,fb)=(mode==1,mode==2);
            let mut s=if configured {Session::with_configs()}else if fb {Session::with_fbos()}else{Session::with_textures()};
            let (_,id)=open(&mut s);
            if configured {
                let r=command(&mut s,id,10006,&choose_words(&[(0x3033,1),(0x3040,0)],4,1));
                assert_eq!((word(&r,0),word(&r,1)),(0,1));
            }
            let ctx=val(command(&mut s,id,10008,&[0,0,2]));
            let surf=val(command(&mut s,id,10010,&[0,8,6]));
            let out=val(command(&mut s,id,10012,&[8,6,RGBA]));
            command(&mut s,id,10015,&[surf,out]);
            assert_eq!(val(command(&mut s,id,10017,&[ctx,surf,surf])),1);
            let (v,f)=(shader(&mut s,id,0x8b31,TEX_VS,true),shader(&mut s,id,0x8b30,TEX_FS,true));
            let prog=val(command(&mut s,id,2073,&[]));
            command(&mut s,id,2049,&[prog,v]);
            command(&mut s,id,2049,&[prog,f]);
            for (n,name) in [(0,b"a_pos\0".as_slice()),(1,b"a_uv\0".as_slice())]{
                s.feed(id,&raw(2050,&str_arg(&[prog,n],name))).unwrap();
            }
            command(&mut s,id,2137,&[prog]);
            assert_eq!(val(command(&mut s,id,2112,&[prog,0x8b82,4])),1);
            for (n,name) in [(0,b"a_pos\0".as_slice()),(1,b"a_uv\0".as_slice())]{
                assert_eq!(val(s.feed(id,&raw(2105,&str_arg(&[prog],name))).unwrap()),n);
            }
            assert_eq!(val(s.feed(id,&raw(2124,&str_arg(&[prog],b"u_tex\0"))).unwrap()),0);
            assert_eq!(val(s.feed(id,&raw(2124,&str_arg(&[prog],b"bogus\0"))).unwrap()),u32::MAX);
            command(&mut s,id,2178,&[prog]);
            command(&mut s,id,2161,&[0,0]);
            command(&mut s,id,2048,&[0x84c0]);
            let texture=val(command(&mut s,id,2101,&[1,4]));
            command(&mut s,id,2054,&[0x0de1,texture]);
            for (p,v) in [(0x2800,0x2600),(0x2801,0x2600),(0x2802,0x812f),(0x2803,0x812f)]{
                command(&mut s,id,2156,&[0x0de1,p,v]);
            }
            if fb {
                let framebuffer=val(command(&mut s,id,2099,&[1,4]));
                command(&mut s,id,2052,&[0x8d40,framebuffer]);
                assert_eq!(val(command(&mut s,id,2062,&[0x8d40])),0x8cd7);
                s.feed(id,&upload(2,2,&[])).unwrap();
                command(&mut s,id,2095,&[0x8d40,0x8ce0,0x0de1,texture,0]);
                assert_eq!(val(command(&mut s,id,2062,&[0x8d40])),0x8cd5);
                command(&mut s,id,2090,&[SCISSOR_TEST]);
                for (i,pixel) in TEXELS.chunks_exact(4).enumerate() {
                    let color:Vec<_>=pixel.iter().map(|n|(f32::from(*n)/255.).to_bits()).collect();
                    command(&mut s,id,2144,&[i as u32%2,i as u32/2,1,1]);
                    command(&mut s,id,2064,&color);
                    command(&mut s,id,2063,&[COLOR_BUFFER_BIT]);
                }
                assert_eq!(command(&mut s,id,2140,&[0,0,2,2,RGBA,UNSIGNED_BYTE,16]),TEXELS);
                command(&mut s,id,2086,&[SCISSOR_TEST]);
                command(&mut s,id,2052,&[0x8d40,0]);
                command(&mut s,id,2077,&[1,4,framebuffer]); // rendered texture outlives FBO
            }else{
                for bytes in upload(2,2,&TEXELS).chunks(3){assert!(s.feed(id,bytes).unwrap().is_empty());}
            }
            command(&mut s,id,2090,&[tex::BLEND]);
            command(&mut s,id,2059,&[0x0302,0x0303,1,0x0303]);
            let w=1f32.to_bits();
            let white=if scene==0 {0}else{w};
            command(&mut s,id,2064,&[white,white,w,w]);
            command(&mut s,id,2063,&[COLOR_BUFFER_BIT]);
            command(&mut s,id,2189,&[0,0,8,6]);
            command(&mut s,id,2091,&[0]);
            command(&mut s,id,2091,&[1]);
            let mut vertices=[[-1.,-1.],[1.,-1.],[1.,1.],[-1.,-1.],[1.,1.],[-1.,1.]];
            if scene==1{vertices.swap(1,2);vertices.swap(4,5);} // exercise opposite winding, with paired UVs
            let uv=vertices.map(|[x,y]|[if scene==0 {(x+1.)/2.}else{(1.-x)/2.},(y+1.)/2.]);
            for (i,a) in [(0,&vertices),(1,&uv)] {
                for bytes in attribute(i,a).chunks(5){assert!(s.feed(id,bytes).unwrap().is_empty());}
            }
            command(&mut s,id,2088,&[4,0,6]);
            assert_eq!(val(command(&mut s,id,10016,&[surf])),0);
            let rgba=command(&mut s,id,10023,&[out,0,0,8,6,RGBA,UNSIGNED_BYTE,192]);
            let table=if scene==0 {
                [[240,40,100,255],[20,110,217,255],[28,18,254,255],[0,0,255,255]]
            }else{
                [[240,40,100,255],[147,237,217,255],[219,209,254,255],[255,255,255,255]]
            };
            let expected:Vec<_>=(0..6).flat_map(|y|(0..8).flat_map(move|x|{
                let tx=usize::from((x>=4)^(scene==1));
                table[tx+2*usize::from(y>=3)]
            })).collect();
            assert_eq!(rgba,expected,"texture scene {scene}");
            assert_eq!(s.diagnostics(id),Some(Progress {clears:if fb {5}else{1},flushes:1,readbacks:1,compiled_shaders:2,
                linked_programs:1,draws:1,texture_uploads:(!fb) as u32,texture_upload_bytes:if fb {0}else{16},textured_draws:1,
                fbo_complete_checks:fb as u32,fbo_incomplete_checks:fb as u32,fbo_readbacks:fb as u32,
                fbo_clears:if fb {4}else{0},fbo_readback_bytes:if fb {16}else{0},fbo_texture_allocations:fb as u32,
                config_queries:configured as u32,config_chosen:configured as u32,config_clears:configured as u32,..Progress::default()}));
            command(&mut s,id,2054,&[0x0de1,0]);
            command(&mut s,id,2081,&[1,4,texture]);
            command(&mut s,id,2178,&[0]);
            assert!(s.feed(id,&frame(2054,&[0x0de1,texture])).is_err());
        }
    }

    #[test]
    fn malformed_texture_and_cross_varying_fail_closed_without_legacy_changes(){
        let mut s=Session::with_textures();
        let (_,id)=open(&mut s);
        setup(&mut s,id);
        let v=shader(&mut s,id,0x8b31,TEX_VS,true);
        let changed=b"precision mediump float; varying vec2 other_uv; uniform sampler2D u_tex; void main(){gl_FragColor=texture2D(u_tex,other_uv);}\0";
        let f=shader(&mut s,id,0x8b30,changed,true);
        let altered=b"precision mediump float; varying vec2 v_uv; uniform sampler2D u_tex; void main(){gl_FragColor=texture2D(u_tex,u_tex);}\0";
        shader(&mut s,id,0x8b30,altered,false);
        let p=val(command(&mut s,id,2073,&[]));
        command(&mut s,id,2049,&[p,v]);
        command(&mut s,id,2049,&[p,f]);
        command(&mut s,id,2137,&[p]);
        assert_eq!(val(command(&mut s,id,2112,&[p,0x8b82,4])),0);
        let t=val(command(&mut s,id,2101,&[1,4]));
        command(&mut s,id,2054,&[0x0de1,t]);
        assert!(s.feed(id,&upload(65,2,&TEXELS)).is_err());
        assert!(s.diagnostics(id).is_none());

        let (_,id)=open(&mut s);
        setup(&mut s,id);
        let t=val(command(&mut s,id,2101,&[1,4]));
        command(&mut s,id,2054,&[0x0de1,t]);
        assert!(s.feed(id,&upload(3,2,&TEXELS)).is_err());

        let mut legacy=Session::with_triangles();
        let (_,id)=open(&mut legacy);
        setup(&mut legacy,id);
        assert!(legacy.feed(id,&frame(2101,&[1,4])).is_err());
    }

    fn choose_words(pairs:&[(u32,u32)],out_bytes:u32,slots:u32)->Vec<u32> {
        let n=(2*pairs.len() as u32+1)*4;
        let mut a=vec![n];
        for &(k,v) in pairs {a.extend([k,v]);}
        a.extend([0x3038,n,out_bytes,slots]);
        a
    }

    #[test]
    fn config_table_filters_and_binds_real_offscreen_rgba_pixels() {
        let mut s=Session::with_configs();
        let (_,id)=open(&mut s);
        assert_eq!(val(command(&mut s,id,10008,&[0,0,2])),0,"no guessed row");
        let reply=command(&mut s,id,10004,&[4]);
        assert_eq!((word(&reply,0),word(&reply,1)),(18,1));
        let short=command(&mut s,id,10005,&[4,4]);
        assert_eq!(word(&short,1) as i32,-144);
        let table=command(&mut s,id,10005,&[148,148]);
        let columns:[u32;18]=[0x3020,0x3021,0x3022,0x3023,0x3024,0x3025,0x3026,
            0x3027,0x3028,0x302a,0x302b,0x302c,0x3031,0x3032,0x3033,0x303f,0x3040,0x3042];
        let row=[32,8,8,8,8,0,0,0x3051,1,64,4096,64,0,0,1,0x308e,0,0];
        assert_eq!(table.len(),152);
        for (i,attr) in columns.iter().enumerate() {
            assert_eq!(word(&table,i),*attr);
            assert_eq!(word(&table,i+18),row[i]);
        }
        assert_eq!((word(&table,36),word(&table,37)),(0,1));
        let basic=[(0x3033,1),(0x3040,0),(0x3024,8)];
        for attr in [(0x3025,1),(0x3026,1),(0x3032,1),(0x3020,64),(0x3028,2)] {
            let attrs=[basic.as_slice(),&[attr]].concat();
            assert_eq!(command(&mut s,id,10006,&choose_words(&attrs,4,1)),[0;8]);
        }
        for attrs in [vec![],vec![(0x3040,0)],vec![(0x3033,1)],vec![(0x3033,4),(0x3040,0)],
                      vec![(0x3033,1),(0x3040,4)]] {
            assert_eq!(command(&mut s,id,10006,&choose_words(&attrs,4,1)),[0;8]);
        }
        assert_eq!(val(command(&mut s,id,10006,&choose_words(&basic,0,0))),1);
        assert_eq!(val(command(&mut s,id,10010,&[0,5,3])),0,"count does not select row");
        let choice=command(&mut s,id,10006,&choose_words(&basic,4,1));
        assert_eq!((word(&choice,0),word(&choice,1)),(0,1));
        assert_eq!(val(command(&mut s,id,10010,&[1,5,3])),0,"ID is not row index");
        let [_,sur,color]=setup(&mut s,id);
        command(&mut s,id,2064,&[1f32.to_bits(),0,0,1f32.to_bits()]);
        command(&mut s,id,2063,&[COLOR_BUFFER_BIT]);
        assert_eq!(val(command(&mut s,id,10016,&[sur])),0);
        assert_eq!(command(&mut s,id,10023,&[color,0,0,5,3,RGBA,UNSIGNED_BYTE,60]),[255,0,0,255].repeat(15));
        let d=s.diagnostics(id).unwrap();
        assert_eq!((d.config_queries,d.config_chosen,d.config_no_match,d.config_clears),(15,1,10,1));
    }

    #[test]
    fn malformed_config_requests_fail_closed_and_legacy_does_not_advertise_configs() {
        let valid=choose_words(&[(0x3033,1),(0x3040,0)],4,1);
        let mut s=Session::with_configs();
        for (at,val) in [(0,0),(6,8),(7,8),(8,257),(5,0)] {
            let (_,id)=open(&mut s);
            let mut a=valid.clone();
            a[at]=val;
            assert!(s.feed(id,&frame(10006,&a)).is_err());
        }
        let (_,id)=open(&mut s);
        let unknown=choose_words(&[(0x1234567,0)],4,1);
        let r=command(&mut s,id,10006,&unknown);
        assert_eq!(word(&r,1) as i32,-0x3004);
        assert_eq!(val(command(&mut s,id,10008,&[0,0,2])),0);
        for mut s in [Session::new(),Session::with_triangles(),Session::with_textures()] {
            let (_,id)=open(&mut s);
            assert!(s.feed(id,&frame(10004,&[4])).is_err());
        }
    }
    #[test]
    fn config_frame_at_bound_is_consumed_and_over_bound_closes_only_that_pipe() {
        let mut s=Session::with_configs();
        let (_,id)=open(&mut s);
        let pairs=vec![(0x3024,8);32];
        let r=frame(10006,&choose_words(&pairs,4,1));
        assert_eq!(r.len(),config::MAX_CHOOSE_FRAME);
        let mut out=Vec::new();
        for byte in r.chunks(1) {out.extend(s.feed(id,byte).unwrap());}
        assert_eq!(word(&out,1) as i32,-0x3004,"duplicate attributes");
        let (_,other)=open(&mut s);
        let over=frame(10006,&choose_words(&vec![(0x3024,8);33],4,1));
        assert!(s.feed(other,&over[..8]).is_err());
        assert!(s.diagnostics(other).is_none());
        assert_eq!(word(&command(&mut s,id,10004,&[4]),1),1);
    }

    #[test]
    fn framebuffer_lifetime_readback_and_query_errors_are_context_local() {
        let mut s=Session::with_fbos();
        let (_,id)=open(&mut s);
        let [ctx,surf,_]=setup(&mut s,id);
        let names=command(&mut s,id,2099,&[2,8]);
        let (a,b)=(word(&names,0),word(&names,1));
        let t=val(command(&mut s,id,2101,&[1,4]));
        command(&mut s,id,2054,&[0x0de1,t]);
        command(&mut s,id,2052,&[0x8d40,a]);
        assert_eq!(val(command(&mut s,id,2111,&[0x8ca6,4])),a);
        command(&mut s,id,2095,&[0x8d40,0x8ce0,0x0de1,t,0]);
        assert_eq!(val(command(&mut s,id,2062,&[0x8d40])),0x8cd6); // image not allocated
        command(&mut s,id,2063,&[COLOR_BUFFER_BIT]);
        assert_eq!(val(command(&mut s,id,2108,&[])),0x0506);
        assert_eq!(val(command(&mut s,id,2108,&[])),0);
        let other=val(command(&mut s,id,10008,&[0,0,2]));
        command(&mut s,id,10017,&[other,surf,surf]);
        command(&mut s,id,2052,&[0x8d40,a]);
        assert_eq!(val(command(&mut s,id,2111,&[0x8ca6,4])),0);
        assert_eq!(val(command(&mut s,id,2108,&[])),0x0502);
        command(&mut s,id,10017,&[ctx,surf,surf]);
        assert_eq!(val(command(&mut s,id,2111,&[0x8ca6,4])),a);
        // Both attachments follow glTexImage2D redefinition.
        s.feed(id,&upload(2,2,&[])).unwrap();
        command(&mut s,id,2052,&[0x8d40,b]);
        command(&mut s,id,2095,&[0x8d40,0x8ce0,0x0de1,t,0]);
        s.feed(id,&upload(3,1,&[])).unwrap();
        command(&mut s,id,2064,&[0,1f32.to_bits(),0,1f32.to_bits()]);
        command(&mut s,id,2063,&[COLOR_BUFFER_BIT]);
        command(&mut s,id,2081,&[1,4,t]);
        assert_eq!(val(command(&mut s,id,2062,&[0x8d40])),0x8cd7); // current bound attachment detached
        assert_eq!(val(command(&mut s,id,2111,&[0x8069,4])),0);
        command(&mut s,id,2052,&[0x8d40,a]);
        assert_eq!(val(command(&mut s,id,2062,&[0x8d40])),0x8cd5); // different FBO retains storage
        assert_eq!(command(&mut s,id,2140,&[0,0,3,1,RGBA,UNSIGNED_BYTE,12]),[0,255,0,255].repeat(3));
        command(&mut s,id,2077,&[2,8,a,b]);
        assert_eq!(val(command(&mut s,id,2111,&[0x8ca6,4])),0);
        assert_eq!(val(command(&mut s,id,2108,&[])),0);
    }

    #[test]
    fn framebuffer_malformed_frames_close_and_old_modes_reject_fbo() {
        for mut old in [Session::new(),Session::with_triangles(),Session::with_textures(),Session::with_configs()] {
            let (_,id)=open(&mut old);
            assert!(old.feed(id,&frame(2099,&[1,4])).is_err());
        }
        for bad in [frame(2099,&[2,4]),frame(2077,&[2,8,1]),frame(2140,&[0,0,1,1,RGBA,UNSIGNED_BYTE,1000])] {
            let mut s=Session::with_fbos();
            let (_,id)=open(&mut s);
            setup(&mut s,id);
            assert!(s.feed(id,&bad).is_err());
        }
    }

    #[test]
    #[cfg(target_os="linux")]
    #[ignore="requires actual host EGL/GLES; no CPU fallback"]
    fn guest_driver_scissor_subrectangle_and_invalid_resource_isolation(){
        let mut s=Session::with_host_driver().unwrap();
        let (_,id)=open(&mut s);
        let [ctx,surf,buffer]=setup(&mut s,id);
        let (_,other)=open(&mut s);
        assert!(s.feed(other,&frame(10008,&[0,0,2])).is_err()); // only one active render pipe
        command(&mut s,id,2064,&[1f32.to_bits(),0,0,1f32.to_bits()]);
        command(&mut s,id,2063,&[COLOR_BUFFER_BIT]);
        command(&mut s,id,2090,&[SCISSOR_TEST]);
        command(&mut s,id,2144,&[1,0,2,1]);
        command(&mut s,id,2064,&[0,0,1f32.to_bits(),1f32.to_bits()]);
        command(&mut s,id,2063,&[COLOR_BUFFER_BIT]);
        assert_eq!(val(command(&mut s,id,10016,&[surf])),0);
        assert_eq!(command(&mut s,id,10023,&[buffer,0,0,3,1,RGBA,UNSIGNED_BYTE,12]),
                   [255,0,0,255,0,0,255,255,0,0,255,255]);
        let stats=s.diagnostics(id).unwrap();
        assert_eq!((stats.driver_clears,stats.driver_draws,stats.driver_readback_bytes),(2,0,60));
        assert_eq!(val(command(&mut s,id,10017,&[0,0,0])),1);
        for (op,handle) in [(10009,ctx),(10011,surf),(10014,buffer)]{command(&mut s,id,op,&[handle]);}
        assert!(s.feed(id,&frame(10023,&[buffer,0,0,1,1,RGBA,UNSIGNED_BYTE,4])).is_err());
        // The faulting pipe released its objects, a later client starts empty.
        let (_,fresh)=open(&mut s);
        setup(&mut s,fresh);
        assert_eq!(s.diagnostics(fresh),Some(Progress::default()));
    }

}
