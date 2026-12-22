//! Mechanism #1 and fixed modern VirtIO PCI lab endpoints, no hardware passthrough.
//! VirtIO 1.2 §4.1: https://docs.oasis-open.org/virtio/virtio/v1.2/virtio-v1.2.html
use super::virtio_block::{Device as Block, Memory};
use super::{virtio_console as console, virtio_touch as touch};
use super::{virtio_gpu_2d as gpu, virtio_gpu_transport as gpu_transport};
use std::io;

pub const BASE: u64 = 0xd100_0000;
pub const SIZE: u64 = 4096;
pub const METADATA_BASE: u64 = 0xd200_0000;
pub const METADATA_SLOT: u32 = 6;
const CACHE_BASE: u64 = 0xd300_0000;
const CACHE_SLOT: u32 = 4;
const USERDATA_BASE: u64 = 0xd400_0000;
pub const USERDATA_SLOT: u32 = 5;
const CONSOLE_BASE: u64 = 0xd500_0000;
pub const CONSOLE_SLOT: u32 = 7;
const GPU_BASE: u64 = 0xd600_0000;
pub const GPU_SLOT: u32 = 2;
const TOUCH_BASE: u64 = 0xd700_0000;
pub const TOUCH_SLOT: u32 = 8;
pub const IRQ: u32 = 5;
pub const LINUX_SLOT: u32 = 6;
pub const AOSP_SYSTEM_SLOT: u32 = 3;
const HOST: u32 = 0;
const ADDRESS: u16 = 0xcf8;
const DATA: u16 = 0xcfc;
const COMMAND_MEMORY: u16 = 1 << 1;
const COMMAND_MASTER: u16 = 1 << 2;
const COMMAND_INTX_DISABLE: u16 = 1 << 10;
const COMMAND_MASK: u16 = COMMAND_MEMORY | COMMAND_MASTER | COMMAND_INTX_DISABLE;
const NOTIFY: usize = 0x100;
const ISR: usize = 0x200;
const DEVICE: usize = 0x300;

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}
fn put16(cfg: &mut [u8;256], index: usize, value: u16) {
    cfg[index..index+2].copy_from_slice(&value.to_le_bytes());
}
fn put32(cfg: &mut [u8;256], index: usize, value: u32) {
    cfg[index..index+4].copy_from_slice(&value.to_le_bytes());
}
#[derive(Default)]
pub struct Pci {
    slot: u32,
    base: u64,
    address: u32,
    command: u16,
    bar_probe: bool,
    bar_assigned: bool,
    is_console: bool,
    is_gpu: bool,
    is_touch: bool,
}
impl Pci {
    pub fn linux() -> Self { Self::new(LINUX_SLOT, BASE) }
    pub fn aosp_system() -> Self { Self::new(AOSP_SYSTEM_SLOT, BASE) }
    pub fn metadata() -> Self { Self::new(METADATA_SLOT, METADATA_BASE) }
    pub fn cache() -> Self { Self::new(CACHE_SLOT, CACHE_BASE) }
    pub fn userdata() -> Self { Self::new(USERDATA_SLOT, USERDATA_BASE) }
    pub fn output_console() -> Self {
        Self { is_console:true,..Self::new(CONSOLE_SLOT,CONSOLE_BASE) }
    }
    pub fn gpu_2d() -> Self {Self {is_gpu:true,..Self::new(GPU_SLOT,GPU_BASE)}}
    pub fn fixture_touch() -> Self {Self {is_touch:true,..Self::new(TOUCH_SLOT,TOUCH_BASE)}}
    pub fn slot(&self) -> u32 { self.slot }
    fn new(slot: u32, base: u64) -> Self { Self { slot, base, bar_assigned: true, ..Self::default() } }
    pub fn base(&self) -> u64 { self.base }
    pub fn mmio_enabled(&self) -> bool { self.bar_assigned && self.command&COMMAND_MEMORY!=0 }
    pub fn asserted(&self, block: &Block) -> bool { self.intx(block.asserted()) }
    pub fn intx(&self, irq:bool) -> bool { self.command&COMMAND_INTX_DISABLE==0 && irq }
    pub fn bus_master_enabled(&self)->bool { self.command&COMMAND_MASTER!=0 }
    fn selected(&self, port: u16, bytes: usize) -> Option<(u32, usize)> {
        if !(DATA..=DATA+3).contains(&port) ||
            usize::from(port-DATA).checked_add(bytes)? > 4 ||
            self.address & (1<<31)==0 ||
            (self.address>>16)&0xff!=0 || (self.address>>8)&7!=0
        {
            return None;
        }
        let slot=(self.address>>11)&0x1f;
        let offset=(self.address&0xfc) as usize+usize::from(port-DATA);
        Some((slot,offset))
    }
    fn config(&self, slot: u32, irq:bool) -> [u8;256] {
        let mut cfg=[0u8;256];
        if slot==HOST {
            // A minimal type-0 host bridge is enough for Linux's bus-0 sanity probe.
            put16(&mut cfg,0,0x8086);
            put16(&mut cfg,2,0x1237);
            cfg[0x0b]=0x06;
            return cfg;
        }
        if slot!=self.slot {return [0xff;256];}
        put16(&mut cfg,0,0x1af4);
        put16(&mut cfg,2,if self.is_touch {touch::PCI_DEVICE_ID}else if self.is_gpu {gpu::PCI_DEVICE_ID}else if self.is_console {console::VIRTIO_PCI_DEVICE_ID}else{0x1042});
        put16(&mut cfg,4,self.command);
        put16(&mut cfg,6,0x10 | if irq{8}else{0});
        cfg[8]=1;               // modern virtio, revision 1
        cfg[0x0a]=0x80;        // other subclass for each endpoint class
        cfg[0x0b]=if self.is_touch {0x09}else if self.is_gpu {0x03}else if self.is_console {0x07}else{0x01};
        let bar=if self.bar_probe {!(SIZE as u32-1)}else if self.bar_assigned{self.base as u32}else{0};
        put32(&mut cfg,0x10,bar); // 32-bit non-prefetch memory BAR
        put16(&mut cfg,0x2c,0x1af4);
        put16(&mut cfg,0x2e,if self.is_touch {18}else if self.is_gpu {16}else if self.is_console {3}else{2});
        cfg[0x34]=0x40;        // pointer to linked vendor capabilities
        cfg[0x3c]=IRQ as u8;
        cfg[0x3d]=1;           // Interrupt Pin A
        let mut cap=|at:usize,next:u8,kind:u8,length:u8,bar_off:usize,bar_len:u32|{
            cfg[at]=0x09; // PCI_CAP_ID_VNDR
            cfg[at+1]=next;
            cfg[at+2]=length;
            cfg[at+3]=kind;
            cfg[at+4]=0; // BAR 0
            put32(&mut cfg,at+8,bar_off as u32);
            put32(&mut cfg,at+12,bar_len);
        };
        let (common,notify,device,multiplier)=if self.is_touch {
            (touch::COMMON_LEN,touch::NOTIFY_LEN,touch::DEVICE_LEN,touch::NOTIFY_MULTIPLIER)
        } else if self.is_gpu {
            (gpu_transport::COMMON_LEN,gpu_transport::NOTIFY_LEN,gpu_transport::DEVICE_LEN,gpu_transport::NOTIFY_MULTIPLIER)
        } else if self.is_console {
            (console::COMMON_LEN,console::NOTIFY_LEN,console::DEVICE_LEN,console::NOTIFY_MULTIPLIER)
        } else { (0x38,4,0x100,4) };
        cap(0x40,0x50,1,16,0,common);
        cap(0x50,0x64,2,20,NOTIFY,notify);
        cap(0x64,0x74,3,16,ISR,1);
        cap(0x74,0,4,16,DEVICE,device);
        put32(&mut cfg,0x60,multiplier);
        cfg
    }
    #[cfg(test)]
    pub fn ports(&mut self, port: u16, width: usize, out: bool, data: &mut [u8], block: &Block) -> io::Result<bool> {
        self.ports_pair(port,width,out,data,block,None)
    }
    #[cfg(test)]
    pub fn ports_pair(&mut self, port: u16, width: usize, out: bool, data: &mut [u8],
        block: &Block, other: Option<(&mut Self,&Block)>) -> io::Result<bool>
    {
        let mut items: Vec<_> = other.into_iter().collect();
        self.ports_many(port,width,out,data,block,&mut items)
    }
    pub fn ports_many(&mut self, port: u16, width: usize, out: bool, data: &mut [u8],
        block: &Block, others: &mut [(&mut Self,&Block)]) -> io::Result<bool>
    {
        self.ports_bus(port,width,out,data,block.asserted(),others,None,None)
    }

    pub fn data_and_console_ports(&mut self, port:u16, width:usize, out:bool, data:&mut [u8],
        block:&Block, others:&mut [(&mut Self,&Block)], diag:(&mut Self,&console::Console)) -> io::Result<bool>
    {
        self.ports_bus(port,width,out,data,block.asserted(),others,Some(diag),None)
    }

    pub fn console_ports(&mut self, port:u16, width:usize, out:bool, data:&mut [u8],
        console:&console::Console) -> io::Result<bool>
    {
        self.ports_bus(port,width,out,data,console.asserted(),&mut [],None,None)
    }

    pub fn gpu_ports(&mut self,port:u16,width:usize,out:bool,data:&mut [u8],gpu:&gpu_transport::Transport)
        ->io::Result<bool>
    {
        self.ports_bus(port,width,out,data,gpu.asserted(),&mut [],None,None)
    }

    pub fn touch_ports(&mut self,port:u16,width:usize,out:bool,data:&mut [u8],device:&touch::TouchInput)
        ->io::Result<bool>
    {
        self.ports_bus(port,width,out,data,device.asserted(),&mut [],None,None)
    }

    pub fn aosp_gpu_bus_ports(&mut self,port:u16,width:usize,out:bool,data:&mut [u8],block:&Block,
        disks:&mut [(&mut Self,&Block)], diag:(&mut Self,&console::Console),
        gpu:(&mut Self,&gpu_transport::Transport)) -> io::Result<bool>
    {
        self.ports_bus(port,width,out,data,block.asserted(),disks,Some(diag),Some(gpu))
    }

    fn ports_bus(&mut self, port:u16, width:usize, out:bool, data:&mut [u8],
        irq:bool, others:&mut [(&mut Self,&Block)], mut diag:Option<(&mut Self,&console::Console)>,
        mut gpu:Option<(&mut Self,&gpu_transport::Transport)>) -> io::Result<bool>
    {
        if !((ADDRESS..ADDRESS+4).contains(&port) || (DATA..DATA+4).contains(&port)) {return Ok(false);}
        if !matches!(width,1|2|4) || data.len()%width!=0 {
            return Err(invalid("invalid PCI configuration I/O width"));
        }
        for word in data.chunks_exact_mut(width) {
            if port<DATA {
                let n=usize::from(port-ADDRESS);
                if n+width>4 {return Err(invalid("PCI address port access crosses register boundary"));}
                let mut bytes=self.address.to_le_bytes();
                if out {
                    bytes[n..n+width].copy_from_slice(word);
                    self.address=u32::from_le_bytes(bytes);
                }else {word.copy_from_slice(&bytes[n..n+width]);}
                continue;
            }
            let Some((slot,offset))=self.selected(port,width) else {
                if !out {word.fill(0xff);}
                continue;
            };
            if let Some((transport,device)) = gpu.as_mut().filter(|(endpoint,_)|endpoint.slot==slot) {
                if !out {
                    let cfg=transport.config(slot,device.asserted());
                    word.copy_from_slice(&cfg[offset..offset+width]);
                } else {transport.config_write(offset,word);}
            } else if let Some((transport,device)) = diag.as_mut().filter(|(endpoint,_)|endpoint.slot==slot) {
                if !out {
                    let cfg=transport.config(slot,device.asserted());
                    word.copy_from_slice(&cfg[offset..offset+width]);
                } else {transport.config_write(offset,word);}
            } else if let Some((scratch, storage)) = others.iter_mut().find(|(endpoint,_)| endpoint.slot == slot) {
                if !out {
                    let cfg=scratch.config(slot,storage.asserted());
                    word.copy_from_slice(&cfg[offset..offset+width]);
                } else {
                    scratch.config_write(offset,word);
                }
            } else if !out {
                let cfg=self.config(slot,irq);
                word.copy_from_slice(&cfg[offset..offset+width]);
            } else if slot==self.slot {
                self.config_write(offset,word);
            }
        }
        Ok(true)
    }
    fn config_write(&mut self,offset:usize,bytes:&[u8]){
        if offset==0x10 && bytes.len()==4 {
            let bar=u32::from_le_bytes(bytes.try_into().unwrap());
            // Sizing and restore are supported; the only decoded GPA is the fixed safe BAR.
            self.bar_probe=bar==u32::MAX;
            if !self.bar_probe {self.bar_assigned=bar & !(SIZE as u32-1)==self.base as u32;}
        }
        if (4..=5).contains(&offset) {
            let mut value=self.command.to_le_bytes();
            let n=(6-offset).min(bytes.len());
            value[offset-4..offset-4+n].copy_from_slice(&bytes[..n]);
            self.command=u16::from_le_bytes(value)&COMMAND_MASK;
        }
    }

    pub fn mmio(
        &mut self, memory:&mut impl Memory, block:&mut Block, offset:usize, out:bool, data:&mut [u8]
    ) -> io::Result<()> {
        if !self.mmio_enabled(){
            if !out {data.fill(0xff);}
            return Ok(());
        }
        if offset.checked_add(data.len()).map_or(true,|end|end>SIZE as usize){
            return Err(invalid("PCI VirtIO MMIO crosses BAR boundary"));
        }
        if offset<0x38 {return self.common(memory,block,offset,out,data);}
        if offset==NOTIFY && out && matches!(data.len(),2|4) {
            let mut word=[0;4];
            word[..data.len()].copy_from_slice(data);
            if self.command&COMMAND_MASTER!=0 {
                return block.write(memory,0x50,&word);
            }
            return Ok(());
        }
        if offset==ISR && !out && data.len()==1{
            let value=block.pci_isr();
            data[0]=value as u8;
            return block.write(memory,0x64,&value.to_le_bytes());
        }
        if (DEVICE..DEVICE+0x100).contains(&offset){
            if !out {return block.read(0x100+offset-DEVICE,data);}
            return Ok(());
        }
        if !out {data.fill(0);}
        Ok(())
    }
    fn common(&mut self,memory:&mut impl Memory,block:&mut Block,off:usize,out:bool,data:&mut [u8])->io::Result<()> {
        // Models the field widths defined by the modern PCI common capability.
        let (width,mmio)=match off {
            0=> (4,Some(0x14)),     // device_feature_select
            4=> (4,Some(0x10)),     // device_feature (read-only)
            8=> (4,Some(0x24)),     // driver_feature_select
            12=> (4,Some(0x20)),    // driver_feature
            16|18=> (2,None),      // config MSI-X vector and queue count
            20=> (1,Some(0x70)),   // device_status
            21=> (1,Some(0xfc)),   // config_generation
            22=> (2,Some(0x30)),   // queue_select
            24=> (2,Some(0x38)),   // queue_size
            26=> (2,None),         // queue MSI-X vector
            28=> (2,Some(0x44)),   // queue_enable
            30=> (2,None),         // queue_notify_off
            32=> (4,Some(0x80)),   // queue_desc
            36=> (4,Some(0x84)),
            40=> (4,Some(0x90)),   // queue_driver
            44=> (4,Some(0x94)),
            48=> (4,Some(0xa0)),   // queue_device
            52=> (4,Some(0xa4)),
            _=>return Err(invalid("unrecognized VirtIO PCI common register")),
        };
        if matches!(off,32|40|48)&&data.len()==8 {
            let lo=mmio.unwrap();
            if out {
                block.write(memory,lo,&data[..4])?;
                return block.write(memory,lo+4,&data[4..]);
            }
            data[..4].copy_from_slice(&block.pci_read(lo)?.to_le_bytes());
            data[4..].copy_from_slice(&block.pci_read(lo+4)?.to_le_bytes());
            return Ok(());
        }
        if data.len()!=width {return Err(invalid("invalid VirtIO PCI common width"));}
        if out {
            if let Some(reg)=mmio {
                if matches!(off,4|21) {return Ok(());}
                let mut word=[0;4];
                word[..width].copy_from_slice(data);
                block.write(memory,reg,&word)?;
            }
        } else{
            let value=match mmio {
                Some(reg)=>block.pci_read(reg)?,
                None=>match off {16|26=>0xffff,18=>1,_=>0},
            };
            data.copy_from_slice(&value.to_le_bytes()[..width]);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Ram(Vec<u8>);
    impl Memory for Ram {
        fn size(&self)->usize {self.0.len()}
        fn read<const N:usize>(&self, address:usize)->io::Result<[u8;N]>{
            let bytes=self.0.get(address..address.checked_add(N).ok_or_else(||invalid("overflow"))?)
                .ok_or_else(||invalid("read out of bounds"))?;
            bytes.try_into().map_err(|_|invalid("invalid test memory width"))
        }
        fn write(&mut self,address:usize,bytes:&[u8])->io::Result<()>{
            let end=address.checked_add(bytes.len()).ok_or_else(||invalid("overflow"))?;
            self.0.get_mut(address..end).ok_or_else(||invalid("write out of bounds"))?.copy_from_slice(bytes);
            Ok(())
        }
    }
    fn cfg(p:&mut Pci,b:&Block,slot:u32,off:u32,write:Option<u32>)->u32{
        let mut selector=(0x8000_0000|(slot<<11)|off).to_le_bytes();
        assert!(p.ports(0xcf8,4,true,&mut selector,b).unwrap());
        let mut bytes=write.unwrap_or(0).to_le_bytes();
        assert!(p.ports(0xcfc,4,write.is_some(),&mut bytes,b).unwrap());
        u32::from_le_bytes(bytes)
    }
    fn w(p:&mut Pci,b:&mut Block,ram:&mut Ram,offset:usize,data:&[u8]){
        p.mmio(ram,b,offset,true,&mut data.to_vec()).unwrap();
    }
    fn r<const N:usize>(p:&mut Pci,b:&mut Block,ram:&mut Ram,offset:usize)->[u8;N]{
        let mut data=[0u8;N];
        p.mmio(ram,b,offset,false,&mut data).unwrap();
        data
    }
    #[test]
    fn mechanism_one_discovers_only_bridge_and_modern_endpoint(){
        let mut p=Pci::linux();
        let b=Block::new(vec![0;512]);
        assert_eq!(cfg(&mut p,&b,0,0,None),0x1237_8086);
        assert_eq!(cfg(&mut p,&b,6,0,None),0x1042_1af4);
        assert_eq!(cfg(&mut p,&b,5,0,None),u32::MAX);
        assert_eq!(cfg(&mut p,&b,6,0x34,None)&255,0x40);
        let cap=cfg(&mut p,&b,6,0x40,None).to_le_bytes();
        assert_eq!(cap,[9,0x50,16,1]);
        assert_eq!(cfg(&mut p,&b,6,0x50,None).to_le_bytes(),[9,0x64,20,2]);
        assert_eq!(cfg(&mut p,&b,6,0x60,None),4);
        assert_eq!(cfg(&mut p,&b,6,0x64,None).to_le_bytes(),[9,0x74,16,3]);
        assert_eq!(cfg(&mut p,&b,6,0x74,None).to_le_bytes(),[9,0,16,4]);
        assert_eq!(cfg(&mut p,&b,6,0x3c,None)&0xffff,0x0105);
    }
    #[test]
    fn aosp_exposes_system_endpoint_only_at_slot_three() {
        let mut p = Pci::aosp_system();
        let b = Block::new(vec![0;512]);
        assert_eq!(cfg(&mut p,&b,0,0,None), 0x1237_8086);
        assert_eq!(cfg(&mut p,&b,3,0,None), 0x1042_1af4);
        assert_eq!(cfg(&mut p,&b,6,0,None), u32::MAX);
        cfg(&mut p,&b,6,4,Some(6));
        assert!(!p.mmio_enabled());
        cfg(&mut p,&b,3,4,Some(6));
        assert!(p.mmio_enabled());
    }

    #[test]
    fn stock_mixed_bus_preserves_six_fixed_endpoints_and_independent_interrupt_masks(){
        let (mut system,mut cache,mut user,mut metadata)=(Pci::aosp_system(),Pci::cache(),Pci::userdata(),Pci::metadata());
        let (mut gpu,mut diag)=(Pci::gpu_2d(),Pci::output_console());
        let (g,c,b)=(gpu_transport::Transport::default(),console::Console::default(),Block::new(vec![0;512]));
        let mut disks=[(&mut cache,&b),(&mut user,&b),(&mut metadata,&b)];
        let mut cfg=|slot:u32,off:u32,write:Option<u32>|{
            let mut addr=(0x8000_0000|(slot<<11)|off).to_le_bytes();
            system.aosp_gpu_bus_ports(0xcf8,4,true,&mut addr,&b,&mut disks,(&mut diag,&c),(&mut gpu,&g)).unwrap();
            let mut v=write.unwrap_or(0).to_le_bytes();
            system.aosp_gpu_bus_ports(0xcfc,4,write.is_some(),&mut v,&b,&mut disks,(&mut diag,&c),(&mut gpu,&g)).unwrap();
            u32::from_le_bytes(v)
        };
        let mut bars=std::collections::BTreeSet::new();
        for (slot,id) in [(2,0x1050),(3,0x1042),(4,0x1042),(5,0x1042),(6,0x1042),(7,0x1043)] {
            assert_eq!(cfg(slot,0,None),id<<16|0x1af4);
            assert_eq!(cfg(slot,0x3c,None)&0xffff,0x0105);
            assert!(bars.insert(cfg(slot,0x10,None)));
        }
        assert_eq!(cfg(8,0,None),u32::MAX);
        cfg(2,4,Some(0x0406));
        assert!(gpu.mmio_enabled() && gpu.bus_master_enabled() && !gpu.intx(true));
        assert!(diag.intx(true) && system.intx(true) && user.intx(true));
    }

    #[test]
    fn gpu_isolated_pci_function_reports_modern_2d_identity_and_two_queues() {
        let mut p=Pci::gpu_2d();
        let gpu=gpu_transport::Transport::default();
        let mut cfg=|slot:u32,off:u32,write:Option<u32>|{
            let mut addr=(0x8000_0000|(slot<<11)|off).to_le_bytes();
            p.gpu_ports(0xcf8,4,true,&mut addr,&gpu).unwrap();
            let mut v=write.unwrap_or(0).to_le_bytes();
            p.gpu_ports(0xcfc,4,write.is_some(),&mut v,&gpu).unwrap();
            u32::from_le_bytes(v)
        };
        assert_eq!(cfg(2,0,None),0x1050_1af4);
        assert_eq!(cfg(2,8,None),0x0380_0001);
        assert_eq!(cfg(2,0x10,None),GPU_BASE as u32);
        assert_eq!(cfg(2,0x5c,None),8);
        assert_eq!(cfg(2,0x80,None),16);
        assert_eq!(cfg(7,0,None),u32::MAX);
        assert_eq!(cfg(3,0,None),u32::MAX);
        cfg(2,4,Some(6));
        assert!(p.mmio_enabled() && p.bus_master_enabled());
    }

    #[test]
    fn touch_has_only_its_pci_function_and_two_queue_notify_window() {
        let mut p=Pci::fixture_touch();
        let device=touch::TouchInput::default();
        let mut cfg=|slot:u32,off:u32,write:Option<u32>| {
            let mut addr=(0x8000_0000|(slot<<11)|off).to_le_bytes();
            p.touch_ports(0xcf8,4,true,&mut addr,&device).unwrap();
            let mut v=write.unwrap_or(0).to_le_bytes();
            p.touch_ports(0xcfc,4,write.is_some(),&mut v,&device).unwrap();
            u32::from_le_bytes(v)
        };
        assert_eq!(cfg(0,0,None),0x1237_8086);
        assert_eq!(cfg(8,0,None),0x1052_1af4);
        assert_eq!(cfg(8,8,None),0x0980_0001);
        assert_eq!(cfg(8,0x10,None),TOUCH_BASE as u32);
        cfg(8,0x10,Some(u32::MAX));
        assert_eq!(cfg(8,0x10,None),0xffff_f000);
        cfg(8,0x10,Some(TOUCH_BASE as u32));
        assert_eq!(cfg(8,0x5c,None),touch::NOTIFY_LEN);
        assert_eq!(cfg(8,0x60,None),touch::NOTIFY_MULTIPLIER);
        assert_eq!(cfg(8,0x80,None),touch::DEVICE_LEN);
        assert_eq!(cfg(8,0x3c,None)&0xffff,0x0105);
        for slot in 1..8 {assert_eq!(cfg(slot,0,None),u32::MAX);}
        cfg(8,4,Some(0x0406));
        assert!(p.mmio_enabled() && p.bus_master_enabled() && !p.intx(true));
    }

    #[test]
    fn console_isolated_pci_function_exposes_six_queue_notify_window() {
        let mut p=Pci::output_console();
        let console=console::Console::default();
        let mut cfg=|slot:u32,off:u32,write:Option<u32>| {
            let mut addr=(0x8000_0000|(slot<<11)|off).to_le_bytes();
            p.console_ports(0xcf8,4,true,&mut addr,&console).unwrap();
            let mut v=write.unwrap_or(0).to_le_bytes();
            p.console_ports(0xcfc,4,write.is_some(),&mut v,&console).unwrap();
            u32::from_le_bytes(v)
        };
        assert_eq!(cfg(7,0,None),0x1043_1af4);
        assert_eq!(cfg(0,0,None),0x1237_8086);
        assert_eq!(cfg(6,0,None),u32::MAX);
        assert_eq!(cfg(3,0,None),u32::MAX);
        assert_eq!(cfg(7,0x10,None),CONSOLE_BASE as u32);
        assert_eq!(cfg(7,0x5c,None),console::NOTIFY_LEN);
        assert_eq!(cfg(7,0x60,None),console::NOTIFY_MULTIPLIER);
        assert_eq!(cfg(7,0x80,None),console::DEVICE_LEN);
        assert_eq!(cfg(7,0x3c,None)&0xffff,0x0105);
        cfg(7,4,Some(6));
        assert!(p.mmio_enabled() && p.bus_master_enabled());
    }

    #[test]
    fn android_has_four_independent_pci_storage_slots() {
        let mut system = Pci::aosp_system();
        let (mut cache,mut data,mut meta) = (Pci::cache(),Pci::userdata(),Pci::metadata());
        let disk = Block::new(vec![0;512]);
        let mut others = [(&mut cache,&disk),(&mut data,&disk),(&mut meta,&disk)];
        let mut cfg = |slot:u32, off:u32, write:Option<u32>| {
            let mut addr=(0x8000_0000|(slot<<11)|off).to_le_bytes();
            system.ports_many(0xcf8,4,true,&mut addr,&disk,&mut others).unwrap();
            let mut v=write.unwrap_or(0).to_le_bytes();
            system.ports_many(0xcfc,4,write.is_some(),&mut v,&disk,&mut others).unwrap();
            u32::from_le_bytes(v)
        };
        for (slot,base) in [(3,BASE),(4,CACHE_BASE),(5,USERDATA_BASE),(6,METADATA_BASE)] {
            assert_eq!(cfg(slot,0,None),0x1042_1af4);
            assert_eq!(cfg(slot,0x10,None),base as u32);
        }
        assert_eq!(cfg(7,0,None),u32::MAX);
        cfg(5,4,Some(6)); // bus mastering and memory decoding for userdata only
        assert!(!system.mmio_enabled() && !cache.mmio_enabled() && !meta.mmio_enabled());
        assert!(data.mmio_enabled());
    }

    #[test]
    fn second_endpoint_has_own_config_bar_and_command_through_shared_address_port() {
        let mut stock = Pci::aosp_system();
        let mut scratch = Pci::metadata();
        let stock_disk = Block::new(vec![0;512]);
        let scratch_disk = Block::new(vec![0;512]);
        let mut cfg = |slot:u32, off:u32, write:Option<u32>| {
            let mut address = (0x8000_0000|(slot<<11)|off).to_le_bytes();
            assert!(stock.ports_pair(0xcf8,4,true,&mut address,&stock_disk,
                Some((&mut scratch,&scratch_disk))).unwrap());
            let mut value = write.unwrap_or(0).to_le_bytes();
            assert!(stock.ports_pair(0xcfc,4,write.is_some(),&mut value,&stock_disk,
                Some((&mut scratch,&scratch_disk))).unwrap());
            u32::from_le_bytes(value)
        };
        assert_eq!(cfg(3,0,None),0x1042_1af4);
        assert_eq!(cfg(6,0,None),0x1042_1af4);
        assert_eq!(cfg(5,0,None),u32::MAX);
        assert_eq!(cfg(3,0x10,None),BASE as u32);
        assert_eq!(cfg(6,0x10,None),METADATA_BASE as u32);
        assert_eq!(cfg(3,0x3c,None)&0xffff,0x0105);
        assert_eq!(cfg(6,0x3c,None)&0xffff,0x0105);
        cfg(6,0x10,Some(u32::MAX));
        assert_eq!(cfg(6,0x10,None),0xffff_f000);
        assert_eq!(cfg(3,0x10,None),BASE as u32);
        cfg(6,0x10,Some(METADATA_BASE as u32));
        cfg(6,4,Some(6));
        assert!(!stock.mmio_enabled());
        assert!(scratch.mmio_enabled());
    }

    #[test]
    fn bar_probe_reports_4k_but_decodes_only_fixed_safe_address(){
        let mut p=Pci::linux();
        let b=Block::new(vec![0;512]);
        assert_eq!(cfg(&mut p,&b,6,0x10,None),BASE as u32);
        cfg(&mut p,&b,6,0x10,Some(u32::MAX));
        assert_eq!(cfg(&mut p,&b,6,0x10,None),0xffff_f000);
        cfg(&mut p,&b,6,4,Some(6));
        cfg(&mut p,&b,6,0x10,Some(0x400));
        assert!(!p.mmio_enabled());
        cfg(&mut p,&b,6,0x10,Some(BASE as u32));
        assert!(p.mmio_enabled());
    }
    fn descriptor(ram:&mut Ram,slot:usize,gpa:u64,len:u32,flags:u16,next:u16) {
        let loc=0x1000+16*slot;
        ram.write(loc,&gpa.to_le_bytes()).unwrap();
        ram.write(loc+8,&len.to_le_bytes()).unwrap();
        ram.write(loc+12,&flags.to_le_bytes()).unwrap();
        ram.write(loc+14,&next.to_le_bytes()).unwrap();
    }
    fn queue(p:&mut Pci,b:&mut Block,ram:&mut Ram) {
        cfg(p,b,6,4,Some(6));
        assert_eq!(r::<2>(p,b,ram,18),[1,0]); // one queue
        assert_eq!(r::<2>(p,b,ram,26),[255,255]); // no MSI-X vector
        w(p,b,ram,20,&[3]);
        w(p,b,ram,0,&1u32.to_le_bytes());
        assert_eq!(r::<4>(p,b,ram,4),1u32.to_le_bytes()); // VERSION_1
        w(p,b,ram,8,&1u32.to_le_bytes());
        w(p,b,ram,12,&1u32.to_le_bytes());
        w(p,b,ram,8,&0u32.to_le_bytes());
        w(p,b,ram,12,&32u32.to_le_bytes()); // RO
        w(p,b,ram,20,&[11]);
        assert_eq!(r::<1>(p,b,ram,20),[11]);
        w(p,b,ram,22,&[0,0]);
        assert_eq!(r::<2>(p,b,ram,24),128u16.to_le_bytes());
        w(p,b,ram,24,&8u16.to_le_bytes());
        w(p,b,ram,32,&0x1000u64.to_le_bytes());
        w(p,b,ram,40,&0x2000u64.to_le_bytes());
        w(p,b,ram,48,&0x3000u64.to_le_bytes());
        w(p,b,ram,28,&1u16.to_le_bytes());
        w(p,b,ram,20,&[15]);
    }
    #[test]
    fn modern_pci_queue_notifies_and_isr_read_acknowledges_intx(){
        let mut p=Pci::linux();
        let mut disk=vec![0;2*512];
        disk[512..517].copy_from_slice(b"KERYX");
        let mut b=Block::new(disk);
        let mut ram=Ram(vec![0;0x10000]);
        queue(&mut p,&mut b,&mut ram);
        ram.write(0x4008,&1u64.to_le_bytes()).unwrap();
        descriptor(&mut ram,0,0x4000,16,1,1);
        descriptor(&mut ram,1,0x5000,513,2,0);
        ram.write(0x2002,&1u16.to_le_bytes()).unwrap();
        cfg(&mut p,&b,6,4,Some(2));
        w(&mut p,&mut b,&mut ram,NOTIFY,&0u16.to_le_bytes());
        assert_eq!(b.reads(),0); // bus mastering is required
        cfg(&mut p,&b,6,4,Some(6));
        w(&mut p,&mut b,&mut ram,NOTIFY,&0u16.to_le_bytes());
        assert_eq!(b.reads(),1);
        assert_eq!(ram.read::<5>(0x5000).unwrap(),*b"KERYX");
        assert!(p.asserted(&b));
        cfg(&mut p,&b,6,4,Some(6|1024));
        assert!(!p.asserted(&b)); // INTx can be masked without discarding pending status
        cfg(&mut p,&b,6,4,Some(6));
        assert_eq!(r::<1>(&mut p,&mut b,&mut ram,ISR),[1]);
        assert!(!p.asserted(&b));
        assert_eq!(r::<1>(&mut p,&mut b,&mut ram,ISR),[0]);
    }
}
