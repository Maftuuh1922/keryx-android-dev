//! Goldfish address-space BAR0 register model. BAR1 is separate *per-VM*, fresh,
//! zeroed guest memory. Register callbacks use bounded aperture offsets or guest
//! physical addresses, never native addresses or guest-supplied pointers.
//! Kernel ABI: AOSP kernel/goldfish-modules 430d447afb2f5b5b4013ecace9f6f150f50b4fad,
//! goldfish_address_space.c and uapi/goldfish_address_space.h.
//! Host address-space services/gralloc and a visible frame are not implied here.
use std::collections::BTreeMap;

pub const PCI_ID: (u16,u16)=(0x607d,0xf153);
pub const PING_BYTES:usize=40;
const MAX_OBJECTS:usize=1024;
const MAX_AREA:u64=256*1024*1024;
const EINVAL:u32=22;
const ENOMEM:u32=12;
const EFAULT:u32=14;
const ENOTSUP:u32=95;
const PAGE:u64=4096;
const SIZE_LO:u64=12;const SIZE_HI:u64=16;const OFF_LO:u64=20;const OFF_HI:u64=24;

pub trait AddressSpaceMemory {
    /// Zero *all* bytes of this offset range in the actual BAR1 mapping. False
    /// means no allocation/release is committed. Validate again at the mapping.
    fn zero_aperture(&mut self,offset:u64,len:usize)->bool;
    /// This exact span must lie wholly in writable ordinary RAM of this VM.
    fn writable_guest_ram(&self,gpa:u64,len:usize)->bool;
    /// Copy the live 40-byte registered record, not a cached or synthetic value.
    fn read_guest_ping(&mut self,gpa:u64)->Option<[u8;PING_BYTES]>;
}
#[derive(Debug,PartialEq,Eq)]
pub enum Fault { Access,UnsupportedPing,MissingRegistration,GuestMemory }
#[derive(Debug,Copy,Clone,Default,PartialEq,Eq)]
pub struct Progress {
    pub page_seen:bool,pub phys_seen:bool,pub page_size_writes:u64,pub phys_start_matches:u64,
    pub allocations:u64,pub frees:u64,pub zeroed_bytes:u64,
    pub handles_created:u64,pub handles_destroyed:u64,pub ping_registrations:u64,
    pub ping_reads:u64,pub unsupported_pings:u64,pub failed_ops:u64,
    pub status_reads:u64,pub alloc_status_reads:u64,pub free_status_reads:u64,
    pub handle_status_reads:u64,pub register_status_reads:u64,pub handle_echoes:u64,pub ping_echoes:u64,
    pub last_command:u32,pub last_status:u32,
    /// Only bounded low dispatch values, not a raw guest pointer/record.
    pub last_ping_selector:Option<u64>,
}
pub struct AddressSpace {
    area_base:u64,area_len:u64,page:u32,size:u64,offset:u64,ping_gpa:u64,handle:u32,
    phys_start:u64,phys_halves:u8,status:u32,next:u32,allocations:BTreeMap<u64,u64>,
    handles:BTreeMap<u32,Option<u64>>,progress:Progress,pending_status:Option<u32>,
    pending_handle:Option<u32>,pending_echo:Option<(u64,u8)>,
}
fn halves(v:&mut u64,hi:bool,n:u32){if hi{*v=(*v&0xffff_ffff)|(u64::from(n)<<32)}else{*v=(*v&!0xffff_ffff)|u64::from(n)}}
fn inc(n:&mut u64,add:u64){*n=n.saturating_add(add)}
impl AddressSpace{
    pub fn new(area_base:u64,area_len:u64)->Option<Self>{
        if !(PAGE..=MAX_AREA).contains(&area_len)||!area_len.is_power_of_two()||area_base==0||
            area_base%area_len!=0||area_base.checked_add(area_len).is_none(){return None;}
        Some(Self{area_base,area_len,page:0,size:0,offset:0,ping_gpa:0,handle:0,phys_start:0,phys_halves:0,
            status:0,next:1,allocations:BTreeMap::new(),handles:BTreeMap::new(),progress:Progress::default(),
            pending_status:None,pending_handle:None,pending_echo:None})
    }
    pub fn progress(&self)->Progress{self.progress}
    pub fn configured(&self)->bool{self.phys_halves==3&&self.phys_start==self.area_base&&self.page==PAGE as u32}
    fn status(&mut self,s:u32){self.status=s;self.progress.last_status=s;if s!=0{inc(&mut self.progress.failed_ops,1);}}
    pub fn read(&mut self,o:u64,width:usize)->Result<u32,Fault>{
        if width!=4{return Err(Fault::Access);}
        Ok(match o{
            4=>{
                inc(&mut self.progress.status_reads,1);
                if let Some(cmd)=self.pending_status.take(){match cmd{
                    1=>inc(&mut self.progress.alloc_status_reads,1),2=>inc(&mut self.progress.free_status_reads,1),
                    3=>inc(&mut self.progress.handle_status_reads,1),5=>inc(&mut self.progress.register_status_reads,1),_=>{}
                }}self.status
            }
            8=>self.page,SIZE_LO=>self.size as u32,SIZE_HI=>(self.size>>32) as u32,
            OFF_LO=>self.offset as u32,OFF_HI=>(self.offset>>32) as u32,
            32|36=>{
                if let Some((g,seen))=self.pending_echo.as_mut(){
                    if *g==self.ping_gpa{*seen|=if o==32{1}else{2};if *seen==3{inc(&mut self.progress.ping_echoes,1);self.pending_echo=None;}}
                }
                if o==32{self.ping_gpa as u32}else{(self.ping_gpa>>32)as u32}
            }
            40=>{if self.pending_handle.take()==Some(self.handle){inc(&mut self.progress.handle_echoes,1);}self.handle}
            44=>self.phys_start as u32,48=>(self.phys_start>>32)as u32,_=>return Err(Fault::Access)
        })
    }
    pub fn write(&mut self,o:u64,width:usize,v:u32,m:&mut impl AddressSpaceMemory)->Result<(),Fault>{
        if width!=4{return Err(Fault::Access);}
        match o{
            0=>{
                self.pending_status=None;self.pending_handle=None;self.pending_echo=None;
                self.progress.last_command=v;let s=self.command(v,m);self.status(s);
                if s==0{self.pending_status=Some(v);if v==3{self.pending_handle=Some(self.handle);}
                    if v==5{self.pending_echo=Some((self.ping_gpa,0));}}
            }
            8 if v==PAGE as u32=>{self.page=v;self.progress.page_seen=true;inc(&mut self.progress.page_size_writes,1);}
            SIZE_LO|SIZE_HI=>halves(&mut self.size,o==SIZE_HI,v),OFF_LO|OFF_HI=>halves(&mut self.offset,o==OFF_HI,v),
            32|36=>{self.pending_echo=None;halves(&mut self.ping_gpa,o==36,v);}
            40=>{self.pending_handle=None;self.handle=v;}
            44|48=>{
                halves(&mut self.phys_start,o==48,v);self.phys_halves|=if o==44{1}else{2};
                if self.phys_halves==3&&self.phys_start==self.area_base{self.progress.phys_seen=true;inc(&mut self.progress.phys_start_matches,1);}
            }
            28=>{
                self.pending_status=None;self.pending_handle=None;self.pending_echo=None;
                self.progress.last_ping_selector=None;
                let Some(g)=self.handles.get(&v).copied().flatten()else{self.status(EINVAL);return Err(Fault::MissingRegistration);};
                if !self.normal_span(g,m){self.status(EFAULT);return Err(Fault::GuestMemory);}
                let Some(record)=m.read_guest_ping(g)else{self.status(EFAULT);return Err(Fault::GuestMemory);};
                inc(&mut self.progress.ping_reads,1);
                let tag=u64::from_le_bytes(record[16..24].try_into().unwrap());
                if tag<=255{self.progress.last_ping_selector=Some(tag);}
                // Subservice negotiation is *not* implemented. Do not write
                // any designated success in the record or accept host addresses.
                inc(&mut self.progress.unsupported_pings,1);self.status(ENOTSUP);return Err(Fault::UnsupportedPing);
            }
            _=>return Err(Fault::Access)
        }Ok(())
    }
    fn normal_span(&self,g:u64,m:&impl AddressSpaceMemory)->bool{
        let Some(end)=g.checked_add(PING_BYTES as u64)else{return false;};
        g!=0&&g%8==0&&(end<=self.area_base||g>=self.area_base+self.area_len)&&m.writable_guest_ram(g,PING_BYTES)
    }
    fn command(&mut self,c:u32,m:&mut impl AddressSpaceMemory)->u32{
        match c{
            1=>{
                // The kernel handles per-open allocation ownership. These
                // low-level commands contain no handle; do not invent one.
                self.offset=u64::MAX;
                if !self.configured()||self.size==0{return EINVAL;}
                let Some(sz)=self.size.checked_add(PAGE-1).map(|n|n&!(PAGE-1))else{return EINVAL;};
                self.size=sz;
                if sz>self.area_len||self.allocations.len()>=MAX_OBJECTS{return ENOMEM;}
                let mut pos=0;for (&off,&len)in &self.allocations{
                    if sz<=off-pos{break;}pos=off+len;
                }
                if sz>self.area_len-pos{return ENOMEM;}
                if !m.zero_aperture(pos,sz as usize){return EFAULT;}
                self.allocations.insert(pos,sz);self.offset=pos;
                inc(&mut self.progress.zeroed_bytes,sz);inc(&mut self.progress.allocations,1);0
            }
            2=>{
                let Some(&sz)=self.allocations.get(&self.offset)else{return EINVAL;};
                if !m.zero_aperture(self.offset,sz as usize){return EFAULT;}
                self.allocations.remove(&self.offset);inc(&mut self.progress.zeroed_bytes,sz);inc(&mut self.progress.frees,1);0
            }
            3=>{if self.handles.len()>=MAX_OBJECTS||self.next==u32::MAX{self.handle=u32::MAX;return ENOMEM;}
                self.handle=self.next;self.next+=1;self.handles.insert(self.handle,None);inc(&mut self.progress.handles_created,1);0}
            4=>if self.handles.remove(&self.handle).is_some(){inc(&mut self.progress.handles_destroyed,1);0}else{EINVAL},
            5=>{
                let g=self.ping_gpa;let valid=self.handles.get(&self.handle)==Some(&None);
                if !valid{self.ping_gpa=0;return EINVAL;}
                if !self.normal_span(g,m)||self.handles.values().flatten().any(|&p|g<p+PING_BYTES as u64&&p<g+PING_BYTES as u64){self.ping_gpa=0;return EFAULT;}
                self.handles.insert(self.handle,Some(g));inc(&mut self.progress.ping_registrations,1);0
            }
            _=>ENOTSUP
        }
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    const BASE:u64=0x2000_0000;
    struct Mem{bar:Vec<u8>,ram:Vec<u8>,deny_zero:bool,deny_ram:bool,deny_read:bool,reads:u64}
    impl Mem{fn new()->Self{Self{bar:vec![0xa5;(4*PAGE)as usize],ram:vec![0;0x4000],deny_zero:false,deny_ram:false,deny_read:false,reads:0}}}
    impl AddressSpaceMemory for Mem{
        fn zero_aperture(&mut self,off:u64,n:usize)->bool{
            if self.deny_zero{return false;}let Ok(off)=usize::try_from(off)else{return false;};
            let Some(end)=off.checked_add(n)else{return false;};let Some(s)=self.bar.get_mut(off..end)else{return false;};
            s.fill(0);true
        }
        fn writable_guest_ram(&self,g:u64,n:usize)->bool{
            !self.deny_ram&&g>=0x1000&&g.checked_add(n as u64).is_some_and(|e|e<=self.ram.len()as u64)
        }
        fn read_guest_ping(&mut self,g:u64)->Option<[u8;PING_BYTES]>{
            if self.deny_read||!self.writable_guest_ram(g,PING_BYTES){return None;}
            self.reads+=1;self.ram[g as usize..g as usize+PING_BYTES].try_into().ok()
        }
    }
    fn dev()->(AddressSpace,Mem){
        let mut d=AddressSpace::new(BASE,4*PAGE).unwrap();let mut m=Mem::new();
        for (o,v)in[(8,PAGE as u32),(44,BASE as u32),(48,0)]{w(&mut d,&mut m,o,v);}(d,m)
    }
    fn w(d:&mut AddressSpace,m:&mut Mem,o:u64,v:u32){d.write(o,4,v,m).unwrap();}
    fn cmd(d:&mut AddressSpace,m:&mut Mem,v:u32)->u32{w(d,m,0,v);d.read(4,4).unwrap()}
    #[test] fn bounded_first_fit_and_exact_free_and_reuse_zero_real_bytes(){
        let(mut d,mut m)=dev();assert!(d.configured());w(&mut d,&mut m,12,1);assert_eq!(cmd(&mut d,&mut m,1),0);
        assert_eq!((d.size,d.offset),(4096,0));m.bar[..4096].fill(0x7a);
        w(&mut d,&mut m,12,5000);assert_eq!(cmd(&mut d,&mut m,1),0);
        assert_eq!((d.size,d.offset),(8192,4096));
        assert!(m.bar[..4096].iter().all(|&b|b==0x7a));assert!(m.bar[4096..12288].iter().all(|&b|b==0));
        assert!(m.bar[12288..].iter().all(|&b|b==0xa5));assert_eq!(cmd(&mut d,&mut m,1),ENOMEM);
        w(&mut d,&mut m,24,0);w(&mut d,&mut m,20,4097);assert_eq!(cmd(&mut d,&mut m,2),EINVAL);
        w(&mut d,&mut m,20,0);assert_eq!(cmd(&mut d,&mut m,2),0);
        assert!(m.bar[..4096].iter().all(|&b|b==0));assert_eq!(cmd(&mut d,&mut m,2),EINVAL);
        // Even writes into freed BAR1 bytes don't survive the next allocation.
        m.bar[..4096].fill(0x19);w(&mut d,&mut m,12,4096);assert_eq!(cmd(&mut d,&mut m,1),0);
        assert_eq!(d.offset,0);assert!(m.bar[..4096].iter().all(|&b|b==0));assert_eq!(d.read(4,4),Ok(0));
        let p=d.progress();assert_eq!((p.allocations,p.frees,p.zeroed_bytes,p.alloc_status_reads,p.free_status_reads),(3,1,5*PAGE,3,1));
    }
    #[test] fn corrupt_shape_no_alias_or_wrap(){
        assert!(AddressSpace::new(u64::MAX,8192).is_none());let(mut d,mut m)=dev();
        assert_eq!(d.write(13,4,4,&mut m),Err(Fault::Access));assert_eq!(d.read(4,1),Err(Fault::Access));
        assert_eq!(cmd(&mut d,&mut m,1),EINVAL);w(&mut d,&mut m,12,u32::MAX);w(&mut d,&mut m,16,u32::MAX);
        assert_eq!(cmd(&mut d,&mut m,1),EINVAL);assert!(d.allocations.is_empty());assert_eq!(cmd(&mut d,&mut m,99),ENOTSUP);
        assert_eq!(d.progress().zeroed_bytes,0);assert!(m.bar.iter().all(|&x|x==0xa5));
    }
    #[test] fn callback_failure_does_not_commit_or_free_allocation(){
        let(mut d,mut m)=dev();w(&mut d,&mut m,12,1);m.deny_zero=true;
        assert_eq!(cmd(&mut d,&mut m,1),EFAULT);assert_eq!(d.offset,u64::MAX);assert_eq!(d.progress().allocations,0);
        m.deny_zero=false;assert_eq!(cmd(&mut d,&mut m,1),0);
        m.bar[0]=0x53;m.deny_zero=true;assert_eq!(cmd(&mut d,&mut m,2),EFAULT);
        assert_eq!(m.bar[0],0x53);assert_eq!(d.allocations.get(&0),Some(&PAGE));assert_eq!(d.progress().frees,0);
        m.deny_zero=false;assert_eq!(cmd(&mut d,&mut m,2),0);assert_eq!(m.bar[0],0);
        assert_eq!(d.progress().zeroed_bytes,2*PAGE);
    }
    #[test] fn stock_open_sees_invalid_handle_on_exhaustion(){
        let(mut d,mut m)=dev();for _ in 0..MAX_OBJECTS{assert_eq!(cmd(&mut d,&mut m,3),0);}
        assert_eq!(cmd(&mut d,&mut m,3),ENOMEM);assert_eq!(d.read(40,4),Ok(u32::MAX));
        assert_eq!(d.progress().handle_echoes,0);
    }
    #[test] fn validated_per_handle_ping_records_no_fabricated_service(){
        let(mut d,mut m)=dev();assert_eq!(cmd(&mut d,&mut m,3),0);let a=d.read(40,4).unwrap();
        assert_eq!(d.read(40,4),Ok(a));assert_eq!(d.progress().handle_echoes,1);
        w(&mut d,&mut m,32,0x1000);assert_eq!(cmd(&mut d,&mut m,5),0);
        assert_eq!(d.read(32,4),Ok(0x1000));assert_eq!(d.read(32,4),Ok(0x1000));assert_eq!(d.progress().ping_echoes,0);
        assert_eq!(d.read(36,4),Ok(0));assert_eq!(d.read(36,4),Ok(0));assert_eq!(d.progress().ping_echoes,1);
        m.ram[0x1010..0x1018].copy_from_slice(&6u64.to_le_bytes());let before=m.ram.clone();
        assert_eq!(d.write(28,4,a,&mut m),Err(Fault::UnsupportedPing));assert_eq!(m.ram,before);
        assert_eq!((d.progress().last_ping_selector,d.progress().ping_reads,d.progress().unsupported_pings),(Some(6),1,1));
        m.deny_ram=true;assert_eq!(d.write(28,4,a,&mut m),Err(Fault::GuestMemory));assert_eq!(m.reads,1);
        m.deny_ram=false;m.deny_read=true;assert_eq!(d.write(28,4,a,&mut m),Err(Fault::GuestMemory));
        assert_eq!(d.progress().ping_reads,1);m.deny_read=false;
        assert_eq!(cmd(&mut d,&mut m,3),0);let b=d.handle;assert_ne!(a,b);
        for bad in [0u32,0x1008,0x3ff0,BASE as u32]{w(&mut d,&mut m,32,bad);assert_eq!(cmd(&mut d,&mut m,5),EFAULT);assert_eq!(d.ping_gpa,0);}
        w(&mut d,&mut m,32,0x2000);assert_eq!(cmd(&mut d,&mut m,5),0);assert_eq!(cmd(&mut d,&mut m,4),0);
        assert_eq!(d.write(28,4,b,&mut m),Err(Fault::MissingRegistration));assert_eq!(d.handles.get(&a),Some(&Some(0x1000)));
        let p=d.progress();assert_eq!((p.ping_registrations,p.register_status_reads,p.handles_destroyed),(2,2,1));
    }
    #[test] fn must_program_both_physical_halves_and_page_to_allocate(){
        let mut d=AddressSpace::new(BASE,4*PAGE).unwrap();let mut m=Mem::new();w(&mut d,&mut m,12,1);
        w(&mut d,&mut m,8,PAGE as u32);w(&mut d,&mut m,44,BASE as u32);assert!(!d.configured());
        assert_eq!(cmd(&mut d,&mut m,1),EINVAL);w(&mut d,&mut m,48,1);assert_eq!(cmd(&mut d,&mut m,1),EINVAL);
        w(&mut d,&mut m,48,0);assert!(d.configured());assert_eq!(cmd(&mut d,&mut m,1),0);
        let p=d.progress();assert!(p.page_seen&&p.phys_seen);assert_eq!((p.page_size_writes,p.phys_start_matches),(1,1));
    }
}
