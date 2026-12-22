//! Conventional PCI config endpoint, not a gralloc/presentation service.
//! BAR0: control registers; BAR1/BAR2: 64-bit nonprefetchable VM-private RAM.
//! Reference: Android external/qemu hw/pci/goldfish_address_space.c,
//! include/hw/acpi/goldfish_defs.h, and kernel/goldfish-modules/goldfish_address_space.c.
//! The project caps the aperture at 64 MiB and implements the polled register path.
//! No interrupt pin, IRQ, MSI, ROM, DMA grants or host memory pointers are advertised.
//! The bus must withdraw any installed KVM aperture when aperture_enabled is false.
pub const CONTROL_BASE: u64 = 0xd810_0000; // avoid Goldfish pipe at 0xd800_0000
pub const CONTROL_SIZE: u64 = 0x1000;
pub const AREA_BASE: u64 = 0xe000_0000;
pub const AREA_SIZE: u64 = 64 << 20;

const MEMORY: u32 = 1 << 1;
const BUS_MASTER: u32 = 1 << 2;
const CONTROL_MASK: u32 = !(CONTROL_SIZE as u32 - 1);
const AREA_MASK: u32 = !(AREA_SIZE as u32 - 1);
const MEM64: u32 = 4; // memory BAR, bits 2:1 = 10b, nonprefetchable

#[derive(Clone, Debug)]
pub struct AddressPci {
    command: u32,
    bar0: u32,
    bar1: u32, // address bits, not type/icon flags
    bar2: u32,
}
impl Default for AddressPci {
    fn default() -> Self { Self::new() }
}
impl AddressPci {
    /// Firmware-assigned addresses, but the device starts with memory decode OFF.
    pub fn new() -> Self {
        Self { command: 0, bar0: CONTROL_BASE as u32, bar1: AREA_BASE as u32, bar2: 0 }
    }
    pub fn control_enabled(&self) -> bool {
        self.command & MEMORY != 0 && self.bar0 as u64 == CONTROL_BASE
    }
    pub fn aperture_enabled(&self) -> bool {
        self.command & MEMORY != 0 && self.bar2 == (AREA_BASE >> 32) as u32
            && self.bar1 == AREA_BASE as u32
    }
    /// Config bus-master bit (independent of memory decoding). A set bit by
    /// itself does not grant access to arbitrary guest physical memory.
    pub fn bus_master_enabled(&self) -> bool { self.command & BUS_MASTER != 0 }
    fn shape(offset: u16, width: usize) -> bool {
        matches!(width,1|2|4) && usize::from(offset)%width==0
            && usize::from(offset)+width<=256
    }
    fn dword(&self, aligned: u16) -> u32 {
        match aligned {
            0x00 => 0xf153_607d,
            0x04 => self.command, // no optional status features
            // Current upstream realize sets revision 1; PCI_CLASS_OTHERS is 0x00ff.
            0x08 => 0x00ff_0001,
            0x10 => self.bar0,
            0x14 => self.bar1 | MEM64,
            0x18 => self.bar2,
            _ => 0, // type 0, single-function; unimplemented BARs read zero
        }
    }
    pub fn read(&self, offset: u16, width: usize) -> Option<u32> {
        if !Self::shape(offset,width) {return None}
        let shift=u32::from(offset%4)*8;
        let mask=u32::MAX >> ((4-width)*8);
        Some((self.dword(offset & !3) >> shift) & mask)
    }
    /// BAR sizing is the same masking as normal writes, including high/low
    /// halves independently. No shadow "probed" state: real restoration is
    /// required before decoding resumes. Unknown relocation is recorded in
    /// config space, but the fixed-map VMM must not decode the new address.
    pub fn write(&mut self, offset: u16, width: usize, value: u32) -> bool {
        if !Self::shape(offset,width) {return false}
        let pos=offset & !3;
        let shift=u32::from(offset%4)*8;
        let mask=(u32::MAX >> ((4-width)*8)) << shift;
        let word=(self.dword(pos) & !mask) | ((value << shift) & mask);
        match pos {
            0x04=>self.command=word & (MEMORY|BUS_MASTER),
            0x10=>self.bar0=word&CONTROL_MASK,
            0x14=>self.bar1=word&AREA_MASK,
            0x18=>self.bar2=word,
            _=>{} // read-only header or unimplemented config fields
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn ids_header_and_config_widths() {
        let mut p=AddressPci::new();
        assert_eq!(p.read(0,2),Some(0x607d));assert_eq!(p.read(2,2),Some(0xf153));
        assert_eq!(p.read(8,1),Some(1));assert_eq!(p.read(10,2),Some(0x00ff));
        assert_eq!(p.read(14,1),Some(0)); assert_eq!(p.read(0x3d,1),Some(0));
        for off in [0x1c,0x20,0x24,0x30] {assert!(p.write(off,4,!0));assert_eq!(p.read(off,4),Some(0));}
        assert!(p.write(0,4,0));assert_eq!(p.read(0,4),Some(0xf153607d));
        for (off,w) in [(0,0),(0,3),(0,8),(1,2),(2,4),(255,2),(256,1),(u16::MAX,4)] {
            assert_eq!(p.read(off,w),None);assert!(!p.write(off,w,!0));
        }
    }
    #[test] fn standard_linux_sizing_then_restore_in_any_order() {
        let mut p=AddressPci::new();
        let original=[0x10,0x14,0x18].map(|r|p.read(r,4).unwrap());
        assert_eq!(original,[CONTROL_BASE as u32,AREA_BASE as u32|4,0]);
        assert!(!p.control_enabled()&&!p.aperture_enabled());
        p.write(4,2,2); assert!(p.control_enabled()&&p.aperture_enabled());
        for r in [0x10,0x14,0x18]{p.write(r,4,!0);}
        let ctrl=p.read(0x10,4).unwrap()&!15;
        let lo=p.read(0x14,4).unwrap(); let hi=p.read(0x18,4).unwrap();
        assert_eq!((!ctrl).wrapping_add(1) as u64,CONTROL_SIZE);
        assert_eq!(lo&15,4);assert_eq!(hi,!0);
        assert_eq!((!((u64::from(hi)<<32)|u64::from(lo&!15))).wrapping_add(1),AREA_SIZE);
        assert!(!p.control_enabled()&&!p.aperture_enabled());
        p.write(0x14,4,original[1]);assert!(!p.aperture_enabled());
        p.write(0x18,4,original[2]);assert!(p.aperture_enabled()&&!p.control_enabled());
        p.write(0x10,4,original[0]);assert!(p.control_enabled());
    }
    #[test] fn decode_depends_on_fixed_gpa_and_memory_not_bus_master() {
        let mut p=AddressPci::new();
        p.write(4,1,4);assert!(p.bus_master_enabled());assert!(!p.aperture_enabled()&&!p.control_enabled());
        p.write(4,1,2);assert!(!p.bus_master_enabled());assert!(p.aperture_enabled()&&p.control_enabled());
        p.write(0x10,4,0xd800_0000);assert!(!p.control_enabled()); // must not shadow pipe
        p.write(0x14,4,0);assert!(!p.aperture_enabled());assert_eq!(p.read(0x14,4),Some(4));
        p.write(0x18,4,1);p.write(0x14,4,AREA_BASE as u32);
        assert!(!p.aperture_enabled());p.write(0x18,4,0);assert!(p.aperture_enabled());
        // Exercise normal partial config cycles, preserving read-only BAR flags.
        p.write(0x12,2,(CONTROL_BASE>>16) as u32);p.write(0x10,2,0x000f);
        assert!(p.control_enabled());p.write(4,2,0);assert!(!p.aperture_enabled()&&!p.control_enabled());
        assert_eq!(p.read(0x10,4),Some(CONTROL_BASE as u32));
    }
}
