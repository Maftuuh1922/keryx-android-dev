//! Bounded Goldfish address-space register model. No PCI/KVM wiring, BAR1 backing,
//! host-memory allocator service, gralloc or display is implied by these tests.
//! Kernel ABI: AOSP kernel/goldfish-modules 430d447afb2f5b5b4013ecace9f6f150f50b4fad,
//! goldfish_address_space.c and uapi/goldfish_address_space.h.
use std::collections::BTreeMap;

pub const PCI_ID: (u16, u16) = (0x607d, 0xf153);
pub const PING_BYTES: usize = 40; // 3 * u64 + 4 * u32; never a host pointer
const MAX_OBJECTS: usize = 1024;
const MAX_AREA: u64 = 256 * 1024 * 1024;
const EINVAL: u32 = 22;
const ENOMEM: u32 = 12;
const EFAULT: u32 = 14;
const ENOTSUP: u32 = 95;
const PAGE: u64 = 4096; // pinned 4K x86_64 guest only
const SIZE_LO: u64 = 12;
const SIZE_HI: u64 = 16;
const OFF_LO: u64 = 20;
const OFF_HI: u64 = 24;

#[derive(Debug, PartialEq, Eq)]
pub enum Fault { Access, UnsupportedPing, MissingRegistration }

/// Programmed precisely once per VM. The integration must choose the BAR1 GPA and
/// length, reject overlapping VM mappings, and clear/revoke backing on reuse.
pub struct AddressSpace {
    area_base: u64, area_len: u64, page: u32, size: u64, offset: u64,
    ping_gpa: u64, handle: u32, phys_start: u64, status: u32, next: u32,
    allocations: BTreeMap<u64, u64>, handles: BTreeMap<u32, Option<u64>>,
}
fn halves(v: &mut u64, high: bool, w: u32) {
    if high { *v = (*v & 0xffff_ffff) | (u64::from(w) << 32) }
    else { *v = (*v & !0xffff_ffff) | u64::from(w) }
}
impl AddressSpace {
    pub fn new(area_base: u64, area_len: u64) -> Option<Self> {
        if !(PAGE..=MAX_AREA).contains(&area_len) || !area_len.is_power_of_two()
            || area_base == 0 || area_base % area_len != 0 || area_base.checked_add(area_len).is_none() {
            return None;
        }
        Some(Self {area_base,area_len,page:0,size:0,offset:0,ping_gpa:0,handle:0,
            phys_start:0,status:0,next:1,allocations:BTreeMap::new(),handles:BTreeMap::new()})
    }

    /// Aligned, 32-bit MMIO operations only; offsets are relative to BAR0.
    pub fn read(&self, offset: u64, width: usize) -> Result<u32, Fault> {
        if width != 4 {return Err(Fault::Access)}
        Ok(match offset {
            4=>self.status,8=>self.page,SIZE_LO=>self.size as u32,SIZE_HI=>(self.size>>32) as u32,
            OFF_LO=>self.offset as u32,OFF_HI=>(self.offset>>32) as u32,
            32=>self.ping_gpa as u32,36=>(self.ping_gpa>>32) as u32,40=>self.handle,
            44=>self.phys_start as u32,48=>(self.phys_start>>32) as u32,
            _=>return Err(Fault::Access),
        })
    }
    /// The supplied predicate must accept only *writable normal RAM* wholly inside
    /// this same VM. Side effects after successful registration are deliberately
    /// unsupported. A ping fault must stop the caller's probe, not return success.
    pub fn write(&mut self, offset: u64, width: usize, value: u32,
                 writable_ram: impl Fn(u64,usize)->bool) -> Result<(), Fault> {
        if width != 4 {return Err(Fault::Access)}
        match offset {
            0 => self.status = self.command(value, writable_ram),
            8 if value == PAGE as u32 => self.page=value,
            SIZE_LO|SIZE_HI=>halves(&mut self.size,offset==SIZE_HI,value),
            OFF_LO|OFF_HI=>halves(&mut self.offset,offset==OFF_HI,value),
            32|36=>halves(&mut self.ping_gpa,offset==36,value),
            40=>self.handle=value,44|48=>halves(&mut self.phys_start,offset==48,value),
            28=>{
                let reg=self.handles.get(&value).copied().flatten();
                self.status=if reg.is_some(){ENOTSUP}else{EINVAL};
                return Err(if reg.is_some(){Fault::UnsupportedPing}else{Fault::MissingRegistration});
            }
            _=>return Err(Fault::Access),
        } Ok(())
    }
    fn command(&mut self, command:u32, ram:impl Fn(u64,usize)->bool)->u32 {
        match command {
            1 => {
                // Low-level allocator commands do NOT carry a file handle. The
                // stock kernel enforces file ownership on the ioctl side.
                if self.page!=PAGE as u32 || self.phys_start!=self.area_base || self.size==0 {return EINVAL}
                let Some(sz)=self.size.checked_add(PAGE-1).map(|n|n & !(PAGE-1)) else {return EINVAL};
                self.size=sz;
                let mut pos=0;
                for (&off,&len) in &self.allocations {
                    if sz<=off-pos {break} pos=off+len;
                }
                if self.allocations.len()>=MAX_OBJECTS || sz>self.area_len-pos {
                    self.offset=u64::MAX;return ENOMEM
                }
                self.offset=pos;self.allocations.insert(pos,sz);0
            }
            2=>if self.allocations.remove(&self.offset).is_some(){0}else{EINVAL},
            3=>{
                if self.handles.len()>=MAX_OBJECTS || self.next==u32::MAX {self.handle=u32::MAX;return ENOMEM}
                self.handle=self.next;self.next+=1;self.handles.insert(self.handle,None);0
            }
            4=>if self.handles.remove(&self.handle).is_some(){0}else{EINVAL},
            5=>{
                let g=self.ping_gpa;
                // Driver verifies the echoed GPA rather than checking STATUS.
                if !self.handles.contains_key(&self.handle) || self.handles[&self.handle].is_some() {
                    self.ping_gpa=0;return EINVAL
                }
                let end=g.checked_add(PING_BYTES as u64);
                if g==0 || g%8!=0 || end.is_none() || (g<self.area_base+self.area_len && end.unwrap()>self.area_base)
                    || !ram(g,PING_BYTES) || self.handles.values().flatten().any(|&p|g<p+PING_BYTES as u64 && p<end.unwrap()) {
                    self.ping_gpa=0;return EFAULT
                }
                self.handles.insert(self.handle,Some(g));0
            }
            _=>ENOTSUP,
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn dev()->AddressSpace {
        let mut d=AddressSpace::new(0x2000_0000,4*PAGE).unwrap();
        w(&mut d,8,4096);w(&mut d,44,0x2000_0000);w(&mut d,48,0);d
    }
    fn w(d:&mut AddressSpace,o:u64,v:u32) { d.write(o,4,v,|p,n|p>=0x1000 && p+n as u64<=0x4000).unwrap(); }
    fn cmd(d:&mut AddressSpace,v:u32)->u32 {w(d,0,v);d.read(4,4).unwrap()}
    #[test] fn bounded_first_fit_and_exact_free() {
        let mut d=dev();w(&mut d,12,1);assert_eq!(cmd(&mut d,1),0);
        assert_eq!((d.size,d.offset),(4096,0));w(&mut d,12,5000);assert_eq!(cmd(&mut d,1),0);
        assert_eq!((d.size,d.offset),(8192,4096));assert_eq!(cmd(&mut d,1),ENOMEM);
        w(&mut d,24,0);w(&mut d,20,4097);assert_eq!(cmd(&mut d,2),EINVAL);
        w(&mut d,20,0);assert_eq!(cmd(&mut d,2),0);assert_eq!(cmd(&mut d,2),EINVAL);
        w(&mut d,12,4096);assert_eq!(cmd(&mut d,1),0);assert_eq!(d.offset,0);
    }
    #[test] fn corrupt_shape_no_alias_or_wrap() {
        assert!(AddressSpace::new(u64::MAX,8192).is_none());let mut d=dev();
        assert_eq!(d.write(13,4,4,|_,_|true),Err(Fault::Access));
        assert_eq!(d.read(4,1),Err(Fault::Access));assert_eq!(cmd(&mut d,1),EINVAL);
        w(&mut d,12,u32::MAX);w(&mut d,16,u32::MAX);assert_eq!(cmd(&mut d,1),EINVAL);
        assert_eq!(d.allocations.len(),0);assert_eq!(cmd(&mut d,99),ENOTSUP);
    }
    #[test] fn stock_open_sees_invalid_handle_on_exhaustion() {
        let mut d=dev();
        for _ in 0..MAX_OBJECTS { assert_eq!(cmd(&mut d,3),0); }
        assert_eq!(cmd(&mut d,3),ENOMEM); assert_eq!(d.read(40,4),Ok(u32::MAX));
    }
    #[test] fn validated_per_handle_ping_records_no_fabricated_service() {
        let mut d=dev();assert_eq!(cmd(&mut d,3),0);let first=d.handle;
        w(&mut d,32,0x1000);assert_eq!(cmd(&mut d,5),0);
        assert_eq!(d.write(28,4,first,|_,_|false),Err(Fault::UnsupportedPing));
        assert_eq!(cmd(&mut d,3),0);let second=d.handle;assert_ne!(first,second);
        for bad in [0u32, 0x1008,0x3ff0,0x2000_0000] {
            w(&mut d,32,bad);assert_eq!(cmd(&mut d,5),EFAULT);assert_eq!(d.ping_gpa,0);
        }
        w(&mut d,32,0x2000);assert_eq!(cmd(&mut d,5),0);assert_eq!(cmd(&mut d,4),0);
        assert_eq!(d.write(28,4,second,|_,_|true),Err(Fault::MissingRegistration));
        assert_eq!(d.handles.get(&first),Some(&Some(0x1000)));
    }
}
