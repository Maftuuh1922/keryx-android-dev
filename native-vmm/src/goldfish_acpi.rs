//! Fixed, checked ACPI descriptions for the opt-in, PIC-based Goldfish pipe lane.
//! References: ACPI 6.5 §§5.2, 6.4, 20.2; Linux x86 Zero Page and KVM API.
//!
//! The first page is ACPI reclaim memory (E820 type 3). The second contains
//! the mutable FACS and must be ACPI NVS (E820 type 4). Keep both fully backed
//! by guest RAM and outside the general allocator, stack, kernel and initrd.
//! Put ACPI_BASE in the zero page's acpi_rsdp_addr (LE u64 at offset 0x70).
//! The device's MMIO page is separate, not guest RAM.

// All guest physical addresses supplied in this platform are below 4 GiB.
pub const ACPI_BASE: u64 = 0xe_0000;
pub const ACPI_TABLE_SIZE: u64 = 0x1000;
pub const ACPI_NVS_BASE: u64 = ACPI_BASE + ACPI_TABLE_SIZE;
pub const ACPI_NVS_SIZE: u64 = 0x1000;
pub const PM1_EVENT_PORT: u16 = 0x600;
pub const PM1_CONTROL_PORT: u16 = 0x604;
pub const SCI_IRQ: u8 = 9;

const XSDT: usize = 0x40;
const RSDT: usize = 0x80;
const FADT: usize = 0x100;
const DSDT: usize = 0x240;
const FACS: usize = ACPI_TABLE_SIZE as usize;
const HEADER: usize = 36;
const MMIO_PAGE: u32 = 0x1000;

fn err(message: &'static str) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidInput, message)
}
fn le16(bytes: &mut [u8], at: usize, n: u16) {
    bytes[at..at + 2].copy_from_slice(&n.to_le_bytes());
}
fn le32(bytes: &mut [u8], at: usize, n: u32) {
    bytes[at..at + 4].copy_from_slice(&n.to_le_bytes());
}
fn le64(bytes: &mut [u8], at: usize, n: u64) {
    bytes[at..at + 8].copy_from_slice(&n.to_le_bytes());
}
fn sum(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0u8, |n, b| n.wrapping_add(*b))
}
fn checksum(bytes: &mut [u8], at: usize) {
    bytes[at] = 0;
    bytes[at] = 0u8.wrapping_sub(sum(bytes));
}
fn pa(offset: usize) -> u64 {
    ACPI_BASE + offset as u64
}

fn header(signature: &[u8; 4], revision: u8, size: usize) -> Vec<u8> {
    let mut bytes = vec![0; size];
    bytes[..4].copy_from_slice(signature);
    le32(&mut bytes, 4, size as u32);
    bytes[8] = revision;
    bytes[10..16].copy_from_slice(b"KERYX ");
    bytes[16..24].copy_from_slice(b"KERYXVMM");
    le32(&mut bytes, 24, 1);
    bytes[28..32].copy_from_slice(b"KRYX");
    le32(&mut bytes, 32, 1);
    bytes
}

// ACPI AML PkgLength includes the width of PkgLength itself, not the opcode.
// The only two forms we need are a low six-bit byte or a low nibble + byte.
fn package(op: &[u8], body: &[u8]) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(op);
    match body.len() {
        0..=62 => bytes.push((body.len() + 1) as u8),
        63..=4093 => {
            let n = body.len() + 2;
            bytes.push(0x40 | (n & 0x0f) as u8);
            bytes.push((n >> 4) as u8);
        }
        _ => return Err(err("ACPI AML package exceeds its fixed maximum")),
    }
    bytes.extend_from_slice(body);
    Ok(bytes)
}

fn make_dsdt(mmio_base: u32, irq: u8) -> std::io::Result<Vec<u8>> {
    // Memory32Fixed (read/write), ExtendedInterrupt (consumer, level,
    // active-high, shared), and EndTag. The descriptor itself ends inside
    // _CRS's Buffer, not in the next AML package.
    let mut resources = Vec::from([0x86, 9, 0, 1]);
    resources.extend_from_slice(&mmio_base.to_le_bytes());
    resources.extend_from_slice(&MMIO_PAGE.to_le_bytes());
    resources.extend_from_slice(&[0x89, 6, 0, 0x09, 1]);
    resources.extend_from_slice(&u32::from(irq).to_le_bytes());
    resources.extend_from_slice(&[0x79, 0]);
    let end_sum = resources.len() - 1;
    checksum(&mut resources, end_sum);
    let mut buffer = Vec::from([0x0a, resources.len() as u8]);
    buffer.extend_from_slice(&resources);

    let mut device = Vec::from(&b"GPIP"[..]);
    device.extend_from_slice(b"\x08_HID\x0dGFSH0003\0");
    device.extend_from_slice(b"\x08_UID\x00");
    device.extend_from_slice(b"\x08_STA\x0a\x0f");
    device.extend_from_slice(b"\x08_CRS");
    device.extend_from_slice(&package(&[0x11], &buffer)?);
    let mut scope = Vec::from(&b"\\_SB_"[..]);
    scope.extend_from_slice(&package(&[0x5b, 0x82], &device)?);
    let aml = package(&[0x10], &scope)?;

    let mut table = header(b"DSDT", 2, HEADER + aml.len());
    table[HEADER..].copy_from_slice(&aml);
    checksum(&mut table, 9);
    Ok(table)
}

fn gas_io(table: &mut [u8], offset: usize, bits: u8, port: u16) {
    // System I/O, zero bit offset, word access. The 32-bit event block
    // describes consecutive 16-bit Status and Enable registers.
    table[offset..offset + 4].copy_from_slice(&[1, bits, 0, 2]);
    le64(table, offset + 4, u64::from(port));
}

/// Builds only firmware tables for a single Goldfish pipe, not a device model.
/// The caller must check the chosen MMIO aperture against all actual guest
/// memory slots and PCI BARs. This specific board supports IRQ10 or IRQ11.
pub fn tables(mmio_base: u32, irq: u8) -> std::io::Result<Vec<u8>> {
    if !(0xd800_0000..=0xefff_f000).contains(&mmio_base)
        || mmio_base % MMIO_PAGE != 0
        || !matches!(irq, 10 | 11)
    {
        return Err(err("Goldfish ACPI requires a high aligned MMIO page and legacy IRQ10/11"));
    }

    let dsdt = make_dsdt(mmio_base, irq)?;
    if DSDT + dsdt.len() > ACPI_TABLE_SIZE as usize {
        return Err(err("Goldfish ACPI DSDT does not fit the table page"));
    }
    let mut out = vec![0; (ACPI_TABLE_SIZE + ACPI_NVS_SIZE) as usize];
    out[..8].copy_from_slice(b"RSD PTR ");
    out[9..15].copy_from_slice(b"KERYX ");
    out[15] = 2;
    le32(&mut out, 16, pa(RSDT) as u32);
    le32(&mut out, 20, HEADER as u32);
    le64(&mut out, 24, pa(XSDT));
    checksum(&mut out[..20], 8);
    checksum(&mut out[..HEADER], 32);

    let mut xsdt = header(b"XSDT", 1, HEADER + 8);
    le64(&mut xsdt, HEADER, pa(FADT));
    checksum(&mut xsdt, 9);
    out[XSDT..XSDT + xsdt.len()].copy_from_slice(&xsdt);
    let mut rsdt = header(b"RSDT", 1, HEADER + 4);
    le32(&mut rsdt, HEADER, pa(FADT) as u32);
    checksum(&mut rsdt, 9);
    out[RSDT..RSDT + rsdt.len()].copy_from_slice(&rsdt);

    // Revision 6 (0x114 bytes). No hardware-reduced flag, no MADT, and
    // SMI_CMD/ACPI_ENABLE/ACPI_DISABLE=0: starts in ACPI mode on PIC/PIT.
    let mut fadt = header(b"FACP", 6, 0x114);
    le32(&mut fadt, 36, pa(FACS) as u32);
    le32(&mut fadt, 40, pa(DSDT) as u32);
    le16(&mut fadt, 46, u16::from(SCI_IRQ));
    le32(&mut fadt, 56, u32::from(PM1_EVENT_PORT));
    le32(&mut fadt, 64, u32::from(PM1_CONTROL_PORT));
    fadt[88] = 4;
    fadt[89] = 2;
    // IA-PC boot architecture: legacy devices, but no 8042 announced.
    le16(&mut fadt, 109, 1);
    fadt[131] = 1;
    le64(&mut fadt, 132, pa(FACS));
    le64(&mut fadt, 140, pa(DSDT));
    gas_io(&mut fadt, 148, 32, PM1_EVENT_PORT);
    gas_io(&mut fadt, 172, 16, PM1_CONTROL_PORT);
    checksum(&mut fadt, 9);
    out[FADT..FADT + fadt.len()].copy_from_slice(&fadt);
    out[DSDT..DSDT + dsdt.len()].copy_from_slice(&dsdt);

    // FACS is not an SDT (no ACPI header/checksum); its lock/waking vector
    // are mutable in NVS. No S-state methods or wake vectors are advertised.
    out[FACS..FACS + 4].copy_from_slice(b"FACS");
    le32(&mut out, FACS + 4, 64);
    out[FACS + 32] = 2;
    Ok(out)
}

// Only fixed events are described. No source is generated by this discovery
// lane, but reads/writes obey the fixed-register ABI rather than stubbing it.
#[derive(Default)]
pub struct Pm1 {
    status: u16,
    enabled: u16,
    control: u16,
}
impl Pm1 {
    const SCI_EN: u16 = 1;
    const CONTROL_RW: u16 = 0x1c02; // SLP_TYP and BM_RLD, not SLP_EN/GBL_RLS.
    const ENABLE_RW: u16 = 0x4721; // Architectural fixed enable bits.

    fn select(port: u16, width: usize) -> Option<(bool, usize)> {
        if !matches!(width, 1 | 2 | 4) {
            return None;
        }
        let addr = usize::from(port);
        for (control, base, size) in [(false, PM1_EVENT_PORT, 4), (true, PM1_CONTROL_PORT, 2)] {
            let lo = usize::from(base);
            if addr >= lo && addr + width <= lo + size {
                return Some((control, addr - lo));
            }
        }
        None
    }

    pub fn read(&mut self, port: u16, data: &mut [u8]) -> bool {
        let Some((control, at)) = Self::select(port, data.len()) else {
            return false;
        };
        let word = if control {
            u32::from(self.control | Self::SCI_EN)
        } else {
            u32::from(self.status) | (u32::from(self.enabled) << 16)
        };
        data.copy_from_slice(&word.to_le_bytes()[at..at + data.len()]);
        true
    }

    pub fn write(&mut self, port: u16, data: &[u8]) -> bool {
        let Some((control, at)) = Self::select(port, data.len()) else {
            return false;
        };
        let mut value = [0; 4];
        value[at..at + data.len()].copy_from_slice(data);
        let value = u32::from_le_bytes(value);
        let mask = [0, 0xff, 0xffff, 0, u32::MAX][data.len()] << (8 * at);
        if control {
            let mask = mask as u16 & Self::CONTROL_RW;
            self.control = (self.control & !mask) | (value as u16 & mask);
        } else {
            // A write-one clears Status; the upper word is Enable.
            self.status &= !(value as u16);
            let mask = (mask >> 16) as u16 & Self::ENABLE_RW;
            self.enabled = (self.enabled & !mask) | ((value >> 16) as u16 & mask);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u32_at(bytes: &[u8], at: usize) -> u32 {
        u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
    }
    fn u64_at(bytes: &[u8], at: usize) -> u64 {
        u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap())
    }

    #[test]
    fn rsdp_and_all_sdts_have_checked_sizes_and_consistent_addresses() {
        let data = tables(0xd800_0000, 10).unwrap();
        assert_eq!(data.len(), 8192);
        assert_eq!(&data[..8], b"RSD PTR ");
        assert_eq!(u32_at(&data, 20), 36);
        assert_eq!(sum(&data[..20]), 0);
        assert_eq!(sum(&data[..36]), 0);
        assert_eq!(u32_at(&data, 16) as u64, pa(RSDT));
        assert_eq!(u64_at(&data, 24), pa(XSDT));
        for (at, sign) in [(XSDT, b"XSDT"), (RSDT, b"RSDT"), (FADT, b"FACP"), (DSDT, b"DSDT")] {
            assert_eq!(&data[at..at + 4], sign);
            let end = at + u32_at(&data, at + 4) as usize;
            assert!((at + HEADER..=4096).contains(&end));
            assert_eq!(sum(&data[at..end]), 0);
        }
        assert_eq!(u32_at(&data, RSDT + HEADER) as u64, pa(FADT));
        assert_eq!(u64_at(&data, XSDT + HEADER), pa(FADT));
        assert_eq!(u64_at(&data, FADT + 132), ACPI_NVS_BASE);
        assert_eq!(u64_at(&data, FADT + 140), pa(DSDT));
        assert_eq!(u32_at(&data, FADT + 112), 0); // HW_REDUCED_ACPI absent.
        assert_eq!(&data[FACS..FACS + 4], b"FACS");
        assert_eq!(u32_at(&data, FACS + 4), 64);
    }

    #[test]
    fn aml_scope_package_and_resources_are_not_constant_address_blobs() {
        let d = tables(0xda00_0000, 11).unwrap();
        let aml = &d[DSDT + HEADER..DSDT + u32_at(&d, DSDT + 4) as usize];
        fn end_at(aml: &[u8], len_at: usize) -> usize {
            let len = aml[len_at];
            let v = match len >> 6 {
                0 => len & 0x3f,
                1 => return len_at + (usize::from(aml[len_at + 1]) << 4) + usize::from(len & 0xf),
                _ => panic!("unexpected PkgLength form"),
            };
            len_at + usize::from(v)
        }
        assert_eq!(aml[0], 0x10);
        assert_eq!(end_at(aml, 1), aml.len());
        let dev = aml.windows(2).position(|w| w == [0x5b, 0x82]).unwrap();
        assert_eq!(end_at(aml, dev + 2), aml.len());
        let crs = aml.windows(5).position(|w| w == b"_CRS\x11").unwrap();
        assert_eq!(end_at(aml, crs + 5), aml.len());
        assert!(aml.windows(8).any(|w| w == b"GFSH0003"));
        let res = aml.windows(4).position(|w| w == [0x86, 9, 0, 1]).unwrap();
        assert_eq!(u32_at(aml, res + 4), 0xda00_0000);
        assert_eq!(u32_at(aml, res + 8), 4096);
        assert_eq!(u32_at(aml, res + 17), 11);
        assert_eq!(sum(&aml[res..]), 0);
    }

    #[test]
    fn invalid_or_colliding_mmio_and_irq_choices_fail_closed() {
        assert!(tables(0xd800_0001, 10).is_err());
        assert!(tables(0xd700_0000, 10).is_err());
        assert!(tables(0xfec0_0000, 10).is_err());
        assert!(tables(0xd800_0000, SCI_IRQ).is_err());
        assert!(tables(0xd800_0000, 24).is_err());
    }

    #[test]
    fn pm1_preserves_fragmented_enables_and_clears_status_w1c() {
        let mut pm = Pm1 { status: 0x100, ..Pm1::default() };
        let mut data = [0; 4];
        assert!(pm.read(PM1_EVENT_PORT, &mut data));
        assert_eq!(data, [0, 1, 0, 0]);
        assert!(pm.write(PM1_EVENT_PORT + 3, &[1]));
        assert!(pm.write(PM1_EVENT_PORT + 1, &[1]));
        assert!(pm.read(PM1_EVENT_PORT, &mut data));
        assert_eq!(data, [0, 0, 0, 1]);
        assert!(pm.write(PM1_CONTROL_PORT, &[2, 4]));
        assert!(pm.read(PM1_CONTROL_PORT, &mut data[..2]));
        assert_eq!(data[..2], [3, 4]);
        assert!(!pm.read(PM1_CONTROL_PORT, &mut data));
        assert!(!pm.write(PM1_EVENT_PORT - 1, &[0, 0]));
        assert!(!pm.write(PM1_CONTROL_PORT + 1, &[0, 0]));
    }
}

