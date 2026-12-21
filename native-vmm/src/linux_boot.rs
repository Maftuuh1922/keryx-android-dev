//! Narrow Linux/x86 direct boot of trusted bzImage + newc fixtures.
//! References: Linux x86 boot protocol, Linux zero page, and Linux KVM API.
use super::*;
#[path = "virtio_block.rs"]
mod virtio_block;
#[path = "virtio_pci.rs"]
mod virtio_pci;
use std::{collections::VecDeque, io::Read, path::Path};

const RAM: usize = 384 * 1024 * 1024;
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
const STORAGE_BOOT_ARGS: &[u8] = b"console=ttyS0,115200n8 earlycon=uart8250,io,0x3f8,115200n8 rdinit=/init nokaslr acpi=off noapic pci=off i8042.nokbd i8042.noaux panic=0 loglevel=5 virtio_mmio.device=4K@0xd0000000:5\0";
const PCI_STORAGE_BOOT_ARGS: &[u8] = b"console=ttyS0,115200n8 earlycon=uart8250,io,0x3f8,115200n8 rdinit=/init nokaslr acpi=off noapic pci=conf1,nomsi i8042.nokbd i8042.noaux panic=0 loglevel=5\0";
const AOSP_PCI_BOOT_ARGS: &[u8] = b"console=ttyS0,115200n8 earlycon=uart8250,io,0x3f8,115200n8 rdinit=/init nokaslr acpi=off noapic pci=conf1,nomsi i8042.nokbd i8042.noaux panic=0 loglevel=7 printk.time=1 8250.nr_uarts=1 clocksource=pit androidboot.hardware=ranchu androidboot.force_normal_boot=1\0";
const STORAGE_PROOF: &[u8] = b"NATIVE_VIRTIO_BLOCK_READ=1\n";
const STORAGE_WRONG_SECTOR: &[u8] = b"NATIVE_VIRTIO_WRONG_SECTOR=1\n";
const AOSP_FIRST_STAGE_LOG: &str = "init: init first stage started!";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Goal {
    LinuxPid1,
    AospFirstStage,
    VirtioStorage,
    PciStorage,
    AospPciGpt,
}
impl Goal {
    fn cmdline(self) -> &'static [u8] {
        match self {
            Self::LinuxPid1 => BOOT_ARGS,
            Self::AospFirstStage => AOSP_BOOT_ARGS,
            Self::VirtioStorage => STORAGE_BOOT_ARGS,
            Self::PciStorage => PCI_STORAGE_BOOT_ARGS,
            Self::AospPciGpt => AOSP_PCI_BOOT_ARGS,
        }
    }
    fn description(self) -> &'static str {
        match self {
            Self::LinuxPid1 => "Linux PID 1 proof",
            Self::AospFirstStage => "AOSP first-stage init log",
            Self::VirtioStorage => "guest VirtIO MMIO block proof",
            Self::PciStorage => "guest VirtIO PCI block proof",
            Self::AospPciGpt => "AOSP first-stage COM1 and stock PCI system GPT read proofs",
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

struct Layout {
    file_start:usize, payload_bytes:usize, load:usize, initrd:usize, zero:[u8;PAGE],
}
impl Layout {
    fn parse(image:&[u8],initrd:&[u8],goal: Goal)->Result<Self> {
        if get::<2>(image,0x1fe)?!=[0x55,0xaa] || get::<4>(image,0x202)?!=*b"HdrS" {
            return Err(invalid("not an x86 Linux bzImage boot header"));
        }
        if u16_at(image,0x206)?<0x20c || get::<1>(image,0x211)?[0]&1==0 || u16_at(image,0x236)?&1==0 {
            return Err(invalid("requires a high-loaded x86-64 bzImage with boot protocol 2.12 or newer"));
        }
        if !initrd.starts_with(b"070701") && !initrd.starts_with(b"070702") {
            return Err(invalid("requires the trusted newc initramfs fixture (uncompressed)"));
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
        if !(payload_bytes..=RAM/2).contains(&runtime_bytes){
            return Err(invalid("protected payload and init_size cannot fit the bounded guest"));
        }

        let load=if get::<1>(image,0x234)?[0]!=0 {
            let align=usize32(image,0x230)?;
            if !align.is_power_of_two() || !(PAGE..=RAM).contains(&align){return Err(invalid("bad relocatable kernel alignment"));}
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
        let init_limit=usize32(image,0x22c)?.saturating_add(1).min(RAM);
        let init_location=init_limit.checked_sub(initrd.len()).map(|end|end & !(PAGE-1))
            .ok_or_else(||invalid("initramfs will not fit under initrd_addr_max"))?;
        if load<LOW_BOUNDARY || image_end>init_location || init_location>=RAM {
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
        zero[0x1e8]=3;
        for (n,(addr,len,kind)) in [
            (0u64,LEGACY_RAM_END,1u32),
            (LEGACY_RAM_END,LOW_BOUNDARY as u64-LEGACY_RAM_END,2),
            (LOW_BOUNDARY as u64,(RAM-LOW_BOUNDARY) as u64,1),
        ].into_iter().enumerate() {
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
        if tag.trim() != "T1" {
            return None;
        }
        return Some(body.trim_start_matches(' '));
    }
    Some(body)
}

#[derive(Default)]
struct AospLog {
    line: Vec<u8>,
    overflow: bool,
    proof: Option<String>,
    diagnostics: usize,
    pci_probe: bool,
    panic: bool,
}
impl AospLog {
    fn receive(&mut self, byte: u8) {
        const MAX_LINE: usize = 384;
        const MAX_DIAGNOSTIC_LINES: usize = 18;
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
                } else if self.diagnostics < MAX_DIAGNOSTIC_LINES &&
                    (body.starts_with("Run /init as init process") ||
                     body.starts_with("Failed to execute /init") ||
                     body.starts_with("Kernel panic") ||
                     body.starts_with("init: ") ||
                     (self.pci_probe && (body.starts_with("pci 0000:00:03.0:") ||
                      body.starts_with("virtio_blk ") || body.starts_with("vda: ")))) {
                    // Selected guest diagnostics are bounded and never treated as proof.
                    let safe: String = body.chars().filter(|c| !c.is_control()).collect();
                    eprintln!("AOSP guest COM1: {safe}");
                    self.diagnostics += 1;
                }
            }
        }
        self.line.clear();
        self.overflow = false;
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
        if self.storage_goal && byte == b'\n' && self.storage_failure.is_none() {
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
                let expected = if self.storage_goal { STORAGE_PROOF } else { PROOF };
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
    )->Result<()> {
        let [dir,width,pl,ph,c0,c1,c2,c3]=run.read(RUN_IO_FIELDS)?;
        let width=usize::from(width);
        let count=u32::from_le_bytes([c0,c1,c2,c3]) as usize;
        let port=u16::from_le_bytes([pl,ph]);
        let off=usize::try_from(u64::from_le_bytes(run.read(RUN_IO_DATA_OFFSET)?)).map_err(|_|invalid("KVM I/O offset overflow"))?;
        if off<RUN_MIN_SIZE || !matches!(width,1|2|4) || count==0 { return Err(invalid("bad Linux PIO transfer header")); }
        let bytes=width.checked_mul(count).filter(|n|*n<=MAX_PIO_BYTES).ok_or_else(||invalid("Linux PIO transfer exceeds the size budget"))?;
        if let Some((transport,block)) = pci {
            if !matches!(dir,0|KVM_EXIT_IO_OUT) {return Err(invalid("unknown Linux PIO direction"));}
            if (0xcf8..=0xcff).contains(&port) {
                let mut data = if dir == KVM_EXIT_IO_OUT {run.read_dynamic(off,bytes)?} else {vec![0xff;bytes]};
                if transport.ports(port,width,dir == KVM_EXIT_IO_OUT,&mut data,block)? {
                    if dir == 0 {run.put(off,&data)?;}
                    return Ok(());
                }
            }
        }
        match dir {
            KVM_EXIT_IO_OUT=>{
                let data=run.read_dynamic(off,bytes)?;
                if width==1 {
                    for byte in data {self.write(port,byte);}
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
) -> Result<()> {
    let addr = u64::from_le_bytes(run.read(MMIO_ADDR)?);
    let len = u32::from_le_bytes(run.read(MMIO_LEN)?) as usize;
    let write = run.read::<1>(MMIO_IS_WRITE)?[0];
    let end = addr.checked_add(len as u64).ok_or_else(|| invalid("MMIO address overflow"))?;
    if !(1..=8).contains(&len) || write>1 {
        return Err(invalid("bad MMIO transfer header"));
    }
    if let Some(device) = disk {
        let (base,extent)=if pci.is_some() {(virtio_pci::BASE,virtio_pci::SIZE)}
                          else {(virtio_block::BASE,virtio_block::REGION)};
        if (base..base+extent).contains(&addr) {
            if end > base+extent {return Err(invalid("VirtIO access crosses MMIO device window"));}
            let off = (addr-base) as usize;
            let mut data = run.read::<8>(MMIO_DATA)?;
            if let Some(transport)=pci {
                transport.mmio(ram,device,off,write!=0,&mut data[..len])?;
            } else if write==0 {
                device.read(off,&mut data[..len])?;
            } else {
                device.write(ram,off,&data[..len])?;
            }
            if write == 0 {run.put(MMIO_DATA,&data[..len])?;}
            return Ok(());
        }
    }
    if addr<(RAM as u64) {
        return Err(invalid(format!("unexpected MMIO inside guest RAM at {addr:#x}")));
    }
    if write==0 {run.put(MMIO_DATA,&[0xff;8][..len])?;}
    Ok(())
}

pub fn boot_fixture(image_path:&Path, initrd_path:&Path)->Result<()> {
    run_linux_fixture(image_path, initrd_path, Goal::LinuxPid1, None)
}

pub fn boot_aosp_fixture(image_path:&Path, initrd_path:&Path)->Result<()> {
    run_linux_fixture(image_path, initrd_path, Goal::AospFirstStage, None)
}

pub fn boot_storage_fixture(image_path: &Path, initrd_path: &Path, disk_path: &Path) -> Result<()> {
    let disk = virtio_block::read_fixture(disk_path).map_err(|e| at("open read-only storage fixture",e))?;
    run_linux_fixture(image_path,initrd_path,Goal::VirtioStorage,Some(virtio_block::Device::new(disk)))
}

pub fn boot_pci_storage_fixture(image_path:&Path, initrd_path:&Path, disk_path:&Path)->Result<()> {
    let device=virtio_block::Device::open_file(disk_path)
        .map_err(|e|at("open read-only file-backed PCI disk fixture",e))?;
    run_linux_fixture(image_path,initrd_path,Goal::PciStorage,Some(device))
}

pub fn boot_aosp_pci_probe(image_path: &Path, initrd_path: &Path, disk_path: &Path) -> Result<()> {
    let device = virtio_block::Device::open_system_gpt_file(disk_path)
        .map_err(|e| at("open read-only AOSP PCI system disk fixture", e))?;
    run_linux_fixture(image_path, initrd_path, Goal::AospPciGpt, Some(device))
}

fn run_linux_fixture(image_path:&Path, initrd_path:&Path, goal: Goal,
    mut disk: Option<virtio_block::Device>,
)->Result<()> {
    let (kvm,_)=open_kvm()?;
    let image=load_file(image_path,MAX_KERNEL)?;
    let initrd=load_file(initrd_path,MAX_INITRD)?;
    let layout=Layout::parse(&image,&initrd,goal)?;
    let run_len=scalar(&kvm,KVM_GET_VCPU_MMAP_SIZE,0).map_err(|e|at("KVM_GET_VCPU_MMAP_SIZE",e))? as usize;
    // mmap is lazy and zeroed, so only pages touched by loader or guest are backed.
    let mut ram=Mapping::new(RAM,MAP_PRIVATE|MAP_ANONYMOUS,-1).map_err(|e|at("allocate Linux guest RAM",e))?;
    ram.put(layout.load,&image[layout.file_start..layout.file_start+layout.payload_bytes])?;
    ram.put(layout.initrd,&initrd)?;
    ram.put(PARAMS,&layout.zero)?;
    ram.put(CMDLINE,goal.cmdline())?;
    ram.put(GDT,&mock_gdt())?;

    let vm=new_fd(&kvm,KVM_CREATE_VM,0).map_err(|e|at("KVM_CREATE_VM",e))?;
    if scalar(&kvm,KVM_CHECK_EXTENSION,KVM_CAP_SET_TSS_ADDR).map_err(|e|at("KVM_CHECK_EXTENSION for TSS",e))?>0 {
        scalar(&vm,KVM_SET_TSS_ADDR,0xfffb_d000).map_err(|e|at("KVM_SET_TSS_ADDR",e))?;
    }
    let region=MemoryRegion{slot:0,flags:0,guest_address:0,size:RAM as u64,userspace_address:ram.pointer.as_ptr() as u64};
    with_input(&vm,KVM_SET_USER_MEMORY_REGION,&region).map_err(|e|at("KVM_SET_USER_MEMORY_REGION",e))?;
    scalar(&vm,KVM_CREATE_IRQCHIP,0).map_err(|e|at("KVM_CREATE_IRQCHIP",e))?;
    with_input(&vm,KVM_CREATE_PIT2,&Pit{flags:1,pad:[0;15]}).map_err(|e|at("KVM_CREATE_PIT2",e))?;
    let vcpu=new_fd(&vm,KVM_CREATE_VCPU,0).map_err(|e|at("KVM_CREATE_VCPU",e))?;
    let mut run=Mapping::run(&vcpu,run_len).map_err(|e|at("mmap kvm_run",e))?;
    setup_protected_cpu(&kvm,&vcpu,layout.load)?;

    let mut devices=Devices {
        aosp: matches!(goal, Goal::AospFirstStage | Goal::AospPciGpt).then(|| AospLog {
            pci_probe: goal == Goal::AospPciGpt,
            ..AospLog::default()
        }),
        storage_goal: matches!(goal, Goal::VirtioStorage | Goal::PciStorage),
        ..Devices::default()
    };
    let mut block_irq = false;
    let mut pci = match goal {
        Goal::PciStorage => Some(virtio_pci::Pci::linux()),
        Goal::AospPciGpt => Some(virtio_pci::Pci::aosp_system()),
        _ => None,
    };
    let mut aosp_reported = false;
    let mut gpt_reported = false;
    let result=(||{
        for _ in 0..1_000_000 {
            match scalar(&vcpu,KVM_RUN,0) {
                Ok(_)=>{},
                Err(e) if e.kind()==io::ErrorKind::Interrupted=>continue,
                Err(e)=>return Err(at("KVM_RUN (Linux)",e)),
            }
            match u32::from_le_bytes(run.read(RUN_EXIT_REASON)?) {
                KVM_EXIT_IO=>devices.exit_io(&vm,&mut run,pci.as_mut().zip(disk.as_ref()))?,
                KVM_EXIT_MMIO=>exit_mmio(&mut run, &mut ram, disk.as_mut(), pci.as_mut())?,
                KVM_EXIT_INTR=>{},
                reason=>return Err(invalid(format!("guest exited before {}: {reason}", goal.description()))),
            }
            if devices.storage_wrong_sector {
                if disk.as_ref().map_or(0, virtio_block::Device::reads) == 0 {
                    return Err(invalid("guest wrong-sector marker preceded a successful VirtIO read"));
                }
                return Err(invalid("guest storage fixture reported STORAGE_FIXTURE_FAIL=payload-checksum (PIO after VirtIO read)"));
            }
            if let Some(device) = &disk {
                let (irq,asserted)=match &pci {
                    Some(p)=>(virtio_pci::IRQ,p.asserted(device)),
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
            if devices.proof {
                if matches!(goal, Goal::VirtioStorage | Goal::PciStorage) {
                    let reads = disk.as_ref().map_or(0, virtio_block::Device::reads);
                    if reads == 0 {
                        return Err(invalid("guest storage marker preceded any successful real VirtIO read"));
                    }
                    let lane=if goal == Goal::PciStorage {"PCI"} else {"MMIO"};
                    eprintln!("VirtIO {lane} storage guest marker received after {reads} successful block reads");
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
                if goal == Goal::AospPciGpt && log.panic {
                    return Err(invalid(format!(
                        "guest kernel panicked before both AOSP PCI proofs (init={aosp_reported}, GPT={gpt_reported})"
                    )));
                }
            }
        }
        Err(invalid(format!("KVM exit budget exhausted before {}", goal.description())))
    })();
    if result.is_err() {
        let tail=devices.serial_tail();
        if !tail.is_empty(){eprintln!("Linux guest COM1 diagnostic tail:\n{tail}");}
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
