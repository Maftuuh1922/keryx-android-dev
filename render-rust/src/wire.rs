//! Strict passive decoding for the first, checksum-free Gfxstream RenderControl
//! requests. Independent Rust implementation of published wire fields only.
//!
//! References: Google Gfxstream guest sources:
//! - https://github.com/google/gfxstream/blob/main/guest/OpenglSystemCommon/VirtioGpuPipeStream.cpp#L49-L98
//! - https://github.com/google/gfxstream/blob/main/guest/OpenglSystemCommon/HostConnection.cpp#L220-L236
//! - https://github.com/google/gfxstream/blob/main/guest/renderControl_enc/renderControl_enc.cpp
//! - https://github.com/google/gfxstream/blob/main/guest/renderControl_enc/renderControl_opcodes.h
//!
//! Does not expose a device, implement a pipe or DRM, advertise capabilities,
//! emulate EGL/GLES, or generate replies. A decoded opcode is not evidence of
//! implementation. The separate process registration event never assigns a
//! PUID. Any parsed PUID is guest-claimed data, never authenticated identity.

use std::fmt;

pub const MAX_INPUT_CHUNK: usize = 64 * 1024;
pub const MAX_REPLY_STORAGE: u32 = 64 * 1024;

const RENDER_SELECTOR: &[u8] = b"pipe:opengles\0";
const PROCESS_SELECTOR: &[u8] = b"pipe:GLProcessPipe\0";
const SELECTOR_MAX: usize = PROCESS_SELECTOR.len();
const HEADER_SIZE: usize = 8;
const MAX_ATTR_WORDS: usize = 32; // up to 16 explicit (name,value) pairs
const MAX_CHOOSE:usize=24+4*(MAX_ATTR_WORDS+1);
const MAX_REQUEST:usize=crate::gl_objects::MAX_PACKET;
pub(crate) const MAX_BUFFER_INLINE:usize=1024*1024;
const MAX_BUFFER_PACKET:usize=24+MAX_BUFFER_INLINE;
const PROCESS_CONFIRM: [u8; 4] = 100u32.to_le_bytes();

const GET_RENDERER_VERSION: u32 = 10000;
const GET_EGL_VERSION: u32 = 10001;
const QUERY_EGL_STRING: u32 = 10002;
const GET_GL_STRING: u32 = 10003;
const GET_CONFIG_COUNT: u32 = 10004;
const GET_CONFIGS: u32 = 10005;
const SET_PUID: u32 = 10033;
const GET_HOST_EXTENSIONS: u32 = 10069;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Entry {
    /// Start before the NUL-terminated VirtioGpuPipeStream service selector.
    VirtioGpuPipe,
    /// Start after the transport has independently selected the render service.
    ConnectedRender,
    /// Start after the transport has independently selected the process service.
    ConnectedProcess,
}

#[derive(Clone,PartialEq,Eq)]
pub struct HostCommand {opcode:u32,bytes:std::sync::Arc<[u8]>}
impl HostCommand{
    pub fn opcode(&self)->u32{self.opcode}
    pub(crate) fn body(&self)->&[u8]{&self.bytes}
}
impl fmt::Debug for HostCommand{
    fn fmt(&self,f:&mut fmt::Formatter<'_>)->fmt::Result{f.debug_struct("HostCommand").field("opcode",&self.opcode).field("bytes",&self.bytes.len()).finish()}
}
fn live_size(op:u32,n:usize)->Option<usize>{
    match op{
        1025=>Some(24),1069=>Some(12),1143=>Some(36),
        // QPR2 buffer objects and checked VBO/EBO offset commands. Large
        // packets are scoped to these two data commands only.
        2051|2097=>Some(16),2107=>Some(20),2129=>Some(12),
        2060|2061=>(24..=MAX_BUFFER_PACKET).contains(&n).then_some(n),
        2076=>(n%4==0&&(16..=16+4*64).contains(&n)).then_some(n),
        2250=>Some(29),2251=>Some(24),
        10008|10010|10012|10017=>Some(20),10015=>Some(16),10023=>Some(40),
        10009|10011|10014|10016|2063|2086|2090=>Some(12),
        2064|2144|2117=>Some(24),2108=>Some(8),2109|2111=>Some(16),
        // QPR2 core scalar raster-state family. GLboolean is a one-byte
        // wire type, not a padded word; following headers can be unaligned.
        2083=>Some(9), // glDepthMask
        2056|2065|2066|2067|2075|2082|2096|2136|2149=>Some(12),
        2057|2058|2084|2106|2150=>Some(16),
        2147|2151=>Some(20),
        2055|2059|2148|2152=>Some(24),
        _=>crate::shader_wire::size(op,n).or_else(||crate::gl_objects::size(op,n)).or_else(||crate::fixture_triangle::packet_size(op,n,false)),
    }
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Request {
    HostCommand(HostCommand),
    RendererVersion,
    EglVersion,
    EglString { name: u32, capacity: u32 },
    GlString { name: u32, capacity: u32 },
    ConfigCount,
    ConfigChoice { words:[u32;MAX_ATTR_WORDS], used:u8, output_bytes:u32 },
    Configs { capacity: u32 },
    HostExtensions { capacity: u32 },
    SetProcessId { guest_claimed_puid: u64 },
}

impl Request {pub fn opcode(&self)->u32{match self{
    Self::HostCommand(c)=>c.opcode,Self::ConfigChoice{..}=>10006,Self::RendererVersion=>10000,Self::EglVersion=>10001,
    Self::EglString{..}=>10002,Self::GlString{..}=>10003,Self::ConfigCount=>10004,Self::Configs{..}=>10005,
    Self::HostExtensions{..}=>10069,Self::SetProcessId{..}=>10033,
}}}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Event {
    ProcessRegistrationRequested,
    RenderRequest(Request),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Fault {
    Closed,
    ChunkLimit,
    ServiceNotAllowed,
    NonzeroClientFlags,
    InvalidProcessConfirmation,
    ExtraProcessInput,
    PacketLength { reported: u32 },
    UnsupportedOpcode { opcode: u32 },
    UnexpectedRequestLength { opcode: u32, reported: u32, expected: u32 },
    InvalidOutputShape { opcode: u32 },
    Incomplete,
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Closed => f.write_str("graphics input decoder is closed"),
            Self::ChunkLimit => f.write_str("graphics input chunk exceeds its byte budget"),
            Self::ServiceNotAllowed => f.write_str("unsupported graphics pipe service"),
            Self::NonzeroClientFlags => f.write_str("unsupported graphics client flags"),
            Self::InvalidProcessConfirmation => f.write_str("invalid graphics process confirmation"),
            Self::ExtraProcessInput => f.write_str("unexpected bytes after graphics process confirmation"),
            Self::PacketLength { reported } => write!(f, "graphics request length {reported} is out of range"),
            Self::UnsupportedOpcode { opcode } => write!(f, "unsupported graphics request {opcode}"),
            Self::UnexpectedRequestLength { opcode, reported, expected } =>
                write!(f, "graphics request {opcode} has length {reported}, expected {expected}"),
            Self::InvalidOutputShape { opcode } =>
                write!(f, "graphics request {opcode} has an invalid output buffer shape"),
            Self::Incomplete => f.write_str("incomplete graphics input"),
        }
    }
}

impl std::error::Error for Fault {}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Selector,
    RenderFlags,
    ProcessConfirm,
    ProcessComplete,
    Header,
    Body { opcode: u32, total: usize },
    Closed,
}

pub struct Ingress {
    host_configs:bool,host_live:bool,colors:bool,last_header:Option<u32>,
    buffer_budget:usize,
    stage: Stage,
    used: usize,
    // Small bootstrap records stay small. Oversized payloads allocate on the
    // heap only after opcode-specific bounds and header lengths pass.
    packet: Vec<u8>,
}

impl Ingress {
    fn command_size(&self,op:u32,n:usize)->Option<usize>{
        if self.colors{
            if matches!(op,10007|10020|10031|10062){return Some(12);}
            if op==10063{return Some(32);}
            if op==10035{return Some(24);}
            if op==10024{return (40..=40+16*1024).contains(&n).then_some(n);}
        }
        live_size(op,n)
    }
    pub(crate) fn color_live(entry:Entry)->Self{Self{colors:true,..Self::host_live(entry)}}
    pub fn new(entry: Entry) -> Self {
        let stage = match entry {
            Entry::VirtioGpuPipe => Stage::Selector,
            Entry::ConnectedRender => Stage::RenderFlags,
            Entry::ConnectedProcess => Stage::ProcessConfirm,
        };
        Self { host_live:false,colors:false,last_header:None,buffer_budget:MAX_BUFFER_PACKET,host_configs:false,stage, used: 0, packet: vec![0;SELECTOR_MAX.max(HEADER_SIZE)] }
    }

    pub(crate) fn host_configs(entry:Entry)->Self {Self{host_configs:true,..Self::new(entry)}}

    pub(crate) fn host_live(entry:Entry)->Self {Self{host_live:true,..Self::host_configs(entry)}}
    pub(crate) fn last_opcode(&self)->Option<u32>{self.last_header}
    pub(crate) fn large_pending_bytes(&self)->usize{
        match self.stage{Stage::Body{total,..} if total>MAX_REQUEST=>total,_=>0}
    }
    pub(crate) fn limit_buffer_packet_bytes(&mut self,n:usize){self.buffer_budget=n.min(MAX_BUFFER_PACKET);}

    /// Delivers completed, fully validated events in order. A later error
    /// closes the decoder permanently; earlier completed events remain delivered.
    /// This parser does not write guest replies. Callers must split large input
    /// into bounded chunks and decide whether a real implementation can handle
    /// any decoded request before exposing a connected transport.
    pub fn push(&mut self, chunk: &[u8], mut emit: impl FnMut(Event)) -> Result<(), Fault> {
        if self.stage == Stage::Closed {
            return Err(Fault::Closed);
        }
        if chunk.len() > MAX_INPUT_CHUNK {
            self.stage = Stage::Closed;
            return Err(Fault::ChunkLimit);
        }
        for &byte in chunk {
            match self.byte(byte) {
                Ok(Some(event)) => emit(event),
                Ok(None) => {}
                Err(fault) => {
                    self.stage = Stage::Closed;
                    return Err(fault);
                }
            }
        }
        Ok(())
    }

    pub fn finish(self) -> Result<(), Fault> {
        match self.stage {
            Stage::Closed => Err(Fault::Closed),
            Stage::ProcessComplete | Stage::Header if self.used == 0 => Ok(()),
            _ => Err(Fault::Incomplete),
        }
    }

    fn byte(&mut self, byte: u8) -> Result<Option<Event>, Fault> {
        match self.stage {
            Stage::Selector => {
                if self.used == SELECTOR_MAX {
                    return Err(Fault::ServiceNotAllowed);
                }
                self.packet[self.used] = byte;
                self.used += 1;
                let selector = &self.packet[..self.used];
                if selector == RENDER_SELECTOR {
                    self.stage = Stage::RenderFlags;
                    self.used = 0;
                } else if selector == PROCESS_SELECTOR {
                    self.stage = Stage::ProcessConfirm;
                    self.used = 0;
                } else if !RENDER_SELECTOR.starts_with(selector) && !PROCESS_SELECTOR.starts_with(selector) {
                    return Err(Fault::ServiceNotAllowed);
                }
            }
            Stage::RenderFlags => {
                if byte != 0 {
                    return Err(Fault::NonzeroClientFlags);
                }
                self.used += 1;
                if self.used == 4 {
                    self.stage = Stage::Header;
                    self.used = 0;
                }
            }
            Stage::ProcessConfirm => {
                if byte != PROCESS_CONFIRM[self.used] {
                    return Err(Fault::InvalidProcessConfirmation);
                }
                self.used += 1;
                if self.used == PROCESS_CONFIRM.len() {
                    self.stage = Stage::ProcessComplete;
                    self.used = 0;
                    return Ok(Some(Event::ProcessRegistrationRequested));
                }
            }
            Stage::ProcessComplete => return Err(Fault::ExtraProcessInput),
            Stage::Header => {
                self.packet[self.used] = byte;
                self.used += 1;
                if self.used == HEADER_SIZE {
                    let opcode = self.word(0);
                    self.last_header=Some(opcode);
                    let reported = self.word(4);
                    let limit=if self.host_live && self.command_size(opcode,reported as usize).is_some(){
                        if matches!(opcode,2060|2061){self.buffer_budget as u32}else{MAX_REQUEST as u32}
                    }
                        else if self.host_configs && opcode==10006 {MAX_CHOOSE as u32}else{20};
                    if !(HEADER_SIZE as u32..=limit).contains(&reported) {
                        return Err(Fault::PacketLength { reported });
                    }
                    let expected = match opcode {
                        10006 if self.host_configs && reported>=24 && reported%4==0=>reported,
                        GET_RENDERER_VERSION => 8,
                        GET_CONFIG_COUNT => 12,
                        GET_EGL_VERSION | GET_CONFIGS | GET_HOST_EXTENSIONS | SET_PUID => 16,
                        QUERY_EGL_STRING | GET_GL_STRING => 20,
                        _ if self.host_live => self.command_size(opcode,reported as usize).ok_or(Fault::UnsupportedOpcode{opcode})? as u32,
                        _ => return Err(Fault::UnsupportedOpcode { opcode }),
                    };
                    if reported != expected {
                        return Err(Fault::UnexpectedRequestLength { opcode, reported, expected });
                    }
                    if reported as usize == HEADER_SIZE {
                        return self.request(opcode);
                    }
                    self.packet.resize(reported as usize,0);
                    self.stage = Stage::Body { opcode, total: reported as usize };
                }
            }
            Stage::Body { opcode, total } => {
                self.packet[self.used] = byte;
                self.used += 1;
                if self.used == total {
                    return self.request(opcode);
                }
            }
            Stage::Closed => return Err(Fault::Closed),
        }
        Ok(None)
    }

    fn word(&self, offset: usize) -> u32 {
        u32::from_le_bytes(self.packet[offset..offset + 4].try_into().unwrap())
    }

    fn request(&mut self, opcode: u32) -> Result<Option<Event>, Fault> {
        let invalid = Fault::InvalidOutputShape { opcode };
        let sized_output = |first: u32, second: u32| {
            if first == second && first <= MAX_REPLY_STORAGE {
                Ok(first)
            } else {
                Err(invalid)
            }
        };
        let request = match opcode {
            GET_RENDERER_VERSION => Request::RendererVersion,
            GET_EGL_VERSION if self.word(8) == 4 && self.word(12) == 4 => Request::EglVersion,
            GET_CONFIG_COUNT if self.word(8) == 4 => Request::ConfigCount,
            QUERY_EGL_STRING | GET_GL_STRING => {
                let name = self.word(8);
                // The encoder puts both the output slot size and the signed API
                // capacity on the wire. A negative capacity appears as >4GiB.
                let capacity = sized_output(self.word(12), self.word(16))?;
                if opcode == QUERY_EGL_STRING {
                    Request::EglString { name, capacity }
                } else {
                    Request::GlString { name, capacity }
                }
            }
            10006 if self.host_configs => {
                let n=self.word(8) as usize;
                if n>(MAX_ATTR_WORDS+1)*4 || (n!=0 && n%8!=4) || self.used!=24+n || self.word(12+n) as usize!=n {
                    return Err(invalid);
                }
                let bytes=self.word(16+n); let slots=self.word(20+n);
                if slots>MAX_REPLY_STORAGE/4 || bytes!=0 && bytes!=slots*4 {return Err(invalid);}
                let used=(n/4).saturating_sub(1);
                if n!=0 && self.word(12+4*used)!=0x3038{return Err(invalid);}
                let mut words=[0;MAX_ATTR_WORDS];
                for (i,v) in words[..used].iter_mut().enumerate(){*v=self.word(12+i*4);}
                Request::ConfigChoice{words,used:used as u8,output_bytes:bytes}
            }
            GET_CONFIGS => {
                let capacity = sized_output(self.word(8), self.word(12))?;
                if capacity % 4 != 0 {
                    return Err(invalid);
                }
                Request::Configs { capacity }
            }
            GET_HOST_EXTENSIONS => Request::HostExtensions {
                capacity: sized_output(self.word(8), self.word(12))?,
            },
            SET_PUID => Request::SetProcessId {
                guest_claimed_puid: u64::from_le_bytes(self.packet[8..16].try_into().unwrap()),
            },
            _ if self.host_live && self.command_size(opcode,self.used)==Some(self.used)=>{
                // Validate the inline-size field before duplicating a large
                // packet into its immutable command body.
                if matches!(opcode,2060|2061){
                    let inline=self.word(if opcode==2060{16}else{20}) as usize;
                    if inline>MAX_BUFFER_INLINE||24+inline!=self.used{return Err(invalid);}
                }
                if opcode==2076{
                    let n=self.word(8) as usize;
                    if n>64||self.word(12) as usize!=n*4||self.used!=16+n*4{return Err(invalid);}
                }
                let bytes=std::sync::Arc::from(&self.packet[8..self.used]);
                Request::HostCommand(HostCommand{opcode,bytes})
            }
            _ => return Err(invalid),
        };
        self.stage = Stage::Header;
        self.used = 0;
        // Don't retain <=1MiB of previous geometry inputs per idle pipe.
        if self.packet.capacity()>MAX_REQUEST{self.packet=vec![0;HEADER_SIZE];}
        Ok(Some(Event::RenderRequest(request)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Wire fixtures use the actual upstream little-endian opcode and total
    // record sizes, with deliberately different fragmentation schedules.
    const VERSION: &[u8] = &[0x10, 0x27, 0, 0, 8, 0, 0, 0];
    const EGL_VERSION: &[u8] = &[0x11, 0x27, 0, 0, 16, 0, 0, 0, 4, 0, 0, 0, 4, 0, 0, 0];
    const EGL_STRING: &[u8] = &[
        0x12, 0x27, 0, 0, 20, 0, 0, 0, 0x55, 0x30, 0, 0, 32, 0, 0, 0, 32, 0, 0, 0,
    ];
    const GL_STRING: &[u8] = &[
        0x13, 0x27, 0, 0, 20, 0, 0, 0, 3, 0x1f, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    ];
    const CONFIG_COUNT: &[u8] = &[0x14, 0x27, 0, 0, 12, 0, 0, 0, 4, 0, 0, 0];
    const CONFIGS: &[u8] = &[0x15, 0x27, 0, 0, 16, 0, 0, 0, 64, 0, 0, 0, 64, 0, 0, 0];
    const EXTENSIONS: &[u8] = &[0x55, 0x27, 0, 0, 16, 0, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0];
    const PUID: &[u8] = &[0x31, 0x27, 0, 0, 16, 0, 0, 0, 8, 7, 6, 5, 4, 3, 2, 1];

    #[test]
    fn parses_real_bootstrap_shapes_across_every_fragmentation_size() {
        let wire = [
            RENDER_SELECTOR, &[0; 4], EXTENSIONS, VERSION, PUID, EGL_VERSION,
            EGL_STRING, GL_STRING, CONFIG_COUNT, CONFIGS,
        ].concat();
        let expected = [
            Request::HostExtensions { capacity: 256 },
            Request::RendererVersion,
            Request::SetProcessId { guest_claimed_puid: 0x0102_0304_0506_0708 },
            Request::EglVersion,
            Request::EglString { name: 0x3055, capacity: 32 },
            Request::GlString { name: 0x1f03, capacity: 0 },
            Request::ConfigCount,
            Request::Configs { capacity: 64 },
        ].map(Event::RenderRequest);
        for size in 1..=wire.len() {
            let mut parser = Ingress::new(Entry::VirtioGpuPipe);
            let mut events = Vec::new();
            for chunk in wire.chunks(size) {
                parser.push(chunk, |e| events.push(e)).unwrap();
            }
            assert_eq!(events, expected, "fragment size={size}");
            assert_eq!(parser.finish(), Ok(()));
        }
    }

    #[test]
    fn accepts_process_confirmation_only_on_separate_process_stream() {
        let bytes = [PROCESS_SELECTOR, &[100, 0, 0, 0]].concat();
        let mut parser = Ingress::new(Entry::VirtioGpuPipe);
        let mut events = Vec::new();
        for chunk in bytes.chunks(3) {
            parser.push(chunk, |e| events.push(e)).unwrap();
        }
        assert_eq!(events, [Event::ProcessRegistrationRequested]);
        assert_eq!(parser.push(VERSION, |_| panic!()), Err(Fault::ExtraProcessInput));
        let mut parser = Ingress::new(Entry::ConnectedProcess);
        assert_eq!(parser.push(&[99, 0, 0, 0], |_| panic!()), Err(Fault::InvalidProcessConfirmation));
        let mut parser = Ingress::new(Entry::ConnectedRender);
        assert_eq!(parser.push(&[100, 0, 0, 0], |_| panic!()), Err(Fault::NonzeroClientFlags));
    }

    #[test]
    fn incomplete_inputs_emit_nothing_and_cannot_finish() {
        for prefix in [b"pipe:ope".as_slice(), &[0; 3], &VERSION[..7], &EGL_VERSION[..15]] {
            let mut parser = Ingress::new(if prefix[0] == b'p' { Entry::VirtioGpuPipe } else { Entry::ConnectedRender });
            if prefix[0] != 0 && prefix[0] != b'p' {
                parser.push(&[0; 4], |_| panic!()).unwrap();
            }
            parser.push(prefix, |_| panic!()).unwrap();
            assert_eq!(parser.finish(), Err(Fault::Incomplete));
        }
    }

    #[test]
    fn rejects_bad_lengths_opcodes_and_mismatched_bounded_output_shapes() {
        let reject = |frame: &[u8], fault| {
            let mut parser = Ingress::new(Entry::ConnectedRender);
            parser.push(&[0; 4], |_| panic!()).unwrap();
            assert_eq!(parser.push(frame, |_| panic!()), Err(fault));
            assert_eq!(parser.push(VERSION, |_| panic!()), Err(Fault::Closed));
        };
        for len in [0, 7, 21, u32::MAX] {
            let packet = [&VERSION[..4], &len.to_le_bytes()].concat();
            reject(&packet, Fault::PacketLength { reported: len });
        }
        reject(&[0xff, 0x27, 0, 0, 8, 0, 0, 0], Fault::UnsupportedOpcode { opcode: 0x27ff });
        reject(&[0x10, 0x27, 0, 0, 16, 0, 0, 0], Fault::UnexpectedRequestLength {
            opcode: 10000, reported: 16, expected: 8,
        });
        let mut packet = EGL_STRING.to_vec();
        packet[16] = 31;
        reject(&packet, Fault::InvalidOutputShape { opcode: 10002 });
        packet[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
        packet[16..20].copy_from_slice(&u32::MAX.to_le_bytes());
        reject(&packet, Fault::InvalidOutputShape { opcode: 10002 });
        let mut packet = CONFIGS.to_vec();
        packet[8] = 63;
        packet[12] = 63;
        reject(&packet, Fault::InvalidOutputShape { opcode: 10005 });
        let mut packet = EGL_VERSION.to_vec();
        packet[12] = 8;
        reject(&packet, Fault::InvalidOutputShape { opcode: 10001 });
    }

    #[test]
    fn unknown_pipe_services_and_over_budget_chunks_fail_closed() {
        let mut parser = Ingress::new(Entry::VirtioGpuPipe);
        assert_eq!(parser.push(b"pipe:opengles-extra\0", |_| panic!()), Err(Fault::ServiceNotAllowed));
        assert_eq!(parser.push(RENDER_SELECTOR, |_| panic!()), Err(Fault::Closed));
        let mut parser = Ingress::new(Entry::ConnectedRender);
        assert_eq!(parser.push(&[0; MAX_INPUT_CHUNK+1], |_| panic!()), Err(Fault::ChunkLimit));
        assert_eq!(parser.finish(), Err(Fault::Closed));
    }

    #[test]
    fn accepted_request_before_invalid_frame_does_not_legalize_remainder() {
        let mut parser = Ingress::new(Entry::ConnectedRender);
        let malformed = [0x10, 0x27, 0, 0, 7, 0, 0, 0];
        let wire = [&[0; 4][..], VERSION, malformed.as_slice(), CONFIG_COUNT].concat();
        let mut events = Vec::new();
        assert_eq!(parser.push(&wire, |e| events.push(e)), Err(Fault::PacketLength { reported: 7 }));
        assert_eq!(events, [Event::RenderRequest(Request::RendererVersion)]);
        assert_eq!(parser.finish(), Err(Fault::Closed));
    }
}
