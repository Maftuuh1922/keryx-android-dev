//! Minimal bounded VirtIO 1.2 modern MMIO block device, one split queue, read-only.
 //! Standard: https://docs.oasis-open.org/virtio/virtio/v1.2/virtio-v1.2.html
use std::{
    fs::{self, OpenOptions},
    io::{self, Read},
    ops::Range,
    os::unix::fs::OpenOptionsExt,
    path::Path,
    sync::atomic::{fence, Ordering},
};

#[path = "file_disk.rs"]
mod file_disk;
#[path = "scratch_disk.rs"]
mod scratch_disk;

enum Backing {
    Memory(Vec<u8>),
    File(file_disk::FileDisk),
    Scratch(scratch_disk::ScratchDisk),
}
impl Backing {
    fn size(&self) -> u64 {
        match self {
            Self::Memory(data) => data.len() as u64,
            Self::File(file) => file.size(),
            Self::Scratch(file) => file.size(),
        }
    }
    fn read_at(&self, offset: u64, data: &mut [u8]) -> io::Result<()> {
        if offset.checked_add(data.len() as u64).map_or(true, |end| end > self.size()) {
            return Err(invalid("read exceeds virtual disk capacity"));
        }
        match self {
            Self::Memory(image) => {
                let start = usize::try_from(offset).map_err(|_|invalid("invalid memory disk offset"))?;
                let slice = image.get(start..start+data.len()).ok_or_else(||invalid("invalid memory disk read"))?;
                data.copy_from_slice(slice);
                Ok(())
            }
            Self::File(file) => file.read_exact_at(offset, data),
            Self::Scratch(file) => file.read_exact_at(offset, data),
        }
    }
    #[cfg(test)]
    fn memory(&self) -> &[u8] {
        match self { Self::Memory(data) => data, _ => panic!("expected test memory backing") }
    }
}

pub const BASE: u64 = 0xd000_0000;
pub const REGION: u64 = 4096;
pub const IRQ: u32 = 5;
const SECTOR: usize = 512;
const PRIMARY_GPT_OFFSET: u64 = SECTOR as u64;
const MAX_DISK: usize = 16 * 1024 * 1024;
const MAX_REQUEST: usize = 512 * 1024;
const MOUNT_SEGMENT_BYTES: usize = 256 * 1024;
const MOUNT_SEGMENTS: usize = 16;
const MOUNT_MAX_REQUEST: usize = MOUNT_SEGMENT_BYTES * MOUNT_SEGMENTS;
const MAX_QUEUE: usize = 128;
const VERSION_1: u64 = 1 << 32;
const FEATURE_SIZE_MAX: u64 = 1 << 1;
const FEATURE_SEG_MAX: u64 = 1 << 2;
const FEATURE_RO: u64 = 1 << 5;
const FEATURE_FLUSH: u64 = 1 << 9;
const FEATURES_OK: u32 = 8;
const DRIVER_OK: u32 = 4;
const NEEDS_RESET: u32 = 64;
const FAILED: u32 = 128;
const S_OK: u8 = 0;
const S_IOERR: u8 = 1;
const S_UNSUPP: u8 = 2;

fn invalid(message: &'static str)->io::Error {io::Error::new(io::ErrorKind::InvalidData,message)}

pub trait Memory {
    fn size(&self) -> usize;
    fn read<const N:usize>(&self, address:usize)->io::Result<[u8;N]>;
    fn write(&mut self, address:usize, data:&[u8])->io::Result<()>;
}

pub fn read_fixture(path:&Path)->io::Result<Vec<u8>> {
    const O_NONBLOCK:i32=0x800;
    const O_NOFOLLOW:i32=0x2_0000;
    if !fs::symlink_metadata(path)?.file_type().is_file() {
        return Err(invalid("disk fixture must be a regular file, not a link, FIFO or host device"));
    }
    let file=OpenOptions::new().read(true).custom_flags(O_NONBLOCK|O_NOFOLLOW).open(path)?;
    let meta=file.metadata()?;
    let size=meta.len();
    if !meta.is_file() || size<SECTOR as u64 || size>MAX_DISK as u64 || size%SECTOR as u64!=0 {
        return Err(invalid("disk must be a regular 512-byte-aligned file of 512 bytes to 16 MiB"));
    }
    let mut data=Vec::new();
    file.take(MAX_DISK as u64+1).read_to_end(&mut data)?;
    if data.len() as u64!=size {
        return Err(invalid("disk fixture changed length while being read"));
    }
    Ok(data)
}

fn bounded(mem:&impl Memory, address:u64, size:usize)->io::Result<Range<usize>> {
    let start=usize::try_from(address).map_err(|_|invalid("guest DMA address does not fit"))?;
    let end=start.checked_add(size).filter(|end|*end<=mem.size()).ok_or_else(||invalid("guest DMA range outside RAM"))?;
    Ok(start..end)
}
fn intersects(a:&Range<usize>,b:&Range<usize>)->bool { a.start<a.end && b.start<b.end && a.start<b.end && b.start<a.end }

#[derive(Default)]
struct Queue {
    n:usize,
    ready:bool,
    desc:u64,
    avail:u64,
    used:u64,
    seen:u16,
    tail:u16,
}
struct Rings {
    desc:Range<usize>,
    avail:Range<usize>,
    used:Range<usize>,
}
impl Rings {
    fn regions(&self)->[&Range<usize>;3]{[&self.desc,&self.avail,&self.used]}
}
impl Queue {
    fn rings(&self, mem:&impl Memory)->io::Result<Rings> {
        if !self.n.is_power_of_two() || self.n>MAX_QUEUE || self.desc%16!=0 ||
            self.avail%2!=0 || self.used%4!=0 {
            return Err(invalid("invalid VirtIO split-queue size or alignment"));
        }
        let desc=bounded(mem,self.desc,16*self.n)?;
        let avail=bounded(mem,self.avail,4+2*self.n)?;
        let used=bounded(mem,self.used,4+8*self.n)?;
        if intersects(&desc,&avail)||intersects(&desc,&used)||intersects(&avail,&used){
            return Err(invalid("VirtIO ring metadata overlaps"));
        }
        Ok(Rings{desc,avail,used})
    }
}
struct Buffer {
    range:Range<usize>,
    writable:bool,
}
fn read_chain(mem:&impl Memory,q:&Queue,rings:&Rings,head:u16,max_request:usize)->io::Result<Vec<Buffer>> {
    let mut seen=[false;MAX_QUEUE];
    let mut next=head as usize;
    let mut any_writable=false;
    let mut total=0usize;
    let mut buffers=Vec::new();
    loop {
        if next>=q.n || seen[next] {return Err(invalid("invalid or cyclic VirtIO descriptor chain"));}
        seen[next]=true;
        let raw=mem.read::<16>(rings.desc.start+next*16)?;
        let gpa=u64::from_le_bytes(raw[0..8].try_into().unwrap());
        let len=u32::from_le_bytes(raw[8..12].try_into().unwrap()) as usize;
        let flags=u16::from_le_bytes(raw[12..14].try_into().unwrap());
        if flags&!3!=0{return Err(invalid("unsupported VirtIO descriptor flags (no indirect descriptors)"));}
        let writable=flags&2!=0;
        if any_writable && !writable{return Err(invalid("VirtIO writable descriptor precedes a readable descriptor"));}
        any_writable|=writable;
        total=total.checked_add(len).filter(|total|*total<=max_request+16+1)
            .ok_or_else(||invalid("VirtIO request exceeds the transfer bound"))?;
        let range=bounded(mem,gpa,len)?;
        if rings.regions().into_iter().any(|r|intersects(&range,r)){
            return Err(invalid("VirtIO request overlaps its ring metadata"));
        }
        buffers.push(Buffer{range,writable});
        if flags&1==0{break;}
        next=u16::from_le_bytes(raw[14..16].try_into().unwrap()) as usize;
    }
    Ok(buffers)
}

fn copy_out(mem:&mut impl Memory,buffers:&[Buffer],bytes:&[u8])->io::Result<()>{
    let mut pos=0;
    for b in buffers.iter().filter(|b|b.writable){
        if pos==bytes.len(){break;}
        let n=(bytes.len()-pos).min(b.range.len());
        if n!=0 {mem.write(b.range.start,&bytes[pos..pos+n])?;}
        pos+=n;
    }
    if pos!=bytes.len(){return Err(invalid("insufficient VirtIO writable request bytes"));}
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GptRead {
    pub first_lba: u64,
    pub sector_count: usize,
}

struct GptProbe {
    expected: [u8; SECTOR],
    completed: Option<GptRead>,
}
impl GptProbe {
    fn new(disk: &Backing) -> io::Result<Self> {
        let mut expected = [0u8; SECTOR];
        disk.read_at(PRIMARY_GPT_OFFSET, &mut expected)?;
        // This is a narrowly scoped header spot-check, NOT a full GPT/AVB validator.
        let le32 = |n| u32::from_le_bytes(expected[n..n+4].try_into().unwrap());
        if &expected[..8] != b"EFI PART" || le32(8) != 0x0001_0000 ||
            !(92..=SECTOR as u32).contains(&le32(12)) ||
            u64::from_le_bytes(expected[24..32].try_into().unwrap()) != 1
        {
            return Err(invalid("AOSP system disk lacks a valid primary GPT header at LBA 1"));
        }
        Ok(Self { expected, completed: None })
    }
    fn check_read(&self, offset: u64, data: &[u8]) -> Option<GptRead> {
        let start = usize::try_from(PRIMARY_GPT_OFFSET.checked_sub(offset)?).ok()?;
        let actual = data.get(start..start.checked_add(SECTOR)?)?;
        if actual != self.expected { return None; }
        Some(GptRead { first_lba: offset / SECTOR as u64, sector_count: data.len() / SECTOR })
    }
}

#[derive(Default)]
struct Transfers {
    read: bool,
    write: bool,
    flush: bool,
    gpt: Option<GptRead>,
}

fn copy_in(mem: &impl Memory, buffers: &[Buffer], mut skip: usize, data: &mut [u8]) -> io::Result<()> {
    // A validated maximum request and the descriptor bounds constrain each copy.
    let mut done = 0;
    for buffer in buffers.iter().filter(|b| !b.writable) {
        let skip_here = skip.min(buffer.range.len());
        skip -= skip_here;
        let mut pos = buffer.range.start + skip_here;
        while pos < buffer.range.end {
            let count = (buffer.range.end - pos).min(data.len() - done);
            if count == 0 { return Err(invalid("excess VirtIO outgoing request bytes")); }
            if count >= 512 {
                data[done..done+512].copy_from_slice(&mem.read::<512>(pos)?);
                pos += 512;
                done += 512;
            } else {
                data[done] = mem.read::<1>(pos)?[0];
                pos += 1;
                done += 1;
            }
        }
    }
    if skip != 0 || done != data.len() { return Err(invalid("truncated VirtIO outgoing request")); }
    Ok(())
}

fn serve(mem:&mut impl Memory,disk:&Backing,buffers:&[Buffer],gpt:Option<&GptProbe>,
    flush_negotiated: bool)
    ->io::Result<(u32,Transfers)> {

    let readonly_total:usize=buffers.iter().filter(|b|!b.writable).map(|b|b.range.len()).sum();
    let writable_total:usize=buffers.iter().filter(|b|b.writable).map(|b|b.range.len()).sum();
    let Some(status_addr)=buffers.iter().rev().find(|b|b.writable&&!b.range.is_empty()).map(|b|b.range.end-1) else {
        return Err(invalid("VirtIO block request has no writable status byte"));
    };
    if readonly_total<16{
        mem.write(status_addr,&[S_IOERR])?;
        return Ok((1,Transfers::default()));
    }
    let mut hdr=[0u8;16];
    let mut pos=0;
    for b in buffers.iter().filter(|b|!b.writable) {
        for addr in b.range.clone().take(16-pos) {
            hdr[pos]=mem.read::<1>(addr)?[0];pos+=1;
        }
        if pos==16{break;}
    }
    let kind=u32::from_le_bytes(hdr[0..4].try_into().unwrap());
    let sector=u64::from_le_bytes(hdr[8..16].try_into().unwrap());
    let payload=writable_total-1;
    let mut transfers=Transfers::default();
    let mut wrote=0usize;
    let status=match kind {
        0 if readonly_total==16 && payload!=0 && payload%SECTOR==0=>{
            if let Some(offset)=sector.checked_mul(SECTOR as u64) {
                if offset.checked_add(payload as u64).is_some_and(|end|end<=disk.size()) {
                    let mut data=vec![0u8;payload];
                    if disk.read_at(offset,&mut data).is_ok() {
                        copy_out(mem,buffers,&data)?;
                        wrote=data.len();
                        transfers.read=true;
                        transfers.gpt=gpt.and_then(|probe|probe.check_read(offset,&data));
                        S_OK
                    } else {S_IOERR}
                } else {S_IOERR}
            } else {S_IOERR}
        },
        1 if writable_total == 1 && readonly_total > 16 && (readonly_total-16) % SECTOR == 0 => {
            match (disk, sector.checked_mul(SECTOR as u64)) {
                (Backing::Scratch(file), Some(offset))
                    if offset.checked_add((readonly_total-16) as u64).is_some_and(|end| end <= file.size()) =>
                {
                    let mut data = vec![0u8; readonly_total-16];
                    copy_in(mem, buffers, 16, &mut data)?;
                    if file.write_all_at(offset, &data).is_ok() {
                        transfers.write = true;
                        S_OK
                    } else { S_IOERR }
                }
                _ => S_IOERR, // stock is never written or reopened writable
            }
        },
        0|1=>S_IOERR,
        4 if flush_negotiated && readonly_total == 16 && writable_total == 1 && sector == 0 => {
            match disk {
                Backing::Scratch(file) if file.sync_data().is_ok() => {
                    transfers.flush = true;
                    S_OK
                }
                Backing::Scratch(_) => S_IOERR,
                _ => S_UNSUPP,
            }
        },
        8 if readonly_total==16 && payload==20=>{
            let serial = if matches!(disk, Backing::Scratch(_)) { b"ANDROID-AGENT-RW-001" }
                         else { b"ANDROID-AGENT-RO-001" };
            copy_out(mem,buffers,serial)?;wrote=serial.len();S_OK
        },
        _=>S_UNSUPP,
    };
    mem.write(status_addr,&[status])?;
    Ok(((wrote+1) as u32,transfers))
}

pub struct Device {
    disk:Backing,
    device_sel:u32,
    driver_sel:u32,
    accepted:u64,
    status:u32,
    selected:u32,
    interrupt:u32,
    queue:Queue,
    reads:u64,
    writes:u64,
    flushes:u64,
    mount_limits:bool,
    gpt: Option<GptProbe>,
}
impl Device {
    pub fn new(disk:Vec<u8>)->Self{
        Self::from_backing(Backing::Memory(disk))
    }
    pub fn open_file(path: &Path) -> io::Result<Self> {
        Ok(Self::from_backing(Backing::File(file_disk::FileDisk::open(path)?)))
    }
    pub fn open_system_gpt_file(path: &Path) -> io::Result<Self> {
        let mut device = Self::open_file(path)?;
        device.gpt = Some(GptProbe::new(&device.disk)?);
        Ok(device)
    }
    pub fn open_mount_system_file(path: &Path) -> io::Result<Self> {
        let mut device = Self::open_system_gpt_file(path)?;
        device.mount_limits = true;
        Ok(device)
    }
    pub fn completed_gpt_read(&self) -> Option<GptRead> {
        self.gpt.as_ref().and_then(|probe| probe.completed)
    }
    pub fn open_scratch(path: &Path, stock: &Self) -> io::Result<Self> {
        let Backing::File(file) = &stock.disk else {
            return Err(invalid("scratch requires a pinned read-only stock file"));
        };
        Ok(Self::from_backing(Backing::Scratch(scratch_disk::ScratchDisk::open(path, file.identity())?)))
    }
    pub fn open_userdata(path: &Path, stock: &Self) -> io::Result<Self> {
        let Backing::File(file) = &stock.disk else {
            return Err(invalid("userdata requires a pinned read-only stock file"));
        };
        let mut device = Self::from_backing(Backing::Scratch(
            scratch_disk::ScratchDisk::open_userdata(path, file.identity())?));
        device.mount_limits = true; // advertise the same bounded larger requests on userdata
        Ok(device)
    }
    pub fn pinned_scratch_identity(&self) -> Option<(u64,u64)> {
        match &self.disk {
            Backing::Scratch(file) => Some(file.identity()),
            _ => None,
        }
    }
    fn features(&self) -> u64 {
        let mut value = VERSION_1 |
            if matches!(&self.disk, Backing::Scratch(_)) { FEATURE_FLUSH } else { FEATURE_RO };
        if self.mount_limits { value |= FEATURE_SIZE_MAX | FEATURE_SEG_MAX; }
        value
    }
    fn from_backing(disk: Backing) -> Self {
        Self{disk,device_sel:0,driver_sel:0,accepted:0,status:0,selected:0,interrupt:0,queue:Queue::default(),reads:0,writes:0,flushes:0,mount_limits:false,gpt:None}
    }
    pub fn reads(&self)->u64 {self.reads}
    pub fn writes(&self)->u64 {self.writes}
    pub fn flushes(&self)->u64 {self.flushes}
    pub fn asserted(&self)->bool {self.interrupt!=0}
    pub fn pci_isr(&self) -> u32 { self.interrupt }

    // Common PCI registers that need reads as well as their MMIO-equivalent writes.
    pub fn pci_read(&self,reg:usize) -> io::Result<u32> {
        Ok(match reg {
            0x14 => self.device_sel,
            0x24 => self.driver_sel,
            0x20 if self.driver_sel < 2 => (self.accepted >> (self.driver_sel*32)) as u32,
            0x30 => self.selected,
            0x38 if self.selected == 0 => {
                if self.queue.n == 0 {MAX_QUEUE as u32} else {self.queue.n as u32}
            }
            0x80|0x84|0x90|0x94|0xa0|0xa4 if self.selected == 0 => {
                let base=match reg {0x80|0x84=>self.queue.desc,0x90|0x94=>self.queue.avail,_=>self.queue.used};
                (base>>(if reg&4==0{0}else{32})) as u32
            }
            _ => {
                let mut word=[0u8;4];
                self.read(reg,&mut word)?;
                u32::from_le_bytes(word)
            }
        })
    }
    fn failed(&mut self) {
        self.status|=NEEDS_RESET;
        if self.status&DRIVER_OK!=0{self.interrupt|=2;}
    }
    pub fn read(&self,offset:usize,out:&mut [u8]) ->io::Result<()> {
        if offset>=0x100{
            // virtio_blk_config: capacity (0..8), size_max (8..12), seg_max (12..16).
            let mut config=[0u8;16];
            config[..8].copy_from_slice(&(self.disk.size()/SECTOR as u64).to_le_bytes());
            if self.mount_limits {
                config[8..12].copy_from_slice(&(MOUNT_SEGMENT_BYTES as u32).to_le_bytes());
                config[12..16].copy_from_slice(&(MOUNT_SEGMENTS as u32).to_le_bytes());
            }
            for (n,b) in out.iter_mut().enumerate(){*b=config.get(offset-0x100+n).copied().unwrap_or(0);}
            return Ok(());
        }
        if offset%4!=0 || out.len()!=4{return Err(invalid("invalid VirtIO MMIO control read width/alignment"));}
        let value:u32=match offset {
            0x00=>0x7472_6976,
            0x04=>2,
            0x08=>2, // VIRTIO_ID_BLOCK
            0x0c=>u32::from_le_bytes(*b"AGNT"),
            0x10 if self.device_sel<2=>(self.features()>>(self.device_sel*32)) as u32,
            0x34 if self.selected==0=>MAX_QUEUE as u32,
            0x44 if self.selected==0=>u32::from(self.queue.ready),
            0x60=>self.interrupt,
            0x70=>self.status,
            0xfc=>0, // immutable capacity; config generation stays constant
            _=>0,
        };
        out.copy_from_slice(&value.to_le_bytes());
        Ok(())
    }
    pub fn write(&mut self,mem:&mut impl Memory,offset:usize,data:&[u8])->io::Result<()> {
        if offset>=0x100{return Ok(());} // immutable device config
        let value=u32::from_le_bytes(data.try_into().map_err(|_|invalid("invalid VirtIO MMIO control write width"))?);
        if offset%4!=0{return Err(invalid("unaligned VirtIO MMIO control write"));}
        match offset {
            0x14=>self.device_sel=value,
            0x24=>self.driver_sel=value,
            0x20 if self.driver_sel<2 && self.status&FEATURES_OK==0=>{
                let shift=self.driver_sel*32;
                self.accepted=(self.accepted&!(0xffff_ffff_u64<<shift)) | ((value as u64)<<shift);
            },
            0x30=>self.selected=value,
            0x38 if self.selected==0&&!self.queue.ready=>self.queue.n=value as usize,
            0x44 if self.selected==0=>{
                if value==0{self.queue.ready=false;}
                else if value==1 && !self.queue.ready {
                    if self.queue.rings(mem).is_ok(){self.queue.ready=true;}
                    else{self.failed();}
                }
            },
            0x50 if value==0=>self.notify(mem)?,
            0x64=>self.interrupt&=!value,
            0x70=>self.set_status(value),
            0x80|0x84|0x90|0x94|0xa0|0xa4 if self.selected==0&&!self.queue.ready=>{
                let dst=match offset {
                    0x80|0x84=>&mut self.queue.desc,
                    0x90|0x94=>&mut self.queue.avail,
                    _=>&mut self.queue.used,
                };
                let shift=if offset&4==0{0}else{32};
                *dst=(*dst&!(0xffff_ffff_u64<<shift)) | ((value as u64)<<shift);
            },
            _=>{},
        }
        Ok(())
    }
    fn set_status(&mut self,value:u32) {
        if value==0 {
            self.status=0;self.device_sel=0;self.driver_sel=0;self.accepted=0;
            self.selected=0;self.interrupt=0;self.queue=Queue::default();
            return;
        }
        let mut wanted=(self.status&NEEDS_RESET)|(value&0x8f);
        if wanted&FEATURES_OK!=0 &&
            (wanted&3!=3 || self.accepted&!self.features()!=0 || self.accepted&VERSION_1==0) {
            wanted&=!FEATURES_OK;
        }
        if wanted&DRIVER_OK!=0 && (wanted&FEATURES_OK==0||!self.queue.ready){wanted&=!DRIVER_OK;}
        self.status=wanted;
    }
    fn notify(&mut self,mem:&mut impl Memory)->io::Result<()>{
        if self.status&DRIVER_OK==0 || self.status&(FAILED|NEEDS_RESET)!=0 || !self.queue.ready{return Ok(());}
        if let Err(err)=self.service(mem){self.failed();return Err(err);}
        Ok(())
    }
    fn service(&mut self,mem:&mut impl Memory)->io::Result<()>{
        let rings=self.queue.rings(mem)?;
        let next=u16::from_le_bytes(mem.read(rings.avail.start+2)?);
        let pending=next.wrapping_sub(self.queue.seen) as usize;
        if pending>self.queue.n{return Err(invalid("VirtIO available index exceeds queue capacity"));}
        fence(Ordering::Acquire);
        let max_request = if self.mount_limits { MOUNT_MAX_REQUEST } else { MAX_REQUEST };
        let mut completed_gpt = None;
        let (mut reads, mut writes, mut flushes) = (0u64, 0u64, 0u64);
        for _ in 0..pending{
            let avail_slot=self.queue.seen as usize&(self.queue.n-1);
            let head=u16::from_le_bytes(mem.read(rings.avail.start+4+2*avail_slot)?);
            let chain=read_chain(mem,&self.queue,&rings,head,max_request)?;
            let (len,transfer)=serve(mem,&self.disk,&chain,self.gpt.as_ref(),self.accepted&FEATURE_FLUSH!=0)?;
            let used_slot=self.queue.tail as usize&(self.queue.n-1);
            let entry=rings.used.start+4+8*used_slot;
            mem.write(entry,&u32::from(head).to_le_bytes())?;
            mem.write(entry+4,&len.to_le_bytes())?;
            self.queue.seen=self.queue.seen.wrapping_add(1);
            self.queue.tail=self.queue.tail.wrapping_add(1);
            if transfer.read { reads += 1; }
            if transfer.write { writes += 1; }
            if transfer.flush { flushes += 1; }
            completed_gpt = completed_gpt.or(transfer.gpt);
        }
        if pending!=0{
            fence(Ordering::Release);
            mem.write(rings.used.start+2,&self.queue.tail.to_le_bytes())?;
            fence(Ordering::SeqCst);
            self.reads = self.reads.saturating_add(reads);
            self.writes = self.writes.saturating_add(writes);
            self.flushes = self.flushes.saturating_add(flushes);
            // Observe only transfers published as completed in the guest's used ring.
            if let Some(probe) = &mut self.gpt {
                probe.completed = probe.completed.or(completed_gpt);
            }
            let flags=u16::from_le_bytes(mem.read(rings.avail.start)?);
            if flags&1==0{self.interrupt|=1;}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Ram(Vec<u8>);
    impl Memory for Ram {
        fn size(&self)->usize{self.0.len()}
        fn read<const N:usize>(&self, address:usize)->io::Result<[u8;N]>{
            self.0.get(bounded(self,address as u64,N)?).ok_or_else(||invalid("bad test memory read"))?.try_into().map_err(|_|invalid("bad test width"))
        }
        fn write(&mut self,address:usize,data:&[u8])->io::Result<()>{
            let range=bounded(self,address as u64,data.len())?;
            self.0[range].copy_from_slice(data);
            Ok(())
        }
    }
    fn reg(dev:&mut Device,mem:&mut Ram,offset:usize,value:u32) {
        dev.write(mem,offset,&value.to_le_bytes()).unwrap();
    }
    fn get(dev:&Device,offset:usize)->u32{
        let mut bytes=[0;4];dev.read(offset,&mut bytes).unwrap();u32::from_le_bytes(bytes)
    }
    fn ready()->(Device,Ram){
        let mut disk=vec![0;SECTOR*2];
        disk[SECTOR..SECTOR+5].copy_from_slice(b"KERYX");
        let mut d=Device::new(disk);
        let mut m=Ram(vec![0;0x10000]);
        reg(&mut d,&mut m,0x70,3);
        reg(&mut d,&mut m,0x24,1);
        reg(&mut d,&mut m,0x20,1);
        reg(&mut d,&mut m,0x24,0);
        reg(&mut d,&mut m,0x20,1<<5);
        reg(&mut d,&mut m,0x70,11);
        reg(&mut d,&mut m,0x38,8);
        reg(&mut d,&mut m,0x80,0x1000);
        reg(&mut d,&mut m,0x90,0x2000);
        reg(&mut d,&mut m,0xa0,0x3000);
        reg(&mut d,&mut m,0x44,1);
        reg(&mut d,&mut m,0x70,15);
        assert_eq!(get(&d,0x70),15);
        (d,m)
    }
    fn desc(m:&mut Ram,i:usize,addr:u64,len:u32,flags:u16,next:u16) {
        let loc=0x1000+i*16;
        m.write(loc,&addr.to_le_bytes()).unwrap();
        m.write(loc+8,&len.to_le_bytes()).unwrap();
        m.write(loc+12,&flags.to_le_bytes()).unwrap();
        m.write(loc+14,&next.to_le_bytes()).unwrap();
    }
    fn request(m:&mut Ram,req:u32,sector:u64) {
        m.write(0x4000,&req.to_le_bytes()).unwrap();
        m.write(0x4008,&sector.to_le_bytes()).unwrap();
        desc(m,0,0x4000,16,1,1);
        let flags=if req==1{1}else{3};
        desc(m,1,0x5000,SECTOR as u32,flags,2);
        desc(m,2,0x6000,1,2,0);
        m.write(0x6000,&[0xf0]).unwrap();
        m.write(0x2002,&1u16.to_le_bytes()).unwrap();
    }
    #[test]
    fn discovers_modern_read_only_device() {
        let (mut dev,mut ram)=ready();
        assert_eq!(get(&dev,0),0x74726976);
        assert_eq!(get(&dev,4),2);
        assert_eq!(get(&dev,8),2);
        assert_eq!(get(&dev,0x100),2);
        reg(&mut dev,&mut ram,0x14,0);
        assert_eq!(get(&dev,0x10),1<<5);
        reg(&mut dev,&mut ram,0x14,1);
        assert_eq!(get(&dev,0x10),1);
        reg(&mut dev,&mut ram,0x14,2);
        assert_eq!(get(&dev,0x10),0);
    }
    #[test]
    fn reads_real_fixture_bytes_and_completes_queue_with_irq() {
        let (mut d,mut m)=ready();
        request(&mut m,0,1);
        reg(&mut d,&mut m,0x50,0);
        assert_eq!(m.read::<5>(0x5000).unwrap(),*b"KERYX");
        assert_eq!(m.read::<1>(0x6000).unwrap(),[S_OK]);
        assert_eq!(u16::from_le_bytes(m.read(0x3002).unwrap()),1);
        assert_eq!(u32::from_le_bytes(m.read(0x3008).unwrap()),513);
        assert_eq!(d.reads(),1);
        assert_eq!(get(&d,0x60),1);
        reg(&mut d,&mut m,0x64,1);
        assert!(!d.asserted());
    }
    #[test]
    fn rejects_write_and_out_of_disk_without_mutating_disk() {
        let (mut d,mut m)=ready();
        let prior=d.disk.memory().to_owned();
        request(&mut m,1,1);
        m.write(0x5000,b"tried to alter fixture").unwrap();
        reg(&mut d,&mut m,0x50,0);
        assert_eq!(m.read::<1>(0x6000).unwrap(),[S_IOERR]);
        assert_eq!(d.disk.memory(),prior.as_slice());
        assert_eq!(u32::from_le_bytes(m.read(0x3008).unwrap()),1);
        assert_eq!(d.reads(),0);

        let (mut d,mut m)=ready();
        request(&mut m,0,u64::MAX);
        reg(&mut d,&mut m,0x50,0);
        assert_eq!(m.read::<1>(0x6000).unwrap(),[S_IOERR]);
        assert_eq!(d.reads(),0);
    }
    #[test]
    fn rejects_bad_queue_ranges_and_descriptor_cycles() {
        let (mut d,mut m)=ready();
        request(&mut m,0,1);
        desc(&mut m,1,0xffff,SECTOR as u32,3,2);
        assert!(d.write(&mut m,0x50,&0u32.to_le_bytes()).is_err());
        assert_eq!(d.reads(),0);
        assert_ne!(get(&d,0x70)&NEEDS_RESET,0);

        let (mut d,mut m)=ready();
        request(&mut m,0,1);
        desc(&mut m,1,0x5000,SECTOR as u32,3,1);
        assert!(d.write(&mut m,0x50,&0u32.to_le_bytes()).is_err());
        assert_eq!(d.reads(),0);

        let (mut d,mut m)=ready();
        request(&mut m,0,1);
        desc(&mut m,1,0x2000,SECTOR as u32,3,2);
        assert!(d.write(&mut m,0x50,&0u32.to_le_bytes()).is_err());
    }
    fn gpt_header() -> [u8; SECTOR] {
        let mut header = [0u8; SECTOR];
        header[..8].copy_from_slice(b"EFI PART");
        header[8..12].copy_from_slice(&0x0001_0000u32.to_le_bytes());
        header[12..16].copy_from_slice(&92u32.to_le_bytes());
        header[24..32].copy_from_slice(&1u64.to_le_bytes());
        header
    }

    #[test]
    fn mount_stock_advertises_and_services_bounded_large_reads() {
        let (mut d, mut m) = ready();
        d.mount_limits = true;
        let cap = MOUNT_SEGMENT_BYTES * 4;
        d.disk = Backing::Memory(vec![0x7c;cap]);
        m.0.resize(0x10000 + cap,0);
        let mut config = [0;16];
        d.read(0x100,&mut config).unwrap();
        assert_eq!(u32::from_le_bytes(config[8..12].try_into().unwrap()), MOUNT_SEGMENT_BYTES as u32);
        assert_eq!(u32::from_le_bytes(config[12..16].try_into().unwrap()), MOUNT_SEGMENTS as u32);
        assert_eq!(get(&d,0x10), (FEATURE_RO|FEATURE_SIZE_MAX|FEATURE_SEG_MAX) as u32);
        request(&mut m,0,0);
        for i in 1..=4 {
            desc(&mut m,i,(0x10000+(i-1)*MOUNT_SEGMENT_BYTES) as u64,MOUNT_SEGMENT_BYTES as u32,3,(i+1) as u16);
        }
        desc(&mut m,5,0x6000,1,2,0);
        reg(&mut d,&mut m,0x50,0);
        assert_eq!(m.read::<1>(0x10000+cap-1).unwrap(),[0x7c]);
        assert_eq!(m.read::<1>(0x6000).unwrap(),[S_OK]);
        assert_eq!(d.reads(),1);
        let rings = d.queue.rings(&m).unwrap();
        assert!(read_chain(&m,&d.queue,&rings,0,MAX_REQUEST).is_err());
        desc(&mut m,1,0x10000,(MOUNT_MAX_REQUEST+1) as u32,3,5);
        assert!(read_chain(&m,&d.queue,&rings,0,MOUNT_MAX_REQUEST).is_err());
    }

    #[test]
    fn scratch_queue_writes_and_flushes_only_its_distinct_file() {
        use std::{os::unix::fs::FileExt, time::{SystemTime,UNIX_EPOCH}};
        let unique = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("vmm-scratch-queue-{}-{unique}",std::process::id()));
        fs::create_dir(&dir).unwrap();
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup { fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); } }
        let _cleanup = Cleanup(dir.clone());
        let stock_path = dir.join("stock");
        fs::write(&stock_path,[0x53;512]).unwrap();
        let stock = Device::open_file(&stock_path).unwrap();
        let scratch_path = dir.join("metadata");
        let on_disk = OpenOptions::new().read(true).write(true).create_new(true).mode(0o600)
            .open(&scratch_path).unwrap();
        on_disk.set_len(16*1024*1024).unwrap();
        let mut d = Device::open_scratch(&scratch_path,&stock).unwrap();
        let mut m = Ram(vec![0;0x10000]);
        reg(&mut d,&mut m,0x70,3);
        reg(&mut d,&mut m,0x24,1);
        reg(&mut d,&mut m,0x20,1);
        reg(&mut d,&mut m,0x24,0);
        reg(&mut d,&mut m,0x20,FEATURE_FLUSH as u32);
        reg(&mut d,&mut m,0x70,11);
        reg(&mut d,&mut m,0x38,8);
        reg(&mut d,&mut m,0x80,0x1000);
        reg(&mut d,&mut m,0x90,0x2000);
        reg(&mut d,&mut m,0xa0,0x3000);
        reg(&mut d,&mut m,0x44,1);
        reg(&mut d,&mut m,0x70,15);
        assert_eq!(get(&d,0x70),15);
        assert_eq!(get(&d,0x10), FEATURE_FLUSH as u32);
        assert_eq!(get(&stock,0x10), FEATURE_RO as u32);

        request(&mut m,1,8);
        let bytes = [0x6d;512];
        m.write(0x5000,&bytes).unwrap();
        reg(&mut d,&mut m,0x50,0);
        assert_eq!(m.read::<1>(0x6000).unwrap(),[S_OK]);
        assert_eq!(d.writes(),1);
        assert_eq!(d.flushes(),0);
        let mut raw = [0;512];
        on_disk.read_exact_at(&mut raw,512*8).unwrap();
        assert_eq!(raw,bytes);
        assert_eq!(fs::read(&stock_path).unwrap(),vec![0x53;512]);

        request(&mut m,4,0);
        desc(&mut m,0,0x4000,16,1,2);
        m.write(0x2004,&0u16.to_le_bytes()).unwrap();
        m.write(0x2002,&2u16.to_le_bytes()).unwrap();
        reg(&mut d,&mut m,0x50,0);
        assert_eq!(m.read::<1>(0x6000).unwrap(),[S_OK]);
        assert_eq!(d.writes(),1);
        assert_eq!(d.flushes(),1);

        request(&mut m,1,u64::MAX);
        m.write(0x2006,&0u16.to_le_bytes()).unwrap();
        m.write(0x2002,&3u16.to_le_bytes()).unwrap();
        reg(&mut d,&mut m,0x50,0);
        assert_eq!(m.read::<1>(0x6000).unwrap(),[S_IOERR]);
        assert_eq!(d.writes(),1);
        assert_eq!(d.flushes(),1);
        assert_eq!(on_disk.metadata().unwrap().len(),16*1024*1024);
    }

    #[test]
    fn aosp_gpt_probe_requires_shape_and_exact_full_sector() {
        let mut disk = vec![0; SECTOR * 4];
        let header = gpt_header();
        disk[SECTOR..SECTOR*2].copy_from_slice(&header);
        let probe = GptProbe::new(&Backing::Memory(disk.clone())).unwrap();
        assert_eq!(probe.check_read(0, &disk[..SECTOR*2]),
            Some(GptRead { first_lba: 0, sector_count: 2 }));
        assert_eq!(probe.check_read(SECTOR as u64, &header),
            Some(GptRead { first_lba: 1, sector_count: 1 }));
        assert_eq!(probe.check_read(0, &disk[..SECTOR*2-1]), None);
        assert_eq!(probe.check_read((SECTOR*2) as u64, &header), None);
        disk[SECTOR*2-1] = 1;
        assert_eq!(probe.check_read(0, &disk[..SECTOR*2]), None);
        disk[SECTOR+24] = 2;
        assert!(GptProbe::new(&Backing::Memory(disk)).is_err());
    }

    #[test]
    fn aosp_gpt_proof_follows_actual_successful_used_ring_completion() {
        let (mut d, mut m) = ready();
        let header = gpt_header();
        let mut disk = vec![0; SECTOR * 4];
        disk[SECTOR..SECTOR*2].copy_from_slice(&header);
        d.disk = Backing::Memory(disk.clone());
        d.gpt = Some(GptProbe::new(&d.disk).unwrap());
        assert_eq!(d.completed_gpt_read(), None); // opening the backing is not a guest read
        request(&mut m, 0, 0);
        reg(&mut d, &mut m, 0x50, 0);
        assert_eq!(d.reads(), 1);
        assert_eq!(d.completed_gpt_read(), None); // valid read of protective MBR only
        request(&mut m, 0, 0);
        desc(&mut m, 1, 0x5000, (SECTOR*2) as u32, 3, 2);
        m.write(0x2004, &0u16.to_le_bytes()).unwrap();
        m.write(0x2002, &2u16.to_le_bytes()).unwrap();
        reg(&mut d, &mut m, 0x50, 0);
        assert_eq!(m.read::<SECTOR>(0x5200).unwrap(), header);
        assert_eq!(m.read::<1>(0x6000).unwrap(), [S_OK]);
        assert_eq!(u16::from_le_bytes(m.read(0x3002).unwrap()), 2);
        assert_eq!(d.completed_gpt_read(), Some(GptRead { first_lba: 0, sector_count: 2 }));
    }

    #[test]
    fn layout_allows_scattered_headers_and_combined_input_plus_status() {
        let (mut d,mut m)=ready();
        m.write(0x4100,&1u64.to_le_bytes()).unwrap();
        desc(&mut m,0,0x4000,8,1,1);
        desc(&mut m,1,0x4100,8,1,2);
        desc(&mut m,2,0x5000,513,2,0);
        m.write(0x2002,&1u16.to_le_bytes()).unwrap();
        reg(&mut d,&mut m,0x50,0);
        assert_eq!(m.read::<5>(0x5000).unwrap(),*b"KERYX");
        assert_eq!(m.read::<1>(0x5200).unwrap(),[S_OK]);
    }
    #[test]
    fn refused_feature_and_bad_available_budget() {
        let (mut d,mut m)=ready();
        reg(&mut d,&mut m,0x70,0);
        reg(&mut d,&mut m,0x70,3);
        reg(&mut d,&mut m,0x24,1);
        reg(&mut d,&mut m,0x20,1|2);
        reg(&mut d,&mut m,0x70,11);
        assert_eq!(get(&d,0x70)&FEATURES_OK,0);
        let (mut d,mut m)=ready();
        m.write(0x2002,&9u16.to_le_bytes()).unwrap();
        assert!(d.write(&mut m,0x50,&0u32.to_le_bytes()).is_err());
        assert_eq!(d.reads(),0);
    }
}
