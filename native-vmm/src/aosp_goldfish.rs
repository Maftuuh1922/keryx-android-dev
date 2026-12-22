//! Fixed, observation-only Goldfish service selectors for the stock AOSP lane.
//! No executable services, EGL replies, PUIDs, renderer, or arbitrary logging.
//! The original guest routes these exact NUL-terminated names through its pipe:
//! https://android.googlesource.com/platform/hardware/google/gfxstream/+/refs/heads/android17-qpr2-release/guest/OpenglSystemCommon/QemuPipeStream.cpp

use super::goldfish_pipe::{ChannelKey, Device};
use std::{collections::BTreeMap, io};

const OPENGLES: &[u8] = b"pipe:opengles\0";
const GL_PROCESS: &[u8] = b"pipe:GLProcessPipe\0";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SelectorStatus {
    More,
    Opengles,
    GlProcess,
    Refused,
}

#[derive(Default)]
struct Selector {
    bytes: [u8; 19],
    len: usize,
}
impl Selector {
    fn inspect(&mut self, chunk: &[u8]) -> SelectorStatus {
        for &byte in chunk {
            let Some(next)=self.bytes.get_mut(self.len) else {return SelectorStatus::Refused;};
            *next=byte;
            self.len+=1;
            let prefix=&self.bytes[..self.len];
            if prefix==OPENGLES {return SelectorStatus::Opengles;}
            if prefix==GL_PROCESS {return SelectorStatus::GlProcess;}
            if !OPENGLES.starts_with(prefix) && !GL_PROCESS.starts_with(prefix) {
                return SelectorStatus::Refused;
            }
        }
        SelectorStatus::More
    }
}

struct Channel {
    key: ChannelKey,
    selector: Selector,
}

#[derive(Default)]
pub struct StockRequests {
    channels: BTreeMap<u32, Channel>,
    opengles: bool,
    process: bool,
    refused: u64,
}
impl StockRequests {
    pub fn opengles_seen(&self)->bool { self.opengles }
    pub fn process_seen(&self)->bool { self.process }
    pub fn refused_channels(&self)->u64 { self.refused }

    pub fn receive(&mut self, device:&mut Device, negotiated:bool)->io::Result<()> {
        let active:Vec<_>=device.channels().collect();
        // Device limits the number of simultaneously open channels regardless of guest id.
        self.channels.retain(|id,entry| active.iter().any(|key| key.guest_id()==*id && *key==entry.key));
        for key in active {
            let entry=self.channels.entry(key.guest_id()).or_insert_with(||Channel {
                key, selector:Selector::default(),
            });
            let mut bytes=[0;32];
            let received=device.take_guest_input(key,&mut bytes)?;
            let status=entry.selector.inspect(&bytes[..received]);
            let mut report_closure=false;
            match status {
                SelectorStatus::More=>continue,
                SelectorStatus::Opengles if negotiated=>{
                    if !self.opengles {
                        eprintln!("AOSP Goldfish guest request: opengles (transport only; no reply)");
                        self.opengles=true;
                        report_closure=true;
                    }
                }
                SelectorStatus::GlProcess if negotiated=>{
                    if !self.process {
                        eprintln!("AOSP Goldfish guest request: GLProcessPipe (transport only; no reply)");
                        self.process=true;
                    }
                }
                _=>{self.refused=self.refused.saturating_add(1);}
            }
            // We implement no stock service, even the recognized graphics
            // selectors. Close to avoid pretending a renderer has connected or
            // trapping early stock services in a blocking read. Never enqueue a
            // stream byte. Unsupported selectors and subsequent payloads are
            // never logged, parsed as commands, or sent anywhere.
            device.host_close(key)?;
            if report_closure {
                eprintln!("AOSP Goldfish pipe closure: opengles (transport CLOSED; zero reply bytes)");
            }
            self.channels.remove(&key.guest_id());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;


    struct Ram(Vec<u8>);
    impl super::super::goldfish_pipe::GuestMemory for Ram {
        fn contains(&self,p:u64,n:usize)->bool {p.checked_add(n as u64).is_some_and(|e|e<=self.0.len() as u64)}
        fn read(&self,p:u64,out:&mut[u8])->io::Result<()>{
            out.copy_from_slice(&self.0[p as usize..p as usize+out.len()]);
            Ok(())
        }
        fn write(&mut self,p:u64,bytes:&[u8])->io::Result<()>{
            self.0[p as usize..p as usize+bytes.len()].copy_from_slice(bytes);
            Ok(())
        }
    }

    fn command(device:&mut Device,ram:&mut Ram,cmd:i32)->i32 {
        ram.0[0x2000..0x2004].copy_from_slice(&cmd.to_le_bytes());
        ram.0[0x2008..0x200c].copy_from_slice(&(-1i32).to_le_bytes());
        device.access(ram,0,true,&mut 0u32.to_le_bytes()).unwrap();
        i32::from_le_bytes(ram.0[0x2008..0x200c].try_into().unwrap())
    }

    fn write_device(device:&mut Device,ram:&mut Ram,bytes:&[u8])->i32 {
        ram.0[0x4000..0x4000+bytes.len()].copy_from_slice(bytes);
        ram.0[0x2010..0x2014].copy_from_slice(&1u32.to_le_bytes());
        ram.0[0x2018..0x2020].copy_from_slice(&0x4000u64.to_le_bytes());
        ram.0[0x2a98..0x2a9c].copy_from_slice(&(bytes.len() as u32).to_le_bytes());
        command(device,ram,4)
    }

    #[test]
    fn observer_only_counts_real_device_input_and_queues_no_service_reply() {
        let mut device=Device::default();
        let mut ram=Ram(vec![0;0x9000]);
        let mut stock=StockRequests::default();
        for (reg,value) in [(0x24,4u32),(8,0x1010),(12,64),(24,0x1000)] {
            device.access(&mut ram,reg,true,&mut value.to_le_bytes()).unwrap();
        }
        ram.0[0x1000..0x1008].copy_from_slice(&0x2000u64.to_le_bytes());
        ram.0[0x1008..0x100c].copy_from_slice(&336u32.to_le_bytes());
        assert_eq!(command(&mut device,&mut ram,1),0);
        assert_eq!(write_device(&mut device,&mut ram,b"pipe:camera\0"),12);
        stock.receive(&mut device,true).unwrap();
        assert_eq!(stock.refused_channels(),1);
        assert!(!stock.opengles_seen() && device.channels().next().is_none());
        assert_eq!(command(&mut device,&mut ram,2),0);
        assert_eq!(command(&mut device,&mut ram,1),0);
        let key=device.channels().next().unwrap();
        assert_eq!(write_device(&mut device,&mut ram,&OPENGLES[..7]),7);
        stock.receive(&mut device,true).unwrap();
        assert!(!stock.opengles_seen());
        assert_eq!(command(&mut device,&mut ram,6),-2);
        assert_eq!(write_device(&mut device,&mut ram,&OPENGLES[7..]),7);
        stock.receive(&mut device,true).unwrap();
        assert!(stock.opengles_seen() && device.irq_asserted());
        assert_eq!(device.progress(key).unwrap().bytes_read,0);
        assert_eq!(command(&mut device,&mut ram,6),-4);
        assert_eq!(&ram.0[0x4000..0x4007],&OPENGLES[7..]);
    }

    #[test]
    fn only_exact_first_nul_terminated_selector_counts() {
        for (selector,expected) in [(OPENGLES,SelectorStatus::Opengles),(GL_PROCESS,SelectorStatus::GlProcess)] {
            for cut in 0..selector.len() {
                let mut state=Selector::default();
                assert_eq!(state.inspect(&selector[..cut]),SelectorStatus::More);
                assert_eq!(state.inspect(&selector[cut..]),expected);
            }
        }
        for invalid in [b"pipe:opengles-more\0".as_slice(),b"pipe:opengles:host\0",
            b"pipe:qemud:opengles\0",b"miss\0pipe:opengles\0",b"pipe:Opengles\0",b"pipe:\0"] {
            assert_eq!(Selector::default().inspect(invalid),SelectorStatus::Refused);
        }
        assert_eq!(Selector::default().inspect(b"pipe:opengles"),SelectorStatus::More);
        assert_eq!(Selector::default().inspect(b"pipe:opengles\0malformed bytes ignored"),SelectorStatus::Opengles);
    }
}
