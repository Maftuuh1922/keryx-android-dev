//! Two-port, output-only modern VirtIO console (VirtIO 1.2 §5.3).
//! Port 0 output is drained/discarded; port 1 feeds a bounded diagnostic buffer.
//! No filesystem, serial host device, guest input, shell or network is attached.
use std::{collections::VecDeque, io, ops::Range, sync::atomic::{fence, Ordering}};

pub const VIRTIO_PCI_DEVICE_ID: u16 = 0x1043;
pub const BAR_BYTES: usize = 4096;
pub const COMMON_LEN: u32 = 56;
pub const NOTIFY_BASE: usize = 0x100;
pub const NOTIFY_MULTIPLIER: u32 = 4;
pub const QUEUE_COUNT: usize = 6;
pub const NOTIFY_LEN: u32 = NOTIFY_MULTIPLIER * QUEUE_COUNT as u32;
pub const ISR_BASE: usize = 0x200;
pub const DEVICE_BASE: usize = 0x300;
pub const DEVICE_LEN: u32 = 12;

const MAX_QUEUE: usize = 64;
const MAX_OUTPUT_CHAIN: usize = 64 * 1024;
const CAPTURE_BYTES: usize = 64 * 1024;
const MAX_CONTROL_PENDING: usize = 8;
const VERSION_1: u64 = 1 << 32;
const MULTIPORT: u64 = 1 << 1;
const FEATURES: u64 = VERSION_1 | MULTIPORT;
const STATUS_ACK: u8 = 1;
const STATUS_DRIVER: u8 = 2;
const STATUS_DRIVER_OK: u8 = 4;
const STATUS_FEATURES_OK: u8 = 8;
const STATUS_NEEDS_RESET: u8 = 64;
const STATUS_FAILED: u8 = 128;
const RX_CTRL: usize = 2;
const TX_CTRL: usize = 3;
const TX_HVC0: usize = 1;
const TX_HVC1: usize = 5;
const DEVICE_READY: u16 = 0;
const PORT_ADD: u16 = 1;
const PORT_READY: u16 = 3;
const CONSOLE_PORT: u16 = 4;
const PORT_OPEN: u16 = 6;
const CTRL_BYTES: usize = 8;

fn bad(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

/// Adapter for the VMM's registered guest RAM only.
pub trait GuestMemory {
    fn size(&self) -> usize;
    fn read(&self, address: usize, output: &mut [u8]) -> io::Result<()>;
    fn write(&mut self, address: usize, input: &[u8]) -> io::Result<()>;
}

fn gpa(mem: &impl GuestMemory, address: u64, len: usize) -> io::Result<Range<usize>> {
    let start = usize::try_from(address).map_err(|_|bad("console guest address overflow"))?;
    let end = start.checked_add(len).filter(|end|*end<=mem.size())
        .ok_or_else(||bad("console DMA lies outside registered RAM"))?;
    Ok(start..end)
}

fn read<const N: usize>(mem: &impl GuestMemory, addr: usize) -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    mem.read(addr,&mut bytes)?;
    Ok(bytes)
}

fn overlap(a:&Range<usize>,b:&Range<usize>)->bool {
    !a.is_empty() && !b.is_empty() && a.start < b.end && b.start < a.end
}

#[derive(Copy, Clone, Default)]
struct Queue {
    size: usize,
    ready: bool,
    desc: u64,
    driver: u64,
    device: u64,
    seen: u16,
    used: u16,
}
struct Ring {
    desc: Range<usize>,
    driver: Range<usize>,
    device: Range<usize>,
}
impl Ring {
    fn all(&self)->[&Range<usize>;3] { [&self.desc,&self.driver,&self.device] }
    fn touches(&self,range:&Range<usize>)->bool { self.all().into_iter().any(|r|overlap(r,range)) }
}
impl Queue {
    fn ring(self, mem: &impl GuestMemory) -> io::Result<Ring> {
        if !self.size.is_power_of_two() || self.size>MAX_QUEUE ||
            self.desc%16!=0 || self.driver%2!=0 || self.device%4!=0
        { return Err(bad("invalid console split queue size or alignment")); }
        let desc=gpa(mem,self.desc,16*self.size)?;
        let driver=gpa(mem,self.driver,4+2*self.size)?;
        let device=gpa(mem,self.device,4+8*self.size)?;
        if overlap(&desc,&driver)||overlap(&desc,&device)||overlap(&driver,&device) {
            return Err(bad("console split ring areas overlap"));
        }
        Ok(Ring {desc,driver,device})
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Message { id: u32, event: u16, value: u16 }
impl Message {
    fn encode(self) -> [u8; CTRL_BYTES] {
        let mut out=[0;CTRL_BYTES];
        out[..4].copy_from_slice(&self.id.to_le_bytes());
        out[4..6].copy_from_slice(&self.event.to_le_bytes());
        out[6..].copy_from_slice(&self.value.to_le_bytes());
        out
    }
    fn decode(bytes: [u8; CTRL_BYTES]) -> Self {
        Self {
            id: u32::from_le_bytes(bytes[..4].try_into().unwrap()),
            event: u16::from_le_bytes(bytes[4..6].try_into().unwrap()),
            value: u16::from_le_bytes(bytes[6..].try_into().unwrap()),
        }
    }
}

#[derive(Default)]
pub struct Console {
    device_select: u32,
    driver_select: u32,
    negotiated: u64,
    status: u8,
    queue_select: usize,
    queues: [Queue; QUEUE_COUNT],
    irq: bool,
    announced: bool,
    port_ready: [bool;2],
    port_open: [bool;2],
    pending: VecDeque<Message>,
    diagnostic: VecDeque<u8>,
    dropped: u64,
    discarded_hvc0: u64,
}

impl Console {
    pub fn asserted(&self) -> bool { self.irq }
    pub fn take_diagnostic(&mut self) -> Vec<u8> { self.diagnostic.drain(..).collect() }
    pub fn dropped_diagnostic_bytes(&self) -> u64 { self.dropped }
    pub fn discarded_hvc0_bytes(&self) -> u64 { self.discarded_hvc0 }

    /// Invoke only for accesses within the console's BAR after PCI gating.
    /// The callback takes guest RAM, never a host path/shell/endpoint.
    pub fn access(&mut self, mem:&mut impl GuestMemory, offset:usize, write:bool, bytes:&mut [u8]) -> io::Result<()> {
        let end=offset.checked_add(bytes.len()).filter(|end|*end<=BAR_BYTES)
            .ok_or_else(||bad("console access outside the BAR"))?;
        if !matches!(bytes.len(),1|2|4|8) { return Err(bad("invalid console PCI access width")); }
        if offset < COMMON_LEN as usize {
            if end>COMMON_LEN as usize { return Err(bad("console common access crosses capability")); }
            return if write { self.write_common(mem,offset,bytes) } else { self.read_common(offset,bytes) };
        }
        if (NOTIFY_BASE..NOTIFY_BASE+NOTIFY_LEN as usize).contains(&offset) {
            if !write { bytes.fill(0); return Ok(()); }
            if bytes.len()!=2 || (offset-NOTIFY_BASE)%NOTIFY_MULTIPLIER as usize!=0 {
                return Err(bad("invalid VirtIO console notification"));
            }
            let queue=(offset-NOTIFY_BASE)/NOTIFY_MULTIPLIER as usize;
            if usize::from(u16::from_le_bytes(bytes.try_into().unwrap()))!=queue {
                return Err(bad("console notification queue mismatch"));
            }
            return self.kick(mem,queue);
        }
        if offset==ISR_BASE && !write && bytes.len()==1 {
            bytes[0]=u8::from(self.irq);
            self.irq=false;
            return Ok(());
        }
        if (DEVICE_BASE..DEVICE_BASE+DEVICE_LEN as usize).contains(&offset) &&
            end<=DEVICE_BASE+DEVICE_LEN as usize
        {
            if !write {
                // Dimensions remain zero because VIRTIO_CONSOLE_F_SIZE is not offered.
                let mut cfg=[0;DEVICE_LEN as usize];
                cfg[4..8].copy_from_slice(&2u32.to_le_bytes());
                bytes.copy_from_slice(&cfg[offset-DEVICE_BASE..end-DEVICE_BASE]);
            }
            return Ok(());
        }
        if !write { bytes.fill(0); }
        Ok(())
    }

    fn read_common(&self, off:usize, out:&mut [u8])->io::Result<()> {
        let queue=self.queues.get(self.queue_select).copied().unwrap_or_default();
        let shift = |selector:u32|selector*32;
        let (value,width):(u64,usize)=match off {
            0=>(self.device_select as u64,4),
            4=>(if self.device_select<2 { (FEATURES>>shift(self.device_select)) & 0xffff_ffff } else {0},4),
            8=>(self.driver_select as u64,4),
            12=>(if self.driver_select<2 { (self.negotiated>>shift(self.driver_select)) & 0xffff_ffff } else {0},4),
            16|26=>(0xffff,2), // legacy/shared INTx only; no MSI-X
            18=>(QUEUE_COUNT as u64,2),
            20=>(self.status as u64,1),
            21=>(0,1), // immutable device config generation
            22=>(self.queue_select as u64,2),
            24=>(if self.queue_select>=QUEUE_COUNT {0} else if queue.size==0 {MAX_QUEUE as u64} else {queue.size as u64},2),
            28=>(u64::from(queue.ready),2),
            30=>(if self.queue_select<QUEUE_COUNT {self.queue_select as u64} else {0},2),
            32|40|48=>{
                let addr=match off {32=>queue.desc,40=>queue.driver,_=>queue.device};
                (addr,if out.len()==8 {8} else {4})
            }
            36|44|52=>(match off {36=>queue.desc,44=>queue.driver,_=>queue.device}>>32,4),
            _=>return Err(bad("invalid VirtIO console common register")),
        };
        if out.len()!=width {return Err(bad("invalid VirtIO console common read width"));}
        out.copy_from_slice(&value.to_le_bytes()[..width]);
        Ok(())
    }

    fn write_common(&mut self, mem:&impl GuestMemory, off:usize, bytes:&[u8])->io::Result<()> {
        let width=match off {
            0|4|8|12|36|44|52=>4,
            16|18|22|24|26|28|30=>2,
            20|21=>1,
            32|40|48=>if bytes.len()==8 {8} else {4},
            _=>return Err(bad("invalid VirtIO console common register")),
        };
        if bytes.len()!=width {return Err(bad("invalid VirtIO console common write width"));}
        let mut word=[0;8];
        word[..width].copy_from_slice(bytes);
        let n=u64::from_le_bytes(word);
        match off {
            0=>self.device_select=n as u32,
            8=>self.driver_select=n as u32,
            12 if self.driver_select<2 && self.status&STATUS_FEATURES_OK==0=>{
                let shift=self.driver_select*32;
                self.negotiated=(self.negotiated&!(0xffff_ffffu64<<shift))|(n<<shift);
            }
            20=>self.set_status(n as u8),
            22=>self.queue_select=n as usize,
            28 if self.queue_select<QUEUE_COUNT && n==1 && !self.queues[self.queue_select].ready=>{
                let index=self.queue_select;
                if self.validate_queue(mem,index).is_err() { self.fail(); }
                else { self.queues[index].ready=true; }
            }
            24|32|36|40|44|48|52 if self.queue_select<QUEUE_COUNT=>{
                let q=&mut self.queues[self.queue_select];
                if q.ready {return Ok(());}
                if off==24 {q.size=n as usize;return Ok(());}
                let addr=match off {32|36=>&mut q.desc,40|44=>&mut q.driver,_=>&mut q.device};
                *addr=if width==8 { n } else if off%8==0 { (*addr & (u64::MAX<<32))|n }
                      else { (*addr&0xffff_ffff)|(n<<32) };
            }
            _=>{} // readonly fields, unsupported reset of individual queues
        }
        Ok(())
    }

    fn validate_queue(&self,mem:&impl GuestMemory,i:usize)->io::Result<()> {
        let r=self.queues[i].ring(mem)?;
        for (j, q) in self.queues.iter().enumerate() {
            if j!=i && q.ready && q.ring(mem)?.all().into_iter().any(|x|r.touches(x)) {
                return Err(bad("console queues overlap"));
            }
        }
        Ok(())
    }

    fn set_status(&mut self,value:u8) {
        if value==0 { *self=Self::default(); return; }
        let mut want=(value&0x8f)|(self.status&STATUS_NEEDS_RESET);
        if want&STATUS_FEATURES_OK!=0 &&
            (want&(STATUS_ACK|STATUS_DRIVER)!=(STATUS_ACK|STATUS_DRIVER) || self.negotiated!=FEATURES)
        { want&=!STATUS_FEATURES_OK; }
        if want&STATUS_DRIVER_OK!=0 &&
            (want&STATUS_FEATURES_OK==0 || self.queues.iter().any(|q|!q.ready))
        { want&=!STATUS_DRIVER_OK; }
        self.status=want;
    }

    fn fail(&mut self) {
        self.status|=STATUS_NEEDS_RESET;
    }

    fn kick(&mut self,mem:&mut impl GuestMemory,i:usize)->io::Result<()> {
        if self.status&STATUS_DRIVER_OK==0 || self.status&(STATUS_FAILED|STATUS_NEEDS_RESET)!=0 {
            return Ok(());
        }
        let result=match i {
            RX_CTRL=>self.drain_control(mem),
            TX_CTRL=>self.drain_transmit(mem,i).and_then(|()|self.drain_control(mem)),
            TX_HVC0|TX_HVC1=>self.drain_transmit(mem,i),
            _=>Ok(()), // port receive descriptors remain available indefinitely: no guest input.
        };
        if result.is_err(){self.fail();}
        result
    }

    fn pending(mem:&impl GuestMemory,q:Queue,r:&Ring)->io::Result<usize> {
        let expected=u16::from_le_bytes(read(mem,r.driver.start+2)?);
        let count=expected.wrapping_sub(q.seen) as usize;
        if count>q.size {return Err(bad("console available index exceeds queue size"));}
        fence(Ordering::Acquire);
        Ok(count)
    }

    fn buffers(&self,mem:&impl GuestMemory,q:Queue,r:&Ring,head:u16,writable:bool,limit:usize)
        ->io::Result<Vec<Range<usize>>>
    {
        let mut active=[false;MAX_QUEUE];
        let mut n=head as usize;
        let mut count=0usize;
        let mut out=Vec::new();
        // Guest buffers cannot overwrite any active console ring, including other ports.
        let rings:Vec<_>=self.queues.iter().filter(|q|q.ready).map(|q|q.ring(mem)).collect::<io::Result<_>>()?;
        loop {
            if n>=q.size || active[n] { return Err(bad("cyclic or invalid console descriptor")); }
            active[n]=true;
            let d=read::<16>(mem,r.desc.start+16*n)?;
            let addr=u64::from_le_bytes(d[..8].try_into().unwrap());
            let len=u32::from_le_bytes(d[8..12].try_into().unwrap()) as usize;
            let flags=u16::from_le_bytes(d[12..14].try_into().unwrap());
            if flags&!3!=0 || (flags&2!=0)!=writable {
                return Err(bad("console descriptor has invalid direction or flags"));
            }
            count=count.checked_add(len).filter(|n|*n<=limit).ok_or_else(||bad("console chain exceeds its transfer budget"))?;
            let b=gpa(mem,addr,len)?;
            if rings.iter().any(|r|r.touches(&b)) || out.iter().any(|a|overlap(a,&b)) {
                return Err(bad("console DMA buffers overlap queue metadata or each other"));
            }
            out.push(b);
            if flags&1==0 {return Ok(out);}
            n=u16::from_le_bytes(d[14..].try_into().unwrap()) as usize;
        }
    }

    fn publish(&mut self,mem:&mut impl GuestMemory,i:usize,r:&Ring,head:u16,bytes:u32)->io::Result<()> {
        let q=&mut self.queues[i];
        let slot=usize::from(q.used)&(q.size-1);
        let at=r.device.start+4+8*slot;
        mem.write(at,&u32::from(head).to_le_bytes())?;
        mem.write(at+4,&bytes.to_le_bytes())?;
        fence(Ordering::Release);
        mem.write(r.device.start+2,&q.used.wrapping_add(1).to_le_bytes())?;
        q.used=q.used.wrapping_add(1);
        q.seen=q.seen.wrapping_add(1);
        fence(Ordering::SeqCst);
        let flags=u16::from_le_bytes(read(mem,r.driver.start)?);
        if flags&1==0 {self.irq=true;}
        Ok(())
    }

    fn drain_transmit(&mut self,mem:&mut impl GuestMemory,i:usize)->io::Result<()> {
        let ring=self.queues[i].ring(mem)?;
        for _ in 0..Self::pending(mem,self.queues[i],&ring)? {
            let q=self.queues[i];
            let slot=usize::from(q.seen)&(q.size-1);
            let head=u16::from_le_bytes(read(mem,ring.driver.start+4+2*slot)?);
            let max=if i==TX_CTRL {CTRL_BYTES} else {MAX_OUTPUT_CHAIN};
            let buffers=self.buffers(mem,q,&ring,head,false,max)?;
            let total:usize=buffers.iter().map(|r|r.len()).sum();
            if i==TX_CTRL {
                if total!=CTRL_BYTES {return Err(bad("console control message must be exactly 8 bytes"));}
                let mut msg=[0;CTRL_BYTES];
                let mut cursor=0;
                for b in buffers {
                    let end=cursor+b.len();
                    mem.read(b.start,&mut msg[cursor..end])?;
                    cursor=end;
                }
                self.on_control(Message::decode(msg))?;
            } else if i==TX_HVC1 && self.port_ready[1] {
                let mut tmp=[0;1024];
                for b in buffers {
                    for offset in (0..b.len()).step_by(tmp.len()) {
                        let n=(b.len()-offset).min(tmp.len());
                        mem.read(b.start+offset,&mut tmp[..n])?;
                        self.capture(&tmp[..n]);
                    }
                }
            }
            // Transmit is device-readable; used length is the count written by the device: zero.
            self.publish(mem,i,&ring,head,0)?;
            if i==TX_HVC0 && self.port_ready[0] {
                self.discarded_hvc0=self.discarded_hvc0.saturating_add(total as u64);
            }
        }
        Ok(())
    }

    fn drain_control(&mut self,mem:&mut impl GuestMemory)->io::Result<()> {
        let ring=self.queues[RX_CTRL].ring(mem)?;
        for _ in 0..Self::pending(mem,self.queues[RX_CTRL],&ring)? {
            let Some(event)=self.pending.front().copied() else {return Ok(());};
            let q=self.queues[RX_CTRL];
            let slot=usize::from(q.seen)&(q.size-1);
            let head=u16::from_le_bytes(read(mem,ring.driver.start+4+2*slot)?);
            let buffers=self.buffers(mem,q,&ring,head,true,MAX_OUTPUT_CHAIN)?;
            if buffers.iter().map(|b|b.len()).sum::<usize>()<CTRL_BYTES {
                return Err(bad("console control RX buffer too short"));
            }
            let mut cursor=0;
            let bytes=event.encode();
            for b in buffers {
                let n=(CTRL_BYTES-cursor).min(b.len());
                if n>0 {mem.write(b.start,&bytes[cursor..cursor+n])?;}
                cursor+=n;
                if cursor==CTRL_BYTES {break;}
            }
            self.publish(mem,RX_CTRL,&ring,head,CTRL_BYTES as u32)?;
            self.pending.pop_front();
        }
        Ok(())
    }

    fn enqueue(&mut self,id:u32,event:u16,value:u16)->io::Result<()> {
        if self.pending.len()==MAX_CONTROL_PENDING {return Err(bad("console control backlog reached its cap"));}
        self.pending.push_back(Message{id,event,value});
        Ok(())
    }

    fn on_control(&mut self,msg:Message)->io::Result<()> {
        match msg.event {
            DEVICE_READY if msg.value==1 && !self.announced=>{
                self.announced=true;
                self.enqueue(0,PORT_ADD,1)?;
                self.enqueue(1,PORT_ADD,1)?;
            }
            PORT_READY if msg.id<2 && msg.value==1 && self.announced && !self.port_ready[msg.id as usize]=>{
                self.port_ready[msg.id as usize]=true;
                self.enqueue(msg.id,CONSOLE_PORT,1)?;
                self.enqueue(msg.id,PORT_OPEN,1)?;
            }
            PORT_OPEN if msg.id<2 && self.port_ready[msg.id as usize] && msg.value<=1=>{
                self.port_open[msg.id as usize]=msg.value==1;
            }
            _=>{}
        }
        Ok(())
    }

    fn capture(&mut self,bytes:&[u8]) {
        let skip=bytes.len().saturating_sub(CAPTURE_BYTES);
        let bytes=&bytes[skip..];
        let excess=(self.diagnostic.len()+bytes.len()).saturating_sub(CAPTURE_BYTES);
        self.dropped=self.dropped.saturating_add((excess+skip) as u64);
        self.diagnostic.drain(..excess);
        self.diagnostic.extend(bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Ram(Vec<u8>);
    impl GuestMemory for Ram {
        fn size(&self)->usize {self.0.len()}
        fn read(&self,addr:usize,out:&mut [u8])->io::Result<()>{
            let end=addr.checked_add(out.len()).ok_or_else(||bad("overflow"))?;
            out.copy_from_slice(self.0.get(addr..end).ok_or_else(||bad("test read out of bounds"))?);
            Ok(())
        }
        fn write(&mut self,addr:usize,data:&[u8])->io::Result<()>{
            let end=addr.checked_add(data.len()).ok_or_else(||bad("overflow"))?;
            self.0.get_mut(addr..end).ok_or_else(||bad("test write out of bounds"))?.copy_from_slice(data);
            Ok(())
        }
    }

    fn reg(d:&mut Console,m:&mut Ram,offset:usize,value:&[u8]){
        d.access(m,offset,true,&mut value.to_vec()).unwrap();
    }
    fn get<const N:usize>(d:&mut Console,m:&mut Ram,offset:usize)->[u8;N] {
        let mut v=[0u8;N];
        d.access(m,offset,false,&mut v).unwrap();
        v
    }
    fn addr(i:usize)->(usize,usize,usize) {
        let base=0x1000 + 0x1800*i;
        (base,base+0x400,base+0x500)
    }
    fn init(negotiation:u32)->(Console,Ram) {
        let mut d=Console::default();
        let mut m=Ram(vec![0;0x40000]);
        reg(&mut d,&mut m,20,&[3]);
        reg(&mut d,&mut m,8,&1u32.to_le_bytes());
        reg(&mut d,&mut m,12,&1u32.to_le_bytes());
        reg(&mut d,&mut m,8,&0u32.to_le_bytes());
        reg(&mut d,&mut m,12,&negotiation.to_le_bytes());
        reg(&mut d,&mut m,20,&[11]);
        for i in 0..QUEUE_COUNT{
            let (desc,driver,device)=addr(i);
            reg(&mut d,&mut m,22,&(i as u16).to_le_bytes());
            reg(&mut d,&mut m,24,&8u16.to_le_bytes());
            reg(&mut d,&mut m,32,&(desc as u64).to_le_bytes());
            reg(&mut d,&mut m,40,&(driver as u64).to_le_bytes());
            reg(&mut d,&mut m,48,&(device as u64).to_le_bytes());
            reg(&mut d,&mut m,28,&1u16.to_le_bytes());
        }
        reg(&mut d,&mut m,20,&[15]);
        (d,m)
    }
    fn provide(m:&mut Ram,i:usize,n:u16,at:usize,len:usize,flags:u16,next:u16) {
        let (base,driver,_)=addr(i);
        let slot=usize::from(n)&7;
        let desc=base+slot*16;
        m.write(desc,&(at as u64).to_le_bytes()).unwrap();
        m.write(desc+8,&(len as u32).to_le_bytes()).unwrap();
        m.write(desc+12,&flags.to_le_bytes()).unwrap();
        m.write(desc+14,&next.to_le_bytes()).unwrap();
        m.write(driver+4+slot*2,&(slot as u16).to_le_bytes()).unwrap();
        m.write(driver+2,&n.wrapping_add(1).to_le_bytes()).unwrap();
    }
    fn kick(d:&mut Console,m:&mut Ram,i:usize)->io::Result<()> {
        d.access(m,NOTIFY_BASE+i*4,true,&mut (i as u16).to_le_bytes())
    }
    fn tx_control(d:&mut Console,m:&mut Ram,n:u16,msg:Message){
        let at=0x28000+(n as usize)*16;
        m.write(at,&msg.encode()).unwrap();
        provide(m,TX_CTRL,n,at,CTRL_BYTES,0,0);
        kick(d,m,TX_CTRL).unwrap();
    }
    fn rx_event(m:&Ram,n:usize)->Message {
        Message::decode(read(m,0x20000+n*512).unwrap())
    }
    fn used(m:&Ram,i:usize)->u16 {
        u16::from_le_bytes(read(m,addr(i).2+2).unwrap())
    }
    fn event(id:u32,event:u16,value:u16)->Message{ Message{id,event,value} }

    #[test]
    fn offers_exact_console_config_and_fails_wrong_negotiation() {
        let (mut d,mut m)=init(MULTIPORT as u32);
        assert_eq!(get::<1>(&mut d,&mut m,20),[15]);
        assert_eq!(get::<2>(&mut d,&mut m,18),[6,0]);
        assert_eq!(get::<4>(&mut d,&mut m,DEVICE_BASE+4),[2,0,0,0]);
        assert_eq!(get::<2>(&mut d,&mut m,30),[5,0]);
        reg(&mut d,&mut m,0,&1u32.to_le_bytes());
        assert_eq!(get::<4>(&mut d,&mut m,4),[1,0,0,0]);
        let (mut no_multi,mut m)=init(0);
        assert_eq!(get::<1>(&mut no_multi,&mut m,20),[3]);
    }

    #[test]
    fn stock_multiport_handshake_and_only_hvc1_diagnostics() {
        let (mut d,mut m)=init(MULTIPORT as u32);
        // DEVICE_READY TX completes without requiring the guest to supply RX first.
        tx_control(&mut d,&mut m,0,event(u32::MAX,DEVICE_READY,1));
        assert_eq!(used(&m,TX_CTRL),1);
        assert_eq!(used(&m,RX_CTRL),0);
        for n in 0..6 {provide(&mut m,RX_CTRL,n,0x20000+usize::from(n)*512,256,2,0);}
        kick(&mut d,&mut m,RX_CTRL).unwrap();
        assert_eq!(used(&m,RX_CTRL),2);
        assert_eq!(rx_event(&m,0),event(0,PORT_ADD,1));
        assert_eq!(rx_event(&m,1),event(1,PORT_ADD,1));
        tx_control(&mut d,&mut m,1,event(0,PORT_READY,1));
        tx_control(&mut d,&mut m,2,event(1,PORT_READY,1));
        assert_eq!(used(&m,RX_CTRL),6);
        assert_eq!(rx_event(&m,2),event(0,CONSOLE_PORT,1));
        assert_eq!(rx_event(&m,3),event(0,PORT_OPEN,1));
        assert_eq!(rx_event(&m,4),event(1,CONSOLE_PORT,1));
        assert_eq!(rx_event(&m,5),event(1,PORT_OPEN,1));
        tx_control(&mut d,&mut m,3,event(0,PORT_OPEN,1));
        tx_control(&mut d,&mut m,4,event(1,PORT_OPEN,1));
        assert!(d.port_open.iter().all(|x|*x));
        assert!(d.asserted());
        assert_eq!(get::<1>(&mut d,&mut m,ISR_BASE),[1]);
        assert!(!d.asserted());

        let log = b"I/vold: actual guest diagnostic\n";
        m.write(0x30000,b"discard").unwrap();
        m.write(0x31000,log).unwrap();
        provide(&mut m,TX_HVC0,0,0x30000,7,0,0);
        provide(&mut m,TX_HVC1,0,0x31000,log.len(),0,0);
        kick(&mut d,&mut m,TX_HVC0).unwrap();
        kick(&mut d,&mut m,TX_HVC1).unwrap();
        assert_eq!(used(&m,TX_HVC0),1);
        assert_eq!(used(&m,TX_HVC1),1);
        assert_eq!(d.discarded_hvc0_bytes(),7);
        assert_eq!(d.take_diagnostic(),log);
        assert!(d.take_diagnostic().is_empty());
        assert_eq!(u32::from_le_bytes(read(&m,addr(TX_HVC1).2+8).unwrap()),0);

        // No console RX transfer takes place, even on an enabled queue.
        for n in [0,4] {
            m.write(0x32000,b"unchanged").unwrap();
            provide(&mut m,n,0,0x32000,9,2,0);
            kick(&mut d,&mut m,n).unwrap();
            assert_eq!(used(&m,n),0);
            assert_eq!(read::<9>(&m,0x32000).unwrap(),*b"unchanged");
        }
        reg(&mut d,&mut m,20,&[0]);
        assert_eq!(get::<1>(&mut d,&mut m,20),[0]);
        assert!(!d.asserted() && d.take_diagnostic().is_empty());
    }

    #[test]
    fn refuses_cyclic_out_of_ram_and_cross_queue_dma() {
        for (at,len,flags,next) in [
            (0x30000,8,1,0), // linked descriptor loops back
            (0x3fff8,9,0,0), // range ends outside RAM
            (addr(0).2,8,0,0), // foreign used ring
            (0x30000,8,2,0), // host-writable on TX
            (0x30000,MAX_OUTPUT_CHAIN+1,0,0),
        ] {
            let (mut d,mut m)=init(MULTIPORT as u32);
            provide(&mut m,TX_HVC1,0,at,len,flags,next);
            assert!(kick(&mut d,&mut m,TX_HVC1).is_err());
            assert_ne!(get::<1>(&mut d,&mut m,20)[0]&STATUS_NEEDS_RESET,0);
            assert_eq!(used(&m,TX_HVC1),0);
            assert!(d.take_diagnostic().is_empty());
        }
    }

    #[test]
    fn console_capture_retains_only_a_bounded_recent_tail() {
        let mut d=Console::default();
        for _ in 0..64 { d.capture(&[b'a';1024]); }
        d.capture(b"log");
        assert_eq!(d.dropped_diagnostic_bytes(),3);
        let tail=d.take_diagnostic();
        assert_eq!(tail.len(),CAPTURE_BYTES);
        assert!(tail.ends_with(b"log"));
    }
}
