//! Narrow Linux/x86 direct boot of trusted bzImage + newc fixtures.
//! References: Linux x86 boot protocol, Linux zero page, and Linux KVM API.
use super::*;
#[path = "virtio_block.rs"]
mod virtio_block;
#[path = "virtio_pci.rs"]
mod virtio_pci;
#[path = "virtio_console.rs"]
mod virtio_console;
#[path = "virtio_gpu_2d.rs"]
mod virtio_gpu_2d;
#[path = "virtio_gpu_transport.rs"]
mod virtio_gpu_transport;
#[path = "aosp_goldfish.rs"]
mod aosp_goldfish;
#[path = "goldfish_acpi.rs"]
mod goldfish_acpi;
#[path = "goldfish_pipe.rs"]
mod goldfish_pipe;
#[path = "goldfish_smoke.rs"]
mod goldfish_smoke;
#[path = "goldfish_address_space.rs"]
mod goldfish_address_space;
#[path = "goldfish_address_space_pci.rs"]
mod goldfish_address_space_pci;
#[path = "virtio_touch.rs"]
mod virtio_touch;
#[path = "gpu_frame_proof.rs"]
mod gpu_frame_proof;
#[path = "aosp_hvc_log.rs"]
mod aosp_hvc_log;
#[path = "aosp_graphics_log.rs"]
mod aosp_graphics_log;
use std::{collections::VecDeque, fs::OpenOptions, io::{Read,Write},
    os::unix::fs::{MetadataExt,OpenOptionsExt}, path::Path, time::{Duration,Instant}};

const RAM: usize = 384 * 1024 * 1024;
const DATA_RAM: usize = 1536 * 1024 * 1024;
const MAX_KERNEL: usize = 128 * 1024 * 1024;
const MAX_INITRD: usize = 32 * 1024 * 1024;
const GDT: usize = 0x500;
const PARAMS: usize = 0x7000;
const CMDLINE: usize = 0x20000;
const STACK: u64 = 0x9f000;
const HEADER: usize = 0x1f1;
const LEGACY_RAM_END: u64 = 0x9fc00;
const LOW_BOUNDARY: usize = 0x100000;
const BOOT_ARGS: &[u8] = b"console=ttyS0,115200n8 earlycon=uart8250,io,0x3f8,115200n8 rdinit=/init nokaslr acpi=off noapic pci=off i8042.nokbd i8042.noaux panic=0 loglevel=5\0";
// The first-phase smoke uses the real init image supplied by the trusted fixture.
const AOSP_BOOT_ARGS: &[u8] = b"console=ttyS0,115200n8 earlycon=uart8250,io,0x3f8,115200n8 rdinit=/init nokaslr acpi=off noapic pci=off i8042.nokbd i8042.noaux panic=0 loglevel=7 printk.time=1 androidboot.hardware=android_agent_native androidboot.force_normal_boot=1\0";
const GOLDFISH_BOOT_ARGS: &[u8] = b"console=ttyS0,115200n8 earlycon=uart8250,io,0x3f8,115200n8 rdinit=/init nokaslr noapic pci=off i8042.nokbd i8042.noaux panic=0 loglevel=6\0";
const STORAGE_BOOT_ARGS: &[u8] = b"console=ttyS0,115200n8 earlycon=uart8250,io,0x3f8,115200n8 rdinit=/init nokaslr acpi=off noapic pci=off i8042.nokbd i8042.noaux panic=0 loglevel=5 virtio_mmio.device=4K@0xd0000000:5\0";
const PCI_STORAGE_BOOT_ARGS: &[u8] = b"console=ttyS0,115200n8 earlycon=uart8250,io,0x3f8,115200n8 rdinit=/init nokaslr acpi=off noapic pci=conf1,nomsi i8042.nokbd i8042.noaux panic=0 loglevel=5\0";
const AOSP_PCI_BOOT_ARGS: &[u8] = b"console=ttyS0,115200n8 earlycon=uart8250,io,0x3f8,115200n8 rdinit=/init nokaslr acpi=off noapic pci=conf1,nomsi i8042.nokbd i8042.noaux panic=0 loglevel=7 printk.time=1 8250.nr_uarts=1 clocksource=pit androidboot.hardware=ranchu androidboot.force_normal_boot=1\0";
// New hardware lane: ACPI exposes only the platform pipe. PCI keeps its
// fixed legacy INTx routing, independent of the minimal ACPI namespace.
const AOSP_GOLDFISH_BOOT_ARGS: &[u8] = b"console=ttyS0,115200n8 earlycon=uart8250,io,0x3f8,115200n8 rdinit=/init nokaslr noapic pci=conf1,nomsi,noacpi i8042.nokbd i8042.noaux panic=0 loglevel=7 printk.time=1 8250.nr_uarts=1 clocksource=pit printk.devkmsg=on bootconfig\0";
const AOSP_MOUNT_BOOT_ARGS: &[u8] = b"console=ttyS0,115200n8 earlycon=uart8250,io,0x3f8,115200n8 rdinit=/init nokaslr acpi=off noapic pci=conf1,nomsi i8042.nokbd i8042.noaux panic=0 loglevel=7 printk.time=1 8250.nr_uarts=1 clocksource=pit printk.devkmsg=on bootconfig\0";
const CONSOLE_PIO_PROOF: &[u8] = b"NATIVE_VIRTIO_CONSOLE_IO=1\n";
const CONSOLE_HVC1_PROOF: &[u8] = b"NATIVE_VIRTIO_CONSOLE_HVC1=1";
const CONSOLE_HVC1_HOLDOUT: &[u8] = b"NATIVE_VIRTIO_CONSOLE_HVC1=HOLDOUT";
const DUAL_STORAGE_PROOF: &[u8] = b"NATIVE_VIRTIO_DUAL_READ_WRITE=1\n";
const STORAGE_PROOF: &[u8] = b"NATIVE_VIRTIO_BLOCK_READ=1\n";
const STORAGE_WRONG_SECTOR: &[u8] = b"NATIVE_VIRTIO_WRONG_SECTOR=1\n";
const AOSP_FIRST_STAGE_LOG: &str = "init: init first stage started!";
const AOSP_SECOND_STAGE_LOG: &str = "init: init second stage started!";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Goal {
    LinuxPid1,
    AospFirstStage,
    VirtioStorage,
    PciStorage,
    AospPciGpt,
    PciDualStorage,
    AospMount,
    AospSecondStage,
    AospData,
    AospHvcData,
    AospGpu,
    AospGoldfish,
    AospRenderBootstrap,
    AospEglBootstrap,
    AospVisual,
    AospHostVisual,
    AospAddressSpace,
    AospAddressService,
    PciAddressSpace,
    AospHostEgl,
    AospHostContext,
    AospHostGles,
    PciConsole,
    PciGpu,
    PciTouch(virtio_touch::FixtureGesture),
    GoldfishPipe { holdout: bool },
    GoldfishRender {pattern:u8},
    GoldfishTriangle {pattern:u8},
    GoldfishTexture {pattern:u8},
    GoldfishConfig {pattern:u8},
    GoldfishFbo {pattern:u8},
    GoldfishHostDraw {pattern:u8},
}
impl Goal {
    fn cmdline(self) -> &'static [u8] {
        match self {
            Self::LinuxPid1 => BOOT_ARGS,
            Self::GoldfishPipe { .. } | Self::GoldfishRender { .. } | Self::GoldfishTriangle { .. } | Self::GoldfishTexture { .. } | Self::GoldfishConfig { .. } | Self::GoldfishFbo { .. } | Self::GoldfishHostDraw { .. } => GOLDFISH_BOOT_ARGS,
            Self::AospGoldfish | Self::AospRenderBootstrap | Self::AospEglBootstrap | Self::AospVisual | Self::AospHostVisual | Self::AospAddressSpace | Self::AospAddressService | Self::AospHostEgl | Self::AospHostContext | Self::AospHostGles => AOSP_GOLDFISH_BOOT_ARGS,
            Self::AospFirstStage => AOSP_BOOT_ARGS,
            Self::VirtioStorage => STORAGE_BOOT_ARGS,
            Self::PciStorage => PCI_STORAGE_BOOT_ARGS,
            Self::AospPciGpt => AOSP_PCI_BOOT_ARGS,
            Self::PciDualStorage | Self::PciConsole | Self::PciGpu | Self::PciTouch(_) | Self::PciAddressSpace => PCI_STORAGE_BOOT_ARGS,
            Self::AospMount | Self::AospSecondStage | Self::AospData | Self::AospHvcData | Self::AospGpu => AOSP_MOUNT_BOOT_ARGS,
        }
    }
    fn aosp_mount_lane(self) -> bool {
        matches!(self, Self::AospMount | Self::AospSecondStage | Self::AospData | Self::AospHvcData | Self::AospGpu | Self::AospGoldfish | Self::AospRenderBootstrap | Self::AospEglBootstrap | Self::AospVisual | Self::AospHostVisual | Self::AospAddressSpace | Self::AospAddressService | Self::AospHostEgl | Self::AospHostContext | Self::AospHostGles)
    }
    fn data_lane(self) -> bool { matches!(self,Self::AospData|Self::AospHvcData|Self::AospGpu|Self::AospGoldfish|Self::AospRenderBootstrap|Self::AospEglBootstrap|Self::AospVisual|Self::AospHostVisual|Self::AospAddressSpace|Self::AospAddressService|Self::AospHostEgl|Self::AospHostContext|Self::AospHostGles) }
    fn hvc_data_lane(self)->bool {matches!(self,Self::AospHvcData|Self::AospGpu|Self::AospGoldfish|Self::AospRenderBootstrap|Self::AospEglBootstrap|Self::AospVisual|Self::AospHostVisual|Self::AospAddressSpace|Self::AospAddressService|Self::AospHostEgl|Self::AospHostContext|Self::AospHostGles)}
    fn graphics_lane(self)->bool {matches!(self,Self::AospGpu|Self::AospGoldfish|Self::AospRenderBootstrap|Self::AospEglBootstrap|Self::AospVisual|Self::AospHostVisual|Self::AospAddressSpace|Self::AospAddressService|Self::AospHostEgl|Self::AospHostContext|Self::AospHostGles)}
    fn goldfish_lane(self)->bool {matches!(self,Self::GoldfishPipe { .. }|Self::GoldfishRender { .. }|Self::GoldfishTriangle { .. }|Self::GoldfishTexture { .. }|Self::GoldfishConfig { .. }|Self::GoldfishFbo { .. }|Self::GoldfishHostDraw { .. }|Self::AospGoldfish|Self::AospRenderBootstrap|Self::AospEglBootstrap|Self::AospVisual|Self::AospHostVisual|Self::AospAddressSpace|Self::AospAddressService|Self::AospHostEgl|Self::AospHostContext|Self::AospHostGles)}
    fn ram_size(self) -> usize { if self.data_lane() { DATA_RAM } else { RAM } }
    fn description(self) -> &'static str {
        match self {
            Self::LinuxPid1 => "Linux PID 1 proof",
            Self::GoldfishPipe { .. } => "Goldfish guest IRQ, exact pipe reading, and guest receipt",
            Self::GoldfishRender { .. } => "Goldfish Linux fixture real RGBA clear/scissor readback",
            Self::GoldfishTriangle { .. } => "Goldfish Linux fixture actual shader and triangle readback",
            Self::GoldfishTexture { .. } => "Goldfish Linux fixture sampled texture and alpha composition readback",
            Self::GoldfishConfig { .. } => "Goldfish Linux fixture real selected configuration and pixel readback",
            Self::GoldfishFbo { .. } => "Goldfish Linux fixture real framebuffer render-to-texture and pixel readback",
            Self::GoldfishHostDraw { .. } => "Goldfish Linux fixture actual Mesa system driver guest shader rendering",
            Self::AospFirstStage => "AOSP first-stage init log",
            Self::VirtioStorage => "guest VirtIO MMIO block proof",
            Self::PciStorage => "guest VirtIO PCI block proof",
            Self::AospPciGpt => "AOSP first-stage COM1 and stock PCI system GPT read proofs",
            Self::PciDualStorage => "guest VirtIO PCI dual-disk I/O proof",
            Self::AospMount => "genuine AOSP first-stage metadata/system/vendor mount proofs",
            Self::AospSecondStage => "genuine AOSP second-stage init plus both disks' I/O",
            Self::AospData => "stock AOSP late /data mount with actual userdata I/O",
            Self::AospHvcData => "stock AOSP late /data evidence from the HVC1 vold log",
            Self::AospGpu => "stock AOSP HVC1 /data and completed VirtIO GPU control command",
            Self::AospGoldfish => "stock AOSP HVC1 /data, VirtIO GPU control and the opengles pipe request",
            Self::AospRenderBootstrap => "stock AOSP HVC1 /data, VirtIO GPU control and Rust extension reply read",
            Self::AospEglBootstrap => "stock AOSP HVC1 /data, VirtIO GPU control and Rust EGL-unavailable diagnostic read",
            Self::AospVisual => "stock AOSP visual capture from actual complete guest scanout",
            Self::AospHostVisual => "stock AOSP system driver and actual complete guest scanout",
            Self::AospAddressService => "stock Goldfish allocator service and mapped BAR allocation",
            Self::AospAddressSpace => "stock Goldfish address-space driver and actual registered ping page",
            Self::PciAddressSpace => "real guest Goldfish PCI shared aperture read/write/zero reuse",
            Self::AospHostEgl => "stock AOSP real system EGL driver version and offscreen configuration read",
            Self::AospHostContext => "stock AOSP driver-backed EGL context, pbuffer, and binding read",
            Self::AospHostGles => "stock AOSP current-driver GLES error and integer receipts",
            Self::PciConsole => "guest two-port VirtIO PCI console proof",
            Self::PciGpu => "guest DRM page flip and exact VirtIO GPU 2D scanout",
            Self::PciTouch(_) => "exact guest evdev touch receipt through VirtIO PCI",
        }
    }
}

const PROOF: &[u8] = b"NATIVE_LINUX_PID1=1\n";
const COM1: u16 = 0x3f8;
const IRQ4: u32 = 4;

const KVM_CREATE_IRQCHIP: c_ulong = plain(0x60);
const KVM_CREATE_PIT2: c_ulong = operation(IOC_WRITE, 0x77, size_of::<Pit>());
const KVM_IRQ_LINE: c_ulong = operation(IOC_WRITE, 0x61, size_of::<IrqLine>());
const KVM_GET_SUPPORTED_CPUID: c_ulong = operation(IOC_READ | IOC_WRITE, 0x05, 8);
const KVM_SET_CPUID2: c_ulong = operation(IOC_WRITE, 0x90, 8);
const KVM_EXIT_MMIO: u32 = 6;
const MMIO_LEN: usize = 48;
const MMIO_IS_WRITE: usize = 52;
const MMIO_ADDR: usize = 32;
const MMIO_DATA: usize = 40;
const MAX_PIO_BYTES: usize = PAGE;

#[repr(C)]
struct Pit { flags:u32, pad:[u32;15] }
#[repr(C)]
struct IrqLine { irq:u32, level:u32 }
#[repr(C)]
#[derive(Copy,Clone,Default)]
struct CpuIdEntry {
    function:u32, index:u32, flags:u32, eax:u32, ebx:u32, ecx:u32, edx:u32, padding:[u32;3],
}
const CPU_LEAVES: usize = 256;
#[repr(C)]
struct CpuId {
    nent:u32, padding:u32, entries:[CpuIdEntry; CPU_LEAVES],
}

fn get<const N:usize>(input:&[u8],index:usize)->Result<[u8;N]> {
    input.get(index..index.checked_add(N).ok_or_else(||invalid("input offset overflow"))?)
        .and_then(|s|s.try_into().ok()).ok_or_else(||invalid("truncated Linux boot header"))
}
fn u16_at(i:&[u8],a:usize)->Result<u16>{Ok(u16::from_le_bytes(get(i,a)?))}
fn u32_at(i:&[u8],a:usize)->Result<u32>{Ok(u32::from_le_bytes(get(i,a)?))}
fn u64_at(i:&[u8],a:usize)->Result<u64>{Ok(u64::from_le_bytes(get(i,a)?))}
fn usize32(i:&[u8],a:usize)->Result<usize>{Ok(u32_at(i,a)? as usize)}
fn put32(p:&mut [u8],addr:usize,value:usize)->Result<()> {
    let v = u32::try_from(value).map_err(|_|invalid("32-bit guest address overflow"))?;
    p[addr..addr+4].copy_from_slice(&v.to_le_bytes());
    Ok(())
}

fn check_bootconfig(initrd: &[u8]) -> Result<&[u8]> {
    const MAGIC: &[u8] = b"#BOOTCONFIG\n";
    const CAP: usize = 32 * 1024;
    let trailer = initrd.strip_suffix(MAGIC)
        .ok_or_else(|| invalid("AOSP mount probe requires a bootconfig-appended trusted initramfs"))?;
    let end = trailer.len().checked_sub(8).ok_or_else(|| invalid("truncated bootconfig trailer"))?;
    let length = usize32(trailer, end)?;
    let expected = u32_at(trailer, end+4)?;
    let start = end.checked_sub(length).filter(|&n|n>=6 && (1..=CAP).contains(&length))
        .ok_or_else(|| invalid("bootconfig trailer length outside byte budget"))?;
    let data = &initrd[start..end];
    let actual = data.iter().fold(0u32, |sum, &byte| sum.wrapping_add(u32::from(byte)));
    if expected != actual || !data.ends_with(&[0]) {
        return Err(invalid("bootconfig trailer checksum or termination invalid"));
    }
    Ok(data)
}

fn stock_goldfish_bootconfig(text:&[u8])->bool {
    // Pin the exact shape generated by the stock fixture helper. It verifies
    // the actual image/archive and original vbmeta fields independently in CI.
    // No unreviewed guest boot flag (including graphics or security overrides)
    // is accepted in this particular diagnostic lane.
    let Some(nul)=text.iter().position(|&b|b==0) else {return false;};
    if text[nul..].iter().any(|&b|b!=0) || !text[..nul].ends_with(b"\n") {return false;}
    let Ok(body)=std::str::from_utf8(&text[..nul]) else {return false;};
    let mut seen=0u8;
    for row in body.split_terminator('\n') {
        let Some((key,value))=row.split_once(" = \"") else {return false;};
        let Some(value)=value.strip_suffix('"') else {return false;};
        let bit=match (key,value) {
            ("androidboot.hardware","ranchu")=>1,
            ("androidboot.boot_devices","pci0000:00/0000:00:03.0 pci0000:00/0000:00:06.0")=>2,
            ("androidboot.vbmeta.size",v) if (1..=8).contains(&v.len())
                && !v.starts_with('0') && v.bytes().all(|b|b.is_ascii_digit())=>4,
            ("androidboot.vbmeta.hash_alg","sha256")=>8,
            ("androidboot.vbmeta.digest",v) if v.len()==64
                && v.bytes().all(|b|b.is_ascii_digit() || (b'a'..=b'f').contains(&b))=>16,
            ("androidboot.logcat",_) if row.as_bytes()==&aosp_graphics_log::PROPERTY_LINE[..aosp_graphics_log::PROPERTY_LINE.len()-1]=>32,
            _=>return false,
        };
        if seen&bit!=0 {return false;}
        seen|=bit;
    }
    seen==63
}

struct Layout {
    file_start:usize, payload_bytes:usize, load:usize, initrd:usize, zero:[u8;PAGE],
}
impl Layout {
    fn parse(image:&[u8],initrd:&[u8],goal: Goal)->Result<Self> {
        let ram = goal.ram_size();
        if get::<2>(image,0x1fe)?!=[0x55,0xaa] || get::<4>(image,0x202)?!=*b"HdrS" {
            return Err(invalid("not an x86 Linux bzImage boot header"));
        }
        if u16_at(image,0x206)?<0x20c || get::<1>(image,0x211)?[0]&1==0 || u16_at(image,0x236)?&1==0 {
            return Err(invalid("requires a high-loaded x86-64 bzImage with boot protocol 2.12 or newer"));
        }
        if !initrd.starts_with(b"070701") && !initrd.starts_with(b"070702") {
            return Err(invalid("requires the trusted newc initramfs fixture (uncompressed)"));
        }
        if goal.aosp_mount_lane() {
            let text=check_bootconfig(initrd)?;
            if matches!(goal,Goal::AospGoldfish|Goal::AospRenderBootstrap|Goal::AospEglBootstrap|Goal::AospVisual|Goal::AospHostVisual|Goal::AospAddressSpace|Goal::AospAddressService|Goal::AospHostEgl|Goal::AospHostContext|Goal::AospHostGles) && !stock_goldfish_bootconfig(text) {
                return Err(invalid("AOSP Goldfish probe requires the exact stock fixture bootconfig fields"));
            }
            if goal==Goal::AospGpu && !aosp_graphics_log::fixed_property_present(text) {
                return Err(invalid("AOSP GPU probe requires the exact fixed graphics HVC bootconfig filter"));
            }
            if goal==Goal::AospHvcData {
                let mut declarations=text.split_inclusive(|b|*b==b'\n').filter(|line|
                    line.starts_with(b"androidboot.logcat "));
                if declarations.next()!=Some(aosp_hvc_log::PROPERTY_LINE) || declarations.next().is_some() {
                    return Err(invalid("AOSP HVC probe requires the exact fixed vold-only bootconfig logcat filter"));
                }
            }
        }
        let version_header_end=0x202 + get::<1>(image,0x201)?[0] as usize;
        if !(0x264..=0x302).contains(&version_header_end) {
            return Err(invalid("unsupported setup header length"));
        }
        let sectors=get::<1>(image,HEADER)?[0] as usize;
        let file_start=(1+if sectors==0{4}else{sectors})*512;
        if version_header_end>file_start || file_start>=image.len(){
            return Err(invalid("bzImage protected-mode payload is absent"));
        }
        let paragraphs=usize32(image,0x1f4)?;
        let rounded=paragraphs.checked_mul(16).filter(|n|*n>0).ok_or_else(||invalid("protected payload size overflow"))?;
        let available=image.len()-file_start;
        if rounded>available.saturating_add(15){return Err(invalid("bzImage protected payload is truncated"));}
        let payload_bytes=rounded.min(available);
        let runtime_bytes=usize32(image,0x260)?;
        if !(payload_bytes..=ram/2).contains(&runtime_bytes){
            return Err(invalid("protected payload and init_size cannot fit the bounded guest"));
        }

        let load=if get::<1>(image,0x234)?[0]!=0 {
            let align=usize32(image,0x230)?;
            if !align.is_power_of_two() || !(PAGE..=ram).contains(&align){return Err(invalid("bad relocatable kernel alignment"));}
            let prefer=usize::try_from(u64_at(image,0x258)?).map_err(|_|invalid("kernel preferred address does not fit"))?;
            let base=prefer.max(LOW_BOUNDARY);
            base.checked_add(align-1).map(|addr|addr & !(align-1)).ok_or_else(||invalid("kernel load address overflow"))?
        } else {
            // The bounded fixture supports the conventional location for fixed bzImage.
            let address=usize32(image,0x214)?;
            if address!=LOW_BOUNDARY{return Err(invalid("unsupported nonrelocatable kernel address"));}
            address
        };
        let image_end=load.checked_add(runtime_bytes).ok_or_else(||invalid("kernel placement overflow"))?;
        let init_limit=usize32(image,0x22c)?.saturating_add(1).min(ram);
        let init_location=init_limit.checked_sub(initrd.len()).map(|end|end & !(PAGE-1))
            .ok_or_else(||invalid("initramfs will not fit under initrd_addr_max"))?;
        if load<LOW_BOUNDARY || image_end>init_location || init_location>=ram {
            return Err(invalid("kernel/initramfs placement overlaps or exceeds guest RAM"));
        }
        if goal.cmdline().len() > usize32(image,0x238)?.saturating_add(1) {
            return Err(invalid("kernel command buffer is too short"));
        }

        let mut zero=[0u8;PAGE];
        zero[HEADER..version_header_end].copy_from_slice(image.get(HEADER..version_header_end).ok_or_else(||invalid("setup header is truncated"))?);
        zero[0x210]=0xff; // unspecified boot loader ID
        put32(&mut zero,0x214,load)?;
        put32(&mut zero,0x228,CMDLINE)?;
        put32(&mut zero,0x218,init_location)?;
        put32(&mut zero,0x21c,initrd.len())?;
        let ordinary = [
            (0u64,LEGACY_RAM_END,1u32),
            (LEGACY_RAM_END,LOW_BOUNDARY as u64-LEGACY_RAM_END,2),
            (LOW_BOUNDARY as u64,(ram-LOW_BOUNDARY) as u64,1),
        ];
        let acpi = [
            ordinary[0],
            (LEGACY_RAM_END,goldfish_acpi::ACPI_BASE-LEGACY_RAM_END,2),
            (goldfish_acpi::ACPI_BASE,goldfish_acpi::ACPI_TABLE_SIZE,3),
            (goldfish_acpi::ACPI_NVS_BASE,goldfish_acpi::ACPI_NVS_SIZE,4),
            (
                goldfish_acpi::ACPI_NVS_BASE+goldfish_acpi::ACPI_NVS_SIZE,
                LOW_BOUNDARY as u64-goldfish_acpi::ACPI_NVS_BASE-goldfish_acpi::ACPI_NVS_SIZE,
                2,
            ),
            ordinary[2],
        ];
        let entries: &[_] = if goal.goldfish_lane() {
            zero[0x70..0x78].copy_from_slice(&goldfish_acpi::ACPI_BASE.to_le_bytes());
            &acpi
        } else {
            &ordinary
        };
        zero[0x1e8]=entries.len() as u8;
        for (n,&(addr,len,kind)) in entries.iter().enumerate() {
            let row=0x2d0+n*20;
            zero[row..row+8].copy_from_slice(&addr.to_le_bytes());
            zero[row+8..row+16].copy_from_slice(&len.to_le_bytes());
            zero[row+16..row+20].copy_from_slice(&kind.to_le_bytes());
        }
        Ok(Self {file_start,payload_bytes,load,initrd:init_location,zero})
    }
}

fn load_file(path:&Path,limit:usize)->Result<Vec<u8>>{
    let file=File::open(path).map_err(|e|at("open Linux fixture",e))?;
    let meta=file.metadata()?;
    if !meta.is_file() || meta.len()==0 || meta.len()>limit as u64 {
        return Err(invalid("Linux fixture must be a nonempty regular file within the size budget"));
    }
    let mut out=Vec::new();
    file.take(limit as u64+1).read_to_end(&mut out)?;
    if out.is_empty() || out.len()>limit {return Err(invalid("Linux fixture exceeds the size budget"));}
    Ok(out)
}
fn mock_gdt()->[u8;32]{
    let mut gdt=[0u8;32];
    gdt[16..24].copy_from_slice(&0x00cf_9b00_0000_ffff_u64.to_le_bytes());
    gdt[24..32].copy_from_slice(&0x00cf_9300_0000_ffff_u64.to_le_bytes());
    gdt
}
impl Mapping {
    fn put(&mut self,offset:usize,data:&[u8])->Result<()>{
        if offset.checked_add(data.len()).map_or(true,|end|end>self.length){
            return Err(invalid("guest mapping write is out of bounds"));
        }
        // SAFETY: range checked; write is in bounds and src does not alias this private mapping.
        unsafe {ptr::copy_nonoverlapping(data.as_ptr(),self.pointer.as_ptr().add(offset),data.len());}
        Ok(())
    }
    fn read_dynamic(&self,offset:usize,len:usize)->Result<Vec<u8>>{
        if len>MAX_PIO_BYTES || offset.checked_add(len).map_or(true,|n|n>self.length){
            return Err(invalid("KVM variable transfer exceeds the mapping"));
        }
        // SAFETY: range checked; KVM_RUN has exited, mapped bytes are read volatile.
        Ok((0..len).map(|n|unsafe {ptr::read_volatile(self.pointer.as_ptr().add(offset+n))}).collect())
    }
}
impl virtio_block::Memory for Mapping {
    fn size(&self) -> usize { self.length }
    fn read<const N: usize>(&self, address: usize) -> Result<[u8;N]> {
        Mapping::read(self, address)
    }
    fn write(&mut self, address: usize, data: &[u8]) -> Result<()> { self.put(address, data) }
}

fn flat(selector:u16,seg_type:u8)->Segment {
    Segment{base:0,limit:u32::MAX,selector,seg_type,present:1,dpl:0,db:1,s:1,l:0,g:1,avl:0,unusable:0,padding:0}
}
fn setup_protected_cpu(kvm:&File,vcpu:&File,load:usize)->Result<()>{
    let mut cpuid=CpuId{nent:CPU_LEAVES as u32,padding:0,entries:[CpuIdEntry::default();CPU_LEAVES]};
    with_output(kvm,KVM_GET_SUPPORTED_CPUID,&mut cpuid).map_err(|e|at("KVM_GET_SUPPORTED_CPUID",e))?;
    if cpuid.nent as usize>CPU_LEAVES || cpuid.nent==0{return Err(invalid("unexpected CPUID entry count"));}
    if !cpuid.entries[..cpuid.nent as usize].iter().any(|leaf|leaf.function==0x80000001 && leaf.edx&(1<<29)!=0){
        return Err(invalid("KVM does not advertise guest x86-64 long mode"));
    }
    with_input(vcpu,KVM_SET_CPUID2,&cpuid).map_err(|e|at("KVM_SET_CPUID2",e))?;

    let mut sregs=SystemRegisters::default();
    with_output(vcpu,KVM_GET_SREGS,&mut sregs).map_err(|e|at("KVM_GET_SREGS",e))?;
    sregs.gdt=Table{base:GDT as u64,limit:31,padding:[0;3]};
    sregs.idt=Table::default();
    sregs.cs=flat(0x10,0xb);sregs.ds=flat(0x18,3);sregs.es=flat(0x18,3);
    sregs.ss=flat(0x18,3);sregs.fs=flat(0x18,3);sregs.gs=flat(0x18,3);
    sregs.cr0=(sregs.cr0 & !((1<<31)|(1<<30)|(1<<29)))|1; // PG=0, PE=1
    sregs.cr3=0;sregs.cr4=0;sregs.efer=0;
    with_input(vcpu,KVM_SET_SREGS,&sregs).map_err(|e|at("KVM_SET_SREGS (protected mode)",e))?;
    let regs=Registers{rip:load as u64,rsi:PARAMS as u64,rsp:STACK,rflags:2,..Registers::default()};
    with_input(vcpu,KVM_SET_REGS,&regs).map_err(|e|at("KVM_SET_REGS (Linux entry)",e))
}
#[derive(Default)]
struct Uart {
    ier:u8, lcr:u8, mcr:u8, scr:u8, dll:u8, dlm:u8, fifo:bool, thre:bool, asserted:bool,
    rx:VecDeque<u8>,
}
impl Uart {
    fn dlab(&self)->bool{self.lcr&0x80!=0}
    fn rx_pending(&self)->bool{!self.rx.is_empty() && self.ier&1!=0}
    fn tx_pending(&self)->bool{self.thre && self.ier&2!=0}
    fn irq(&self)->bool{self.mcr&8!=0 && (self.rx_pending()||self.tx_pending())}
    fn read(&mut self,reg:u8)->u8{
        match reg {
            0 if self.dlab()=>self.dll,
            0=>self.rx.pop_front().unwrap_or(0),
            1 if self.dlab()=>self.dlm,
            1=>self.ier,
            2=>{
                let flags=if self.fifo{0xc0}else{0};
                flags | if self.rx_pending(){4}
                        else if self.tx_pending(){self.thre=false;2}
                        else {1}
            },
            3=>self.lcr,
            4=>self.mcr,
            5=>0x60 | u8::from(!self.rx.is_empty()),
            6 if self.mcr&0x10!=0=>((self.mcr&2)<<3)|((self.mcr&1)<<5)|((self.mcr&12)<<4),
            6=>0xb0,
            7=>self.scr,
            _=>0xff,
        }
    }
    fn write(&mut self,reg:u8,value:u8)->Option<u8>{
        match reg {
            0 if self.dlab()=>self.dll=value,
            0=>{
                self.thre=true; // transmitter drains immediately; no host-connected endpoint
                if self.mcr&0x10!=0 {
                    let cap=if self.fifo{16}else{1};
                    if self.rx.len()<cap{self.rx.push_back(value);}
                }else {return Some(value);}
            },
            1 if self.dlab()=>self.dlm=value,
            1=>{
                if self.ier&2==0 && value&2!=0{self.thre=true;}
                self.ier=value&0xf;
            },
            2=>{
                self.fifo=value&1!=0;
                if value&2!=0{self.rx.clear();}
                if value&4!=0{self.thre=true;}
            },
            3=>self.lcr=value,
            4=>self.mcr=value&0x1f,
            7=>self.scr=value,
            _=>{}
        }
        None
    }
    fn sync_irq(&mut self,vm:&File)->Result<()>{
        let requested=self.irq();
        if requested!=self.asserted{
            with_input(vm,KVM_IRQ_LINE,&IrqLine{irq:IRQ4, level:u32::from(requested)})
                .map_err(|e|at("KVM_IRQ_LINE (COM1)",e))?;
            self.asserted=requested;
        }
        Ok(())
    }
}
// Decode a complete kernel printk line, not a substring in arbitrary serial bytes.
// printk.time=1 requests a timestamp; kernels configured for caller tagging may add [T1].
fn kernel_log_body(line: &[u8]) -> Option<&str> {
    kernel_log_body_task(line, false)
}
fn kernel_log_body_task(line: &[u8], allow_other_processes: bool) -> Option<&str> {
    let mut rest = std::str::from_utf8(line).ok()?.trim_end_matches('\r');
    if rest.starts_with('<') {
        let (priority, payload) = rest[1..].split_once('>')?;
        if priority.is_empty() || priority.len()>3 || !priority.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        rest = payload;
    }
    let (time, payload) = rest.strip_prefix('[')?.split_once(']')?;
    let (seconds, micros) = time.trim().split_once('.')?;
    let decimal = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !decimal(seconds) || !decimal(micros) {
        return None;
    }
    let body = payload.trim_start_matches(' ');
    if let Some(caller) = body.strip_prefix('[') {
        let (tag, body) = caller.split_once(']')?;
        let tag = tag.trim();
        if tag != "T1" && !(allow_other_processes && tag.strip_prefix('T').is_some_and(decimal)) {
            return None;
        }
        return Some(body.trim_start_matches(' '));
    }
    Some(body)
}

const META_MOUNT: u8 = 1;
const SYSTEM_MOUNT: u8 = 2;
const VENDOR_MOUNT: u8 = 4;
const ALL_MOUNTS: u8 = META_MOUNT | SYSTEM_MOUNT | VENDOR_MOUNT;

fn fs_mgr_mount_success(body: &str) -> Option<u8> {
    // First-stage init's libfs_mgr emits this only after an actual mount(2) call.
    // Source and target must match a stock filesystem. Do not accept overlayfs,
    // attempts, standalone ext4 messages, or generic substring success labels.
    let body = body.strip_prefix("init: ").unwrap_or(body);
    let msg = body.strip_prefix("[libfs_mgr]")?.trim_start();
    let (fields, result) = msg.strip_prefix("__mount(source=")?.split_once(")=")?;
    if result != "0" && !result.strip_prefix("0:").is_some_and(|v| v.starts_with(' ')) {
        return None;
    }
    let (source, rest) = fields.split_once(",target=")?;
    let (target, kind) = rest.split_once(",type=")?;
    let dm = source.strip_prefix("/dev/block/dm-").or_else(||source.strip_prefix("/dev/dm-"))
        .is_some_and(|suffix| !suffix.is_empty() && suffix.bytes().all(|byte| byte.is_ascii_digit()));
    match (target, kind) {
        ("/metadata","ext4")
            if source == "/dev/block/pci/pci0000:00/0000:00:06.0/by-name/metadata" =>
        { Some(META_MOUNT) }
        ("/system","ext4"|"erofs") if dm => Some(SYSTEM_MOUNT),
        ("/vendor","ext4"|"erofs") if dm => Some(VENDOR_MOUNT),
        _ => None,
    }
}

fn fs_mgr_data_mount_success(body: &str) -> bool {
    // Stock fstab requires metadata encryption. A bare vdc mount can be merely
    // a transient read-only fs_mgr probe, not the final /data mapping.
    let Some(payload) = body.strip_prefix("vold: ").or_else(||body.strip_prefix("init: ")) else { return false; };
    let Some(payload) = payload.strip_prefix("[libfs_mgr]") else { return false; };
    let Some((fields, result)) = payload.trim_start().strip_prefix("__mount(source=").and_then(|s|s.split_once(")="))
        else { return false; };
    if result != "0" && result != "0: Success" { return false; }
    let Some(source) = fields.strip_suffix(",target=/data,type=ext4") else { return false; };
    source.strip_prefix("/dev/block/dm-").or_else(||source.strip_prefix("/dev/dm-"))
        .is_some_and(|suffix| !suffix.is_empty() && suffix.bytes().all(|b|b.is_ascii_digit()))
}

#[derive(Default)]
struct AospLog {
    line: Vec<u8>,
    overflow: bool,
    proof: Option<String>,
    diagnostics: usize,
    pci_probe: bool,
    panic: bool,
    mounts: bool,
    mounted: u8,
    second_stage: bool,
    data_probe: bool,
    data_mounted: bool,
    late_diag: usize,
    data_trace_bytes: usize,
    graphics: Option<aosp_graphics_log::Graphics>,
}
impl AospLog {
    fn receive(&mut self, byte: u8) {
        const MAX_LINE: usize = 384;
        let max_diagnostics = if self.mounts { 128 } else { 18 };
        if byte != b'\n' {
            if self.line.len() < MAX_LINE {
                self.line.push(byte);
            } else {
                self.overflow = true;
            }
            return;
        }
        if !self.overflow {
            if let Some(body) = kernel_log_body(&self.line) {
                self.panic |= body.starts_with("Kernel panic");
                if body == AOSP_FIRST_STAGE_LOG {
                    if self.proof.is_none() {
                        self.proof = std::str::from_utf8(&self.line).ok()
                            .map(|s| s.trim_end_matches('\r').to_owned());
                    }
                }
                if self.mounts && self.proof.is_some() && body == AOSP_SECOND_STAGE_LOG && !self.second_stage {
                    let line = String::from_utf8_lossy(&self.line);
                    eprintln!("AOSP guest COM1 second-stage evidence: {}", line.trim_end_matches('\r'));
                    self.second_stage = true;
                }
                let mount = (self.mounts && self.proof.is_some()).then(|| fs_mgr_mount_success(body)).flatten();
                if let Some(bit) = mount {
                    if self.mounted & bit == 0 {
                        let safe = String::from_utf8_lossy(&self.line);
                        eprintln!("AOSP guest COM1 mount evidence: {}", safe.trim_end_matches('\r').chars()
                            .filter(|c| !c.is_control()).collect::<String>());
                        self.mounted |= bit;
                    }
                } else if body != AOSP_FIRST_STAGE_LOG && self.diagnostics < max_diagnostics &&
                    (body.starts_with("Run /init as init process") ||
                     body.starts_with("Failed to execute /init") ||
                     body.starts_with("Kernel panic") ||
                     body.starts_with("init: ") ||
                     (self.pci_probe && ["pci 0000:00:03.0:", "pci 0000:00:06.0:", "virtio_blk ", "vda: ", "vdb: "]
                         .iter().any(|prefix| body.starts_with(prefix))) ||
                     (self.mounts && ["[libfs_mgr]", "SELinux policy", "dlkm"]
                         .iter().any(|fragment| body.contains(fragment)))) {
                    // Selected guest diagnostics are bounded and never treated as proof.
                    let safe: String = body.chars().filter(|c| !c.is_control()).collect();
                    eprintln!("AOSP guest COM1: {safe}");
                    self.diagnostics += 1;
                }
            }
        }
        if self.data_probe && self.second_stage && !self.overflow {
            // The external watchdog can end a silent KVM_RUN without unwinding.
            // Stream a hard-capped, sanitized serial transcript as it happens;
            // it is diagnostic only, never accepts a success marker on its own.
            const DATA_TRACE_LIMIT: usize = 384 * 1024;
            if self.graphics.is_none() && self.data_trace_bytes < DATA_TRACE_LIMIT {
                let safe: String = String::from_utf8_lossy(&self.line).chars()
                    .filter(|c| !c.is_control()).collect();
                if self.data_trace_bytes + safe.len() + 32 <= DATA_TRACE_LIMIT {
                    eprintln!("AOSP guest COM1 raw: {safe}");
                    self.data_trace_bytes += safe.len() + 32;
                }
            }
            if let Some(body) = kernel_log_body_task(&self.line, true) {
                if let Some(g)=&mut self.graphics{g.com1(body);}
                if !self.data_mounted && fs_mgr_data_mount_success(body) {
                    let line = String::from_utf8_lossy(&self.line);
                    eprintln!("AOSP guest COM1 /data mount evidence: {}", line.trim_end_matches('\r'));
                    self.data_mounted = true;
                }
                let relevant = ["/data", "vold", "keymint", "KeyMint", "keystore", "zygote", "apexd", "dm-default-key"];
                if self.late_diag < 96 && relevant.iter().any(|word| body.contains(word)) {
                    let safe: String = body.chars().filter(|c| !c.is_control()).collect();
                    eprintln!("AOSP guest COM1 late storage: {safe}");
                    self.late_diag += 1;
                }
            }
        }
        self.line.clear();
        self.overflow = false;
    }
}

impl virtio_console::GuestMemory for Mapping {
    fn size(&self)->usize { self.length }
    fn read(&self,addr:usize,out:&mut [u8])->Result<()> {
        out.copy_from_slice(&self.read_dynamic(addr,out.len())?);
        Ok(())
    }
    fn write(&mut self,addr:usize,bytes:&[u8])->Result<()> { self.put(addr,bytes) }
}

#[derive(Default)]
struct ConsoleMarker {
    line: Vec<u8>,
    outside_budget: bool,
    proof: bool,
    holdout: bool,
    captured: u64,
}
impl ConsoleMarker {
    fn receive(&mut self, bytes:&[u8]) {
        self.captured=self.captured.saturating_add(bytes.len() as u64);
        for &byte in bytes {
            if byte==b'\n' {
                if !self.outside_budget {
                    let line=self.line.strip_suffix(b"\r").unwrap_or(&self.line);
                    self.proof|=line==CONSOLE_HVC1_PROOF;
                    self.holdout|=line==CONSOLE_HVC1_HOLDOUT;
                }
                self.line.clear();
                self.outside_budget=false;
            } else if self.line.len()<64 { self.line.push(byte); }
            else { self.outside_budget=true; }
        }
    }
}

struct ConsoleRun {
    pci: virtio_pci::Pci,
    device: virtio_console::Console,
    marker: ConsoleMarker,
}
impl ConsoleRun {
    fn new() -> Self {
        Self {pci:virtio_pci::Pci::output_console(),device:virtio_console::Console::default(),marker:ConsoleMarker::default()}
    }
    fn observe(&mut self, pio:bool)->Result<bool> {
        self.marker.receive(&self.device.take_diagnostic());
        let discarded=self.device.discarded_hvc0_bytes();
        if !pio || discarded==0 || self.marker.captured==0 {return Ok(false);}
        if self.marker.holdout {
            return Err(invalid(format!(
                "VirtIO PCI console wrong-port holdout: discarded hvc0 bytes={discarded}, captured hvc1 bytes={}, real hvc1 receipt was HOLDOUT",
                self.marker.captured
            )));
        }
        if !self.marker.proof { return Ok(false); }
        eprintln!("VirtIO PCI console evidence: 0000:00:07.0 discarded hvc0 bytes={discarded}, captured hvc1 bytes={}, exact NATIVE_VIRTIO_CONSOLE_HVC1=1",
            self.marker.captured);
        Ok(true)
    }
}

impl virtio_gpu_2d::GuestMemory for Mapping {
    fn size(&self)->usize {self.length}
    fn read(&self,addr:usize,out:&mut [u8])->Result<()> {
        if addr.checked_add(out.len()).map_or(true, |end|end>self.length) {
            return Err(invalid("GPU DMA transfer exceeds registered guest RAM"));
        }
        // The generic variable read helper caps each piece at a PIO page.
        // A valid 2D DMA backing span can cover multiple such pages.
        for (i,chunk) in out.chunks_mut(MAX_PIO_BYTES).enumerate() {
            chunk.copy_from_slice(&self.read_dynamic(addr + i*MAX_PIO_BYTES,chunk.len())?);
        }
        Ok(())
    }
}
impl virtio_gpu_transport::GuestMemory for Mapping {
    fn write(&mut self,addr:usize,data:&[u8])->Result<()> {self.put(addr,data)}
}

fn write_fresh_frame(path:&Path, bytes:&[u8])->Result<()> {
    // Only the user-explicit destination, newly created as regular data;
    // no preexisting file, symlink or device can be replaced.
    let mut output=OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)
        .map_err(|e|at("create fresh GPU RGBA evidence file",e))?;
    output.write_all(bytes).and_then(|()|output.sync_data()).map_err(|e|at("write GPU RGBA evidence",e))
}

struct GpuRun {
    pci:virtio_pci::Pci,
    device:virtio_gpu_transport::Transport,
    checked_generation:u64,
}
impl GpuRun {
    fn new()->Self {
        Self {pci:virtio_pci::Pci::gpu_2d(),device:virtio_gpu_transport::Transport::default(),checked_generation:0}
    }
    fn observe(&mut self,pio:bool,output:Option<&Path>)->Result<bool> {
        let core=self.device.core();
        if !pio || core.transfers()==0 || core.flushes_to_scanout()==0 {return Ok(false);}
        let Some(frame)=core.frame() else {return Ok(false);};
        if self.checked_generation==frame.generation {return Ok(false);}
        self.checked_generation=frame.generation;
        match gpu_frame_proof::classify(&frame) {
            gpu_frame_proof::ResultFrame::Other=>Ok(false),
            gpu_frame_proof::ResultFrame::Expected=>{
                if let Some(path)=output{write_fresh_frame(path,frame.rgba)?;}
                eprintln!("VirtIO PCI GPU frame evidence: 0000:00:02.0 640x480 RGBA, exact expected pixels, real DRM page flip");
                Ok(true)
            }
            gpu_frame_proof::ResultFrame::Holdout=>{
                if let Some(path)=output{write_fresh_frame(path,frame.rgba)?;}
                Err(invalid("VirtIO PCI GPU exact holdout: 0000:00:02.0 640x480 RGBA, changed red at 320,240 after real DRM page flip"))
            }
        }
    }
}

impl virtio_touch::GuestMemory for Mapping {
    fn size(&self) -> usize { self.length }
    fn read(&self, addr: usize, out: &mut [u8]) -> Result<()> {
        out.copy_from_slice(&self.read_dynamic(addr, out.len())?);
        Ok(())
    }
    fn write(&mut self, addr: usize, data: &[u8]) -> Result<()> { self.put(addr, data) }
}

const TOUCH_ARM_PORT: u16 = 0xea;
const TOUCH_ARM: &[u8] = b"NATIVE_VIRTIO_TOUCH_ARM=1";
const TOUCH_RECEIPT: &[u8] = b"NATIVE_VIRTIO_TOUCH=1";
const TOUCH_HOLDOUT_RECEIPT: &[u8] = b"NATIVE_VIRTIO_TOUCH_HOLDOUT=1";

#[derive(Default)]
struct TouchLine {
    bytes: [u8; 32],
    len: usize,
    overflow: bool,
}
impl TouchLine {
    fn receive(&mut self, value: u8) -> Option<&[u8]> {
        if value == b'\n' {
            let n = std::mem::take(&mut self.len);
            return (!std::mem::take(&mut self.overflow)).then_some(&self.bytes[..n]);
        }
        if self.len < self.bytes.len() {
            self.bytes[self.len] = value;
            self.len += 1;
        } else {
            self.overflow = true;
        }
        None
    }
}

struct TouchRun {
    pci: virtio_pci::Pci,
    device: virtio_touch::TouchInput,
    fixture: virtio_touch::FixtureGesture,
    arm: TouchLine,
    proof: TouchLine,
    pending_arm: bool,
    armed: bool,
    receipt: Option<virtio_touch::FixtureGesture>,
}
impl TouchRun {
    fn new(fixture: virtio_touch::FixtureGesture) -> Self {
        Self {
            pci: virtio_pci::Pci::fixture_touch(),
            device: virtio_touch::TouchInput::default(),
            fixture, arm: TouchLine::default(), proof: TouchLine::default(),
            pending_arm: false, armed: false, receipt: None,
        }
    }
    fn accept(&mut self, port: u16, value: u8) -> Result<()> {
        use virtio_touch::FixtureGesture::{Exact, WrongX};
        match port {
            TOUCH_ARM_PORT if self.arm.receive(value)==Some(TOUCH_ARM) => {
                if self.pending_arm || self.armed {
                    return Err(invalid("VirtIO touch guest attempted to arm the fixture more than once"));
                }
                self.pending_arm=true;
            }
            DEBUG_PORT => {
                let Some(line)=self.proof.receive(value) else {return Ok(());};
                let case=match line {
                    TOUCH_RECEIPT => Exact,
                    TOUCH_HOLDOUT_RECEIPT => WrongX,
                    _=>return Ok(()),
                };
                if !self.armed || self.device.delivered_events()!=virtio_touch::EVENT_COUNT {
                    return Err(invalid("VirtIO touch guest receipt preceded a completed six-event delivery"));
                }
                if self.receipt.replace(case).is_some() {
                    return Err(invalid("VirtIO touch guest sent more than one proof receipt"));
                }
            }
            _=>{}
        }
        Ok(())
    }
    fn observe(&mut self, ram: &mut impl virtio_touch::GuestMemory) -> Result<bool> {
        use virtio_touch::FixtureGesture::{Exact, WrongX};
        if self.pending_arm {
            if !self.pci.mmio_enabled() || !self.pci.bus_master_enabled() {
                return Err(invalid("VirtIO touch arm before PCI memory and bus mastering were enabled"));
            }
            self.device.arm_fixture_gesture(ram,self.fixture).map_err(|e|at("VirtIO touch guest arm",e))?;
            self.pending_arm=false;
            self.armed=true;
        }
        let Some(case)=self.receipt else {return Ok(false);};
        eprintln!("VirtIO PCI touch evidence: 0000:00:08.0 delivered 6 events after guest arm");
        let line=if case==Exact {TOUCH_RECEIPT} else {TOUCH_HOLDOUT_RECEIPT};
        let line=std::str::from_utf8(line).expect("static ASCII receipt");
        eprintln!("VirtIO PCI touch guest receipt: {line}");
        if case!=self.fixture {
            return Err(invalid("VirtIO touch guest receipt does not match the selected fixture case"));
        }
        if case==WrongX {
            return Err(invalid("VirtIO touch holdout reached guest, but the first X coordinate differs"));
        }
        Ok(true)
    }
}

struct CompanionPci {
    transport: virtio_pci::Pci,
    disk: virtio_block::Device,
}
impl CompanionPci {
    fn metadata(disk:virtio_block::Device) -> Self { Self {transport:virtio_pci::Pci::metadata(),disk} }
    fn cache(disk:virtio_block::Device) -> Self { Self {transport:virtio_pci::Pci::cache(),disk} }
    fn userdata(disk:virtio_block::Device) -> Self { Self {transport:virtio_pci::Pci::userdata(),disk} }
}

// An actual additional KVM memory slot backs only the fixed BAR1 aperture;
// never translate a guest-provided value into a host pointer. The PCI
// command register controls whether the slot is visible to the vCPU.
struct AddressRun {
    pci:goldfish_address_space_pci::AddressPci,
    model:goldfish_address_space::AddressSpace,
    backing:Mapping,
    config:u32,
    mapped:bool,
    linux:bool,
    configured_reported:bool,
    handle_reported:bool,
    service:bool,
    service_open_reported:bool,
    service_map_reported:bool,
    service_write_reported:bool,
    last_sample:Option<Instant>,
}
struct AddressMemory<'a>{ram:&'a mut Mapping,backing:&'a mut Mapping}
impl goldfish_address_space::AddressSpaceMemory for AddressMemory<'_>{
    fn zero_aperture(&mut self,offset:u64,len:usize)->bool {
        let Ok(start)=usize::try_from(offset)else{return false;};
        if !start.checked_add(len).is_some_and(|end|end<=self.backing.length){return false;}
        // SAFETY: this is a bounded slice of the VM-owned aperture. The
        // sole vCPU is stopped in its MMIO exit during the host zero.
        unsafe{ptr::write_bytes(self.backing.pointer.as_ptr().add(start),0,len);}
        true
    }
    fn writable_guest_ram(&self,gpa:u64,len:usize)->bool{
        usize::try_from(gpa).ok().filter(|&start|start>=LOW_BOUNDARY).and_then(|start|start.checked_add(len).filter(|&end|end<=self.ram.length)).is_some()
    }
    fn read_guest_ping(&mut self,gpa:u64)->Option<[u8;goldfish_address_space::PING_BYTES]>{
        let start=usize::try_from(gpa).ok()?;
        if !self.writable_guest_ram(gpa,goldfish_address_space::PING_BYTES){return None;}
        self.ram.read::<{goldfish_address_space::PING_BYTES}>(start).ok()
    }
    fn write_guest_ping(&mut self,gpa:u64,record:&[u8;goldfish_address_space::PING_BYTES])->bool{
        // Synchronous mailbox copied during MMIO; the stock driver enables
        // memory decoding, not bus mastering. Both directions are bounded RAM.
        self.writable_guest_ram(gpa,record.len())&&self.ram.put(gpa as usize,record).is_ok()
    }
}
impl AddressRun{
    fn new(linux:bool)->Result<Self>{
        use goldfish_address_space_pci::{AREA_BASE,AREA_SIZE};
        let length=usize::try_from(AREA_SIZE).map_err(|_|invalid("Goldfish aperture length"))?;
        let backing=Mapping::new(length,MAP_PRIVATE|MAP_ANONYMOUS,-1).map_err(|e|at("Goldfish shared aperture",e))?;
        let model=goldfish_address_space::AddressSpace::new(AREA_BASE,AREA_SIZE).ok_or_else(||invalid("Goldfish aperture layout"))?;
        Ok(Self{pci:goldfish_address_space_pci::AddressPci::new(),model,backing,config:0,mapped:false,linux,
            configured_reported:false,handle_reported:false,service:false,service_open_reported:false,service_map_reported:false,service_write_reported:false,last_sample:None})
    }
    fn sync_aperture(&mut self,vm:&File)->Result<()>{
        use goldfish_address_space_pci::{AREA_BASE,AREA_SIZE};
        let active=self.pci.aperture_enabled();
        if active==self.mapped{return Ok(());}
        let region=MemoryRegion{slot:1,flags:0,guest_address:AREA_BASE,size:if active{AREA_SIZE}else{0},
            userspace_address:self.backing.pointer.as_ptr() as u64};
        with_input(vm,KVM_SET_USER_MEMORY_REGION,&region).map_err(|e|at("KVM Goldfish aperture slot",e))?;
        self.mapped=active;
        Ok(())
    }
    fn ports(&mut self,vm:&File,port:u16,width:usize,out:bool,data:&mut[u8])->Result<bool>{
        if !matches!(width,1|2|4)||data.len()%width!=0{return Err(invalid("invalid Goldfish PCI I/O width"));}
        if (0xcf8..0xcfc).contains(&port){
            let off=(port-0xcf8) as usize;
            if off+width>4{return Err(invalid("Goldfish PCI address register crossing"));}
            for word in data.chunks_exact_mut(width){
                let mut bytes=self.config.to_le_bytes();
                if out{bytes[off..off+width].copy_from_slice(word);self.config=u32::from_le_bytes(bytes);}
                else{word.copy_from_slice(&bytes[off..off+width]);}
            }
            // In stock mode mirror the common address latch, then let the
            // existing PCI bus handle the same write/read for all other slots.
            return Ok(self.linux);
        }
        let off=usize::from(port-0xcfc);
        if off+width>4{return Err(invalid("Goldfish PCI data register crossing"));}
        let selected=self.config&0x8000_0000!=0 && (self.config>>16)&0xff==0 && (self.config>>8)&7==0;
        let slot=(self.config>>11)&0x1f;
        let register=((self.config&0xfc) as usize+off) as u16;
        if !selected||slot!=9{
            if !self.linux{return Ok(false);}
            if !out{
                // Minimal type-zero host bridge identical to existing
                // VMM PCI bus. All other functions are absent.
                let mut host=[0u8;256];host[..4].copy_from_slice(&[0x86,0x80,0x37,0x12]);host[0x0b]=6;
                for word in data.chunks_exact_mut(width){
                    if selected&&slot==0{word.copy_from_slice(&host[register as usize..register as usize+width]);}
                    else{word.fill(0xff);}
                }
            }
            return Ok(true);
        }
        for word in data.chunks_exact_mut(width){
            if out{
                let mut b=[0u8;4];b[..width].copy_from_slice(word);
                if !self.pci.write(register,width,u32::from_le_bytes(b)){return Err(invalid("invalid Goldfish PCI config write"));}
                self.sync_aperture(vm)?;
            }else{
                let value=self.pci.read(register,width).ok_or_else(||invalid("invalid Goldfish PCI config read"))?;
                word.copy_from_slice(&value.to_le_bytes()[..width]);
            }
        }
        Ok(true)
    }
    fn mmio(&mut self,ram:&mut Mapping,offset:u64,write:bool,data:&mut[u8])->Result<()>{
        if !self.pci.control_enabled(){if !write{data.fill(0xff);}return Ok(());}
        if data.len()!=4{return Err(invalid("Goldfish control MMIO expects 32-bit register"));}
        if write{
            let value=u32::from_le_bytes(data.try_into().unwrap());
            let mut mem=AddressMemory{ram,backing:&mut self.backing};
            let result=self.model.write(offset,4,value,&mut mem);
            if let Err(e)=result{
                self.observe_stock();
                return Err(invalid(format!("Goldfish address-space guest operation refused: {e:?}")));
            }
        }else{
            let value=self.model.read(offset,4).map_err(|e|invalid(format!("Goldfish address-space register read: {e:?}")))?;
            data.copy_from_slice(&value.to_le_bytes());
        }
        Ok(())
    }
    fn linux_proof(&self)->bool{
        let p=self.model.progress();
        self.linux&&self.mapped&&self.model.configured()&&p.page_seen&&p.phys_seen&&p.allocations==3&&p.frees==3&&
            p.zeroed_bytes==24576&&p.status_reads==6&&p.alloc_status_reads==3&&p.free_status_reads==3&&p.failed_ops==0
    }
    fn stock_proof(&self)->bool{
        let p=self.model.progress();
        !self.linux&&self.mapped&&self.model.configured()&&p.page_seen&&p.phys_seen&&p.handles_created>0&&p.handle_echoes>0&&
            p.ping_registrations>0&&p.ping_echoes>0
    }
    fn stock_service_proof(&self)->bool{
        let p=self.model.progress();
        self.stock_proof()&&self.service_open_reported&&self.service_map_reported&&
            p.service_opens>0&&p.service_maps>0&&p.service_reply_writes>=p.service_opens.saturating_add(p.service_maps).saturating_add(p.service_frees)
    }
    fn observe_stock(&mut self){
        if self.linux{return;}
        let p=self.model.progress();
        if self.mapped&&p.page_seen&&p.phys_seen&&!self.configured_reported{
            self.configured_reported=true;
            eprintln!("AOSP Goldfish address-space driver: page and physical aperture configured");
        }
        if self.configured_reported&&self.stock_proof()&&!self.handle_reported{
            self.handle_reported=true;
            eprintln!("AOSP Goldfish address-space driver: guest handle and validated ping page echoed");
        }
        if !self.service||!self.handle_reported{return;}
        if p.service_opens>0&&!self.service_open_reported{
            self.service_open_reported=true;
            eprintln!("AOSP Goldfish host allocator: guest selector5 opened with actual mailbox reply");
        }
        if self.service_open_reported&&p.service_maps>0&&p.service_reply_writes>=2&&!self.service_map_reported{
            self.service_map_reported=true;
            eprintln!("AOSP Goldfish host allocator: guest mapped an exclusive BAR1 allocation with actual mailbox reply");
        }
        if self.service_map_reported&&!self.service_write_reported&&self.last_sample.is_none_or(|t|t.elapsed()>=Duration::from_millis(100)){
            self.last_sample=Some(Instant::now());
            if self.model.service_ranges().into_iter().any(|(off,len)|self.backing.read_dynamic(off as usize,len.min(4096) as usize).is_ok_and(|bytes|bytes.iter().any(|&b|b!=0))){
                self.service_write_reported=true;
                eprintln!("AOSP Goldfish host allocator: guest wrote initialized mapped BAR1 storage");
            }
        }
    }
    fn report(&self){
        let p=self.model.progress();
        if self.service{eprintln!("Goldfish host allocator diagnostic: opens={} maps={} frees={} failures={} mailbox-replies={} active-maps={} guest-write={}",
            p.service_opens,p.service_maps,p.service_frees,p.service_failures,p.service_reply_writes,p.active_service_maps,self.service_write_reported);}
        eprintln!("Goldfish address-space diagnostic: mapped={} page={} phys={} allocations={} frees={} zeroed-bytes={} status-reads={} handles={} ping-registrations={} handle-echoes={} ping-echoes={} unsupported-pings={} failed-ops={}",
            self.mapped,p.page_seen,p.phys_seen,p.allocations,p.frees,p.zeroed_bytes,p.status_reads,p.handles_created,
            p.ping_registrations,p.handle_echoes,p.ping_echoes,p.unsupported_pings,p.failed_ops);
        if let Some(tag)=p.last_ping_selector{eprintln!("Goldfish address-space ping selector: {tag}");}
    }
}

#[derive(Default)]
struct Devices {
    uart:Uart,
    cmos:u8,
    marker_len:usize,
    proof:bool,
    trace:VecDeque<u8>,
    aosp: Option<AospLog>,
    storage_goal: bool,
    dual_goal: bool,
    console_goal: bool,
    gpu_goal: bool,
    gpu_failure: Option<String>,
    gpu_trace_bytes: usize,
    touch_goal: bool,
    touch_failure: Option<String>,
    goldfish_goal: bool,
    address_goal: bool,
    address_failure:Option<String>,
    goldfish_failure: Option<String>,
    goldfish_trace_bytes: usize,
    storage_failure: Option<String>,
    storage_wrong_len: usize,
    storage_wrong_sector: bool,
}
impl Devices {
    fn remember(&mut self,byte:u8) {
        const MAX_TRACE:usize=16*1024;
        if self.trace.len()==MAX_TRACE{self.trace.pop_front();}
        self.trace.push_back(byte);
        if let Some(log) = &mut self.aosp { log.receive(byte); }
        if self.address_goal && byte==b'\n' {
            let mut tail:Vec<_>=self.trace.iter().rev().skip(1).take(96).take_while(|b|**b!=b'\n').copied().collect();
            tail.reverse();
            if let Ok(line)=std::str::from_utf8(&tail){
                if let Some(label)=line.trim_end_matches('\r').strip_prefix("ADDRESS_SPACE_FIXTURE_FAIL="){
                    if !label.is_empty()&&label.len()<=64&&label.bytes().all(|b|b.is_ascii_alphanumeric()||b"-_".contains(&b)){
                        self.address_failure=Some(label.to_owned());
                    }
                }
            }
        }
        if self.gpu_goal && byte == b'\n' {
            let mut tail: Vec<_> = self.trace.iter().rev().skip(1).take(384)
                .take_while(|b| **b != b'\n').copied().collect();
            tail.reverse();
            if let Ok(line) = std::str::from_utf8(&tail) {
                let line = line.trim_end_matches('\r');
                if line.bytes().all(|b| (b' '..=b'~').contains(&b))
                    && self.gpu_trace_bytes + line.len() + 32 <= 32*1024 {
                    eprintln!("GPU fixture COM1: {line}");
                    self.gpu_trace_bytes += line.len() + 32;
                }
                if let Some(payload)=line.strip_prefix("DRM_FIXTURE_FAIL=") {
                    if let Some((label,errno))=payload.split_once(" errno=") {
                        if !label.is_empty() && label.len()<=64 && errno.parse::<i32>().is_ok() &&
                            label.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)) {
                            self.gpu_failure=Some(line.to_owned());
                        }
                    }
                }
            }
        }
        if self.goldfish_goal && byte == b'\n' && self.goldfish_failure.is_none() {
            let mut tail: Vec<_> = self.trace.iter().rev().skip(1).take(384)
                .take_while(|b| **b != b'\n').copied().collect();
            tail.reverse();
            if let Ok(line)=std::str::from_utf8(&tail) {
                let line=line.trim_end_matches('\r');
                if line.bytes().all(|b| (b' '..=b'~').contains(&b))
                    && self.goldfish_trace_bytes + line.len()+32 <= 32*1024 {
                    eprintln!("Goldfish fixture COM1: {line}");
                    self.goldfish_trace_bytes += line.len()+32;
                }
                if let Some((label,errno))=line.strip_prefix("GOLDFISH_FIXTURE_FAIL=").and_then(|v|v.split_once(" errno=")) {
                    if !label.is_empty() && label.len()<=64 && errno.parse::<i32>().is_ok() &&
                        label.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)) {
                        self.goldfish_failure=Some(line.to_owned());
                    }
                }
            }
        }
        if self.touch_goal && byte == b'\n' && self.touch_failure.is_none() {
            let mut tail: Vec<_> = self.trace.iter().rev().skip(1).take(128)
                .take_while(|b| **b != b'\n').copied().collect();
            tail.reverse();
            if let Ok(line)=std::str::from_utf8(&tail) {
                let line=line.trim_end_matches('\r');
                if let Some((label, errno))=line.strip_prefix("TOUCH_FIXTURE_FAIL=").and_then(|v|v.split_once(" errno=")) {
                    if !label.is_empty() && label.len()<=64 && errno.parse::<i32>().is_ok() &&
                        label.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)) {
                        self.touch_failure=Some(line.to_owned());
                    }
                }
            }
        }
        if (self.storage_goal || self.dual_goal) && byte == b'\n' && self.storage_failure.is_none() {
            // Preserve a bounded guest failure even if the guest panics and
            // KVM_RUN would otherwise remain in the kernel until the watchdog.
            let mut tail: Vec<_> = self.trace.iter().rev().skip(1).take(128)
                .take_while(|b| **b != b'\n').copied().collect();
            tail.reverse();
            if let Ok(line) = std::str::from_utf8(&tail) {
                let line = line.trim_end_matches('\r');
                if let Some(label) = line.strip_prefix("STORAGE_FIXTURE_FAIL=") {
                    if !label.is_empty() && label.len() <= 64 &&
                        label.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)) {
                        self.storage_failure = Some(line.to_owned());
                    }
                }
            }
        }
    }
    fn read(&mut self,port:u16)->u8{
        match port {
            COM1..=0x3ff=>self.uart.read((port-COM1) as u8),
            0x71=>match self.cmos {
                0x00|0x02|0x04=>0x00,
                0x06|0x07|0x08=>0x01,
                0x09=>0x25,
                0x0a=>0x26, // UIP clear; an RTC with no host clock connection
                0x0b=>0x02,
                0x0c=>0x00,
                0x0d=>0x80,
                _=>0,
            },
            _=>0xff, // absent legacy port; do not touch host devices
        }
    }
    fn write(&mut self,port:u16,value:u8) {
        match port {
            DEBUG_PORT if self.aosp.is_none()=>{
                // Dedicated proof port. Do not accept a matching byte sequence from printk/COM1.
                if self.storage_goal {
                    if STORAGE_WRONG_SECTOR.get(self.storage_wrong_len).copied() == Some(value) {
                        self.storage_wrong_len += 1;
                        self.storage_wrong_sector |= self.storage_wrong_len == STORAGE_WRONG_SECTOR.len();
                    } else {
                        self.storage_wrong_len = usize::from(value == STORAGE_WRONG_SECTOR[0]);
                    }
                }
                let expected = if self.address_goal { b"NATIVE_GOLDFISH_ADDRESS_SPACE=1\n" as &[u8] }
                    else if self.gpu_goal { gpu_frame_proof::PIO_MARKER }
                    else if self.console_goal { CONSOLE_PIO_PROOF }
                    else if self.dual_goal { DUAL_STORAGE_PROOF }
                    else if self.storage_goal { STORAGE_PROOF } else { PROOF };
                if expected.get(self.marker_len).copied()==Some(value){
                    self.marker_len+=1;
                    if self.marker_len==expected.len(){self.proof=true;}
                }else{self.marker_len=usize::from(value==expected[0]);}
            },
            COM1..=0x3ff=>if let Some(out)=self.uart.write((port-COM1) as u8,value){self.remember(out);},
            0x70=>self.cmos=value&0x7f,
            _=>{}
        }
    }
    fn exit_io(&mut self,vm:&File,run:&mut Mapping,
        pci: Option<(&mut virtio_pci::Pci,&virtio_block::Device)>,
        companions: &mut [CompanionPci],
        console: Option<&mut ConsoleRun>,
        gpu: Option<&mut GpuRun>,
        mut touch: Option<&mut TouchRun>,
        mut goldfish: Option<&mut goldfish_smoke::Run>,
        mut address: Option<&mut AddressRun>,
    )->Result<()> {
        let [dir,width,pl,ph,c0,c1,c2,c3]=run.read(RUN_IO_FIELDS)?;
        let width=usize::from(width);
        let count=u32::from_le_bytes([c0,c1,c2,c3]) as usize;
        let port=u16::from_le_bytes([pl,ph]);
        let off=usize::try_from(u64::from_le_bytes(run.read(RUN_IO_DATA_OFFSET)?)).map_err(|_|invalid("KVM I/O offset overflow"))?;
        if off<RUN_MIN_SIZE || !matches!(width,1|2|4) || count==0 { return Err(invalid("bad Linux PIO transfer header")); }
        let bytes=width.checked_mul(count).filter(|n|*n<=MAX_PIO_BYTES).ok_or_else(||invalid("Linux PIO transfer exceeds the size budget"))?;
        if let Some(addr)=address.as_mut().filter(|_|(0xcf8..=0xcff).contains(&port)) {
            if !matches!(dir,0|KVM_EXIT_IO_OUT){return Err(invalid("invalid address-space PCI direction"));}
            let out=dir==KVM_EXIT_IO_OUT;
            let mut data=if out {run.read_dynamic(off,bytes)?}else{vec![0xff;bytes]};
            if addr.ports(vm,port,width,out,&mut data)? {
                if !out{run.put(off,&data)?;}
                return Ok(());
            }
        }
        if (0xcf8..=0xcff).contains(&port) && (pci.is_some()||console.is_some()||gpu.is_some()||touch.is_some()) {
            if !matches!(dir,0|KVM_EXIT_IO_OUT) {return Err(invalid("unknown Linux PIO direction"));}
            let mut data=if dir==KVM_EXIT_IO_OUT {run.read_dynamic(off,bytes)?} else {vec![0xff;bytes]};
            let out=dir==KVM_EXIT_IO_OUT;
            let handled=match (pci,console,gpu) {
                (Some((transport,block)),diag,gfx)=>{
                    let mut disks:Vec<_>=companions.iter_mut().map(|row|(&mut row.transport,&row.disk)).collect();
                    match (diag,gfx) {
                        (Some(c),Some(g))=>transport.aosp_gpu_bus_ports(port,width,out,&mut data,block,&mut disks,
                            (&mut c.pci,&c.device),(&mut g.pci,&g.device))?,
                        (Some(c),None)=>transport.data_and_console_ports(port,width,out,&mut data,block,&mut disks,
                            (&mut c.pci,&c.device))?,
                        (None,None)=>transport.ports_many(port,width,out,&mut data,block,&mut disks)?,
                        _=>return Err(invalid("unexpected GPU setup without stock HVC transport")),
                    }
                }
                (None,Some(c),None)=>c.pci.console_ports(port,width,out,&mut data,&c.device)?,
                (None,None,Some(g))=>g.pci.gpu_ports(port,width,out,&mut data,&g.device)?,
                (None,None,None)=>match touch.as_mut(){
                    Some(t)=>t.pci.touch_ports(port,width,out,&mut data,&t.device)?,
                    None=>false,
                },
                _=>return Err(invalid("unexpected composite PCI bus setup")),
            };
            if handled {
                if !out {run.put(off,&data)?;}
                return Ok(());
            }
        }
        if let Some(goldfish)=goldfish.as_mut().filter(|_|goldfish_smoke::handles_port(port)) {
            let mut data=if dir==KVM_EXIT_IO_OUT {run.read_dynamic(off,bytes)?} else {vec![0xff;bytes]};
            let handled=match dir {
                KVM_EXIT_IO_OUT => goldfish.out_port(port,width,&data)?,
                0 => goldfish.in_port(port,width,&mut data),
                _ => return Err(invalid("unknown Linux PIO direction")),
            };
            if handled {
                if dir==0 {run.put(off,&data)?;}
                return Ok(());
            }
        }
        match dir {
            KVM_EXIT_IO_OUT=>{
                let data=run.read_dynamic(off,bytes)?;
                if width==1 {
                    for byte in data {
                        if let Some(t)=touch.as_mut().filter(|_|matches!(port,TOUCH_ARM_PORT|DEBUG_PORT)) {
                            t.accept(port,byte)?;
                        } else {self.write(port,byte);}
                    }
                } // wide writes to unmodeled ports have no effects or proof
            },
            0=>{
                let mut result=vec![0xff;bytes];
                if width==1{
                    for byte in &mut result {*byte=self.read(port);}
                }
                run.put(off,&result)?;
            },
            _=>return Err(invalid("unknown Linux PIO direction")),
        }
        self.uart.sync_irq(vm)
    }
    fn serial_tail(&self)->String {
        let data:Vec<_>=self.trace.iter().copied().collect();
        let text=String::from_utf8_lossy(&data);
        let mut lines:Vec<_>=text.lines().rev().take(24).collect();
        lines.reverse();
        lines.join("\n").chars().filter(|c|*c=='\n'||*c=='\t'||!c.is_control()).collect()
    }
}

fn exit_mmio(
    run: &mut Mapping,
    ram: &mut Mapping,
    disk: Option<&mut virtio_block::Device>,
    pci: Option<&mut virtio_pci::Pci>,
    companions: &mut [CompanionPci],
    console: Option<&mut ConsoleRun>,
    gpu: Option<&mut GpuRun>,
    touch: Option<&mut TouchRun>,
    goldfish: Option<&mut goldfish_smoke::Run>,
    address: Option<&mut AddressRun>,
) -> Result<()> {
    let addr = u64::from_le_bytes(run.read(MMIO_ADDR)?);
    let len = u32::from_le_bytes(run.read(MMIO_LEN)?) as usize;
    let write = run.read::<1>(MMIO_IS_WRITE)?[0];
    let end = addr.checked_add(len as u64).ok_or_else(|| invalid("MMIO address overflow"))?;
    if !(1..=8).contains(&len) || write>1 {
        return Err(invalid("bad MMIO transfer header"));
    }
    if let Some(device)=address {
        use goldfish_address_space_pci::{CONTROL_BASE,CONTROL_SIZE};
        if (CONTROL_BASE..CONTROL_BASE+CONTROL_SIZE).contains(&addr) {
            if end>CONTROL_BASE+CONTROL_SIZE{return Err(invalid("Goldfish address-space control BAR crossing"));}
            let mut data=run.read::<8>(MMIO_DATA)?;
            device.mmio(ram,addr-CONTROL_BASE,write!=0,&mut data[..len])?;
            if write==0{run.put(MMIO_DATA,&data[..len])?;}
            return Ok(());
        }
    }
    if let Some(goldfish)=goldfish {
        let base=goldfish_smoke::MMIO as u64;
        let limit=base+goldfish_pipe::MMIO_BYTES as u64;
        if (base..limit).contains(&addr) {
            if end>limit {return Err(invalid("Goldfish MMIO crosses its resource boundary"));}
            let mut data=run.read::<8>(MMIO_DATA)?;
            goldfish.mmio(ram,(addr-base) as usize,write!=0,&mut data[..len])?;
            if write==0 {run.put(MMIO_DATA,&data[..len])?;}
            return Ok(());
        }
    }
    if let Some(touch) = touch {
        let base=touch.pci.base();
        let limit=base+virtio_touch::BAR_BYTES as u64;
        if (base..limit).contains(&addr) {
            if end>limit {return Err(invalid("touch MMIO crosses BAR boundary"));}
            if !touch.pci.mmio_enabled() {
                if write==0 {run.put(MMIO_DATA,&[0xff;8][..len])?;}
                return Ok(());
            }
            let offset=(addr-base) as usize;
            if write!=0 &&
                (virtio_touch::NOTIFY_BASE..virtio_touch::NOTIFY_BASE+virtio_touch::NOTIFY_LEN as usize)
                .contains(&offset) && !touch.pci.bus_master_enabled()
            {return Ok(());}
            let mut data=run.read::<8>(MMIO_DATA)?;
            touch.device.access(ram,offset,write!=0,&mut data[..len]).map_err(|e|at("VirtIO PCI touch BAR",e))?;
            if write==0 {run.put(MMIO_DATA,&data[..len])?;}
            return Ok(());
        }
    }
    if let Some(gpu) = gpu {
        let base=gpu.pci.base();
        if (base..base+virtio_gpu_transport::BAR_BYTES as u64).contains(&addr) {
            if end>base+virtio_gpu_transport::BAR_BYTES as u64{return Err(invalid("GPU MMIO crosses BAR boundary"));}
            if !gpu.pci.mmio_enabled() {
                if write==0 {run.put(MMIO_DATA,&[0xff;8][..len])?;}
                return Ok(());
            }
            let offset=(addr-base) as usize;
            if write!=0 &&
                (virtio_gpu_transport::NOTIFY_BASE..virtio_gpu_transport::NOTIFY_BASE+virtio_gpu_transport::NOTIFY_LEN as usize)
                .contains(&offset) && !gpu.pci.bus_master_enabled()
            {return Ok(());}
            let mut data=run.read::<8>(MMIO_DATA)?;
            gpu.device.access(ram,offset,write!=0,&mut data[..len]).map_err(|e|at("VirtIO PCI GPU BAR",e))?;
            if write==0 {run.put(MMIO_DATA,&data[..len])?;}
            return Ok(());
        }
    }
    if let Some(console) = console {
        let base=console.pci.base();
        if (base..base+virtio_console::BAR_BYTES as u64).contains(&addr) {
            if end>base+virtio_console::BAR_BYTES as u64 {return Err(invalid("console MMIO crosses BAR boundary"));}
            if !console.pci.mmio_enabled() {
                if write==0 {run.put(MMIO_DATA,&[0xff;8][..len])?;}
                return Ok(());
            }
            let offset=(addr-base) as usize;
            if write!=0 && (virtio_console::NOTIFY_BASE..virtio_console::NOTIFY_BASE+virtio_console::NOTIFY_LEN as usize)
                .contains(&offset) && !console.pci.bus_master_enabled()
            { return Ok(()); }
            let mut data=run.read::<8>(MMIO_DATA)?;
            console.device.access(ram,offset,write!=0,&mut data[..len])
                .map_err(|e|at("VirtIO PCI console BAR",e))?;
            if write==0 {run.put(MMIO_DATA,&data[..len])?;}
            return Ok(());
        }
    }
    for row in companions {
        let base = row.transport.base();
        if (base..base+virtio_pci::SIZE).contains(&addr) {
            if end > base+virtio_pci::SIZE { return Err(invalid("VirtIO scratch access crosses its PCI BAR")); }
            let mut data = run.read::<8>(MMIO_DATA)?;
            row.transport.mmio(ram, &mut row.disk, (addr-base) as usize, write!=0, &mut data[..len])
                .map_err(|e| invalid(format!("PCI 00:{:02x}.0 scratch BAR: {e}",row.transport.slot())))?;
            if write==0 { run.put(MMIO_DATA,&data[..len])?; }
            return Ok(());
        }
    }
    if let Some(device) = disk {
        let (base,extent)=pci.as_ref().map_or((virtio_block::BASE,virtio_block::REGION),
            |p|(p.base(),virtio_pci::SIZE));
        if (base..base+extent).contains(&addr) {
            if end > base+extent {return Err(invalid("VirtIO access crosses MMIO device window"));}
            let off = (addr-base) as usize;
            let mut data = run.read::<8>(MMIO_DATA)?;
            if let Some(transport)=pci {
                transport.mmio(ram,device,off,write!=0,&mut data[..len])
                    .map_err(|e| at("PCI primary block BAR",e))?;
            } else if write==0 {
                device.read(off,&mut data[..len])?;
            } else {
                device.write(ram,off,&data[..len])?;
            }
            if write == 0 {run.put(MMIO_DATA,&data[..len])?;}
            return Ok(());
        }
    }
    if addr<(ram.length as u64) {
        return Err(invalid(format!("unexpected MMIO inside guest RAM at {addr:#x}")));
    }
    if write==0 {run.put(MMIO_DATA,&[0xff;8][..len])?;}
    Ok(())
}

pub fn boot_fixture(image_path:&Path, initrd_path:&Path)->Result<()> {
    run_linux_fixture(image_path, initrd_path, Goal::LinuxPid1, None, vec![])
}

pub fn boot_pci_gpu_smoke(image_path:&Path,initrd_path:&Path,output:Option<&Path>)->Result<()> {
    run_linux_fixture_with_output(image_path,initrd_path,Goal::PciGpu,None,vec![],output)
}

pub fn boot_goldfish_pipe_smoke(image_path:&Path,initrd_path:&Path,holdout:bool)->Result<()> {
    run_linux_fixture(image_path,initrd_path,Goal::GoldfishPipe {holdout},None,vec![])
}

pub fn boot_goldfish_render_smoke(image_path:&Path,initrd_path:&Path,pattern:u8)->Result<()> {
    if pattern>2 {return Err(invalid("unknown Goldfish renderer fixture pattern"));}
    run_linux_fixture(image_path,initrd_path,Goal::GoldfishRender {pattern},None,vec![])
}

pub fn boot_goldfish_triangle_smoke(image_path:&Path,initrd_path:&Path,pattern:u8)->Result<()> {
    if pattern>2 {return Err(invalid("unknown Goldfish triangle fixture pattern"));}
    run_linux_fixture(image_path,initrd_path,Goal::GoldfishTriangle {pattern},None,vec![])
}

pub fn boot_goldfish_texture_smoke(image_path:&Path,initrd_path:&Path,pattern:u8)->Result<()> {
    if pattern>2 {return Err(invalid("unknown Goldfish texture fixture pattern"));}
    run_linux_fixture(image_path,initrd_path,Goal::GoldfishTexture {pattern},None,vec![])
}

pub fn boot_goldfish_config_smoke(image_path:&Path,initrd_path:&Path,pattern:u8)->Result<()> {
    if pattern>2 {return Err(invalid("unknown Goldfish config fixture pattern"));}
    run_linux_fixture(image_path,initrd_path,Goal::GoldfishConfig {pattern},None,vec![])
}

pub fn boot_goldfish_fbo_smoke(image_path:&Path,initrd_path:&Path,pattern:u8)->Result<()> {
    if pattern>2 {return Err(invalid("unknown Goldfish FBO fixture pattern"));}
    run_linux_fixture(image_path,initrd_path,Goal::GoldfishFbo {pattern},None,vec![])
}

pub fn boot_goldfish_host_draw_smoke(image_path:&Path,initrd_path:&Path,pattern:u8)->Result<()> {
    if pattern>2 {return Err(invalid("unknown Goldfish host draw fixture pattern"));}
    run_linux_fixture(image_path,initrd_path,Goal::GoldfishHostDraw {pattern},None,vec![])
}

pub fn boot_pci_touch_smoke(image_path:&Path,initrd_path:&Path,holdout:bool)->Result<()> {
    use virtio_touch::FixtureGesture::{Exact, WrongX};
    let fixture=if holdout {WrongX} else {Exact};
    run_linux_fixture(image_path,initrd_path,Goal::PciTouch(fixture),None,vec![])
}

pub fn boot_pci_console_smoke(image_path:&Path, initrd_path:&Path)->Result<()> {
    run_linux_fixture(image_path, initrd_path, Goal::PciConsole, None, vec![])
}

pub fn boot_aosp_fixture(image_path:&Path, initrd_path:&Path)->Result<()> {
    run_linux_fixture(image_path, initrd_path, Goal::AospFirstStage, None, vec![])
}

pub fn boot_storage_fixture(image_path: &Path, initrd_path: &Path, disk_path: &Path) -> Result<()> {
    let disk = virtio_block::read_fixture(disk_path).map_err(|e| at("open read-only storage fixture",e))?;
    run_linux_fixture(image_path,initrd_path,Goal::VirtioStorage,Some(virtio_block::Device::new(disk)),vec![])
}

pub fn boot_pci_storage_fixture(image_path:&Path, initrd_path:&Path, disk_path:&Path)->Result<()> {
    let device=virtio_block::Device::open_file(disk_path)
        .map_err(|e|at("open read-only file-backed PCI disk fixture",e))?;
    run_linux_fixture(image_path,initrd_path,Goal::PciStorage,Some(device),vec![])
}

pub fn boot_aosp_pci_probe(image_path: &Path, initrd_path: &Path, disk_path: &Path) -> Result<()> {
    let device = virtio_block::Device::open_system_gpt_file(disk_path)
        .map_err(|e| at("open read-only AOSP PCI system disk fixture", e))?;
    run_linux_fixture(image_path, initrd_path, Goal::AospPciGpt, Some(device),vec![])
}

pub fn boot_pci_dual_storage(image_path: &Path, initrd_path: &Path, disk_path: &Path, scratch_path: &Path) -> Result<()> {
    let disk = virtio_block::Device::open_file(disk_path)
        .map_err(|e| at("open read-only PCI stock fixture", e))?;
    let scratch = virtio_block::Device::open_scratch(scratch_path, &disk)
        .map_err(|e| at("open dedicated PCI metadata scratch fixture", e))?;
    run_linux_fixture(image_path, initrd_path, Goal::PciDualStorage, Some(disk), vec![CompanionPci::metadata(scratch)])
}

pub fn boot_aosp_mount_probe(image_path: &Path, initrd_path: &Path, disk_path: &Path, scratch_path: &Path,
    second_stage: bool) -> Result<()> {
    let goal = if second_stage { Goal::AospSecondStage } else { Goal::AospMount };
    let disk = virtio_block::Device::open_mount_system_file(disk_path)
        .map_err(|e| at("open read-only AOSP PCI system disk fixture", e))?;
    let scratch = virtio_block::Device::open_scratch(scratch_path, &disk)
        .map_err(|e| at("open dedicated AOSP PCI metadata scratch fixture", e))?;
    run_linux_fixture(image_path, initrd_path, goal, Some(disk), vec![CompanionPci::metadata(scratch)])
}

fn check_distinct_scratch(ids:[(u64,u64);3], image_path:&Path, initrd_path:&Path) -> Result<()> {
    if ids[0]==ids[1] || ids[0]==ids[2] || ids[1]==ids[2] {
        return Err(invalid("metadata, userdata and cache must be distinct dedicated files"));
    }
    for path in [image_path,initrd_path] {
        let meta = std::fs::metadata(path).map_err(|e|at("check protected boot fixture identity",e))?;
        if !meta.is_file() || ids.contains(&(meta.dev(),meta.ino())) {
            return Err(invalid("writable scratch must not alias a kernel or initramfs fixture"));
        }
    }
    Ok(())
}

pub fn boot_aosp_data_probe(image_path:&Path,initrd_path:&Path,disk_path:&Path,
    metadata_path:&Path,userdata_path:&Path,cache_path:&Path,hvc:bool)->Result<()>
{
    let goal=if hvc {Goal::AospHvcData}else{Goal::AospData};
    boot_aosp_data_fixture(image_path,initrd_path,disk_path,metadata_path,userdata_path,cache_path,goal)
}

pub fn boot_aosp_gpu_probe(image_path:&Path,initrd_path:&Path,disk_path:&Path,
    metadata_path:&Path,userdata_path:&Path,cache_path:&Path)->Result<()>
{
    boot_aosp_data_fixture(image_path,initrd_path,disk_path,metadata_path,userdata_path,cache_path,Goal::AospGpu)
}

pub fn boot_aosp_goldfish_probe(image_path:&Path,initrd_path:&Path,disk_path:&Path,
    metadata_path:&Path,userdata_path:&Path,cache_path:&Path)->Result<()>
{
    boot_aosp_data_fixture(image_path,initrd_path,disk_path,metadata_path,userdata_path,cache_path,Goal::AospGoldfish)
}

pub fn boot_aosp_render_bootstrap_probe(image_path:&Path,initrd_path:&Path,disk_path:&Path,
    metadata_path:&Path,userdata_path:&Path,cache_path:&Path)->Result<()>
{
    boot_aosp_data_fixture(image_path,initrd_path,disk_path,metadata_path,userdata_path,cache_path,Goal::AospRenderBootstrap)
}

pub fn boot_aosp_egl_bootstrap_probe(image_path:&Path,initrd_path:&Path,disk_path:&Path,
    metadata_path:&Path,userdata_path:&Path,cache_path:&Path)->Result<()>
{
    boot_aosp_data_fixture(image_path,initrd_path,disk_path,metadata_path,userdata_path,cache_path,Goal::AospEglBootstrap)
}

pub fn boot_aosp_host_egl_probe(image_path:&Path,initrd_path:&Path,disk_path:&Path,
    metadata_path:&Path,userdata_path:&Path,cache_path:&Path)->Result<()>
{
    boot_aosp_data_fixture(image_path,initrd_path,disk_path,metadata_path,userdata_path,cache_path,Goal::AospHostEgl)
}

pub fn boot_aosp_host_context_probe(image_path:&Path,initrd_path:&Path,disk_path:&Path,
    metadata_path:&Path,userdata_path:&Path,cache_path:&Path)->Result<()>
{
    boot_aosp_data_fixture(image_path,initrd_path,disk_path,metadata_path,userdata_path,cache_path,Goal::AospHostContext)
}

pub fn boot_aosp_host_gles_probe(image_path:&Path,initrd_path:&Path,disk_path:&Path,
    metadata_path:&Path,userdata_path:&Path,cache_path:&Path)->Result<()>
{
    boot_aosp_data_fixture(image_path,initrd_path,disk_path,metadata_path,userdata_path,cache_path,Goal::AospHostGles)
}

pub fn boot_aosp_visual_probe(image_path:&Path,initrd_path:&Path,disk_path:&Path,
    metadata_path:&Path,userdata_path:&Path,cache_path:&Path,output:&Path)->Result<()>
{
    if output.exists() {return Err(invalid("stock visual output must be a fresh path"));}
    boot_aosp_data_fixture_with_output(image_path,initrd_path,disk_path,metadata_path,userdata_path,cache_path,Goal::AospVisual,Some(output))
}

pub fn boot_pci_address_space_smoke(image_path:&Path,initrd_path:&Path)->Result<()>{
    run_linux_fixture(image_path,initrd_path,Goal::PciAddressSpace,None,vec![])
}
pub fn boot_aosp_address_space_probe(image_path:&Path,initrd_path:&Path,disk_path:&Path,
    metadata_path:&Path,userdata_path:&Path,cache_path:&Path)->Result<()>
{
    boot_aosp_data_fixture(image_path,initrd_path,disk_path,metadata_path,userdata_path,cache_path,Goal::AospAddressSpace)
}
pub fn boot_aosp_address_service_probe(image_path:&Path,initrd_path:&Path,disk_path:&Path,
    metadata_path:&Path,userdata_path:&Path,cache_path:&Path)->Result<()>{
    boot_aosp_data_fixture(image_path,initrd_path,disk_path,metadata_path,userdata_path,cache_path,Goal::AospAddressService)
}
pub fn boot_aosp_host_visual_probe(image_path:&Path,initrd_path:&Path,disk_path:&Path,
    metadata_path:&Path,userdata_path:&Path,cache_path:&Path,output:&Path)->Result<()>
{
    if output.exists() {return Err(invalid("stock system-driver visual output must be a fresh path"));}
    boot_aosp_data_fixture_with_output(image_path,initrd_path,disk_path,metadata_path,userdata_path,cache_path,Goal::AospHostVisual,Some(output))
}

fn boot_aosp_data_fixture(image_path:&Path,initrd_path:&Path,disk_path:&Path,
    metadata_path:&Path,userdata_path:&Path,cache_path:&Path,goal:Goal)->Result<()>
{
    boot_aosp_data_fixture_with_output(image_path,initrd_path,disk_path,metadata_path,userdata_path,cache_path,goal,None)
}

fn boot_aosp_data_fixture_with_output(image_path:&Path,initrd_path:&Path,disk_path:&Path,
    metadata_path:&Path,userdata_path:&Path,cache_path:&Path,goal:Goal,output:Option<&Path>)->Result<()>
{
    let disk = virtio_block::Device::open_mount_system_file(disk_path)
        .map_err(|e| at("open read-only AOSP PCI system disk fixture",e))?;
    let metadata = virtio_block::Device::open_scratch(metadata_path,&disk)
        .map_err(|e| at("open dedicated AOSP metadata scratch",e))?;
    let userdata = virtio_block::Device::open_userdata(userdata_path,&disk)
        .map_err(|e| at("open dedicated AOSP userdata scratch",e))?;
    let cache = virtio_block::Device::open_scratch(cache_path,&disk)
        .map_err(|e| at("open dedicated AOSP cache placeholder scratch",e))?;
    let ids = [&metadata,&userdata,&cache].map(virtio_block::Device::pinned_scratch_identity);
    let [Some(meta),Some(data),Some(cache_id)] = ids else { return Err(invalid("scratch identity not pinned")); };
    check_distinct_scratch([meta,data,cache_id],image_path,initrd_path)?;
    run_linux_fixture_with_output(image_path,initrd_path,goal,Some(disk),
        vec![CompanionPci::cache(cache),CompanionPci::userdata(userdata),CompanionPci::metadata(metadata)],output)
}

fn run_linux_fixture(image_path:&Path,initrd_path:&Path,goal:Goal,
    disk:Option<virtio_block::Device>,companions:Vec<CompanionPci>)->Result<()>
{
    run_linux_fixture_with_output(image_path,initrd_path,goal,disk,companions,None)
}

fn run_linux_fixture_with_output(image_path:&Path, initrd_path:&Path, goal: Goal,
    mut disk: Option<virtio_block::Device>,
    mut companions: Vec<CompanionPci>,
    output: Option<&Path>,
)->Result<()> {
    let (kvm,_)=open_kvm()?;
    let image=load_file(image_path,MAX_KERNEL)?;
    let initrd=load_file(initrd_path,MAX_INITRD)?;
    let layout=Layout::parse(&image,&initrd,goal)?;
    let run_len=scalar(&kvm,KVM_GET_VCPU_MMAP_SIZE,0).map_err(|e|at("KVM_GET_VCPU_MMAP_SIZE",e))? as usize;
    // mmap is lazy and zeroed, so only pages touched by loader or guest are backed.
    let mut ram=Mapping::new(goal.ram_size(),MAP_PRIVATE|MAP_ANONYMOUS,-1).map_err(|e|at("allocate Linux guest RAM",e))?;
    ram.put(layout.load,&image[layout.file_start..layout.file_start+layout.payload_bytes])?;
    ram.put(layout.initrd,&initrd)?;
    if goal.goldfish_lane() {
        let acpi = goldfish_acpi::tables(goldfish_smoke::MMIO,goldfish_smoke::IRQ as u8)?;
        ram.put(goldfish_acpi::ACPI_BASE as usize,&acpi)?;
    }
    ram.put(PARAMS,&layout.zero)?;
    ram.put(CMDLINE,goal.cmdline())?;
    ram.put(GDT,&mock_gdt())?;

    // Declare the isolated backing before VM/vCPU fds, so it remains
    // valid until the VM is closed. No KVM slot is installed until BAR1
    // has been assigned and PCI memory decoding enabled by this guest.
    let mut address=if matches!(goal,Goal::PciAddressSpace|Goal::AospAddressSpace|Goal::AospAddressService|Goal::AospHostVisual){
        let mut a=AddressRun::new(goal==Goal::PciAddressSpace)?;
        if matches!(goal,Goal::AospAddressService|Goal::AospHostVisual){a.model.enable_host_allocator();a.service=true;}
        Some(a)
    }else{None};
    let vm=new_fd(&kvm,KVM_CREATE_VM,0).map_err(|e|at("KVM_CREATE_VM",e))?;
    if scalar(&kvm,KVM_CHECK_EXTENSION,KVM_CAP_SET_TSS_ADDR).map_err(|e|at("KVM_CHECK_EXTENSION for TSS",e))?>0 {
        scalar(&vm,KVM_SET_TSS_ADDR,0xfffb_d000).map_err(|e|at("KVM_SET_TSS_ADDR",e))?;
    }
    let region=MemoryRegion{slot:0,flags:0,guest_address:0,size:goal.ram_size() as u64,userspace_address:ram.pointer.as_ptr() as u64};
    with_input(&vm,KVM_SET_USER_MEMORY_REGION,&region).map_err(|e|at("KVM_SET_USER_MEMORY_REGION",e))?;
    scalar(&vm,KVM_CREATE_IRQCHIP,0).map_err(|e|at("KVM_CREATE_IRQCHIP",e))?;
    with_input(&vm,KVM_CREATE_PIT2,&Pit{flags:1,pad:[0;15]}).map_err(|e|at("KVM_CREATE_PIT2",e))?;
    let vcpu=new_fd(&vm,KVM_CREATE_VCPU,0).map_err(|e|at("KVM_CREATE_VCPU",e))?;
    let mut run=Mapping::run(&vcpu,run_len).map_err(|e|at("mmap kvm_run",e))?;
    setup_protected_cpu(&kvm,&vcpu,layout.load)?;

    let mut devices=Devices {
        aosp: (matches!(goal, Goal::AospFirstStage | Goal::AospPciGpt) || goal.aosp_mount_lane()).then(|| AospLog {
            pci_probe: goal == Goal::AospPciGpt || goal.aosp_mount_lane(),
            mounts: goal.aosp_mount_lane(),
            data_probe: goal.data_lane(),
            graphics: goal.graphics_lane().then(aosp_graphics_log::Graphics::default),
            ..AospLog::default()
        }),
        storage_goal: matches!(goal, Goal::VirtioStorage | Goal::PciStorage),
        dual_goal: goal == Goal::PciDualStorage,
        console_goal: goal == Goal::PciConsole,
        gpu_goal: goal == Goal::PciGpu,
        address_goal: goal == Goal::PciAddressSpace,
        touch_goal: matches!(goal,Goal::PciTouch(_)),
        goldfish_goal: matches!(goal,Goal::GoldfishPipe { .. }|Goal::GoldfishRender { .. }|Goal::GoldfishTriangle { .. }|Goal::GoldfishTexture { .. }|Goal::GoldfishConfig { .. }|Goal::GoldfishFbo { .. }|Goal::GoldfishHostDraw { .. }),
        ..Devices::default()
    };
    let mut block_irq = false;
    let mut console_irq = false;
    let mut gpu_irq = false;
    let mut touch_irq = false;
    let mut gpu = (goal==Goal::PciGpu||goal.graphics_lane()).then(GpuRun::new);
    let mut goldfish = match goal {
        Goal::GoldfishPipe {holdout}=>Some(goldfish_smoke::Run::new(holdout)),
        Goal::GoldfishRender {pattern}=>Some(goldfish_smoke::Run::render(pattern)),
        Goal::GoldfishTriangle {pattern}=>Some(goldfish_smoke::Run::triangle(pattern)),
        Goal::GoldfishTexture {pattern}=>Some(goldfish_smoke::Run::texture(pattern)),
        Goal::GoldfishConfig {pattern}=>Some(goldfish_smoke::Run::config(pattern)),
        Goal::GoldfishFbo {pattern}=>Some(goldfish_smoke::Run::fbo(pattern)),
        Goal::GoldfishHostDraw {pattern}=>Some(goldfish_smoke::Run::host_draw(pattern)?),
        Goal::AospGoldfish=>Some(goldfish_smoke::Run::stock()),
        Goal::AospRenderBootstrap=>Some(goldfish_smoke::Run::bootstrap()),
        Goal::AospEglBootstrap|Goal::AospVisual=>Some(goldfish_smoke::Run::egl_bootstrap()),
        Goal::AospHostEgl=>Some(goldfish_smoke::Run::host_egl()?),
        Goal::AospHostContext=>Some(goldfish_smoke::Run::host_context()?),
        Goal::AospHostVisual=>{
            let (width,height)=gpu.as_ref().expect("visual goal has primary GPU").device.core().display_dimensions();
            // This virtual display has an explicit 160-dpi logical density;
            // it is not a measurement from the host screen or an invented GPU capability.
            let profile=keryx_render_rust::bootstrap::DisplayProfile::new(width,height,160,160)?;
            Some(goldfish_smoke::Run::host_colors_for_display(profile)?)
        },
        Goal::AospHostGles|Goal::AospAddressSpace|Goal::AospAddressService=>Some(goldfish_smoke::Run::host_gles()?),
        _=>None,
    };
    let mut touch = match goal {
        Goal::PciTouch(fixture)=>Some(TouchRun::new(fixture)),
        _=>None,
    };
    let mut console = (goal==Goal::PciConsole||goal.hvc_data_lane()).then(ConsoleRun::new);
    let mut hvc_mount = goal.hvc_data_lane().then(aosp_hvc_log::MountLog::default);
    let mut gpu_control_reported=false;
    let mut gpu_scanout_reported=false;
    let mut visual_egl_reported=false;
    let mut gles_context_reported=false;
    let mut gles_observe_started=None;
    let mut gpu_grace_started=None;
    let mut stock_hvc_reported=false;
    let vm_started=Instant::now();
    let mut saw_hvc_traffic = false;
    let mut pci = match goal {
        Goal::PciStorage => Some(virtio_pci::Pci::linux()),
        Goal::AospPciGpt | Goal::AospMount | Goal::AospSecondStage | Goal::AospData | Goal::AospHvcData | Goal::AospGpu | Goal::AospGoldfish | Goal::AospRenderBootstrap | Goal::AospEglBootstrap | Goal::AospVisual | Goal::AospHostVisual | Goal::AospAddressSpace | Goal::AospAddressService | Goal::AospHostEgl | Goal::AospHostContext | Goal::AospHostGles | Goal::PciDualStorage => Some(virtio_pci::Pci::aosp_system()),
        _ => None,
    };
    let mut userdata_reported = false;
    let mut reported_userdata_writes = 0;
    let mut reported_userdata_flushes = 0;
    let mut scratch_reported = false;
    let mut aosp_reported = false;
    let mut gpt_reported = false;
    let result=(||{
        for _ in 0..if goal.data_lane() { 4_000_000 } else { 1_000_000 } {
            match scalar(&vcpu,KVM_RUN,0) {
                Ok(_)=>{},
                Err(e) if e.kind()==io::ErrorKind::Interrupted=>continue,
                Err(e)=>return Err(at("KVM_RUN (Linux)",e)),
            }
            match u32::from_le_bytes(run.read(RUN_EXIT_REASON)?) {
                KVM_EXIT_IO=>devices.exit_io(&vm,&mut run,pci.as_mut().zip(disk.as_ref()),
                    &mut companions,console.as_mut(),gpu.as_mut(),touch.as_mut(),goldfish.as_mut(),address.as_mut())?,
                KVM_EXIT_MMIO=>exit_mmio(&mut run, &mut ram, disk.as_mut(), pci.as_mut(),
                    &mut companions,console.as_mut(),gpu.as_mut(),touch.as_mut(),goldfish.as_mut(),address.as_mut())?,
                KVM_EXIT_INTR=>{},
                reason=>return Err(invalid(format!("guest exited before {}: {reason}", goal.description()))),
            }
            if matches!(goal,Goal::AospGoldfish|Goal::AospRenderBootstrap|Goal::AospEglBootstrap|Goal::AospVisual|Goal::AospHostVisual|Goal::AospAddressSpace|Goal::AospAddressService|Goal::AospHostEgl|Goal::AospHostContext|Goal::AospHostGles) && vm_started.elapsed()>=Duration::from_secs(180) {
                return Err(invalid("stock ACPI/Goldfish observation reached its time budget without all real proofs"));
            }
            if let Some(a)=address.as_mut(){a.observe_stock();}
            if let Some(reason)=&devices.address_failure {
                return Err(invalid(format!("Goldfish address-space Linux fixture failed: {reason}")));
            }
            if let Some(goldfish)=&mut goldfish {
                if let Some(reason)=&devices.goldfish_failure {
                    return Err(invalid(format!("guest Goldfish fixture reported {reason}")));
                }
                if goldfish.observe(&vm)? {return Ok(());}
            }
            if let Some(touch)=&mut touch {
                if let Some(reason)=&devices.touch_failure {
                    return Err(invalid(format!("guest evdev fixture reported {reason}")));
                }
                if touch.observe(&mut ram)? {return Ok(());}
                let asserted=touch.pci.intx(touch.device.asserted());
                if touch_irq!=asserted {
                    with_input(&vm,KVM_IRQ_LINE,&IrqLine{irq:virtio_pci::IRQ,level:u32::from(asserted)})
                        .map_err(|e|at("KVM_IRQ_LINE (VirtIO touch)",e))?;
                    touch_irq=asserted;
                }
            }
            if devices.storage_wrong_sector {
                if disk.as_ref().map_or(0, virtio_block::Device::reads) == 0 {
                    return Err(invalid("guest wrong-sector marker preceded a successful VirtIO read"));
                }
                return Err(invalid("guest storage fixture reported STORAGE_FIXTURE_FAIL=payload-checksum (PIO after VirtIO read)"));
            }
            if let Some(device) = &disk {
                let (irq,asserted)=match &pci {
                    Some(p)=>(virtio_pci::IRQ,p.asserted(device) ||
                        companions.iter().any(|row|row.transport.asserted(&row.disk)) ||
                        console.as_ref().is_some_and(|c|c.pci.intx(c.device.asserted())) ||
                        gpu.as_ref().is_some_and(|g|g.pci.intx(g.device.asserted()))),
                    None=>(virtio_block::IRQ,device.asserted()),
                };
                if block_irq!=asserted {
                    with_input(&vm,KVM_IRQ_LINE,&IrqLine{irq,level:u32::from(asserted)})
                        .map_err(|e|at("KVM_IRQ_LINE (VirtIO block)",e))?;
                    block_irq=asserted;
                }
            }
            if let Some(reason) = &devices.storage_failure {
                return Err(invalid(format!("guest storage fixture reported {reason}")));
            }
            if let Some(reason) = &devices.gpu_failure {
                return Err(invalid(format!("guest DRM fixture reported {reason}")));
            }
            if let Some(console)=&mut console {
                let new=console.pci.intx(console.device.asserted());
                // For the HVC data probe the same line is already ORed across all PCI ISRs above.
                if disk.is_none() && new!=console_irq {
                    with_input(&vm,KVM_IRQ_LINE,&IrqLine{irq:virtio_pci::IRQ,level:u32::from(new)})
                        .map_err(|e|at("KVM_IRQ_LINE (VirtIO console)",e))?;
                    console_irq=new;
                }
                if console.device.dropped_diagnostic_bytes()!=0 {
                    return Err(invalid("VirtIO console diagnostic bytes exceeded their retention budget"));
                }
                if let Some(log)=&mut hvc_mount {
                    let bytes=console.device.take_diagnostic();
                    log.receive(&bytes);
                    if matches!(goal,Goal::AospGoldfish|Goal::AospRenderBootstrap|Goal::AospEglBootstrap|Goal::AospVisual|Goal::AospHostVisual|Goal::AospAddressSpace|Goal::AospAddressService|Goal::AospHostEgl|Goal::AospHostContext|Goal::AospHostGles) && !stock_hvc_reported {
                        if let Some(line)=log.exact_line() {
                            eprintln!("AOSP guest HVC1 /data mount evidence: {line}");
                            stock_hvc_reported=true;
                        }
                    }
                    if let Some(g)=devices.aosp.as_mut().and_then(|d|d.graphics.as_mut()){g.hvc(&bytes);}
                    if !saw_hvc_traffic && log.captured_bytes()!=0 {
                        eprintln!("AOSP guest HVC1 transport: received diagnostic bytes from the second output queue");
                        saw_hvc_traffic=true;
                    }
                } else if console.observe(devices.proof)? {
                    return Ok(());
                }
            }
            if let Some(gpu)=&mut gpu {
                let new=gpu.pci.intx(gpu.device.asserted());
                if disk.is_none() && new!=gpu_irq {
                    with_input(&vm,KVM_IRQ_LINE,&IrqLine{irq:virtio_pci::IRQ,level:u32::from(new)})
                        .map_err(|e|at("KVM_IRQ_LINE (VirtIO GPU)",e))?;
                    gpu_irq=new;
                }
                if goal==Goal::PciGpu && gpu.observe(devices.proof,output)?{return Ok(());}
                if goal.graphics_lane() {
                    if let Some(info)=gpu.device.completed_display_info() {
                        if !gpu_control_reported {
                            eprintln!("AOSP PCI GPU control evidence: 0000:00:02.0 completed GET_DISPLAY_INFO ({}x{}, {} scanout)",
                                info.width,info.height,info.scanouts);
                            gpu_control_reported=true;
                        }
                    }
                    if !gpu_scanout_reported && gpu.device.core().transfers()>0 {
                        if let Some(frame)=gpu.device.core().frame() {
                            eprintln!("AOSP PCI GPU scanout diagnostic: completed 2D transfer and visible flush ({}x{}); content unverified",
                                frame.width,frame.height);
                            gpu_scanout_reported=true;
                        }
                    }
                }
            }
            if goal==Goal::PciAddressSpace && devices.proof {
                let a=address.as_ref().ok_or_else(||invalid("address-space Linux device missing"))?;
                if !a.linux_proof(){return Err(invalid("guest address-space receipt without exact host allocation/zero/status evidence"));}
                eprintln!("Goldfish address-space Linux proof: configured; allocations=3 frees=3 zeroed-bytes=24576 status-reads=6");
                eprintln!("Goldfish address-space Linux guest receipt: NATIVE_GOLDFISH_ADDRESS_SPACE=1");
                return Ok(());
            }
            if devices.proof && !matches!(goal,Goal::PciAddressSpace|Goal::PciConsole|Goal::PciGpu|Goal::PciTouch(_)|Goal::GoldfishPipe { .. }|Goal::GoldfishRender { .. }|Goal::GoldfishTriangle { .. }|Goal::GoldfishTexture { .. }|Goal::GoldfishConfig { .. }|Goal::GoldfishFbo { .. }|Goal::GoldfishHostDraw { .. }) {
                if matches!(goal, Goal::VirtioStorage | Goal::PciStorage) {
                    let reads = disk.as_ref().map_or(0, virtio_block::Device::reads);
                    if reads == 0 {
                        return Err(invalid("guest storage marker preceded any successful real VirtIO read"));
                    }
                    let lane=if goal == Goal::PciStorage {"PCI"} else {"MMIO"};
                    eprintln!("VirtIO {lane} storage guest marker received after {reads} successful block reads");
                }
                if goal == Goal::PciDualStorage {
                    let stock = disk.as_ref().ok_or_else(||invalid("missing stock disk proof endpoint"))?;
                    let scratch = &companions.iter().find(|row|row.transport.slot()==virtio_pci::METADATA_SLOT)
                        .ok_or_else(||invalid("missing scratch proof endpoint"))?.disk;
                    if stock.reads()==0 || stock.writes()!=0 || scratch.reads()==0 ||
                        scratch.writes()==0 || scratch.flushes()==0 {
                        return Err(invalid("dual-disk marker preceded completed stock read and scratch read/write/flush"));
                    }
                    eprintln!("VirtIO PCI dual-disk evidence: slot 03.0 {} stock reads and slot 06.0 {} scratch reads, {} writes, {} flushes",
                        stock.reads(), scratch.reads(), scratch.writes(), scratch.flushes());
                }
                return Ok(());
            }
            if let Some(log) = &devices.aosp {
                if let Some(line) = &log.proof {
                    if !aosp_reported {
                        eprintln!("AOSP guest COM1 first-stage evidence: {line}");
                        aosp_reported = true;
                    }
                    if goal == Goal::AospFirstStage {
                        return Ok(());
                    }
                }
                if let Some(read) = disk.as_ref().and_then(virtio_block::Device::completed_gpt_read) {
                    if !gpt_reported {
                        eprintln!(
                            "AOSP PCI block evidence: 0000:00:{:02x}.0 completed read at LBA {} ({} sectors) includes exact GPT LBA 1 from read-only backing",
                            virtio_pci::AOSP_SYSTEM_SLOT, read.first_lba, read.sector_count
                        );
                        gpt_reported = true;
                    }
                }
                // A built-in driver can read the partition table before PID 1.
                // Neither event proves a mount; require both regardless of order.
                if goal == Goal::AospPciGpt && aosp_reported && gpt_reported {
                    return Ok(());
                }
                if goal.aosp_mount_lane() {
                    if !scratch_reported && companions.iter().any(|row|
                        row.transport.slot() == virtio_pci::METADATA_SLOT && row.disk.reads()>0) {
                        eprintln!("AOSP PCI metadata evidence: 0000:00:06.0 completed a scratch disk read");
                        scratch_reported = true;
                    }
                    if goal.data_lane() && !userdata_reported && companions.iter().any(|row|
                        row.transport.slot() == virtio_pci::USERDATA_SLOT && row.disk.reads()>0) {
                        eprintln!("AOSP PCI userdata evidence: 0000:00:05.0 completed a userdata disk read");
                        userdata_reported = true;
                    }
                    if goal.data_lane() {
                        if let Some(userdata) = companions.iter().find(|row|
                            row.transport.slot() == virtio_pci::USERDATA_SLOT).map(|row| &row.disk) {
                            let (writes, flushes) = (userdata.writes(), userdata.flushes());
                            if (writes.is_power_of_two() && writes != reported_userdata_writes)
                                || (flushes.is_power_of_two() && flushes != reported_userdata_flushes) {
                                eprintln!("AOSP userdata IO progress: {} reads, {writes} writes, {flushes} flushes", userdata.reads());
                                reported_userdata_writes = writes;
                                reported_userdata_flushes = flushes;
                            }
                        }
                    }
                    let stage_proof = match goal {
                        Goal::AospData => log.second_stage && userdata_reported && log.data_mounted,
                        Goal::AospHvcData | Goal::AospGpu | Goal::AospGoldfish | Goal::AospRenderBootstrap | Goal::AospEglBootstrap | Goal::AospVisual | Goal::AospHostVisual | Goal::AospAddressSpace | Goal::AospAddressService | Goal::AospHostEgl | Goal::AospHostContext | Goal::AospHostGles => log.second_stage && userdata_reported &&
                            hvc_mount.as_ref().and_then(|h|h.exact_line()).is_some(),
                        Goal::AospSecondStage => log.second_stage,
                        _ => log.mounted == ALL_MOUNTS,
                    };
                    if aosp_reported && gpt_reported && scratch_reported && stage_proof {
                        if goal==Goal::AospAddressService {
                            if gpu_control_reported {
                                if let Some(a)=address.as_ref().filter(|a|a.stock_service_proof()){
                                    let p=a.model.progress();
                                    eprintln!("AOSP Goldfish host allocator counters: opens={} maps={} frees={} mailbox-replies={}",p.service_opens,p.service_maps,p.service_frees,p.service_reply_writes);
                                    eprintln!("AOSP Goldfish host allocator observation: stock mailbox and exclusive BAR allocation; gralloc/HWC UI unverified");
                                    return Ok(());
                                }
                                let start=gpu_grace_started.get_or_insert_with(Instant::now);
                                if start.elapsed()>=Duration::from_secs(90){
                                    return Err(invalid("stock /data and GPU control passed, but real Goldfish allocator open/map not observed"));
                                }
                            }
                        } else if goal==Goal::AospAddressSpace {
                            if gpu_control_reported {
                                if address.as_ref().is_some_and(|a|a.stock_proof()) {
                                    eprintln!("AOSP Goldfish address-space observation: actual driver register configuration and handle/ping page echo; gralloc services unverified");
                                    return Ok(());
                                }
                                let start=gpu_grace_started.get_or_insert_with(Instant::now);
                                if start.elapsed()>=Duration::from_secs(70) {
                                    return Err(invalid("stock /data and GPU control passed, but Goldfish address-space driver did not complete real validated registration"));
                                }
                            }
                        } else if goal==Goal::AospHostGles {
                            if gpu_control_reported {
                                if goldfish.as_ref().is_some_and(|f|f.host_context_read()) && !gles_context_reported {
                                    gles_context_reported=true;
                                    eprintln!("AOSP stock EGL context observation: guest consumed real driver-backed context, pbuffer and make-current replies; Android UI unverified");
                                }
                                if gles_context_reported && goldfish.as_ref().is_some_and(|f|f.host_gles_read()) {
                                    // The milestone is historical. Observe briefly for
                                    // actual later commands/diagnostics, not a fake frame.
                                    let start=gles_observe_started.get_or_insert_with(Instant::now);
                                    if start.elapsed()>=Duration::from_secs(2) {
                                        eprintln!("AOSP stock GLES observation: guest consumed glGetError on its current driver context; Android UI unverified");
                                        return Ok(());
                                    }
                                }
                                let start=gpu_grace_started.get_or_insert_with(Instant::now);
                                if start.elapsed()>=Duration::from_secs(75) {
                                    return Err(invalid("stock /data and GPU control passed, but no complete GLES error and integer replies were read on the current driver context"));
                                }
                            }
                        } else if goal==Goal::AospHostContext {
                            if gpu_control_reported {
                                if goldfish.as_ref().is_some_and(|f|f.host_context_read()) {
                                    eprintln!("AOSP stock EGL context observation: guest consumed real driver-backed context, pbuffer and make-current replies; Android UI unverified");
                                    return Ok(());
                                }
                                let start=gpu_grace_started.get_or_insert_with(Instant::now);
                                if start.elapsed()>=Duration::from_secs(60) {
                                    return Err(invalid("stock /data and GPU control passed, but no complete real EGL context/pbuffer/binding replies were read"));
                                }
                            }
                        } else if goal==Goal::AospHostEgl {
                            if gpu_control_reported {
                                if goldfish.as_ref().is_some_and(|f|f.host_config_read()) {
                                    eprintln!("AOSP host EGL observation: stock guest consumed real driver EGL version and offscreen config table; stock window and Android UI unverified");
                                    return Ok(());
                                }
                                let start=gpu_grace_started.get_or_insert_with(Instant::now);
                                if start.elapsed()>=Duration::from_secs(40) {
                                    return Err(invalid("stock /data and GPU control passed, but no complete host-driver EGL config table was read"));
                                }
                            }
                        } else if goal==Goal::AospHostVisual {
                            if gpu_control_reported {
                                if goldfish.as_ref().is_some_and(|f|f.host_context_read()) && !gles_context_reported {
                                    gles_context_reported=true;
                                    eprintln!("AOSP stock EGL context observation: guest consumed real driver-backed context, pbuffer and make-current replies; Android UI unverified");
                                }
                                if gles_context_reported && goldfish.as_ref().is_some_and(|f|f.host_gles_read()) && !visual_egl_reported {
                                    // Start a fresh observation epoch; a framebuffer
                                    // from before the real GLES binding cannot pass.
                                    if let Some(g)=gpu.as_mut(){g.device.begin_capture_epoch();}
                                    visual_egl_reported=true;
                                    eprintln!("AOSP stock GLES observation: guest consumed glGetError on its current driver context; Android UI unverified");
                                }
                                // A real frame must have arrived after guest-controlled
                                // transfers+flush; EGL success alone cannot produce a PNG.
                                // This gate requires the stock system-driver context
                                // and GLES receipts and only captures actual VirtIO scanout.
                                if visual_egl_reported {
                                    if let Some(frame)=gpu.as_ref().and_then(|g|g.device.core().guest_scanout_frame()) {
                                        let path=output.ok_or_else(||invalid("missing stock system-driver visual output path"))?;
                                        write_fresh_frame(path,frame.rgba)?;
                                        eprintln!("AOSP visual frame evidence: complete guest transfer and flush; width={} height={} bytes={}",frame.width,frame.height,frame.rgba.len());
                                        eprintln!("AOSP visual observation: real nonuniform stock guest scanout, Home unverified");
                                        return Ok(());
                                    }
                                }
                                let start=gpu_grace_started.get_or_insert_with(Instant::now);
                                // A different HWC publication route may eventually post
                                // a real shared colorbuffer; until that is instrumented
                                // a missing scanout is a true negative, never a frame.
                                if start.elapsed()>=Duration::from_secs(100) || vm_started.elapsed()>=Duration::from_secs(170) || log.panic {
                                    if log.graphics.as_ref().is_some_and(|g|g.hard_failure_seen()) {
                                        eprintln!("AOSP host visual diagnostic: stock graphics hard failure observed");
                                    }
                                    eprintln!("AOSP host visual diagnostic: no guest-rendered scanout after bounded observation");
                                    return Err(invalid("stock system-driver visual capture did not observe a real guest scanout"));
                                }
                            }
                        } else if goal==Goal::AospVisual {
                            if gpu_control_reported {
                                if let Some(frame)=gpu.as_ref().and_then(|g|g.device.core().guest_scanout_frame()) {
                                    let path=output.ok_or_else(||invalid("missing stock visual output path"))?;
                                    write_fresh_frame(path,frame.rgba)?;
                                    eprintln!("AOSP visual frame evidence: complete guest transfer and flush; width={} height={} bytes={}",frame.width,frame.height,frame.rgba.len());
                                    eprintln!("AOSP visual observation: real nonuniform stock guest scanout, Home unverified");
                                    return Ok(());
                                }
                                if goldfish.as_ref().is_some_and(|f|f.egl_diagnostic_read()) && !visual_egl_reported {
                                    visual_egl_reported=true;
                                    eprintln!("AOSP visual diagnostic: stock EGL unavailable reply read");
                                }
                                let start=gpu_grace_started.get_or_insert_with(Instant::now);
                                let failed=log.graphics.as_ref().is_some_and(|g|g.hard_failure_seen());
                                // Allow a bounded grace period after the known graphics
                                // failure: the capture can only pass on guest DMA/flush,
                                // never on an EGL diagnostic or an implicit blank screen.
                                if (failed && start.elapsed()>=Duration::from_secs(8)) ||
                                    start.elapsed()>=Duration::from_secs(25) ||
                                    vm_started.elapsed()>=Duration::from_secs(170) || log.panic {
                                    if failed {eprintln!("AOSP visual diagnostic: stock graphics hard failure observed");}
                                    eprintln!("AOSP visual diagnostic: no guest-rendered scanout after bounded observation");
                                    return Err(invalid("stock visual capture did not observe a real guest scanout"));
                                }
                            }
                        } else if goal==Goal::AospEglBootstrap {
                            if gpu_control_reported {
                                if goldfish.as_ref().is_some_and(|f|f.egl_diagnostic_read()) {
                                    eprintln!("AOSP Rust EGL diagnostic observation: stock guest consumed an explicit EGL-unavailable reply; no initialized EGL or UI claim");
                                    return Ok(());
                                }
                                let start=gpu_grace_started.get_or_insert_with(Instant::now);
                                if start.elapsed()>=Duration::from_secs(40) {
                                    return Err(invalid("stock /data and GPU control passed, but no complete Rust EGL diagnostic reply was read"));
                                }
                            }
                        } else if goal==Goal::AospRenderBootstrap {
                            if gpu_control_reported {
                                if goldfish.as_ref().is_some_and(|f|f.bootstrap_extension_read()) {
                                    eprintln!("AOSP Rust bootstrap observation: stock guest consumed a complete host extensions reply; EGL and UI unverified");
                                    return Ok(());
                                }
                                let start=gpu_grace_started.get_or_insert_with(Instant::now);
                                if start.elapsed()>=Duration::from_secs(40) {
                                    return Err(invalid("stock /data and GPU control passed, but no complete Rust host extensions reply was read"));
                                }
                            }
                        } else if goal==Goal::AospGoldfish {
                            if gpu_control_reported {
                                if goldfish.as_ref().is_some_and(|f|f.stock_opengles_seen()) {
                                    eprintln!("AOSP Goldfish observation: stock opengles selector reached the transport; UI unverified");
                                    return Ok(());
                                }
                                let start=gpu_grace_started.get_or_insert_with(Instant::now);
                                if start.elapsed()>=Duration::from_secs(26) {
                                    return Err(invalid("stock /data and GPU control passed, but no exact Goldfish opengles request arrived"));
                                }
                            }
                        } else if goal==Goal::AospGpu {
                            if gpu_control_reported {
                                let start=gpu_grace_started.get_or_insert_with(||{
                                    if let Some(line)=hvc_mount.as_ref().and_then(|h|h.exact_line()){
                                        eprintln!("AOSP guest HVC1 /data mount evidence: {line}");
                                    }
                                    Instant::now()
                                });
                                let failed=log.graphics.as_ref().is_some_and(|g|g.hard_failure_seen());
                                if failed || log.panic || start.elapsed()>=Duration::from_secs(12) ||
                                    vm_started.elapsed()>=Duration::from_secs(185)
                                {
                                    let outcome=if failed {"matched a stock graphics failure"}
                                        else if log.panic {"guest kernel panicked after control/data proof"}
                                        else {"no classified terminal graphics error before observation ended"};
                                    eprintln!("AOSP GPU graphics observation: {outcome}; UI unverified");
                                    return Ok(());
                                }
                            }
                        } else {
                            if let Some(line)=hvc_mount.as_ref().and_then(|h|h.exact_line()) {
                                eprintln!("AOSP guest HVC1 /data mount evidence: {line}");
                            }
                            return Ok(());
                        }
                    }
                    if log.panic {
                        return Err(invalid(format!(
                            "guest panicked before {} (first-init={aosp_reported}, second-init={}, GPT={gpt_reported}, metadata-I/O={scratch_reported}, userdata-I/O={userdata_reported}, /data={}, mount-mask={:#x})",
                            goal.description(), log.second_stage, log.data_mounted, log.mounted
                        )));
                    }
                }
                if goal == Goal::AospPciGpt && log.panic {
                    return Err(invalid(format!(
                        "guest kernel panicked before both AOSP PCI proofs (init={aosp_reported}, GPT={gpt_reported})"
                    )));
                }
            }
        }
        Err(invalid(format!("KVM exit budget exhausted before {}", goal.description())))
    })();
    if let Some(a)=&address {a.report();}
    if let Some(g)=devices.aosp.as_ref().and_then(|d|d.graphics.as_ref()){g.report();}
    if result.is_err() {
        let tail=devices.serial_tail();
        if let Some(goldfish)=&goldfish {goldfish.report_stock_state();}
        if !goal.graphics_lane() && !tail.is_empty(){eprintln!("Linux guest COM1 diagnostic tail:\n{tail}");}
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    fn synthetic()->Vec<u8>{
        let mut i=vec![0u8;512*7];
        i[0x1f1]=4;
        i[0x201]=0x66;
        i[0x1f4..0x1f8].copy_from_slice(&64u32.to_le_bytes());
        i[0x1fe..0x200].copy_from_slice(&[0x55,0xaa]);
        i[0x202..0x206].copy_from_slice(b"HdrS");
        i[0x206..0x208].copy_from_slice(&0x020fu16.to_le_bytes());
        i[0x211]=1;
        i[0x22c..0x230].copy_from_slice(&0x37ff_ffffu32.to_le_bytes());
        i[0x230..0x234].copy_from_slice(&0x20_0000u32.to_le_bytes());
        i[0x234]=1;
        i[0x236]=1;
        i[0x238..0x23c].copy_from_slice(&4096u32.to_le_bytes());
        i[0x258..0x260].copy_from_slice(&0x100_0000u64.to_le_bytes());
        i[0x260..0x264].copy_from_slice(&0x200_0000u32.to_le_bytes());
        i
    }
    #[test]
    fn valid_linux_setup_uses_protected_entry_and_disjoint_regions(){
        let l=Layout::parse(&synthetic(),b"070701 fixture", Goal::LinuxPid1).unwrap();
        assert_eq!(l.file_start,2560);
        assert_eq!(l.payload_bytes,1024);
        assert_eq!(l.load,0x100_0000);
        assert_eq!(usize32(&l.zero,0x214).unwrap(),l.load);
        assert_eq!(usize32(&l.zero,0x218).unwrap(),l.initrd);
        assert_eq!(l.zero[0x1e8],3);
        assert_eq!(usize32(&l.zero,0x228).unwrap(),CMDLINE);
        assert_eq!(u64_at(&l.zero,0x2d0+20).unwrap(),LEGACY_RAM_END);
    }
    #[test]
    fn refuses_missing_header_and_overlapping_placements(){
        assert!(Layout::parse(&synthetic()[..0x220],b"070701 fixture", Goal::LinuxPid1).is_err());
        let mut bad=synthetic();
        bad[0x258..0x260].copy_from_slice(&0xffff_ffff_ffff_ffffu64.to_le_bytes());
        assert!(Layout::parse(&bad,b"070701 fixture", Goal::LinuxPid1).is_err());
        let mut bad=synthetic();
        bad[0x22c..0x230].copy_from_slice(&0x100000u32.to_le_bytes());
        assert!(Layout::parse(&bad,b"070701 fixture", Goal::LinuxPid1).is_err());
        assert!(Layout::parse(&synthetic(),b"not cpio", Goal::LinuxPid1).is_err());
    }
    #[test]
    fn acpi_goldfish_tables_are_scoped_and_excluded_from_ordinary_guest_ram() {
        let old = Layout::parse(&synthetic(), b"070701fixture", Goal::LinuxPid1).ok().unwrap();
        assert_eq!(u64_at(&old.zero, 0x70).unwrap(), 0);
        assert_eq!(old.zero[0x1e8], 3);
        assert!(Goal::LinuxPid1.cmdline().windows(b"acpi=off".len()).any(|s|s==b"acpi=off"));
        for holdout in [false,true] {
            let goal=Goal::GoldfishPipe {holdout};
            let x = Layout::parse(&synthetic(), b"070701fixture", goal).ok().unwrap();
            assert_eq!(u64_at(&x.zero, 0x70).unwrap(), goldfish_acpi::ACPI_BASE);
            assert_eq!(x.zero[0x1e8], 6);
            assert!(!goal.cmdline().windows(b"acpi=off".len()).any(|s|s==b"acpi=off"));
            assert!(goal.cmdline().windows(b" noapic ".len()).any(|s|s==b" noapic "));
            let map:Vec<_>=(0..usize::from(x.zero[0x1e8])).map(|i|{
                let off=0x2d0+i*20;
                (u64_at(&x.zero,off).unwrap(),u64_at(&x.zero,off+8).unwrap(),u32_at(&x.zero,off+16).unwrap())
            }).collect();
            assert_eq!(map[2],(goldfish_acpi::ACPI_BASE,goldfish_acpi::ACPI_TABLE_SIZE,3));
            assert_eq!(map[3],(goldfish_acpi::ACPI_NVS_BASE,goldfish_acpi::ACPI_NVS_SIZE,4));
            assert!(map.windows(2).all(|rows|rows[0].0+rows[0].1==rows[1].0));
            let tables=goldfish_acpi::tables(goldfish_smoke::MMIO,goldfish_smoke::IRQ as u8).unwrap();
            assert_eq!(tables.len() as u64,map[2].1+map[3].1);
            assert_eq!(&tables[..8],b"RSD PTR ");
            assert!(u64::from(goldfish_smoke::MMIO)>goal.ram_size() as u64);
        }
    }

    #[test]
    fn checks_cpuid_pit_and_irq_abi(){
        assert_eq!(size_of::<CpuIdEntry>(),40);
        assert_eq!(size_of::<CpuId>(),8+40*CPU_LEAVES);
        assert_eq!(size_of::<Pit>(),64);
        assert_eq!(size_of::<IrqLine>(),8);
        assert_eq!(KVM_GET_SUPPORTED_CPUID,0xc008ae05);
        assert_eq!(KVM_SET_CPUID2,0x4008ae90);
        assert_eq!(KVM_CREATE_IRQCHIP,0xae60);
        assert_eq!(KVM_CREATE_PIT2,0x4040ae77);
        assert_eq!(KVM_IRQ_LINE,0x4008ae61);
    }
    #[test]
    fn com1_loopback_and_thre_irq(){
        let mut u=Uart::default();
        u.write(4,0x0a);
        u.write(1,2);
        assert!(u.irq());
        assert_eq!(u.read(2),2);
        assert!(!u.irq());
        assert_eq!(u.write(0,b'x'),Some(b'x'));
        assert!(u.irq());
        u.write(2,1);
        u.write(4,0x1a);
        assert_eq!(u.read(6),0x90);
        assert_eq!(u.write(0,7),None);
        assert_eq!(u.read(5)&1,1);
        assert_eq!(u.read(0),7);
    }
    #[test]
    fn pid_proof_requires_the_dedicated_port(){
        let mut d=Devices::default();
        for &ch in PROOF { d.write(COM1,ch); }
        assert!(!d.proof);
        for &ch in &PROOF[..PROOF.len()-1] {d.write(DEBUG_PORT,ch);}
        assert!(!d.proof);
        d.write(DEBUG_PORT,b'\n');
        assert!(d.proof);
    }

    #[test]
    fn aosp_proof_requires_complete_genuine_style_uart_line() {
        let mut devices = Devices {aosp:Some(AospLog::default()), ..Devices::default()};
        for &c in PROOF {
            devices.write(DEBUG_PORT, c);
        }
        assert!(!devices.proof);
        for line in [
            "init: init first stage started!\n",
            "[  1.022] other: init first stage started!\n",
            "[  1.022] init: init first stage started! extras\n",
            "[  1.022][ C1] init: init first stage started!\n",
            "[  1.022] init: init first stage started!",
        ] {
            for &c in line.as_bytes() { devices.write(COM1, c); }
            assert!(devices.aosp.as_ref().unwrap().proof.is_none());
        }
        // Complete the previous line with an invalid suffix so it cannot count.
        for &c in b" invalid\n<6>[    1.040332][    T1] init: init first stage started!\r" {
            devices.write(COM1, c);
        }
        assert!(devices.aosp.as_ref().unwrap().proof.is_none());
        devices.write(COM1,b'\n');
        assert_eq!(devices.aosp.as_ref().unwrap().proof.as_deref(),
            Some("<6>[    1.040332][    T1] init: init first stage started!"));
    }

    #[test]
    fn accepts_kernel_printk_without_caller_tag_and_stays_bounded() {
        assert_eq!(kernel_log_body(b"[    6.011072] init: init first stage started!"),
            Some(AOSP_FIRST_STAGE_LOG));
        assert!(kernel_log_body(b"[garbage] init: init first stage started!").is_none());
        let mut log=AospLog::default();
        for _ in 0..999 {log.receive(b'x');}
        assert!(log.overflow);
        assert_eq!(log.line.len(),384);
        log.receive(b'\n');
        assert!(!log.overflow && log.line.is_empty() && log.proof.is_none());
    }

    #[test]
    fn aosp_has_logging_and_scoped_boot_arguments() {
        let a = std::str::from_utf8(Goal::AospFirstStage.cmdline()).unwrap();
        let l = std::str::from_utf8(Goal::LinuxPid1.cmdline()).unwrap();
        assert!(a.contains("rdinit=/init") && a.contains("loglevel=7") && a.contains("printk.time=1"));
        assert!(a.contains("androidboot.hardware=android_agent_native") && !l.contains("androidboot"));
        assert!(Layout::parse(&synthetic(), b"070701 fixture", Goal::AospFirstStage).is_ok());
    }
    #[test]
    fn stock_aosp_has_pci_ranchu_arguments_without_security_overrides() {
        let cmd = std::str::from_utf8(Goal::AospPciGpt.cmdline()).unwrap();
        assert!(cmd.contains("pci=conf1,nomsi") && cmd.contains("androidboot.hardware=ranchu"));
        assert!(cmd.contains("8250.nr_uarts=1") && cmd.contains("clocksource=pit"));
        assert!(!cmd.contains("virtio_mmio") && !cmd.contains("pci=off"));
        assert!(!cmd.contains("verity") && !cmd.contains("vbmeta") && !cmd.contains("selinux"));
        assert!(Layout::parse(&synthetic(), b"070701 fixture", Goal::AospPciGpt).is_ok());
    }

    #[test]
    fn bootconfig_trailer_checksum_is_bounded_and_required_only_for_mount_probe() {
        let mut init = b"070701 pristine fixture".to_vec();
        let payload = b"androidboot.hardware = ranchu\n\0";
        init.extend_from_slice(payload);
        init.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        init.extend_from_slice(&payload.iter().map(|b|u32::from(*b)).sum::<u32>().to_le_bytes());
        init.extend_from_slice(b"#BOOTCONFIG\n");
        assert!(check_bootconfig(&init).is_ok());
        assert!(Layout::parse(&synthetic(), &init, Goal::AospMount).is_ok());
        init[b"070701 pristine fixture".len()] ^= 1;
        assert!(check_bootconfig(&init).is_err());
        assert!(Layout::parse(&synthetic(), b"070701 fixture", Goal::AospMount).is_err());
        assert!(Layout::parse(&synthetic(), b"070701 fixture", Goal::AospPciGpt).is_ok());
    }

    #[test]
    fn aosp_gpu_lane_uses_stock_mount_args_and_only_its_fixed_log_filter() {
        fn init_with(filter:&[u8])->Vec<u8>{
            let mut out=b"070701 minimal fixture".to_vec();
            let mut text=b"androidboot.hardware = ranchu\n".to_vec();
            text.extend_from_slice(filter);
            text.push(0);
            let sum=text.iter().fold(0u32,|n,b|n+u32::from(*b));
            out.extend_from_slice(&text);
            out.extend_from_slice(&(text.len() as u32).to_le_bytes());
            out.extend_from_slice(&sum.to_le_bytes());
            out.extend_from_slice(b"#BOOTCONFIG\n");
            out
        }
        assert_eq!(Goal::AospGpu.cmdline(),Goal::AospHvcData.cmdline());
        assert!(Goal::AospGpu.hvc_data_lane());
        assert_eq!(Goal::AospGpu.ram_size(),DATA_RAM);
        let graphics=init_with(aosp_graphics_log::PROPERTY_LINE);
        let vold=init_with(aosp_hvc_log::PROPERTY_LINE);
        assert!(Layout::parse(&synthetic(),&graphics,Goal::AospGpu).is_ok());
        assert!(Layout::parse(&synthetic(),&vold,Goal::AospGpu).is_err());
        assert!(Layout::parse(&synthetic(),&vold,Goal::AospHvcData).is_ok());
        assert!(Layout::parse(&synthetic(),&graphics,Goal::AospHvcData).is_err());
    }

    #[test]
    fn stock_goldfish_inherits_stock_disks_and_hvc_but_no_guest_property_overrides() {
        let mut text=b"androidboot.hardware = \"ranchu\"\n".to_vec();
        text.extend_from_slice(b"androidboot.boot_devices = \"pci0000:00/0000:00:03.0 pci0000:00/0000:00:06.0\"\n");
        text.extend_from_slice(b"androidboot.vbmeta.size = \"4096\"\nandroidboot.vbmeta.hash_alg = \"sha256\"\n");
        text.extend_from_slice(format!("androidboot.vbmeta.digest = \"{}\"\n","a1".repeat(32)).as_bytes());
        text.extend_from_slice(aosp_graphics_log::PROPERTY_LINE);
        let wrap=|lines:&[u8]| {
            let mut rd=b"070701 minimal fixture".to_vec();
            let mut trailer=lines.to_vec();
            trailer.extend_from_slice(&[0;4]);
            rd.extend_from_slice(&trailer);
            rd.extend_from_slice(&(trailer.len() as u32).to_le_bytes());
            rd.extend_from_slice(&trailer.iter().map(|&b|u32::from(b)).sum::<u32>().to_le_bytes());
            rd.extend_from_slice(b"#BOOTCONFIG\n");
            rd
        };
        let g=Goal::AospGoldfish;
        assert!(g.graphics_lane() && g.hvc_data_lane() && g.goldfish_lane());
        assert_eq!(g.ram_size(),Goal::AospGpu.ram_size());
        let b=Goal::AospRenderBootstrap;
        assert!(b.graphics_lane() && b.hvc_data_lane() && b.goldfish_lane());
        assert_eq!(b.cmdline(),g.cmdline());
        assert!(Layout::parse(&synthetic(),&wrap(&text),b).is_ok());
        let e=Goal::AospEglBootstrap;
        assert!(e.graphics_lane() && e.hvc_data_lane() && e.goldfish_lane());
        assert_eq!(e.cmdline(),g.cmdline());
        assert!(Layout::parse(&synthetic(),&wrap(&text),e).is_ok());
        let v=Goal::AospVisual;
        assert!(v.graphics_lane() && v.hvc_data_lane() && v.goldfish_lane());
        assert_eq!(v.cmdline(),g.cmdline());
        assert!(Layout::parse(&synthetic(),&wrap(&text),v).is_ok());
        let h=Goal::AospHostEgl;
        assert!(h.graphics_lane() && h.hvc_data_lane() && h.goldfish_lane());
        assert_eq!(h.cmdline(),g.cmdline());
        assert!(Layout::parse(&synthetic(),&wrap(&text),h).is_ok());
        let hc=Goal::AospHostContext;
        assert!(hc.graphics_lane() && hc.hvc_data_lane() && hc.goldfish_lane());
        assert_eq!(hc.cmdline(),g.cmdline());
        assert!(Layout::parse(&synthetic(),&wrap(&text),hc).is_ok());
        let hg=Goal::AospHostGles;
        assert!(hg.graphics_lane() && hg.hvc_data_lane() && hg.goldfish_lane());
        assert_eq!(hg.cmdline(),g.cmdline());
        assert!(Layout::parse(&synthetic(),&wrap(&text),hg).is_ok());
        let hv=Goal::AospHostVisual;
        assert!(hv.graphics_lane() && hv.hvc_data_lane() && hv.goldfish_lane());
        assert_eq!(hv.cmdline(),g.cmdline());
        assert!(Layout::parse(&synthetic(),&wrap(&text),hv).is_ok());
        assert!(!Goal::AospGpu.goldfish_lane());
        let args=std::str::from_utf8(g.cmdline()).unwrap();
        assert!(!args.contains("acpi=off") && args.contains("pci=conf1,nomsi,noacpi"));
        let x=Layout::parse(&synthetic(), &wrap(&text), g).unwrap_or_else(|err|panic!("{err}"));
        assert_eq!(u64_at(&x.zero,0x70).unwrap(),goldfish_acpi::ACPI_BASE);
        for extra in [
            b"androidboot.hardware.gltransport = \"virtio-gpu-pipe\"\n".as_slice(),
            b"androidboot.verifiedbootstate = \"orange\"\n",
            b"androidboot.selinux = \"permissive\"\n",
            b"androidboot.hardware = \"ranchu\"\n",
        ] {
            let bad=[text.as_slice(),extra].concat();
            assert!(Layout::parse(&synthetic(),&wrap(&bad),g).is_err());
            assert!(Layout::parse(&synthetic(),&wrap(&bad),b).is_err());
            assert!(Layout::parse(&synthetic(),&wrap(&bad),e).is_err());
            assert!(Layout::parse(&synthetic(),&wrap(&bad),v).is_err());
            assert!(Layout::parse(&synthetic(),&wrap(&bad),h).is_err());
        }
    }

    #[test]
    fn only_successful_exact_first_stage_mounts_count() {
        let metadata = "init: [libfs_mgr]__mount(source=/dev/block/pci/pci0000:00/0000:00:06.0/by-name/metadata,target=/metadata,type=ext4)=0: Success";
        let system = "init: [libfs_mgr]__mount(source=/dev/block/dm-16,target=/system,type=ext4)=0";
        let vendor = "init: [libfs_mgr] __mount(source=/dev/dm-4,target=/vendor,type=erofs)=0";
        assert_eq!(fs_mgr_mount_success(metadata),Some(META_MOUNT));
        assert_eq!(fs_mgr_mount_success(system),Some(SYSTEM_MOUNT));
        assert_eq!(fs_mgr_mount_success(vendor),Some(VENDOR_MOUNT));
        for false_evidence in [
            system.replace(")=0",")=-1"),
            system.replace(")=0",")=0000"),
            system.replace("/system","/system_ext"),
            system.replace("ext4","overlay"),
            system.replace("/dev/block/dm-16","/dev/block/vda"),
            system.replace("libfs_mgr","other"),
            metadata.replace("06.0","03.0"),
        ] {
            assert!(fs_mgr_mount_success(&false_evidence).is_none());
        }
        let mut log=AospLog {mounts:true,..AospLog::default()};
        let mut line = |body:&str| {
            for b in format!("[    8.000003][    T1] {body}\n").bytes() { log.receive(b); }
            log.mounted
        };
        assert_eq!(line(system),0); // trusted PID 1 first-stage log must precede all mounts
        assert_eq!(line(AOSP_FIRST_STAGE_LOG),0);
        assert_eq!(line(metadata),META_MOUNT);
        assert_eq!(line(system),META_MOUNT|SYSTEM_MOUNT);
        assert_eq!(line(vendor),ALL_MOUNTS);
    }

    #[test]
    fn second_stage_requires_earlier_first_stage_and_is_not_a_mount() {
        let mut log = AospLog { mounts:true, ..AospLog::default() };
        fn write(log:&mut AospLog,body:&str) {
            for b in format!("[    8.000003][    T1] {body}\n").bytes() { log.receive(b); }
        }
        write(&mut log,AOSP_SECOND_STAGE_LOG);
        assert!(!log.second_stage);
        write(&mut log,AOSP_FIRST_STAGE_LOG);
        write(&mut log,"other: init second stage started!");
        assert!(!log.second_stage);
        write(&mut log,AOSP_SECOND_STAGE_LOG);
        assert!(log.second_stage);
        assert_eq!(log.mounted,0);
        let cfg = std::str::from_utf8(Goal::AospSecondStage.cmdline()).unwrap();
        assert!(cfg.contains("printk.devkmsg=on"));
        assert!(!std::str::from_utf8(Goal::AospPciGpt.cmdline()).unwrap().contains("printk.devkmsg"));
    }

    #[test]
    fn late_data_proof_requires_precise_successful_dm_mount_after_second_init() {
        let success = "vold: [libfs_mgr] __mount(source=/dev/block/dm-4,target=/data,type=ext4)=0: Success";
        assert!(fs_mgr_data_mount_success(success));
        assert!(!fs_mgr_data_mount_success(&success.replace("dm-4","vdc")));
        assert!(!fs_mgr_data_mount_success(&success.replace("ext4","tmpfs")));
        assert!(!fs_mgr_data_mount_success(&success.replace("=0: Success","=-1: Permission denied")));
        assert!(!fs_mgr_data_mount_success(&success.replace("/data","/data_mirror")));
        assert!(!fs_mgr_data_mount_success(&success.replace("vold: ","other: ")));
        assert!(!fs_mgr_data_mount_success("init: processing action (post-fs-data)"));
        fn signal(log:&mut AospLog,tag:&str,msg:&str) {
            for b in format!("[    8.440243][ {tag}] {msg}\n").bytes(){log.receive(b);}
        }
        let mut log = AospLog {mounts:true,data_probe:true,..AospLog::default()};
        signal(&mut log,"T55",success);
        assert!(!log.data_mounted);
        signal(&mut log,"T1",AOSP_FIRST_STAGE_LOG);
        signal(&mut log,"T1",AOSP_SECOND_STAGE_LOG);
        signal(&mut log,"C1",success);
        assert!(!log.data_mounted);
        signal(&mut log,"T55",success);
        assert!(log.data_mounted);
        assert_eq!(log.mounted,0);
    }

    #[test]
    fn data_scratch_identity_must_be_pairwise_and_distinct_from_boot_fixtures() {
        let path = Path::new(file!());
        // Unit-test current package runs from native-vmm root.
        let meta = std::fs::metadata(path).unwrap();
        let actual = (meta.dev(),meta.ino());
        assert!(check_distinct_scratch([(0,1),(0,2),(0,3)],path,path).is_ok());
        assert!(check_distinct_scratch([(0,1),(0,2),(0,1)],path,path).is_err());
        assert!(check_distinct_scratch([(0,1),actual,(0,3)],path,path).is_err());
        assert_eq!(Goal::AospPciGpt.ram_size(),RAM);
        assert_eq!(Goal::AospData.ram_size(),DATA_RAM);
    }

    #[test]
    fn gpu_output_evidence_is_new_private_and_never_overwrites_or_follows_links() {
        use std::{fs,os::unix::fs::symlink,time::{SystemTime,UNIX_EPOCH}};
        let t=SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir=std::env::temp_dir().join(format!("native-gpu-evidence-{}-{t}",std::process::id()));
        fs::create_dir(&dir).unwrap();
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup{fn drop(&mut self){let _=std::fs::remove_dir_all(&self.0);}}
        let _cleanup=Cleanup(dir.clone());
        let frame=dir.join("receipt.rgba");
        write_fresh_frame(&frame,b"RGBA").unwrap();
        assert_eq!(fs::metadata(&frame).unwrap().mode()&0o777,0o600);
        assert!(write_fresh_frame(&frame,b"do not overwrite").is_err());
        let link=dir.join("link.rgba");
        symlink(&frame,&link).unwrap();
        assert!(write_fresh_frame(&link,b"do not follow").is_err());
        assert_eq!(fs::read(&frame).unwrap(),b"RGBA");
        let mut pio=Devices {gpu_goal:true,..Devices::default()};
        for &c in gpu_frame_proof::PIO_MARKER {pio.write(COM1,c);}
        assert!(!pio.proof);
        for &c in gpu_frame_proof::PIO_MARKER {pio.write(DEBUG_PORT,c);}
        assert!(pio.proof);
    }

    #[test]
    fn console_proof_requires_exact_bounded_hvc1_line_and_separate_pio() {
        let mut log=ConsoleMarker::default();
        log.receive(b"prefix NATIVE_VIRTIO_CONSOLE_HVC1=1\n");
        log.receive(b"NATIVE_VIRTIO_CONSOLE_HVC1=1");
        assert!(!log.proof);
        log.receive(b" suffix\n");
        assert!(!log.proof);
        log.receive(&[b'x';80]);
        log.receive(b"NATIVE_VIRTIO_CONSOLE_HVC1=1\n");
        assert!(!log.proof);
        log.receive(b"NATIVE_VIRTIO_CONSOLE_HVC1=HOLDOUT\r\n");
        assert!(log.holdout && !log.proof);
        log.receive(b"NATIVE_VIRTIO_CONSOLE_HVC1=1\r");
        assert!(!log.proof);
        log.receive(b"\n");
        assert!(log.proof);
        let mut pio=Devices {console_goal:true,..Devices::default()};
        for &c in CONSOLE_PIO_PROOF { pio.write(COM1,c); }
        for &c in PROOF { pio.write(DEBUG_PORT,c); }
        assert!(!pio.proof);
        for &c in CONSOLE_PIO_PROOF { pio.write(DEBUG_PORT,c); }
        assert!(pio.proof);
        assert!(!ConsoleRun::new().observe(true).unwrap());
    }

    #[test]
    fn touch_requires_full_arm_on_its_port_and_pickup_after_six_events() {
        use virtio_touch::FixtureGesture::Exact;
        let mut run=TouchRun::new(Exact);
        for &b in TOUCH_ARM.iter().chain(b"\n"){
            run.accept(DEBUG_PORT,b).unwrap();
        }
        assert!(!run.pending_arm);
        for &b in b"x".iter().chain(TOUCH_ARM).chain(b"\n"){
            run.accept(TOUCH_ARM_PORT,b).unwrap();
        }
        assert!(!run.pending_arm);
        for _ in 0..48 {run.accept(TOUCH_ARM_PORT,b'x').unwrap();}
        for &b in TOUCH_ARM.iter().chain(b"\n") {run.accept(TOUCH_ARM_PORT,b).unwrap();}
        assert!(!run.pending_arm);
        for &b in TOUCH_ARM {run.accept(TOUCH_ARM_PORT,b).unwrap();}
        assert!(!run.pending_arm);
        run.accept(TOUCH_ARM_PORT,b'\n').unwrap();
        assert!(run.pending_arm && !run.armed);
        for &b in TOUCH_RECEIPT {run.accept(DEBUG_PORT,b).unwrap();}
        assert!(run.accept(DEBUG_PORT,b'\n').is_err());
        assert!(run.receipt.is_none());
        for &b in TOUCH_ARM {run.accept(TOUCH_ARM_PORT,b).unwrap();}
        assert!(run.accept(TOUCH_ARM_PORT,b'\n').is_err());
    }

    #[test]
    fn dual_marker_requires_exact_debug_port_sequence() {
        let mut d=Devices {dual_goal:true,..Devices::default()};
        for b in DUAL_STORAGE_PROOF { d.write(COM1,*b); }
        for b in STORAGE_PROOF { d.write(DEBUG_PORT,*b); }
        assert!(!d.proof);
        for b in DUAL_STORAGE_PROOF { d.write(DEBUG_PORT,*b); }
        assert!(d.proof);
    }

    #[test]
    fn storage_holdout_never_marks_success() {
        let mut d = Devices { storage_goal: true, ..Devices::default() };
        for &c in STORAGE_WRONG_SECTOR { d.write(COM1, c); }
        assert!(!d.storage_wrong_sector && !d.proof);
        for &c in STORAGE_WRONG_SECTOR { d.write(DEBUG_PORT, c); }
        assert!(d.storage_wrong_sector && !d.proof);
        let mut other = Devices::default();
        for &c in STORAGE_WRONG_SECTOR { other.write(DEBUG_PORT, c); }
        assert!(!other.storage_wrong_sector && !other.proof);
    }

    #[test]
    fn storage_failure_line_is_reported_early_and_stays_scoped() {
        let mut d = Devices {storage_goal:true, ..Devices::default()};
        for &c in b"prefix STORAGE_FIXTURE_FAIL=irrelevant\nSTORAGE_FIXTURE_FAIL=payload-checksum\r\n" {
            d.write(COM1,c);
        }
        assert_eq!(d.storage_failure.as_deref(),Some("STORAGE_FIXTURE_FAIL=payload-checksum"));
        assert!(!d.proof);
        let mut l = Devices::default();
        for &c in b"STORAGE_FIXTURE_FAIL=irrelevant\n" {l.write(COM1,c);}
        assert!(l.storage_failure.is_none());
    }
}
