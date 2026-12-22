//! Minimal Linux x86-64 KVM userspace ABI, based on the published kernel UAPI.
//! https://docs.kernel.org/virt/kvm/api.html
#[path = "linux_boot.rs"]
mod linux_boot;
pub use linux_boot::{boot_goldfish_pipe_smoke,boot_goldfish_render_smoke,boot_goldfish_triangle_smoke,boot_goldfish_texture_smoke,boot_goldfish_config_smoke,boot_goldfish_fbo_smoke,boot_goldfish_host_draw_smoke,boot_aosp_fixture,boot_aosp_gpu_probe,boot_aosp_goldfish_probe,boot_aosp_render_bootstrap_probe,boot_aosp_egl_bootstrap_probe,boot_aosp_visual_probe,boot_aosp_host_visual_probe,boot_pci_address_space_smoke,boot_aosp_address_space_probe,boot_aosp_address_service_probe,boot_aosp_host_egl_probe,boot_aosp_host_context_probe,boot_aosp_host_gles_probe, boot_pci_gpu_smoke, boot_pci_touch_smoke, boot_pci_console_smoke, boot_aosp_data_probe, boot_aosp_mount_probe, boot_pci_dual_storage, boot_aosp_pci_probe, boot_fixture, boot_pci_storage_fixture, boot_storage_fixture};

use std::{
    ffi::{c_int, c_ulong, c_void},
    fs::{File, OpenOptions},
    io,
    mem::size_of,
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::fs::FileTypeExt,
    },
    ptr::{self, NonNull},
};

type Result<T> = io::Result<T>;
fn invalid(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}
const KVM_VERSION: c_int = 12;
const KVM_IOC_TYPE: c_ulong = 0xae;
const KVM_CAP_USER_MEMORY: c_ulong = 3;
const KVM_CAP_SET_TSS_ADDR: c_ulong = 4;
const IOC_WRITE: c_ulong = 1;
const IOC_READ: c_ulong = 2;
const fn operation(dir: c_ulong, nr: c_ulong, size: usize) -> c_ulong {
    (dir << 30) | ((size as c_ulong) << 16) | (KVM_IOC_TYPE << 8) | nr
}
const fn plain(nr: c_ulong) -> c_ulong {
    operation(0, nr, 0)
}
const KVM_GET_API_VERSION: c_ulong = plain(0x00);
const KVM_CREATE_VM: c_ulong = plain(0x01);
const KVM_CHECK_EXTENSION: c_ulong = plain(0x03);
const KVM_GET_VCPU_MMAP_SIZE: c_ulong = plain(0x04);
const KVM_CREATE_VCPU: c_ulong = plain(0x41);
const KVM_SET_USER_MEMORY_REGION: c_ulong = operation(IOC_WRITE, 0x46, size_of::<MemoryRegion>());
const KVM_SET_TSS_ADDR: c_ulong = plain(0x47);
const KVM_RUN: c_ulong = plain(0x80);
const KVM_SET_REGS: c_ulong = operation(IOC_WRITE, 0x82, size_of::<Registers>());
const KVM_GET_SREGS: c_ulong = operation(IOC_READ, 0x83, size_of::<SystemRegisters>());
const KVM_SET_SREGS: c_ulong = operation(IOC_WRITE, 0x84, size_of::<SystemRegisters>());

const PROT_READ: c_int = 1;
const PROT_WRITE: c_int = 2;
const MAP_SHARED: c_int = 1;
const MAP_PRIVATE: c_int = 2;
const MAP_ANONYMOUS: c_int = 0x20;
const KVM_EXIT_IO: u32 = 2;
const KVM_EXIT_HLT: u32 = 5;
const KVM_EXIT_INTR: u32 = 10;
const KVM_EXIT_IO_OUT: u8 = 1;
// Offsets in the current stable kvm_run UAPI verified against installed kernel headers.
const RUN_EXIT_REASON: usize = 8;
const RUN_IO_FIELDS: usize = 32;
const RUN_IO_DATA_OFFSET: usize = 40;
const RUN_MIN_SIZE: usize = 48;

const GUEST_ADDR: u64 = 0x1000;
const PAGE: usize = 4096;
const DEBUG_PORT: u16 = 0xe9;
const EXPECTED: &[u8; 4] = b"RUST";
// 16-bit real mode: MOV DX,0x00E9; (MOV AL, byte; OUT DX,AL) x4; HLT.
// This is the only runnable guest. It cannot receive injected code or access any host resources.
const GUEST: [u8; 16] = [
    0xba, 0xe9, 0x00, 0xb0, b'R', 0xee, 0xb0, b'U', 0xee, 0xb0, b'S', 0xee, 0xb0, b'T', 0xee, 0xf4,
];

#[repr(C)]
struct MemoryRegion {
    slot: u32,
    flags: u32,
    guest_address: u64,
    size: u64,
    userspace_address: u64,
}
#[repr(C)]
#[derive(Default)]
struct Registers {
    rax: u64,
    rbx: u64,
    rcx: u64,
    rdx: u64,
    rsi: u64,
    rdi: u64,
    rsp: u64,
    rbp: u64,
    r8: u64,
    r9: u64,
    r10: u64,
    r11: u64,
    r12: u64,
    r13: u64,
    r14: u64,
    r15: u64,
    rip: u64,
    rflags: u64,
}
#[repr(C)]
#[derive(Default)]
struct Segment {
    base: u64,
    limit: u32,
    selector: u16,
    seg_type: u8,
    present: u8,
    dpl: u8,
    db: u8,
    s: u8,
    l: u8,
    g: u8,
    avl: u8,
    unusable: u8,
    padding: u8,
}
#[repr(C)]
#[derive(Default)]
struct Table {
    base: u64,
    limit: u16,
    padding: [u16; 3],
}
#[repr(C)]
#[derive(Default)]
struct SystemRegisters {
    cs: Segment,
    ds: Segment,
    es: Segment,
    fs: Segment,
    gs: Segment,
    ss: Segment,
    tr: Segment,
    ldt: Segment,
    gdt: Table,
    idt: Table,
    cr0: u64,
    cr2: u64,
    cr3: u64,
    cr4: u64,
    cr8: u64,
    efer: u64,
    apic_base: u64,
    irq_bitmap: [u64; 4],
}

extern "C" {
    fn ioctl(fd: c_int, request: c_ulong, ...) -> c_int;
    fn mmap(
        address: *mut c_void,
        length: usize,
        protect: c_int,
        flags: c_int,
        fd: c_int,
        offset: i64,
    ) -> *mut c_void;
    fn munmap(address: *mut c_void, length: usize) -> c_int;
    fn alarm(seconds: u32) -> u32;
    // SIG_DFL is a null function pointer on Linux x86-64.
    fn signal(sig: c_int, handler: usize) -> usize;
}

pub fn arm_deadline(seconds: u32) {
    // This runs only in the dedicated worker, before touching /dev/kvm.
    // SAFETY: only reset the worker's SIGALRM disposition, then schedule its deadline.
    unsafe {
        signal(14, 0);
        alarm(seconds);
    }
}
fn checked(value: c_int) -> Result<c_int> {
    if value < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(value)
    }
}
fn scalar(f: &File, req: c_ulong, arg: c_ulong) -> Result<c_int> {
    // SAFETY: only used with the no-pointer requests declared above and their scalar arguments.
    checked(unsafe { ioctl(f.as_raw_fd(), req, arg) })
}
fn with_input<T>(f: &File, req: c_ulong, data: &T) -> Result<()> {
    // SAFETY: call sites pass the UAPI type corresponding to the encoded input ioctl request.
    checked(unsafe { ioctl(f.as_raw_fd(), req, data as *const T) }).map(|_| ())
}
fn with_output<T>(f: &File, req: c_ulong, data: &mut T) -> Result<()> {
    // SAFETY: call sites pass the matching writable C representation corresponding to req.
    checked(unsafe { ioctl(f.as_raw_fd(), req, data as *mut T) }).map(|_| ())
}
fn new_fd(f: &File, req: c_ulong, arg: c_ulong) -> Result<File> {
    let fd = scalar(f, req, arg)?;
    // SAFETY: KVM_CREATE_VM and KVM_CREATE_VCPU return a new fd for the caller on success.
    Ok(unsafe { File::from_raw_fd(fd) })
}
fn at(operation: &'static str, err: io::Error) -> io::Error {
    io::Error::new(err.kind(), format!("{operation}: {err}"))
}

struct Mapping {
    pointer: NonNull<u8>,
    length: usize,
}
impl Mapping {
    fn new(length: usize, flags: c_int, fd: c_int) -> Result<Self> {
        // SAFETY: the arguments are a zero offset and either anonymous memory or a vCPU fd;
        // the returned VM mapping is owned by this RAII object, never passed outside it.
        let p = unsafe {
            mmap(
                ptr::null_mut(),
                length,
                PROT_READ | PROT_WRITE,
                flags,
                fd,
                0,
            )
        };
        if p as isize == -1 {
            return Err(io::Error::last_os_error());
        }
        let Some(pointer) = NonNull::new(p.cast::<u8>()) else {
            // SAFETY: mmap succeeded at address 0, but we choose not to hold a null mapping.
            unsafe {
                munmap(p, length);
            }
            return Err(invalid("unexpected mmap of address zero"));
        };
        Ok(Self { pointer, length })
    }
    fn guest() -> Result<Self> {
        Self::new(PAGE, MAP_PRIVATE | MAP_ANONYMOUS, -1)
    }
    fn run(f: &File, length: usize) -> Result<Self> {
        if !(PAGE..=1024 * 1024).contains(&length) {
            return Err(invalid(format!("unexpected vCPU mapping size: {length}")));
        }
        Self::new(length, MAP_SHARED, f.as_raw_fd())
    }
    fn install_guest(&mut self) {
        assert!(GUEST.len() <= self.length);
        // SAFETY: the new standalone writable guest page and Rust static GUEST do not overlap.
        unsafe {
            ptr::copy_nonoverlapping(GUEST.as_ptr(), self.pointer.as_ptr(), GUEST.len());
        }
    }
    fn read<const N: usize>(&self, offset: usize) -> Result<[u8; N]> {
        if offset.checked_add(N).map_or(true, |end| end > self.length) {
            return Err(invalid("KVM returned an out-of-range vCPU data offset"));
        }
        let mut value = [0u8; N];
        // Only used after KVM_RUN completed: raw volatile reads avoid borrowing kernel-shared memory.
        for (n, byte) in value.iter_mut().enumerate() {
            // SAFETY: checked the whole interval above and the mapping remains alive.
            *byte = unsafe { ptr::read_volatile(self.pointer.as_ptr().add(offset + n)) };
        }
        Ok(value)
    }
}
impl Drop for Mapping {
    fn drop(&mut self) {
        // SAFETY: this object owns the entire mmap, with no live references at drop.
        unsafe {
            munmap(self.pointer.as_ptr().cast(), self.length);
        }
    }
}

fn open_kvm() -> Result<(File, c_int)> {
    let kvm = OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/kvm")
        .map_err(|e| at("cannot open /dev/kvm", e))?;
    if !kvm.metadata()?.file_type().is_char_device() {
        return Err(invalid("/dev/kvm is not a character device"));
    }
    let version = scalar(&kvm, KVM_GET_API_VERSION, 0).map_err(|e| at("KVM_GET_API_VERSION", e))?;
    if version != KVM_VERSION {
        return Err(invalid(format!("expected KVM API 12; found {version}")));
    }
    if scalar(&kvm, KVM_CHECK_EXTENSION, KVM_CAP_USER_MEMORY)
        .map_err(|e| at("KVM_CHECK_EXTENSION", e))?
        == 0
    {
        return Err(invalid("KVM user-managed guest memory is not available"));
    }
    Ok((kvm, version))
}

pub fn doctor() -> Result<c_int> {
    open_kvm().map(|(_, version)| version)
}

fn read_port_byte(run: &Mapping) -> Result<u8> {
    let [direction, size, port_lo, port_hi, count_0, count_1, count_2, count_3] =
        run.read(RUN_IO_FIELDS)?;
    let port = u16::from_le_bytes([port_lo, port_hi]);
    let count = u32::from_le_bytes([count_0, count_1, count_2, count_3]);
    if direction != KVM_EXIT_IO_OUT || size != 1 || count != 1 || port != DEBUG_PORT {
        return Err(invalid(format!("unexpected guest port I/O: direction={direction}, width={size}, count={count}, port={port:#x}")));
    }
    let raw_offset = u64::from_le_bytes(run.read(RUN_IO_DATA_OFFSET)?);
    let offset =
        usize::try_from(raw_offset).map_err(|_| invalid("invalid vCPU I/O data offset"))?;
    if offset < RUN_MIN_SIZE {
        return Err(invalid("vCPU I/O offset overlaps the fixed exit header"));
    }
    Ok(run.read::<1>(offset)?[0])
}

pub fn smoke() -> Result<()> {
    let (kvm, _) = open_kvm()?;
    let run_len = scalar(&kvm, KVM_GET_VCPU_MMAP_SIZE, 0)
        .map_err(|e| at("KVM_GET_VCPU_MMAP_SIZE", e))? as usize;
    let mut guest = Mapping::guest().map_err(|e| at("allocate guest page", e))?;
    guest.install_guest();

    // Declaration order deliberately closes vCPU and VM before unmapping the guest page.
    let vm = new_fd(&kvm, KVM_CREATE_VM, 0).map_err(|e| at("KVM_CREATE_VM", e))?;
    if scalar(&kvm, KVM_CHECK_EXTENSION, KVM_CAP_SET_TSS_ADDR)
        .map_err(|e| at("KVM_CHECK_EXTENSION for TSS", e))?
        > 0
    {
        // Reserve the legacy Intel real-mode TSS range away from the single guest page.
        scalar(&vm, KVM_SET_TSS_ADDR, 0xfffb_d000).map_err(|e| at("KVM_SET_TSS_ADDR", e))?;
    }
    let region = MemoryRegion {
        slot: 0,
        flags: 0,
        guest_address: GUEST_ADDR,
        size: PAGE as u64,
        userspace_address: guest.pointer.as_ptr() as u64,
    };
    with_input(&vm, KVM_SET_USER_MEMORY_REGION, &region)
        .map_err(|e| at("KVM_SET_USER_MEMORY_REGION", e))?;
    let vcpu = new_fd(&vm, KVM_CREATE_VCPU, 0).map_err(|e| at("KVM_CREATE_VCPU", e))?;
    let run = Mapping::run(&vcpu, run_len).map_err(|e| at("mmap kvm_run", e))?;

    // Keep the KVM power-on x86 real-mode defaults, except start CS at address zero.
    let mut sregs = SystemRegisters::default();
    with_output(&vcpu, KVM_GET_SREGS, &mut sregs).map_err(|e| at("KVM_GET_SREGS", e))?;
    sregs.cs.base = 0;
    sregs.cs.selector = 0;
    with_input(&vcpu, KVM_SET_SREGS, &sregs).map_err(|e| at("KVM_SET_SREGS", e))?;
    let regs = Registers {
        rip: GUEST_ADDR,
        rflags: 2,
        ..Registers::default()
    };
    with_input(&vcpu, KVM_SET_REGS, &regs).map_err(|e| at("KVM_SET_REGS", e))?;

    let mut pos = 0usize;
    for _ in 0..24 {
        match scalar(&vcpu, KVM_RUN, 0) {
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(at("KVM_RUN", e)),
        }
        match u32::from_le_bytes(run.read(RUN_EXIT_REASON)?) {
            KVM_EXIT_IO => {
                let value = read_port_byte(&run)?;
                if EXPECTED.get(pos).copied() != Some(value) {
                    return Err(invalid(format!(
                        "unexpected guest marker byte {value:#04x} at index {pos}"
                    )));
                }
                pos += 1;
            }
            KVM_EXIT_HLT if pos == EXPECTED.len() => return Ok(()),
            KVM_EXIT_HLT => {
                return Err(invalid("guest halted before emitting the full PIO marker"))
            }
            KVM_EXIT_INTR => {}
            reason => return Err(invalid(format!("unexpected KVM guest exit: {reason}"))),
        }
    }
    Err(invalid("KVM smoke exceeded its exit budget"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn uapi_sizes_and_ioctl_commands() {
        assert_eq!(size_of::<MemoryRegion>(), 32);
        assert_eq!(size_of::<Registers>(), 144);
        assert_eq!(size_of::<Segment>(), 24);
        assert_eq!(size_of::<Table>(), 16);
        assert_eq!(size_of::<SystemRegisters>(), 312);
        assert_eq!(KVM_SET_USER_MEMORY_REGION, 0x4020ae46);
        assert_eq!(KVM_SET_REGS, 0x4090ae82);
        assert_eq!(KVM_GET_SREGS, 0x8138ae83);
        assert_eq!(KVM_SET_SREGS, 0x4138ae84);
    }
    fn fixture(direction: u8, size: u8, port: u16, count: u32, offset: u64) -> Mapping {
        let map = Mapping::guest().unwrap();
        let port = port.to_le_bytes();
        let count = count.to_le_bytes();
        let fields = [
            direction, size, port[0], port[1], count[0], count[1], count[2], count[3],
        ];
        // SAFETY: a 4096-byte owned test page; the three nonoverlapping writes stay within its bounds.
        unsafe {
            ptr::copy_nonoverlapping(
                fields.as_ptr(),
                map.pointer.as_ptr().add(RUN_IO_FIELDS),
                fields.len(),
            );
            ptr::copy_nonoverlapping(
                offset.to_le_bytes().as_ptr(),
                map.pointer.as_ptr().add(RUN_IO_DATA_OFFSET),
                8,
            );
            ptr::write(map.pointer.as_ptr().add(100), b'R');
        }
        map
    }
    #[test]
    fn checks_malformed_or_unexpected_io_before_reading() {
        assert_eq!(
            read_port_byte(&fixture(1, 1, DEBUG_PORT, 1, 100)).unwrap(),
            b'R'
        );
        for bad in [
            fixture(0, 1, DEBUG_PORT, 1, 100),
            fixture(1, 2, DEBUG_PORT, 1, 100),
            fixture(1, 1, 0x1234, 1, 100),
            fixture(1, 1, DEBUG_PORT, 2, 100),
            fixture(1, 1, DEBUG_PORT, 1, 0),
            fixture(1, 1, DEBUG_PORT, 1, PAGE as u64),
            fixture(1, 1, DEBUG_PORT, 1, u64::MAX),
        ] {
            assert!(read_port_byte(&bad).is_err());
        }
    }
}
