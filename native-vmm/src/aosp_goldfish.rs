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
            match status {
                SelectorStatus::More=>continue,
                SelectorStatus::Opengles if negotiated=>{
                    if !self.opengles {
                        eprintln!("AOSP Goldfish guest request: opengles (transport only; no reply)");
                        self.opengles=true;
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
            self.channels.remove(&key.guest_id());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
