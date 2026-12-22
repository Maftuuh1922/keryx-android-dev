//! Modern VirtIO PCI GPU register/queue facade for the 2D Linux fixture.
//! Only split queues and one memory-only scanout. Cursor commands complete
//! their own queue and track guest state; they are not blended into scanout pixels.
use super::virtio_gpu_2d::{self as gpu, Gpu2d};
use std::{io,ops::Range,sync::atomic::{fence,Ordering}};

pub const BAR_BYTES: usize=4096;
pub const COMMON_LEN: u32=56;
pub const NOTIFY_BASE: usize=0x100;
pub const NOTIFY_MULTIPLIER:u32=4;
pub const NOTIFY_LEN:u32=8;
pub const ISR_BASE:usize=0x200;
pub const DEVICE_BASE:usize=0x300;
pub const DEVICE_LEN:u32=16;
const MAX_QUEUE:usize=128;
const MAX_REPLY:usize=4096;
const FEATURES:u64=1<<32; // modern only: no EDID, 3D, blobs or indirect rings
const STATUS_ACK:u8=1;
const STATUS_DRIVER:u8=2;
const STATUS_DRIVER_OK:u8=4;
const STATUS_FEATURES_OK:u8=8;
const STATUS_NEEDS_RESET:u8=64;
const STATUS_FAILED:u8=128;
const CURSOR_UPDATE:u32=0x0300;
const CURSOR_MOVE:u32=0x0301;
const CURSOR_BYTES:usize=56;

pub trait GuestMemory:gpu::GuestMemory {
    fn write(&mut self,address:usize,input:&[u8])->io::Result<()>;
}
fn bad(s:&'static str)->io::Error {io::Error::new(io::ErrorKind::InvalidData,s)}
fn read<const N:usize>(m:&impl GuestMemory,addr:usize)->io::Result<[u8;N]>{
    let mut b=[0;N];m.read(addr,&mut b)?;Ok(b)
}
fn range(m:&impl GuestMemory,gpa:u64,n:usize)->io::Result<Range<usize>>{
    let s=usize::try_from(gpa).map_err(|_|bad("GPU guest address overflow"))?;
    let e=s.checked_add(n).filter(|e|*e<=m.size()).ok_or_else(||bad("GPU DMA outside registered RAM"))?;
    Ok(s..e)
}
fn overlaps(a:&Range<usize>,b:&Range<usize>)->bool{
    !a.is_empty()&&!b.is_empty()&&a.start<b.end&&b.start<a.end
}

#[derive(Clone,Copy,Default)]
struct Queue {size:usize,ready:bool,desc:u64,driver:u64,device:u64,seen:u16,used:u16}
struct Rings {desc:Range<usize>,driver:Range<usize>,device:Range<usize>}
impl Rings{
    fn all(&self)->[&Range<usize>;3]{[&self.desc,&self.driver,&self.device]}
    fn touches(&self,b:&Range<usize>)->bool{self.all().iter().any(|x|overlaps(x,b))}
}
impl Queue{
    fn rings(self,m:&impl GuestMemory)->io::Result<Rings>{
        if !self.size.is_power_of_two() || self.size>MAX_QUEUE || self.desc%16!=0 || self.driver%2!=0 || self.device%4!=0{
            return Err(bad("GPU split queue size or alignment invalid"));
        }
        let desc=range(m,self.desc,16*self.size)?;
        let driver=range(m,self.driver,4+2*self.size)?;
        let device=range(m,self.device,4+8*self.size)?;
        if overlaps(&desc,&driver)||overlaps(&desc,&device)||overlaps(&driver,&device){
            return Err(bad("GPU split rings overlap"));
        }
        Ok(Rings{desc,driver,device})
    }
}
struct Chain{ req:Vec<Range<usize>>,reply:Vec<Range<usize>>, req_size:usize,reply_size:usize }
#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
pub struct Cursor{
    pub resource:u32,pub x:u32,pub y:u32,pub hot_x:u32,pub hot_y:u32,
}

#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub struct DisplayInfoReceipt { pub width:u32, pub height:u32, pub scanouts:u32 }

#[derive(Default)]
pub struct Transport{
    device_select:u32,driver_select:u32,accepted:u64,status:u8,selected:usize,
    queues:[Queue;2], irq:bool, core:Gpu2d, cursor:Cursor,
    display_info:Option<DisplayInfoReceipt>,
}
impl Transport {
    pub fn asserted(&self)->bool{self.irq}
    pub fn core(&self)->&Gpu2d{&self.core}
    pub fn begin_capture_epoch(&mut self){self.core.begin_capture_epoch();}
    pub fn completed_display_info(&self)->Option<DisplayInfoReceipt>{self.display_info}
    pub fn cursor(&self)->Cursor{
        if self.core.resource_dimensions(self.cursor.resource).is_some(){self.cursor}
        else {Cursor{resource:0,..self.cursor}}
    }
    pub fn access(&mut self,m:&mut impl GuestMemory,off:usize,write:bool,b:&mut [u8])->io::Result<()>{
        let end=off.checked_add(b.len()).filter(|e|*e<=BAR_BYTES).ok_or_else(||bad("GPU MMIO outside BAR"))?;
        if !matches!(b.len(),1|2|4|8){return Err(bad("invalid GPU MMIO width"));}
        if off<COMMON_LEN as usize {
            if end>COMMON_LEN as usize{return Err(bad("GPU common MMIO crosses capability"));}
            return if write{self.common_write(m,off,b)}else{self.common_read(off,b)};
        }
        if (NOTIFY_BASE..NOTIFY_BASE+NOTIFY_LEN as usize).contains(&off){
            if !write{b.fill(0);return Ok(());}
            if b.len()!=2 || (off-NOTIFY_BASE)%NOTIFY_MULTIPLIER as usize!=0{
                return Err(bad("GPU notification width/alignment invalid"));
            }
            let queue=(off-NOTIFY_BASE)/NOTIFY_MULTIPLIER as usize;
            if usize::from(u16::from_le_bytes(b.try_into().unwrap()))!=queue{
                return Err(bad("GPU notification queue mismatch"));
            }
            if self.status&STATUS_DRIVER_OK==0 || self.status&(STATUS_NEEDS_RESET|STATUS_FAILED)!=0{return Ok(());}
            let result=self.drain(m,queue);
            if result.is_err(){self.status|=STATUS_NEEDS_RESET;}
            return result;
        }
        if off==ISR_BASE&&!write&&b.len()==1 {
            b[0]=u8::from(self.irq);self.irq=false;return Ok(());
        }
        if (DEVICE_BASE..DEVICE_BASE+DEVICE_LEN as usize).contains(&off) &&
            end<=DEVICE_BASE+DEVICE_LEN as usize {
            if !write{
                let mut v=[0;DEVICE_LEN as usize];
                v[8..12].copy_from_slice(&gpu::NUM_SCANOUTS.to_le_bytes());
                b.copy_from_slice(&v[off-DEVICE_BASE..end-DEVICE_BASE]);
            }
            return Ok(()); // No display-change events; num_capsets remains zero.
        }
        if !write {b.fill(0);}
        Ok(())
    }
    fn common_read(&self,off:usize,b:&mut [u8])->io::Result<()>{
        let q=self.queues.get(self.selected).copied().unwrap_or_default();
        let (v,n)=match off{
            0=>(self.device_select as u64,4),
            4=>(if self.device_select<2 {(FEATURES>>(self.device_select*32))&0xffff_ffff}else{0},4),
            8=>(self.driver_select as u64,4),
            12=>(if self.driver_select<2 {(self.accepted>>(self.driver_select*32))&0xffff_ffff}else{0},4),
            16|26=>(0xffff,2), // legacy INTx only
            18=>(2,2),
            20=>(self.status as u64,1),
            21=>(0,1),
            22=>(self.selected as u64,2),
            24=>(if self.selected>=2{0}else if q.size==0{MAX_QUEUE as u64}else{q.size as u64},2),
            28=>(u64::from(q.ready),2),
            30=>(if self.selected<2{self.selected as u64}else{0},2),
            32|40|48=>(match off{32=>q.desc,40=>q.driver,_=>q.device},if b.len()==8{8}else{4}),
            36|44|52=>(match off{36=>q.desc,44=>q.driver,_=>q.device}>>32,4),
            _=>return Err(bad("GPU unknown common register")),
        };
        if b.len()!=n{return Err(bad("GPU invalid common register read width"));}
        b.copy_from_slice(&v.to_le_bytes()[..n]);
        Ok(())
    }
    fn common_write(&mut self,m:&impl GuestMemory,off:usize,b:&[u8])->io::Result<()>{
        let n=match off{
            0|4|8|12|36|44|52=>4,
            16|18|22|24|26|28|30=>2,
            20|21=>1,
            32|40|48=>if b.len()==8{8}else{4},
            _=>return Err(bad("GPU unknown common register")),
        };
        if b.len()!=n{return Err(bad("GPU invalid common register write width"));}
        let mut bytes=[0;8];bytes[..n].copy_from_slice(b);
        let v=u64::from_le_bytes(bytes);
        match off{
            0=>self.device_select=v as u32,
            8=>self.driver_select=v as u32,
            12 if self.driver_select<2 && self.status&STATUS_FEATURES_OK==0=>{
                let shift=self.driver_select*32;
                self.accepted=(self.accepted&!(0xffff_ffffu64<<shift))|(v<<shift);
            }
            20=>{
                if v==0{*self=Self::default();return Ok(());}
                let mut want=(v as u8&0x8f)|(self.status&STATUS_NEEDS_RESET);
                if want&STATUS_FEATURES_OK!=0 &&
                    (want&(STATUS_ACK|STATUS_DRIVER)!=(STATUS_ACK|STATUS_DRIVER)||self.accepted!=FEATURES)
                {want&=!STATUS_FEATURES_OK;}
                if want&STATUS_DRIVER_OK!=0 &&
                    (want&STATUS_FEATURES_OK==0||self.queues.iter().any(|q|!q.ready))
                {want&=!STATUS_DRIVER_OK;}
                self.status=want;
            }
            22=>self.selected=v as usize,
            28 if self.selected<2 && v==1 && !self.queues[self.selected].ready=>{
                let i=self.selected;
                let valid=self.queues[i].rings(m).and_then(|r|{
                    let other=self.queues[1-i];
                    if other.ready && other.rings(m)?.all().iter().any(|b|r.touches(b)){
                        return Err(bad("GPU control and cursor rings overlap"));
                    }
                    Ok(())
                });
                if valid.is_err(){self.status|=STATUS_NEEDS_RESET;}
                else {self.queues[i].ready=true;}
            }
            24|32|36|40|44|48|52 if self.selected<2=>{
                let q=&mut self.queues[self.selected];
                if q.ready{return Ok(());}
                if off==24 {q.size=v as usize;return Ok(());}
                let field=match off{32|36=>&mut q.desc,40|44=>&mut q.driver,_=>&mut q.device};
                *field=if n==8{v}else if off%8==0{(*field&(u64::MAX<<32))|v}else{(*field&0xffff_ffff)|(v<<32)};
            }
            _=>{}
        }
        Ok(())
    }
    fn chain(&self,m:&impl GuestMemory,i:usize,r:&Rings,head:u16)->io::Result<Chain>{
        let q=self.queues[i];
        let other=self.queues[1-i].rings(m)?;
        let mut visited=[false;MAX_QUEUE];
        let mut at=usize::from(head);
        let mut c=Chain{req:Vec::new(),reply:Vec::new(),req_size:0,reply_size:0};
        loop {
            if at>=q.size||visited[at]{return Err(bad("GPU split descriptor absent or cyclic"));}
            visited[at]=true;
            let d=read::<16>(m,r.desc.start+at*16)?;
            let addr=u64::from_le_bytes(d[..8].try_into().unwrap());
            let n=u32::from_le_bytes(d[8..12].try_into().unwrap()) as usize;
            let flags=u16::from_le_bytes(d[12..14].try_into().unwrap());
            if n==0 || flags&!3!=0 || (i==1&&flags&2!=0) || (flags&2==0&&!c.reply.is_empty()){
                return Err(bad("GPU invalid descriptor size/order/direction/flags"));
            }
            let b=range(m,addr,n)?;
            if r.touches(&b)||other.touches(&b)||c.req.iter().chain(&c.reply).any(|x|overlaps(x,&b)){
                return Err(bad("GPU payload aliases queue or request buffers"));
            }
            if flags&2!=0{
                c.reply_size=c.reply_size.checked_add(n).filter(|x|*x<=MAX_REPLY)
                    .ok_or_else(||bad("GPU reply buffer too large"))?;
                c.reply.push(b);
            }else{
                let limit=if i==0{gpu::MAX_COMMAND_BYTES}else{CURSOR_BYTES};
                c.req_size=c.req_size.checked_add(n).filter(|x|*x<=limit)
                    .ok_or_else(||bad("GPU command buffer too large"))?;
                c.req.push(b);
            }
            if flags&1==0{return Ok(c);}
            at=usize::from(u16::from_le_bytes(d[14..16].try_into().unwrap()));
        }
    }
    fn cursor_command(&mut self,v:&[u8])->io::Result<()>{
        if v.len()!=CURSOR_BYTES{return Err(bad("GPU cursor request size invalid"));}
        let get=|i:usize|u32::from_le_bytes(v[i..i+4].try_into().unwrap());
        if get(4)!=0||get(16)!=0||get(24)!=0{return Err(bad("GPU unsupported cursor flags/context/scanout"));}
        let (x,y)=(get(28),get(32));
        match get(0){
            CURSOR_UPDATE=>{
                let (resource,hot_x,hot_y)=(get(40),get(44),get(48));
                if resource!=0 && (self.core.resource_dimensions(resource)!=Some((64,64))||hot_x>=64||hot_y>=64){
                    return Err(bad("GPU cursor resource or hotspot invalid"));
                }
                self.cursor=Cursor{resource,x,y,hot_x,hot_y};
            }
            CURSOR_MOVE=>{self.cursor.x=x;self.cursor.y=y;}
            _=>return Err(bad("GPU unsupported cursor request")),
        }
        Ok(())
    }
    fn drain(&mut self,m:&mut impl GuestMemory,i:usize)->io::Result<()>{
        let rings=self.queues[i].rings(m)?;
        let observed=u16::from_le_bytes(read(m,rings.driver.start+2)?);
        let pending=observed.wrapping_sub(self.queues[i].seen) as usize;
        if pending>self.queues[i].size{return Err(bad("GPU available index exceeds queue size"));}
        fence(Ordering::Acquire);
        for _ in 0..pending {
            let q=self.queues[i];
            let slot=usize::from(q.seen)&(q.size-1);
            let head=u16::from_le_bytes(read(m,rings.driver.start+4+2*slot)?);
            let c=self.chain(m,i,&rings,head)?;
            let mut request=vec![0;c.req_size];
            let mut p=0;
            for b in &c.req{m.read(b.start,&mut request[p..p+b.len()])?;p+=b.len();}
            let mut display_info=None;
            let bytes=if i==1{
                self.cursor_command(&request)?;
                0
            }else{
                let mut reply=vec![0;c.reply_size];
                let used=self.core.execute(m,&request,&mut reply)?;
                if request.len()==gpu::HEADER_BYTES && used==gpu::DISPLAY_INFO_BYTES &&
                    u32::from_le_bytes(request[0..4].try_into().unwrap())==gpu::GET_DISPLAY_INFO &&
                    u32::from_le_bytes(reply[0..4].try_into().unwrap())==gpu::OK_DISPLAY_INFO
                {
                    let field=|at|u32::from_le_bytes(reply[at..at+4].try_into().unwrap());
                    if field(gpu::HEADER_BYTES+16)==1 {
                        display_info=Some(DisplayInfoReceipt {
                            width:field(gpu::HEADER_BYTES+8),height:field(gpu::HEADER_BYTES+12),
                            scanouts:gpu::NUM_SCANOUTS,
                        });
                    }
                }
                let mut p=0;
                for b in &c.reply{
                    let n=(used-p).min(b.len());
                    if n>0{m.write(b.start,&reply[p..p+n])?;}
                    p+=n;
                    if p==used{break;}
                }
                if p!=used{return Err(bad("GPU incomplete response publication"));}
                used
            };
            let at=rings.device.start+4+8*(usize::from(q.used)&(q.size-1));
            m.write(at,&u32::from(head).to_le_bytes())?;
            m.write(at+4,&(bytes as u32).to_le_bytes())?;
            fence(Ordering::Release);
            m.write(rings.device.start+2,&q.used.wrapping_add(1).to_le_bytes())?;
            // This is guest-triggered and recorded only after response DMA and
            // successful used-ring publication, never for a PCI enumeration.
            if display_info.is_some(){self.display_info=display_info;}
            self.queues[i].seen=q.seen.wrapping_add(1);
            self.queues[i].used=q.used.wrapping_add(1);
            fence(Ordering::SeqCst);
        }
        if pending!=0 && u16::from_le_bytes(read(m,rings.driver.start)?)&1==0 {self.irq=true;}
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Ram(Vec<u8>);
    impl gpu::GuestMemory for Ram{
        fn size(&self)->usize{self.0.len()}
        fn read(&self,a:usize,b:&mut [u8])->io::Result<()>{
            let e=a.checked_add(b.len()).ok_or_else(||bad("overflow"))?;
            b.copy_from_slice(self.0.get(a..e).ok_or_else(||bad("RAM read OOB"))?);Ok(())
        }
    }
    impl GuestMemory for Ram{
        fn write(&mut self,a:usize,b:&[u8])->io::Result<()>{
            let e=a.checked_add(b.len()).ok_or_else(||bad("overflow"))?;
            self.0.get_mut(a..e).ok_or_else(||bad("RAM write OOB"))?.copy_from_slice(b);Ok(())
        }
    }
    fn reg(t:&mut Transport,m:&mut Ram,r:usize,v:&[u8]){
        t.access(m,r,true,&mut v.to_vec()).unwrap();
    }
    fn read_reg<const N:usize>(t:&mut Transport,m:&mut Ram,r:usize)->[u8;N] {
        let mut v=[0u8;N];t.access(m,r,false,&mut v).unwrap();v
    }
    fn maps(i:usize)->(usize,usize,usize){
        let base=0x1000+0x1000*i;(base,base+0x400,base+0x600)
    }
    fn ready()->(Transport,Ram){
        let mut t=Transport::default();
        let mut m=Ram(vec![0;0x10000]);
        reg(&mut t,&mut m,20,&[3]);
        reg(&mut t,&mut m,8,&1u32.to_le_bytes());
        reg(&mut t,&mut m,12,&1u32.to_le_bytes());
        reg(&mut t,&mut m,20,&[11]);
        for i in 0..2{
            let (d,a,u)=maps(i);
            reg(&mut t,&mut m,22,&(i as u16).to_le_bytes());
            reg(&mut t,&mut m,24,&8u16.to_le_bytes());
            reg(&mut t,&mut m,32,&(d as u64).to_le_bytes());
            reg(&mut t,&mut m,40,&(a as u64).to_le_bytes());
            reg(&mut t,&mut m,48,&(u as u64).to_le_bytes());
            reg(&mut t,&mut m,28,&1u16.to_le_bytes());
        }
        reg(&mut t,&mut m,20,&[15]);
        assert_eq!(read_reg::<1>(&mut t,&mut m,20),[15]);
        (t,m)
    }
    fn desc(m:&mut Ram,q:usize,n:usize,gpa:u64,len:u32,flags:u16,next:u16){
        let (d,_,_)=maps(q);
        let p=d+n*16;
        m.write(p,&gpa.to_le_bytes()).unwrap();
        m.write(p+8,&len.to_le_bytes()).unwrap();
        m.write(p+12,&flags.to_le_bytes()).unwrap();
        m.write(p+14,&next.to_le_bytes()).unwrap();
    }
    fn avail(m:&mut Ram,q:usize,n:u16,head:u16){
        let (_,a,_)=maps(q);
        m.write(a+4+usize::from(n)*2,&head.to_le_bytes()).unwrap();
        m.write(a+2,&(n+1).to_le_bytes()).unwrap();
    }
    fn kick(t:&mut Transport,m:&mut Ram,q:usize)->io::Result<()>{
        t.access(m,NOTIFY_BASE+q*NOTIFY_MULTIPLIER as usize,true,&mut (q as u16).to_le_bytes())
    }
    #[test]
    fn modern_control_queue_scatters_a_real_display_info_reply_and_uses_fence(){
        let (mut t,mut m)=ready();
        assert_eq!(read_reg::<4>(&mut t,&mut m,DEVICE_BASE+8),[1,0,0,0]);
        assert_eq!(read_reg::<4>(&mut t,&mut m,DEVICE_BASE+12),[0;4]);
        let a=0x7000;
        m.write(a,&gpu::GET_DISPLAY_INFO.to_le_bytes()).unwrap();
        m.write(a+4,&gpu::FLAG_FENCE.to_le_bytes()).unwrap();
        m.write(a+8,&1234u64.to_le_bytes()).unwrap();
        desc(&mut m,0,0,a as u64,8,1,1);
        desc(&mut m,0,1,(a+8) as u64,16,1,2);
        desc(&mut m,0,2,0x8000,16,3,3);
        desc(&mut m,0,3,0x9000,(gpu::DISPLAY_INFO_BYTES-16) as u32,2,0);
        avail(&mut m,0,0,0);
        kick(&mut t,&mut m,0).unwrap();
        let (_,_,u)=maps(0);
        assert_eq!(u16::from_le_bytes(read(&m,u+2).unwrap()),1);
        assert_eq!(u32::from_le_bytes(read(&m,u+8).unwrap()),gpu::DISPLAY_INFO_BYTES as u32);
        assert_eq!(u32::from_le_bytes(read(&m,0x8000).unwrap()),gpu::OK_DISPLAY_INFO);
        assert_eq!(u64::from_le_bytes(read(&m,0x8008).unwrap()),1234);
        assert_eq!(u32::from_le_bytes(read(&m,0x9010).unwrap()),640);
        assert_eq!(u32::from_le_bytes(read(&m,0x9014).unwrap()),480);
        assert_eq!(u32::from_le_bytes(read(&m,0x9018).unwrap()),1);
        assert_eq!(t.completed_display_info(),Some(DisplayInfoReceipt{width:640,height:480,scanouts:1}));
        assert!(t.asserted());
        assert_eq!(read_reg::<1>(&mut t,&mut m,ISR_BASE),[1]);
        assert!(!t.asserted());
    }
    #[test]
    fn cursor_queue_completes_without_reply_and_cannot_modify_canvas(){
        let (mut t,mut m)=ready();
        let at=0x8800usize;
        m.write(at,&CURSOR_MOVE.to_le_bytes()).unwrap();
        m.write(at+28,&63u32.to_le_bytes()).unwrap();
        m.write(at+32,&81u32.to_le_bytes()).unwrap();
        desc(&mut m,1,0,at as u64,CURSOR_BYTES as u32,0,0);
        avail(&mut m,1,0,0);
        kick(&mut t,&mut m,1).unwrap();
        let (_,_,u)=maps(1);
        assert_eq!(u16::from_le_bytes(read(&m,u+2).unwrap()),1);
        assert_eq!(u32::from_le_bytes(read(&m,u+8).unwrap()),0);
        assert_eq!(t.cursor(),Cursor{x:63,y:81,..Cursor::default()});
        assert!(t.core().frame().is_none());
    }
    #[test]
    fn ring_alias_is_rejected_before_dma_and_marks_needs_reset(){
        let (mut t,mut m)=ready();
        let (_,_,foreign)=maps(1);
        desc(&mut m,0,0,foreign as u64,24,1,1);
        desc(&mut m,0,1,0x9000,408,2,0);
        avail(&mut m,0,0,0);
        assert!(kick(&mut t,&mut m,0).is_err());
        assert_ne!(read_reg::<1>(&mut t,&mut m,20)[0]&STATUS_NEEDS_RESET,0);
        assert_eq!(u16::from_le_bytes(read(&m,maps(0).2+2).unwrap()),0);
        assert!(t.completed_display_info().is_none());
        assert!(!t.asserted());
    }
}
