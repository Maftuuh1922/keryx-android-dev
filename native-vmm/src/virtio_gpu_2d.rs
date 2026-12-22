//! Bounded VirtIO GPU 1.2 2D resources, guest DMA reads and one memory-only scanout.
//! OASIS VirtIO 1.2 §§5.7.6–5.7.7; little-endian virtio_gpu control structures.
//! No PCI, queue transport, real host GPU, filesystem, networking, or 3D API here.
use std::{collections::BTreeMap, io};

pub const PCI_DEVICE_ID: u16 = 0x1050;
pub const NUM_SCANOUTS: u32 = 1;
pub const DEFAULT_WIDTH: u32 = 640;
pub const DEFAULT_HEIGHT: u32 = 480;
pub const MAX_DIM_WIDTH: u32 = 1920;
pub const MAX_DIM_HEIGHT: u32 = 1080;
pub const HEADER_BYTES: usize = 24;
pub const DISPLAY_INFO_BYTES: usize = HEADER_BYTES+16*24;
pub const MAX_BACKING_ENTRIES: usize = 2048;
pub const MAX_COMMAND_BYTES: usize = HEADER_BYTES+8+16*MAX_BACKING_ENTRIES;

pub const GET_DISPLAY_INFO: u32 = 0x0100;
pub const RESOURCE_CREATE_2D: u32 = 0x0101;
pub const RESOURCE_UNREF: u32 = 0x0102;
pub const SET_SCANOUT: u32 = 0x0103;
pub const RESOURCE_FLUSH: u32 = 0x0104;
pub const TRANSFER_TO_HOST_2D: u32 = 0x0105;
pub const ATTACH_BACKING: u32 = 0x0106;
pub const DETACH_BACKING: u32 = 0x0107;
pub const OK_NODATA: u32 = 0x1100;
pub const OK_DISPLAY_INFO: u32 = 0x1101;
pub const ERR_UNSPEC: u32 = 0x1200;
pub const ERR_OUT_OF_MEMORY: u32 = 0x1201;
pub const ERR_INVALID_SCANOUT: u32 = 0x1202;
pub const ERR_INVALID_RESOURCE: u32 = 0x1203;
pub const ERR_INVALID_CONTEXT: u32 = 0x1204;
pub const ERR_INVALID_PARAMETER: u32 = 0x1205;
pub const FLAG_FENCE: u32 = 1;

const BPP: usize = 4;
const MAX_RESOURCES: usize = 16;
const MAX_RESOURCE_BYTES: usize = 64*1024*1024;
const MAX_BACKING_BYTES: usize = 32*1024*1024;

/// An adapter for already registered guest RAM. There are no guest DMA writes.
pub trait GuestMemory {
    fn size(&self)->usize;
    fn read(&self,address:usize,output:&mut [u8])->io::Result<()>;
}

fn u32le(p:&[u8],at:usize)->u32 {u32::from_le_bytes(p[at..at+4].try_into().unwrap())}
fn u64le(p:&[u8],at:usize)->u64 {u64::from_le_bytes(p[at..at+8].try_into().unwrap())}
fn put_u32(p:&mut [u8],at:usize,value:u32){p[at..at+4].copy_from_slice(&value.to_le_bytes());}
fn reserve_zeros(size:usize)->Result<Vec<u8>,u32> {
    let mut out=Vec::new();
    out.try_reserve_exact(size).map_err(|_|ERR_OUT_OF_MEMORY)?;
    out.resize(size,0);
    Ok(out)
}

#[derive(Clone, Copy, Eq, PartialEq)]
struct Rect { x:usize,y:usize,w:usize,h:usize }
impl Rect {
    fn parse(p:&[u8])->Self {
        Self{x:u32le(p,0) as usize,y:u32le(p,4) as usize,w:u32le(p,8) as usize,h:u32le(p,12) as usize}
    }
    fn within(self,w:usize,h:usize)->bool {
        self.w>0 && self.h>0 && self.x.checked_add(self.w).is_some_and(|end|end<=w) &&
            self.y.checked_add(self.h).is_some_and(|end|end<=h)
    }
    fn intersection(self,b:Self)->Option<Self> {
        // Both rectangles have already been validated against the bounded owning resource.
        let x=self.x.max(b.x);
        let y=self.y.max(b.y);
        let right=(self.x+self.w).min(b.x+b.w);
        let bottom=(self.y+self.h).min(b.y+b.h);
        if x<right && y<bottom {Some(Self{x,y,w:right-x,h:bottom-y})}else{None}
    }
}

#[derive(Clone, Copy)]
struct Format { r:usize,g:usize,b:usize,a:Option<usize> }
impl Format {
    fn new(wire:u32)->Option<Self>{
        let (r,g,b,a)=match wire {
            1=>(2,1,0,Some(3)),  // B8G8R8A8
            2=>(2,1,0,None),     // B8G8R8X8 (DRM XRGB8888 on x86)
            3=>(1,2,3,Some(0)),  // A8R8G8B8
            4=>(1,2,3,None),     // X8R8G8B8
            67=>(0,1,2,Some(3)), // R8G8B8A8
            68=>(3,2,1,None),    // X8B8G8R8
            121=>(3,2,1,Some(0)),// A8B8G8R8
            134=>(0,1,2,None),   // R8G8B8X8
            _=>return None,
        };
        Some(Self{r,g,b,a})
    }
    fn rgba(self,input:&[u8])->[u8;4] {
        [input[self.r],input[self.g],input[self.b],self.a.map_or(255,|i|input[i])]
    }
}

struct Entry { guest:usize,start:usize,end:usize }
struct Backing { entries:Vec<Entry>,length:usize }
impl Backing {
    fn parse(p:&[u8],count:usize,mem:&impl GuestMemory,required:usize)->Result<Self,u32> {
        if !(1..=MAX_BACKING_ENTRIES).contains(&count) || p.len()!=count*16 {
            return Err(ERR_INVALID_PARAMETER);
        }
        let mut entries=Vec::new();
        entries.try_reserve_exact(count).map_err(|_|ERR_OUT_OF_MEMORY)?;
        let mut length=0usize;
        for e in p.chunks_exact(16) {
            let guest=usize::try_from(u64le(e,0)).map_err(|_|ERR_INVALID_PARAMETER)?;
            let len=u32le(e,8) as usize;
            if len==0 || !guest.checked_add(len).is_some_and(|end|end<=mem.size()) {
                return Err(ERR_INVALID_PARAMETER);
            }
            let end=length.checked_add(len).filter(|end|*end<=MAX_BACKING_BYTES).ok_or(ERR_INVALID_PARAMETER)?;
            entries.push(Entry{guest,start:length,end});
            length=end;
        }
        if length<required {return Err(ERR_INVALID_PARAMETER);}
        let mut ranges=Vec::new();
        ranges.try_reserve_exact(count).map_err(|_|ERR_OUT_OF_MEMORY)?;
        ranges.extend(entries.iter().map(|e|(e.guest,e.guest+(e.end-e.start))));
        ranges.sort_unstable();
        if ranges.windows(2).any(|r|r[0].1>r[1].0) {return Err(ERR_INVALID_PARAMETER);}
        Ok(Self{entries,length})
    }
    fn read(&self,mem:&impl GuestMemory,mut offset:usize,out:&mut [u8])->Result<(),u32>{
        if !offset.checked_add(out.len()).is_some_and(|end|end<=self.length){return Err(ERR_INVALID_PARAMETER);}
        let mut written=0;
        let first=self.entries.partition_point(|e|e.end<=offset);
        for e in &self.entries[first..] {
            if written==out.len(){break;}
            let bytes=(out.len()-written).min(e.end-offset);
            let addr=e.guest+(offset-e.start);
            if !addr.checked_add(bytes).is_some_and(|end|end<=mem.size()){return Err(ERR_INVALID_PARAMETER);}
            mem.read(addr,&mut out[written..written+bytes]).map_err(|_|ERR_UNSPEC)?;
            offset+=bytes;
            written+=bytes;
        }
        if written==out.len(){Ok(())}else{Err(ERR_INVALID_PARAMETER)}
    }
}

struct Resource {
    width:usize,
    height:usize,
    format:Format,
    raw:Vec<u8>,
    backing:Option<Backing>,
}

/// Two bits per scanout pixel distinguish never-transferred (0), successfully
/// DMA-read (1), and read then presented (3). The existing frame() path
/// remains available for ordinary partial-damage display semantics.
struct Capture {
    state:Vec<u8>,
    presented:usize,
    varied:std::sync::OnceLock<bool>,
}
impl Capture {
    fn new(pixels:usize)->Result<Self,u32>{
        Ok(Self{state:reserve_zeros(pixels.div_ceil(4))?,presented:0,varied:Default::default()})
    }
    fn reset(&mut self){self.state.fill(0);self.presented=0;self.varied.take();}
    fn mark_dma(&mut self,index:usize){
        self.state[index/4]|=1<<((index%4)*2);
    }
    fn mark_presented(&mut self,index:usize){
        let shift=(index%4)*2;
        let state=&mut self.state[index/4];
        if (*state>>shift)&3==1 {*state|=2<<shift;self.presented+=1;}
    }
}

struct Scanout {
    id:u32,
    rect:Rect,
    rgba:Vec<u8>,
    generation:Option<u64>,
    capture:Capture,
}

/// The last flushed bounds of scanout zero, with packed RGBA byte order.
pub struct Frame<'a> {
    pub width:u32,
    pub height:u32,
    pub generation:u64,
    pub rgba:&'a [u8],
}

pub struct Gpu2d {
    width:u32,
    height:u32,
    resources:BTreeMap<u32,Resource>,
    resident:usize,
    scanout:Option<Scanout>,
    successful_transfers:u64,
    presented_flushes:u64,
}

impl Default for Gpu2d {
    fn default()->Self {Self::new(DEFAULT_WIDTH,DEFAULT_HEIGHT).expect("default display bounds")}
}
impl Gpu2d {
    pub fn new(width:u32,height:u32)->io::Result<Self>{
        if !(16..=MAX_DIM_WIDTH).contains(&width) || !(16..=MAX_DIM_HEIGHT).contains(&height) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput,"2D scanout dimensions outside fixture bounds"));
        }
        Ok(Self{width,height,resources:BTreeMap::new(),resident:0,scanout:None,successful_transfers:0,presented_flushes:0})
    }
    /// Configured primary virtual display size, independent of guest resources.
    pub fn display_dimensions(&self)->(u32,u32) {(self.width,self.height)}
    pub fn frame(&self)->Option<Frame<'_>> {
        let s=self.scanout.as_ref()?;
        Some(Frame{width:s.rect.w as u32,height:s.rect.h as u32,generation:s.generation?,rgba:&s.rgba})
    }
    /// Read-only evidence from this device, not a generated image. A frame
    /// qualifies only once every displayed pixel was transferred from guest
    /// RAM *after* the current SET_SCANOUT and subsequently flushed in bounds.
    /// Two different visible pixel colours are also required; no guest OS or
    /// "Home" identity is inferred from colour variation.
    pub fn guest_scanout_frame(&self)->Option<Frame<'_>> {
        let s=self.scanout.as_ref()?;
        if s.capture.presented!=s.rect.w*s.rect.h {return None;}
        let frame=self.frame()?;
        let varied=s.capture.varied.get_or_init(|| {
            // Compare visible RGB over black, so transparent garbage or an
            // unused X channel cannot turn a blank frame into screen evidence.
            let visible=|p:&[u8]|[0,1,2].map(|i|(u16::from(p[i])*u16::from(p[3])+127)/255);
            let first=visible(&s.rgba[..4]);
            s.rgba.chunks_exact(4).skip(1).any(|p|visible(p)!=first)
        });
        (*varied).then_some(frame)
    }
    /// Evidence epoch only: do not alter the guest's frame, resource or
    /// generation. Require fresh complete DMA+flush after the caller's
    /// stock EGL/GLES milestone, not a retained early-boot frame.
    pub fn begin_capture_epoch(&mut self){
        if let Some(s)=self.scanout.as_mut(){s.capture.reset();}
    }
    pub fn transfers(&self)->u64 {self.successful_transfers}
    pub fn flushes_to_scanout(&self)->u64 {self.presented_flushes}
    pub fn resource_dimensions(&self,id:u32)->Option<(u32,u32)> {
        let r=self.resources.get(&id)?;
        Some((r.width as u32,r.height as u32))
    }
    pub fn reset(&mut self) {
        let (width,height)=(self.width,self.height);
        *self=Self::new(width,height).expect("existing display bounds");
    }

    /// Execute one complete control queue command synchronously. The caller
    /// must validate and reserve response descriptors before calling this method.
    /// Bad guest arguments get a VirtIO error response; incomplete transport
    /// headers/buffers cannot mutate the device and return an I/O error.
    pub fn execute(&mut self, mem:&impl GuestMemory, request:&[u8], reply:&mut [u8])->io::Result<usize>{
        if request.len()<HEADER_BYTES || reply.len()<HEADER_BYTES {
            return Err(io::Error::new(io::ErrorKind::InvalidData,"truncated VirtIO GPU control header"));
        }
        let cmd=u32le(request,0);
        let flags=u32le(request,4);
        let ctx=u32le(request,16);
        let preflight=if request.len()>MAX_COMMAND_BYTES || flags&!FLAG_FENCE!=0 {Some(ERR_INVALID_PARAMETER)}
            else if ctx!=0 {Some(ERR_INVALID_CONTEXT)} else {None};
        let body=&request[HEADER_BYTES..];
        let display=preflight.is_none() && cmd==GET_DISPLAY_INFO && body.is_empty();
        let size=if display {DISPLAY_INFO_BYTES}else{HEADER_BYTES};
        if reply.len()<size {
            return Err(io::Error::new(io::ErrorKind::InvalidData,"VirtIO GPU reply descriptor too small"));
        }
        let result=if let Some(error)=preflight {error}
            else if display {OK_DISPLAY_INFO}
            else {self.operation(mem,cmd,body).map_or_else(|e|e,|()|OK_NODATA)};
        reply[..size].fill(0);
        put_u32(reply,0,result);
        if flags&FLAG_FENCE!=0 {
            put_u32(reply,4,FLAG_FENCE);
            reply[8..16].copy_from_slice(&request[8..16]);
        }
        if display {
            put_u32(reply,HEADER_BYTES+8,self.width);
            put_u32(reply,HEADER_BYTES+12,self.height);
            put_u32(reply,HEADER_BYTES+16,1); // scanout 0 connected and enabled
        }
        Ok(size)
    }

    fn operation(&mut self,mem:&impl GuestMemory,cmd:u32,body:&[u8])->Result<(),u32>{
        match cmd {
            RESOURCE_CREATE_2D if body.len()==16=>self.create(u32le(body,0),u32le(body,4),u32le(body,8),u32le(body,12)),
            RESOURCE_UNREF if body.len()==8=>self.unref(u32le(body,0)),
            SET_SCANOUT if body.len()==24=>{
                if u32le(body,16)!=0{return Err(ERR_INVALID_SCANOUT);}
                self.set_scanout(u32le(body,20),Rect::parse(body))
            }
            RESOURCE_FLUSH if body.len()==24=>self.flush(u32le(body,16),Rect::parse(body)),
            TRANSFER_TO_HOST_2D if body.len()==32=>{
                let offset=usize::try_from(u64le(body,16)).map_err(|_|ERR_INVALID_PARAMETER)?;
                self.transfer(mem,u32le(body,24),Rect::parse(body),offset)
            }
            ATTACH_BACKING if body.len()>=8=>{
                let res=self.resources.get_mut(&u32le(body,0)).ok_or(ERR_INVALID_RESOURCE)?;
                if res.backing.is_some(){return Err(ERR_INVALID_PARAMETER);}
                let backing=Backing::parse(&body[8..],u32le(body,4) as usize,mem,res.raw.len())?;
                res.backing=Some(backing);
                Ok(())
            }
            DETACH_BACKING if body.len()==8=>{
                let res=self.resources.get_mut(&u32le(body,0)).ok_or(ERR_INVALID_RESOURCE)?;
                if res.backing.take().is_none(){return Err(ERR_INVALID_PARAMETER);}
                Ok(())
            }
            GET_DISPLAY_INFO|RESOURCE_CREATE_2D|RESOURCE_UNREF|SET_SCANOUT|RESOURCE_FLUSH|TRANSFER_TO_HOST_2D|
                ATTACH_BACKING|DETACH_BACKING=>Err(ERR_INVALID_PARAMETER),
            _=>Err(ERR_UNSPEC),
        }
    }

    fn create(&mut self,id:u32,format:u32,width:u32,height:u32)->Result<(),u32>{
        if id==0 || self.resources.contains_key(&id){return Err(ERR_INVALID_RESOURCE);}
        if !(1..=MAX_DIM_WIDTH).contains(&width) || !(1..=MAX_DIM_HEIGHT).contains(&height){
            return Err(ERR_INVALID_PARAMETER);
        }
        let format=Format::new(format).ok_or(ERR_INVALID_PARAMETER)?;
        let w=width as usize;
        let h=height as usize;
        let size=w*h*BPP;
        if self.resources.len()>=MAX_RESOURCES || size>MAX_RESOURCE_BYTES-self.resident{
            return Err(ERR_OUT_OF_MEMORY);
        }
        let raw=reserve_zeros(size)?;
        self.resources.insert(id,Resource{width:w,height:h,format,raw,backing:None});
        self.resident+=size;
        Ok(())
    }

    fn unref(&mut self,id:u32)->Result<(),u32>{
        let r=self.resources.remove(&id).ok_or(ERR_INVALID_RESOURCE)?;
        self.resident-=r.raw.len();
        if self.scanout.as_ref().is_some_and(|s|s.id==id){self.scanout=None;}
        Ok(())
    }

    fn set_scanout(&mut self,id:u32,rect:Rect)->Result<(),u32>{
        if id==0 {self.scanout=None;return Ok(());}
        let res=self.resources.get(&id).ok_or(ERR_INVALID_RESOURCE)?;
        if !rect.within(res.width,res.height) || rect.w>self.width as usize || rect.h>self.height as usize {
            return Err(ERR_INVALID_PARAMETER);
        }
        if let Some(s)=self.scanout.as_mut().filter(|s|s.id==id && s.rect==rect) {
            // Keep the normal displayed frame; start a fresh evidence epoch.
            s.capture.reset(); return Ok(());
        }
        let mut rgba=reserve_zeros(rect.w*rect.h*BPP)?;
        for alpha in rgba[3..].iter_mut().step_by(BPP){*alpha=255;}
        let capture=Capture::new(rect.w*rect.h)?;
        self.scanout=Some(Scanout{id,rect,rgba,generation:None,capture});
        Ok(())
    }

    fn transfer(&mut self,mem:&impl GuestMemory,id:u32,rect:Rect,offset:usize)->Result<(),u32>{
        let res=self.resources.get_mut(&id).ok_or(ERR_INVALID_RESOURCE)?;
        if !rect.within(res.width,res.height){return Err(ERR_INVALID_PARAMETER);}
        let backing=res.backing.as_ref().ok_or(ERR_INVALID_PARAMETER)?;
        let stride=res.width*BPP;
        let row_bytes=rect.w*BPP;
        let extent=(rect.h-1)*stride+row_bytes;
        if !offset.checked_add(extent).is_some_and(|end|end<=backing.length){
            return Err(ERR_INVALID_PARAMETER);
        }
        // Stage a bounded rectangle before changing host pixels. A failed DMA
        // read cannot make a half-updated resource appear as a successful frame.
        let mut loaded=reserve_zeros(rect.h*row_bytes)?;
        for (y,row) in loaded.chunks_exact_mut(row_bytes).enumerate(){
            backing.read(mem,offset+y*stride,row)?;
        }
        for (y,row) in loaded.chunks_exact(row_bytes).enumerate(){
            let first=(rect.y+y)*stride+rect.x*BPP;
            res.raw[first..first+row_bytes].copy_from_slice(row);
        }
        if let Some(s)=self.scanout.as_mut().filter(|s|s.id==id) {
            if let Some(done)=rect.intersection(s.rect) {
                for y in done.y..done.y+done.h {
                    let row=(y-s.rect.y)*s.rect.w+done.x-s.rect.x;
                    for pixel in row..row+done.w {s.capture.mark_dma(pixel);}
                }
            }
        }
        self.successful_transfers=self.successful_transfers.saturating_add(1);
        Ok(())
    }

    fn flush(&mut self,id:u32,rect:Rect)->Result<(),u32>{
        let r=self.resources.get(&id).ok_or(ERR_INVALID_RESOURCE)?;
        if !rect.within(r.width,r.height){return Err(ERR_INVALID_PARAMETER);}
        let Some(s)=self.scanout.as_mut().filter(|s|s.id==id) else {return Ok(());};
        let Some(diff)=rect.intersection(s.rect) else {return Ok(());};
        for y in diff.y..diff.y+diff.h {
            let src=(y*r.width+diff.x)*BPP;
            let dst=((y-s.rect.y)*s.rect.w+(diff.x-s.rect.x))*BPP;
            let len=diff.w*BPP;
            for (i,(raw,rgba)) in r.raw[src..src+len].chunks_exact(BPP)
                .zip(s.rgba[dst..dst+len].chunks_exact_mut(BPP)).enumerate() {
                rgba.copy_from_slice(&r.format.rgba(raw));
                s.capture.mark_presented(dst/BPP+i);
            }
        }
        s.capture.varied.take();
        self.presented_flushes=self.presented_flushes.saturating_add(1);
        s.generation=Some(self.presented_flushes);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    struct Ram { bytes:Vec<u8>, fail:Cell<Option<usize>> }
    impl GuestMemory for Ram {
        fn size(&self)->usize { self.bytes.len() }
        fn read(&self,addr:usize,b:&mut [u8])->io::Result<()> {
            let end=addr.checked_add(b.len()).ok_or(io::ErrorKind::InvalidData)?;
            if self.fail.get().is_some_and(|p|(addr..end).contains(&p)) {
                return Err(io::Error::new(io::ErrorKind::UnexpectedEof,"test DMA failure"));
            }
            b.copy_from_slice(self.bytes.get(addr..end).ok_or(io::ErrorKind::InvalidInput)?);
            Ok(())
        }
    }
    fn ram()->Ram{Ram{bytes:vec![0;0x10000],fail:Cell::new(None)}}
    fn cmd(kind:u32,body:&[u8])->Vec<u8>{
        let mut out=vec![0;HEADER_BYTES];
        put_u32(&mut out,0,kind);
        out.extend_from_slice(body);
        out
    }
    fn words(items:&[u32])->Vec<u8>{
        items.iter().flat_map(|v|v.to_le_bytes()).collect()
    }
    fn response(g:&mut Gpu2d,m:&Ram,kind:u32,body:&[u8])->u32 {
        let mut reply=[0xcc;DISPLAY_INFO_BYTES];
        assert_eq!(g.execute(m,&cmd(kind,body),&mut reply).unwrap(),if kind==GET_DISPLAY_INFO&&body.is_empty(){
            DISPLAY_INFO_BYTES
        }else{HEADER_BYTES});
        u32le(&reply,0)
    }
    fn assert_ok(g:&mut Gpu2d,m:&Ram,kind:u32,body:&[u8]){
        assert_eq!(response(g,m,kind,body),OK_NODATA,"cmd {kind:#x}");
    }
    fn backing(id:u32,entries:&[(usize,usize)])->Vec<u8> {
        let mut bytes=words(&[id,entries.len() as u32]);
        for &(at,len) in entries {
            bytes.extend_from_slice(&(at as u64).to_le_bytes());
            bytes.extend_from_slice(&(len as u32).to_le_bytes());
            bytes.extend_from_slice(&0u32.to_le_bytes());
        }
        bytes
    }
    fn transfer(id:u32,x:u32,y:u32,w:u32,h:u32,offset:u64)->Vec<u8>{
        let mut bytes=words(&[x,y,w,h]);
        bytes.extend_from_slice(&offset.to_le_bytes());
        bytes.extend_from_slice(&words(&[id,0]));
        bytes
    }

    #[test]
    fn reports_one_connected_display_and_echoes_completed_fence() {
        let mut g=Gpu2d::default();
        let m=ram();
        let mut req=cmd(GET_DISPLAY_INFO,&[]);
        put_u32(&mut req,4,FLAG_FENCE);
        let fence=0x1234_abcd_9876_0123u64;
        req[8..16].copy_from_slice(&fence.to_le_bytes());
        let mut reply=[0xff;DISPLAY_INFO_BYTES+2];
        assert_eq!(g.execute(&m,&req,&mut reply).unwrap(),DISPLAY_INFO_BYTES);
        assert_eq!(u32le(&reply,0),OK_DISPLAY_INFO);
        assert_eq!(u32le(&reply,4),FLAG_FENCE);
        assert_eq!(u64le(&reply,8),fence);
        assert_eq!(u32le(&reply,HEADER_BYTES+8),640);
        assert_eq!(u32le(&reply,HEADER_BYTES+12),480);
        assert_eq!(u32le(&reply,HEADER_BYTES+16),1);
        assert!(reply[HEADER_BYTES+24..DISPLAY_INFO_BYTES].iter().all(|b|*b==0));
        assert_eq!(&reply[DISPLAY_INFO_BYTES..],&[0xff;2]);
        assert!(g.execute(&m,&req,&mut reply[..HEADER_BYTES]).is_err());
        assert!(g.frame().is_none());
    }

    #[test]
    fn guest_scatter_gather_pattern_flushed_as_independent_rgba_pixels() {
        let mut g=Gpu2d::default();
        let mut m=ram();
        let (w,h)=(32usize,20usize);
        let mut raw=Vec::new();
        let mut expected=Vec::new();
        for y in 0..h {
            for x in 0..w {
                let (r,green,b)=((x*3+y*5) as u8,(x+y*7) as u8,(x^y) as u8);
                raw.extend_from_slice(&[b,green,r,0x5a]); // guest XRGB8888 wire bytes
                expected.extend_from_slice(&[r,green,b,255]);
            }
        }
        // Logical split through the middle of pixels, deliberately out of physical order.
        let entries=[(0x7000,77),(0x1000,1123),(0x4400,raw.len()-1200)];
        let mut pos=0;
        for (at,len) in entries {m.bytes[at..at+len].copy_from_slice(&raw[pos..pos+len]);pos+=len;}
        assert_ok(&mut g,&m,RESOURCE_CREATE_2D,&words(&[9,2,w as u32,h as u32]));
        assert_ok(&mut g,&m,ATTACH_BACKING,&backing(9,&entries));
        assert_ok(&mut g,&m,SET_SCANOUT,&words(&[0,0,w as u32,h as u32,0,9]));
        assert_ok(&mut g,&m,TRANSFER_TO_HOST_2D,&transfer(9,0,0,w as u32,h as u32,0));
        assert_eq!(g.transfers(),1);
        assert!(g.frame().is_none(),"transfer alone is not a presented frame");
        assert_ok(&mut g,&m,RESOURCE_FLUSH,&words(&[0,0,w as u32,h as u32,9,0]));
        let f=g.frame().unwrap();
        assert_eq!((f.width,f.height,f.generation),(32,20,1));
        assert_eq!(f.rgba,expected);

        // Holdout changes one real input pixel; output changes only on another flush.
        let (x,y)=(2,3);
        let off=(y*w+x)*4;
        let physical=0x1000+(off-77);
        m.bytes[physical+2]^=0x73;
        assert_ok(&mut g,&m,TRANSFER_TO_HOST_2D,&transfer(9,x as u32,y as u32,1,1,off as u64));
        assert_eq!(g.frame().unwrap().rgba,expected);
        assert_ok(&mut g,&m,RESOURCE_FLUSH,&words(&[x as u32,y as u32,1,1,9,0]));
        expected[off]^=0x73;
        let f=g.frame().unwrap();
        assert_eq!(f.generation,2);
        assert_eq!(f.rgba,expected);

        assert_ok(&mut g,&m,DETACH_BACKING,&words(&[9,0]));
        assert_eq!(response(&mut g,&m,TRANSFER_TO_HOST_2D,&transfer(9,0,0,1,1,0)),ERR_INVALID_PARAMETER);
        assert_eq!(g.frame().unwrap().rgba,expected);
        assert_ok(&mut g,&m,RESOURCE_UNREF,&words(&[9,0]));
        assert!(g.frame().is_none());
        assert_eq!(g.resident,0);
    }

    #[test]
    fn clips_flush_to_scanout_and_respects_the_guest_source_offset() {
        let mut g=Gpu2d::default();
        let mut m=ram();
        let size=32*16*4;
        for px in m.bytes[0x5000..0x5000+size].chunks_exact_mut(4){px.copy_from_slice(&[31,57,79,111]);}
        assert_ok(&mut g,&m,RESOURCE_CREATE_2D,&words(&[1,67,32,16]));
        assert_ok(&mut g,&m,ATTACH_BACKING,&backing(1,&[(0x5000,size)]));
        assert_ok(&mut g,&m,SET_SCANOUT,&words(&[8,2,16,12,0,1]));
        assert_ok(&mut g,&m,TRANSFER_TO_HOST_2D,&transfer(1,0,0,32,16,0));
        assert_ok(&mut g,&m,RESOURCE_FLUSH,&words(&[0,0,4,4,1,0]));
        assert!(g.frame().is_none(),"non-intersecting damage cannot advance scanout");
        assert_ok(&mut g,&m,RESOURCE_FLUSH,&words(&[6,1,4,3,1,0]));
        let f=g.frame().unwrap();
        assert_eq!((f.width,f.height,f.generation),(16,12,1));
        for (i,p) in f.rgba.chunks_exact(4).enumerate() {
            let (x,y)=(i%16,i/16);
            assert_eq!(p,if x<2&&y<2{&[31,57,79,111]}else{&[0,0,0,255]});
        }
        // Byte offset is the first source pixel, not a second application of x/y.
        m.bytes[0x5000..0x5004].copy_from_slice(&[4,6,7,8]);
        assert_ok(&mut g,&m,TRANSFER_TO_HOST_2D,&transfer(1,8,2,1,1,0));
        assert_ok(&mut g,&m,RESOURCE_FLUSH,&words(&[8,2,1,1,1,0]));
        assert_eq!(&g.frame().unwrap().rgba[..4],&[4,6,7,8]);
        assert_ok(&mut g,&m,SET_SCANOUT,&words(&[0,0,0,0,0,0]));
        assert!(g.frame().is_none());
    }

    #[test]
    fn fails_before_mutation_for_bad_geometry_sg_overlap_or_partial_dma() {
        let mut g=Gpu2d::default();
        let mut m=ram();
        assert_eq!(response(&mut g,&m,RESOURCE_CREATE_2D,&words(&[0,2,16,16])),ERR_INVALID_RESOURCE);
        assert_eq!(response(&mut g,&m,RESOURCE_CREATE_2D,&words(&[1,9,16,16])),ERR_INVALID_PARAMETER);
        assert_eq!(response(&mut g,&m,RESOURCE_CREATE_2D,&words(&[1,2,u32::MAX,16])),ERR_INVALID_PARAMETER);
        assert_ok(&mut g,&m,RESOURCE_CREATE_2D,&words(&[1,2,16,16]));
        assert_eq!(response(&mut g,&m,RESOURCE_CREATE_2D,&words(&[1,2,16,16])),ERR_INVALID_RESOURCE);
        assert_eq!(response(&mut g,&m,ATTACH_BACKING,&backing(1,&[(0x2000,512),(0x2100,512)])),ERR_INVALID_PARAMETER);
        assert_eq!(response(&mut g,&m,ATTACH_BACKING,&backing(1,&[(0xfff0,1024)])),ERR_INVALID_PARAMETER);
        assert_eq!(response(&mut g,&m,ATTACH_BACKING,&backing(1,&[(0x2200,1023)])),ERR_INVALID_PARAMETER);
        assert_eq!(response(&mut g,&m,SET_SCANOUT,&words(&[0,0,16,16,1,1])),ERR_INVALID_SCANOUT);
        assert_eq!(response(&mut g,&m,SET_SCANOUT,&words(&[u32::MAX,0,16,16,0,1])),ERR_INVALID_PARAMETER);
        assert_ok(&mut g,&m,ATTACH_BACKING,&backing(1,&[(0x2200,1024)]));
        assert_ok(&mut g,&m,SET_SCANOUT,&words(&[0,0,16,16,0,1]));
        m.bytes[0x2200..0x2600].fill(5);
        assert_ok(&mut g,&m,TRANSFER_TO_HOST_2D,&transfer(1,0,0,16,16,0));
        assert_ok(&mut g,&m,RESOURCE_FLUSH,&words(&[0,0,16,16,1,0]));
        let old=g.frame().unwrap().rgba.to_vec();
        m.bytes[0x2200..0x2600].fill(9);
        m.fail.set(Some(0x2200+64));
        assert_eq!(response(&mut g,&m,TRANSFER_TO_HOST_2D,&transfer(1,0,0,16,16,0)),ERR_UNSPEC);
        assert_eq!(response(&mut g,&m,TRANSFER_TO_HOST_2D,&transfer(1,0,0,16,16,u64::MAX)),ERR_INVALID_PARAMETER);
        assert_eq!(g.transfers(),1);
        assert_ok(&mut g,&m,RESOURCE_FLUSH,&words(&[0,0,16,16,1,0]));
        assert_eq!(g.frame().unwrap().rgba,old);
    }

    #[test]
    fn request_response_and_resource_caps_are_enforced() {
        let mut g=Gpu2d::default();
        let m=ram();
        let create=cmd(RESOURCE_CREATE_2D,&words(&[1,2,8,8]));
        let mut short=[0;HEADER_BYTES-1];
        assert!(g.execute(&m,&create,&mut short).is_err());
        assert!(!g.resources.contains_key(&1));
        let mut reply=[0;HEADER_BYTES];
        let mut bad=create.clone();
        put_u32(&mut bad,16,5);
        g.execute(&m,&bad,&mut reply).unwrap();
        assert_eq!(u32le(&reply,0),ERR_INVALID_CONTEXT);
        put_u32(&mut bad,16,0);
        put_u32(&mut bad,4,2);
        g.execute(&m,&bad,&mut reply).unwrap();
        assert_eq!(u32le(&reply,0),ERR_INVALID_PARAMETER);
        assert_eq!(response(&mut g,&m,0x0207,&[]),ERR_UNSPEC); // no 3D
        for id in 1..=MAX_RESOURCES as u32 {
            assert_ok(&mut g,&m,RESOURCE_CREATE_2D,&words(&[id,2,1,1]));
        }
        assert_eq!(response(&mut g,&m,RESOURCE_CREATE_2D,&words(&[700,2,1,1])),ERR_OUT_OF_MEMORY);
        assert_eq!(response(&mut g,&m,ATTACH_BACKING,&words(&[1,MAX_BACKING_ENTRIES as u32+1])),ERR_INVALID_PARAMETER);
        g.reset();
        assert_eq!(g.resident,0);
        assert!(g.resources.is_empty() && g.frame().is_none());
    }
    #[test]
    fn capture_requires_complete_guest_bytes_after_selection_and_presentation() {
        let mut g=Gpu2d::default();
        let mut m=ram();
        let dim=16; let bytes=16*16*4;
        for id in [1,2] {
            assert_ok(&mut g,&m,RESOURCE_CREATE_2D,&words(&[id,67,dim,dim]));
            assert_ok(&mut g,&m,ATTACH_BACKING,&backing(id,&[(0x3000,bytes)]));
        }
        for p in m.bytes[0x3000..0x3000+bytes].chunks_exact_mut(4){p.copy_from_slice(&[1,2,3,255]);}
        m.bytes[0x3000]=10;
        let scan=words(&[0,0,dim,dim,0,1]);
        let flush=words(&[0,0,dim,dim,1,0]);
        assert_ok(&mut g,&m,TRANSFER_TO_HOST_2D,&transfer(1,0,0,dim,dim,0));
        assert_ok(&mut g,&m,SET_SCANOUT,&scan);
        assert_ok(&mut g,&m,TRANSFER_TO_HOST_2D,&transfer(2,0,0,dim,dim,0));
        assert_ok(&mut g,&m,RESOURCE_FLUSH,&flush);
        assert!(g.frame().is_some() && g.guest_scanout_frame().is_none());
        assert_ok(&mut g,&m,TRANSFER_TO_HOST_2D,&transfer(1,0,0,16,8,0));
        assert_ok(&mut g,&m,RESOURCE_FLUSH,&flush);
        assert!(g.guest_scanout_frame().is_none(),"stale backfilled pixels not counted");
        m.fail.set(Some(0x3330));
        assert_eq!(response(&mut g,&m,TRANSFER_TO_HOST_2D,&transfer(1,0,8,16,8,512)),ERR_UNSPEC);
        assert_ok(&mut g,&m,RESOURCE_FLUSH,&flush);
        assert!(g.guest_scanout_frame().is_none(),"failed DMA is not evidence");
        m.fail.set(None);
        assert_ok(&mut g,&m,TRANSFER_TO_HOST_2D,&transfer(1,0,8,16,8,512));
        assert_ok(&mut g,&m,RESOURCE_FLUSH,&words(&[0,0,16,8,1,0]));
        assert!(g.guest_scanout_frame().is_none(),"wrong flush rectangle");
        assert_ok(&mut g,&m,RESOURCE_FLUSH,&words(&[0,8,16,8,1,0]));
        let frame=g.guest_scanout_frame().unwrap();
        assert_eq!((frame.width,frame.height),(16,16));
        assert_eq!(frame.rgba,&m.bytes[0x3000..0x3000+bytes]);
        // Borrowed bytes represent the presented device storage, not a live
        // guest mapping: RAM writes by themselves must not change the receipt.
        m.bytes[0x3000]=99;
        assert_eq!(g.guest_scanout_frame().unwrap().rgba[0],10);
        g.begin_capture_epoch();
        assert_eq!(g.frame().unwrap().rgba[0],10,"evidence reset never changes displayed pixels");
        assert!(g.guest_scanout_frame().is_none(),"prior frame cannot satisfy a new driver epoch");
        assert_ok(&mut g,&m,RESOURCE_FLUSH,&flush);
        assert!(g.guest_scanout_frame().is_none(),"flush without a fresh DMA transfer fails");
        assert_ok(&mut g,&m,TRANSFER_TO_HOST_2D,&transfer(1,0,0,dim,dim,0));
        assert_ok(&mut g,&m,RESOURCE_FLUSH,&flush);
        assert_eq!(g.guest_scanout_frame().unwrap().rgba[0],99);
        assert_ok(&mut g,&m,SET_SCANOUT,&scan);
        assert!(g.guest_scanout_frame().is_none());
    }
    #[test]
    fn capture_rejects_uniform_or_invisible_pixels_and_invalidates_visibility_cache(){
        let mut g=Gpu2d::default(); let mut m=ram();
        assert_ok(&mut g,&m,RESOURCE_CREATE_2D,&words(&[1,67,16,16]));
        assert_ok(&mut g,&m,ATTACH_BACKING,&backing(1,&[(0x4000,1024)]));
        assert_ok(&mut g,&m,SET_SCANOUT,&words(&[0,0,16,16,0,1]));
        for (i,(p,q,visible)) in [
            ([0,0,0,255],[0,0,0,255],false),
            ([255,0,10,0],[5,80,0,0],false),
            ([90,20,40,255],[90,20,40,255],false),
            ([90,20,40,255],[90,20,42,255],true),
            ([90,20,40,255],[90,20,40,255],false),
        ].into_iter().enumerate() {
            for px in m.bytes[0x4000..0x4400].chunks_exact_mut(4){px.copy_from_slice(&p);}
            m.bytes[0x43fc..0x4400].copy_from_slice(&q);
            assert_ok(&mut g,&m,TRANSFER_TO_HOST_2D,&transfer(1,0,0,16,16,0));
            assert_ok(&mut g,&m,RESOURCE_FLUSH,&words(&[0,0,16,16,1,0]));
            assert_eq!(g.guest_scanout_frame().is_some(),visible,"case {i}");
        }
        g.reset();assert!(g.guest_scanout_frame().is_none());
    }

}
