//! Explicit ACPI/GSI test fixture and reply-free stock observer. No default device.
use super::{aosp_goldfish, goldfish_acpi, goldfish_pipe, LOW_BOUNDARY};
use super::super::{at, invalid, with_input, File, Mapping, Result, DEBUG_PORT};
use super::{IrqLine, KVM_IRQ_LINE};
use keryx_render_rust::{bootstrap::{OwnerId, PipeId},fixture_gl};
use std::collections::{BTreeMap,BTreeSet};

pub const MMIO: u32 = 0xd800_0000;
pub const IRQ: u32 = 10;
const REQUEST: &[u8; 27] = b"NATIVE_GOLDFISH_PIPE_REQ=1\n";
const REPLY: &[u8; 29] = b"NATIVE_GOLDFISH_PIPE_REPLY=1\n";
const HOLDOUT_REPLY: &[u8; 29] = b"NATIVE_GOLDFISH_PIPE_REPLY=0\n";
const RECEIPT: &[u8] = b"NATIVE_GOLDFISH_PIPE=1";
const HOLDOUT_RECEIPT: &[u8] = b"NATIVE_GOLDFISH_PIPE_HOLDOUT=1";
const HOST_DRAW_A:&[u8]=b"NATIVE_GOLDFISH_HOST_DRAW_A=1";
const HOST_DRAW_B:&[u8]=b"NATIVE_GOLDFISH_HOST_DRAW_B=1";
const HOST_DRAW_HOLDOUT:&[u8]=b"NATIVE_GOLDFISH_HOST_DRAW_HOLDOUT=1";
const FBO_A:&[u8]=b"NATIVE_GOLDFISH_FBO_A=1";
const FBO_B:&[u8]=b"NATIVE_GOLDFISH_FBO_B=1";
const FBO_HOLDOUT:&[u8]=b"NATIVE_GOLDFISH_FBO_HOLDOUT=1";
const CONFIG_A:&[u8]=b"NATIVE_GOLDFISH_CONFIG_A=1";
const CONFIG_B:&[u8]=b"NATIVE_GOLDFISH_CONFIG_B=1";
const CONFIG_HOLDOUT:&[u8]=b"NATIVE_GOLDFISH_CONFIG_HOLDOUT=1";
const TEXTURE_A:&[u8]=b"NATIVE_GOLDFISH_TEXTURE_A=1";
const TEXTURE_B:&[u8]=b"NATIVE_GOLDFISH_TEXTURE_B=1";
const TEXTURE_HOLDOUT:&[u8]=b"NATIVE_GOLDFISH_TEXTURE_HOLDOUT=1";
const TRIANGLE_A:&[u8]=b"NATIVE_GOLDFISH_TRIANGLE_A=1";
const TRIANGLE_B:&[u8]=b"NATIVE_GOLDFISH_TRIANGLE_B=1";
const TRIANGLE_HOLDOUT:&[u8]=b"NATIVE_GOLDFISH_TRIANGLE_HOLDOUT=1";
const RENDER_A:&[u8]=b"NATIVE_GOLDFISH_RENDER_A=1";
const RENDER_B:&[u8]=b"NATIVE_GOLDFISH_RENDER_B=1";
const RENDER_HOLDOUT:&[u8]=b"NATIVE_GOLDFISH_RENDER_HOLDOUT=1";
const DRIVER_RECEIPT: &[u8] = b"NATIVE_GOLDFISH_DRIVER=1";

struct GuestRam<'a>(&'a mut Mapping);
impl goldfish_pipe::GuestMemory for GuestRam<'_> {
    fn contains(&self, gpa: u64, length: usize) -> bool {
        gpa >= LOW_BOUNDARY as u64
            && gpa.checked_add(length as u64).is_some_and(|end| end <= self.0.length as u64)
    }
    fn read(&self, gpa: u64, output: &mut [u8]) -> Result<()> {
        if !self.contains(gpa, output.len()) {
            return Err(invalid("Goldfish read outside DMA-enabled guest RAM"));
        }
        output.copy_from_slice(&self.0.read_dynamic(gpa as usize,output.len())?);
        Ok(())
    }
    fn write(&mut self, gpa: u64, bytes: &[u8]) -> Result<()> {
        if !self.contains(gpa, bytes.len()) {
            return Err(invalid("Goldfish write outside DMA-enabled guest RAM"));
        }
        self.0.put(gpa as usize,bytes)
    }
}

pub fn handles_port(port:u16)->bool {
    port==DEBUG_PORT || (goldfish_acpi::PM1_EVENT_PORT..goldfish_acpi::PM1_CONTROL_PORT+2).contains(&port)
}

pub struct Run {
    device: goldfish_pipe::Device,
    stock: Option<aosp_goldfish::StockRequests>,
    renderer: Option<RenderFixture>,
    render_receipt: Option<u8>,
    pm: goldfish_acpi::Pm1,
    holdout: bool,
    requested: usize,
    sent: bool,
    irq_level: bool,
    irq_succeeded: bool,
    negotiated: bool,
    channel: Option<goldfish_pipe::ChannelKey>,
    proof: [u8;64],
    proof_len: usize,
    bad_line: bool,
    receipt: Option<bool>,
    driver_seen: bool,
}

impl Run {
    pub fn new(holdout: bool) -> Self {
        Self {
            device: goldfish_pipe::Device::default(),
            stock: None,renderer:None,render_receipt:None,
            pm: goldfish_acpi::Pm1::default(),
            holdout, requested:0, sent:false, irq_level:false, irq_succeeded:false, negotiated:false,
            channel:None, proof:[0;64], proof_len:0, bad_line:false, receipt:None, driver_seen:false,
        }
    }

    pub fn render(pattern:u8)->Self {
        Self {renderer:Some(RenderFixture::new(pattern,0)),..Self::new(false)}
    }

    pub fn triangle(pattern:u8)->Self {
        Self {renderer:Some(RenderFixture::new(pattern,1)),..Self::new(false)}
    }

    pub fn texture(pattern:u8)->Self {
        Self {renderer:Some(RenderFixture::new(pattern,2)),..Self::new(false)}
    }

    pub fn config(pattern:u8)->Self {
        Self {renderer:Some(RenderFixture::new(pattern,3)),..Self::new(false)}
    }

    pub fn fbo(pattern:u8)->Self {
        Self {renderer:Some(RenderFixture::new(pattern,4)),..Self::new(false)}
    }

    pub fn host_draw(pattern:u8)->Result<Self> {
        let session=fixture_gl::Session::with_host_driver()?;
        Ok(Self {renderer:Some(RenderFixture::with_session(pattern,5,session)),..Self::new(false)})
    }

    pub fn stock() -> Self {
        Self {stock:Some(aosp_goldfish::StockRequests::default()),..Self::new(false)}
    }

    pub fn bootstrap() -> Self {
        Self {stock:Some(aosp_goldfish::StockRequests::bootstrap()),..Self::new(false)}
    }

    pub fn egl_bootstrap() -> Self {
        Self {stock:Some(aosp_goldfish::StockRequests::egl_bootstrap()),..Self::new(false)}
    }

    pub fn host_egl()->Result<Self> {
        Ok(Self {stock:Some(aosp_goldfish::StockRequests::host_egl()?),..Self::new(false)})
    }

    pub fn host_context()->Result<Self> {
        Ok(Self {stock:Some(aosp_goldfish::StockRequests::host_context()?),..Self::new(false)})
    }
    pub fn host_gles()->Result<Self> {
        Ok(Self {stock:Some(aosp_goldfish::StockRequests::host_gles()?),..Self::new(false)})
    }
    pub fn host_colors()->Result<Self> {
        Ok(Self {stock:Some(aosp_goldfish::StockRequests::host_colors()?),..Self::new(false)})
    }
    pub fn host_colors_for_display(profile:keryx_render_rust::bootstrap::DisplayProfile)->Result<Self> {
        Ok(Self {stock:Some(aosp_goldfish::StockRequests::host_colors_for_display(profile)?),..Self::new(false)})
    }
    pub fn color_ref_proof(&self)->bool{self.stock.as_ref().is_some_and(|s|s.color_ref_proof())}
    pub fn host_gles_read(&self)->bool {
        self.stock.as_ref().is_some_and(|s|s.host_gles_read())
    }
    pub fn host_context_read(&self)->bool {
        self.stock.as_ref().is_some_and(|s|s.host_context_read())
    }

    pub fn host_config_read(&self)->bool {
        self.stock.as_ref().is_some_and(|s|s.host_config_read())
    }

    pub fn egl_diagnostic_read(&self)->bool {
        self.stock.as_ref().is_some_and(|s|s.egl_diagnostic_read())
    }

    pub fn bootstrap_extension_read(&self)->bool {
        self.stock.as_ref().is_some_and(|s|s.bootstrap_extension_read())
    }

    pub fn stock_opengles_seen(&self)->bool {
        self.stock.as_ref().is_some_and(|s|s.opengles_seen())
    }

    pub fn report_stock_state(&self) {
        if let Some(stock)=&self.stock {
            if stock.is_bootstrap() {
                stock.report_bootstrap();
                return;
            }
            eprintln!("AOSP Goldfish diagnostic: driver-negotiated={}, opengles={}, GLProcessPipe={}, refused-unrecognized-channels={}, reply-bytes=0",
                self.negotiated,stock.opengles_seen(),stock.process_seen(),stock.refused_channels());
        }
    }

    pub fn mmio(&mut self, ram:&mut Mapping, off:usize, write:bool, data:&mut[u8])->Result<()> {
        self.device.access(&mut GuestRam(ram),off,write,data).map_err(|e|at("Goldfish pipe MMIO",e))?;
        if !write && off==goldfish_pipe::REG_VERSION && data==goldfish_pipe::DEVICE_VERSION.to_le_bytes() {
            if let Some(render)=&self.renderer {
                if !self.negotiated {
                    if render.mode==5 {eprintln!("Goldfish host draw driver evidence: driver 4 -> device 2");}
                    else if render.mode==4 {eprintln!("Goldfish FBO driver evidence: driver 4 -> device 2");}
                    else if render.mode==3 {eprintln!("Goldfish config driver evidence: driver 4 -> device 2");}
                    else if render.mode==2 {eprintln!("Goldfish texture driver evidence: driver 4 -> device 2");}
                    else if render.mode==1 {eprintln!("Goldfish triangle driver evidence: driver 4 -> device 2");}
                    else {eprintln!("Goldfish renderer driver evidence: driver 4 -> device 2");}
                }
            }
            if self.stock.is_some() && !self.negotiated {
                eprintln!("AOSP Goldfish driver evidence: driver 4 -> device 2");
            }
            self.negotiated=true;
        }
        if write && off==goldfish_pipe::REG_CMD {
            if let Some(stock)=&mut self.stock {
                stock.receive(&mut self.device,self.negotiated)?;
            }
            if let Some(render)=&mut self.renderer {render.receive(&mut self.device,self.negotiated)?;}
        }
        Ok(())
    }

    fn accept(&mut self, byte:u8)->Result<()> {
        if byte==b'\n' {
            let n=std::mem::take(&mut self.proof_len);
            if !std::mem::take(&mut self.bad_line) {
                if &self.proof[..n]==DRIVER_RECEIPT {
                    if self.driver_seen || self.receipt.is_some() || self.render_receipt.is_some() {
                        return Err(invalid("unexpected duplicate or late Goldfish driver receipt"));
                    }
                    self.driver_seen=true;
                    eprintln!("Goldfish fixture PIO: GOLDFISH_FIXTURE_DRIVER=GFSH0003/goldfish_pipe");
                    return Ok(());
                }
                if let Some(render)=&self.renderer {
                    let pattern=if render.mode==5 {
                        match &self.proof[..n] {HOST_DRAW_A=>0,HOST_DRAW_B=>1,HOST_DRAW_HOLDOUT=>2,_=>return Ok(())}
                    } else if render.mode==4 {
                        match &self.proof[..n] {FBO_A=>0,FBO_B=>1,FBO_HOLDOUT=>2,_=>return Ok(())}
                    } else if render.mode==3 {
                        match &self.proof[..n] {CONFIG_A=>0,CONFIG_B=>1,CONFIG_HOLDOUT=>2,_=>return Ok(())}
                    } else if render.mode==2 {
                        match &self.proof[..n] {TEXTURE_A=>0,TEXTURE_B=>1,TEXTURE_HOLDOUT=>2,_=>return Ok(())}
                    } else if render.mode==1 {
                        match &self.proof[..n] {TRIANGLE_A=>0,TRIANGLE_B=>1,TRIANGLE_HOLDOUT=>2,_=>return Ok(())}
                    } else {match &self.proof[..n] {RENDER_A=>0,RENDER_B=>1,RENDER_HOLDOUT=>2,_=>return Ok(())}};
                    if self.render_receipt.replace(pattern).is_some() {return Err(invalid("duplicate Goldfish renderer guest receipt"));}
                    return Ok(());
                }
                let holdout=match &self.proof[..n] {
                    RECEIPT=>false,
                    HOLDOUT_RECEIPT=>true,
                    _=>return Ok(()),
                };
                if self.receipt.replace(holdout).is_some() {
                    return Err(invalid("Goldfish guest emitted more than one fixture receipt"));
                }
            }
        } else if self.proof_len < self.proof.len() {
            self.proof[self.proof_len]=byte;
            self.proof_len+=1;
        } else {
            self.bad_line=true;
        }
        Ok(())
    }

    pub fn out_port(&mut self, port:u16, width:usize, data:&[u8])->Result<bool> {
        if port==DEBUG_PORT {
            if width==1 && self.stock.is_none() {
                for &byte in data {self.accept(byte)?;}
            }
            return Ok(true);
        }
        let mut handled=false;
        for word in data.chunks_exact(width) {
            handled=self.pm.write(port,word);
            if !handled {break;}
        }
        Ok(handled)
    }

    pub fn in_port(&mut self, port:u16, width:usize, data:&mut[u8])->bool {
        let mut handled=false;
        for word in data.chunks_exact_mut(width) {
            handled=self.pm.read(port,word);
            if !handled {break;}
        }
        handled
    }

    fn progress(&mut self)->Result<Option<goldfish_pipe::Progress>> {
        let mut channels=self.device.channels();
        let key=channels.next();
        if channels.next().is_some() {
            return Err(invalid("separate Goldfish test lane permits exactly one guest pipe"));
        }
        drop(channels);
        let Some(key)=key else {
            if self.channel.is_some() {
                return Err(invalid("Goldfish guest closed the pipe before the test receipt"));
            }
            return Ok(None);
        };
        if self.channel.replace(key).is_some_and(|old| old!=key) {
            return Err(invalid("Goldfish guest reopened its pipe before the test receipt"));
        }
        let mut bytes=[0;32];
        let count=self.device.take_guest_input(key,&mut bytes)?;
        let end=self.requested.checked_add(count)
            .filter(|&end|end<=REQUEST.len())
            .ok_or_else(||invalid("Goldfish guest wrote beyond its fixed fixture request"))?;
        if REQUEST[self.requested..end]!=bytes[..count] {
            return Err(invalid("Goldfish guest did not write the exact fixture request"));
        }
        self.requested=end;
        let observed=self.device.progress(key).ok_or_else(||invalid("Goldfish channel evidence was lost"))?;
        if !self.sent && self.requested==REQUEST.len() && observed.waited_after_empty_read {
            let bytes=if self.holdout {HOLDOUT_REPLY} else {REPLY};
            self.device.enqueue_guest_output(key,bytes)?;
            self.sent=true;
        }
        Ok(Some(observed))
    }

    fn evidence_complete(&self, progress:Option<goldfish_pipe::Progress>)->bool {
        self.driver_seen && self.negotiated && self.requested==REQUEST.len() && self.sent && self.irq_succeeded
            && progress.is_some_and(|p|
                p.waited_after_empty_read && p.read_wake_signals!=0 && p.bytes_read==REPLY.len() as u64)
    }

    pub fn observe(&mut self, vm:&File)->Result<bool> {
        // The stock path cannot call the only route that synthesizes test
        // responses; that route is specific to the independent Linux fixture.
        let progress=if self.stock.is_none() && self.renderer.is_none() {self.progress()?} else {None};
        let level=self.device.irq_asserted();
        if level!=self.irq_level {
            with_input(vm,KVM_IRQ_LINE,&IrqLine {irq:IRQ,level:u32::from(level)})
                .map_err(|e|at("KVM_IRQ_LINE (Goldfish ACPI pipe)",e))?;
            self.irq_level=level;
            self.irq_succeeded|=level;
        }
        if let Some(render)=&self.renderer {
            let Some(pattern)=self.render_receipt else {return Ok(false);};
            if !self.driver_seen || !self.negotiated || !render.complete {
                return Err(invalid("Goldfish renderer receipt preceded complete real pixel read"));
            }
            if pattern!=render.pattern {return Err(invalid("Goldfish renderer guest receipt differs from selected fixture"));}
            if render.mode==5 {
                eprintln!("Goldfish host draw evidence: live PUID, 2 driver-compiled shaders, 1 driver-linked program, 1 driver clear, 1 driver draw, 1 flush, 192 actual RGBA bytes read");
                let line=match pattern {0=>HOST_DRAW_A,1=>HOST_DRAW_B,_=>HOST_DRAW_HOLDOUT};
                eprintln!("Goldfish host draw guest receipt: {}",std::str::from_utf8(line).expect("static receipt"));
                if pattern==2 {return Err(invalid("Goldfish host draw holdout reached guest, but expected pixels differ"));}
                return Ok(true);
            }
            if render.mode==4 {
                eprintln!("Goldfish FBO evidence: live PUID, 1 incomplete check, 1 complete check, 2 FBO clears, 16 FBO RGBA bytes read, 0 source pixel upload bytes, 1 textured draw, 1 flush, 192 actual RGBA bytes read");
                let line=match pattern {0=>FBO_A,1=>FBO_B,_=>FBO_HOLDOUT};
                eprintln!("Goldfish FBO guest receipt: {}",std::str::from_utf8(line).expect("static receipt"));
                if pattern==2 {return Err(invalid("Goldfish FBO holdout reached guest, but expected pixels differ"));}
                return Ok(true);
            }
            if render.mode==3 {
                eprintln!("Goldfish config evidence: live PUID, 4 config queries, 1 selected, 1 no match, 2 selected-config clears, 1 flush, 60 actual RGBA bytes read");
                let line=match pattern {0=>CONFIG_A,1=>CONFIG_B,_=>CONFIG_HOLDOUT};
                eprintln!("Goldfish config guest receipt: {}",std::str::from_utf8(line).expect("static receipt"));
                if pattern==2 {return Err(invalid("Goldfish config holdout reached guest, but expected pixels differ"));}
                return Ok(true);
            }
            if render.mode==2 {
                eprintln!("Goldfish texture evidence: live PUID, 2 compiled shaders, 1 linked program, 1 texture upload (16 bytes), 1 clear, 1 textured draw, 1 flush, 192 actual RGBA bytes read");
                let line=match pattern {0=>TEXTURE_A,1=>TEXTURE_B,_=>TEXTURE_HOLDOUT};
                eprintln!("Goldfish texture guest receipt: {}",std::str::from_utf8(line).expect("static receipt"));
                if pattern==2 {return Err(invalid("Goldfish texture holdout reached guest, but expected pixels differ"));}
                return Ok(true);
            }
            if render.mode==1 {
                eprintln!("Goldfish triangle evidence: live PUID, 2 compiled shaders, 1 linked program, 1 clear, 1 draw, 1 flush, 192 actual RGBA bytes read");
                let line=match pattern {0=>TRIANGLE_A,1=>TRIANGLE_B,_=>TRIANGLE_HOLDOUT};
                eprintln!("Goldfish triangle guest receipt: {}",std::str::from_utf8(line).expect("static receipt"));
                if pattern==2 {return Err(invalid("Goldfish triangle holdout reached guest, but expected pixels differ"));}
                return Ok(true);
            }
            eprintln!("Goldfish renderer evidence: live PUID, 2 clears, 1 flush, 60 actual RGBA bytes read");
            let line=match pattern {0=>RENDER_A,1=>RENDER_B,_=>RENDER_HOLDOUT};
            eprintln!("Goldfish renderer guest receipt: {}",std::str::from_utf8(line).expect("static receipt"));
            if pattern==2 {return Err(invalid("Goldfish renderer holdout reached guest, but expected pixels differ"));}
            return Ok(true);
        }
        let Some(holdout)=self.receipt else {return Ok(false);};
        if !self.evidence_complete(progress) {
            return Err(invalid("Goldfish guest receipt preceded complete request, IRQ and reply evidence"));
        }
        eprintln!("Goldfish pipe transport evidence: driver 4 -> device 2; exact request and 29 reply bytes; IRQ serviced");
        let line=if holdout {HOLDOUT_RECEIPT} else {RECEIPT};
        let line=std::str::from_utf8(line).expect("static ASCII receipt");
        eprintln!("Goldfish pipe guest receipt: {line}");
        if holdout!=self.holdout {
            return Err(invalid("Goldfish guest receipt differs from the selected test case"));
        }
        if holdout {
            return Err(invalid("Goldfish pipe holdout reached guest, but the reply differs"));
        }
        Ok(true)
    }
}

// Explicit isolated Linux-only renderer fixture. No stock boot reaches it.
struct RendererPipe {
    key:goldfish_pipe::ChannelKey,
    pipe:PipeId,
    written:u64,
    process:Option<(u64,u64)>,
    pixel_end:Option<(u64,u64)>, // guest read target and bound PUID
    fbo_end:Option<u64>, // exact independent source framebuffer readback
}
struct RenderFixture {
    session:fixture_gl::Session,
    owner:OwnerId,
    pattern:u8,
    mode:u8,
    channels:BTreeMap<u32,RendererPipe>,
    complete:bool,
}

fn expected_scene(pattern:u8)->[u8;60] {
    let mut bytes=[0;60];
    for y in 0..3 {
        for x in 0..5 {
            let rgba=if pattern==1 {
                if x>=3 && y>=1 {[255,255,255,255]} else {[0,0,255,255]}
            } else if (1..=3).contains(&x) && y<=1 {[0,255,0,255]} else {[255,0,0,255]};
            bytes[(y*5+x)*4..(y*5+x+1)*4].copy_from_slice(&rgba);
        }
    }
    bytes
}
// This oracle is entirely outside the renderer. Coordinates are sample
// centers doubled to integers; no sample lies on the sloped edge.
fn expected_triangle(pattern:u8)->[u8;192] {
    let mut bytes=[0;192];
    for y in 0..6 {
        for x in 0..8 {
            let s=6*(2*x+1)+5*(2*y+1);
            let rgba=if pattern==1 {
                if x<7 && s>84 {[0,255,0,255]} else {[0,0,0,255]}
            } else if x>=1 && s<72 {[255,0,0,255]} else {[0,0,255,255]};
            bytes[(y*8+x)*4..(y*8+x+1)*4].copy_from_slice(&rgba);
        }
    }
    bytes
}

// Independent integer oracle: the quad covers the entire 8x6 target.
// The second pattern mirrors U; Y is bottom-origin for both. Raw source
// contains just 16 bytes, and is not an uploaded expected output frame.
fn expected_texture(pattern:u8)->[u8;192] {
    let source=[[240u32,40,100,255],[40,220,180,128],[110,70,250,64],[255,160,10,0]];
    let clear=if pattern==1 {[255u32,255,255]} else {[0,0,255]};
    let mut bytes=[0;192];
    for y in 0..6 {
        for x in 0..8 {
            let mut tx=usize::from(x>=4);
            if pattern==1 {tx=1-tx;}
            let ty=usize::from(y>=3);
            let s=source[2*ty+tx];
            let a=s[3];
            let rgba=[((s[0]*a+clear[0]*(255-a)+127)/255) as u8,
                      ((s[1]*a+clear[1]*(255-a)+127)/255) as u8,
                      ((s[2]*a+clear[2]*(255-a)+127)/255) as u8,255];
            bytes[(y*8+x)*4..(y*8+x+1)*4].copy_from_slice(&rgba);
        }
    }
    bytes
}

// Independent two-stage pixel oracles. The 2x2 framebuffer is populated
// entirely by guest clears, not by an uploaded texture. Sampling expands
// it to the full 8x6 target (second pattern mirrors the U coordinate).
fn expected_fbo_source(pattern:u8)->[u8;16] {
    if pattern==1 {
        [0,255,255,255, 0,255,255,255, 0,255,255,255, 255,0,255,255]
    } else {
        [0,255,0,255, 255,0,0,255, 255,0,0,255, 255,0,0,255]
    }
}
fn expected_fbo_output(pattern:u8)->[u8;192] {
    let src=expected_fbo_source(pattern);
    let mut out=[0;192];
    for y in 0..6 {
        for x in 0..8 {
            let tx=usize::from(x>=4)^usize::from(pattern==1);
            let ty=usize::from(y>=3);
            let i=(ty*2+tx)*4;
            let at=(y*8+x)*4;
            out[at..at+4].copy_from_slice(&src[i..i+4]);
        }
    }
    out
}
fn matches_counts(mode:u8,d:fixture_gl::Progress)->bool {
    match mode {
        5=> d.driver_clears==1 && d.driver_draws==1 && d.driver_readback_bytes==192 &&
            d.compiled_shaders==2 && d.linked_programs==1 && d.clears==1 && d.draws==1 &&
            d.flushes==1 && d.readbacks==1 && d.texture_upload_bytes==0,
        4=> d.fbo_incomplete_checks==1 && d.fbo_complete_checks==1 && d.fbo_clears==2 &&
            d.fbo_readbacks==1 && d.fbo_readback_bytes==16 && d.fbo_texture_allocations==1 &&
            d.texture_uploads==0 && d.texture_upload_bytes==0 && d.clears==3 && d.draws==1 &&
            d.textured_draws==1 && d.flushes==1 && d.readbacks==1 && d.compiled_shaders==2 && d.linked_programs==1,
        3=> d.config_queries==4 && d.config_chosen==1 && d.config_no_match==1 &&
            d.config_clears==2 && d.clears==2 && d.flushes==1 && d.readbacks==1 && d.draws==0,
        2=> d.clears==1 && d.flushes==1 && d.readbacks==1 && d.draws==1 &&
            d.compiled_shaders==2 && d.linked_programs==1 && d.texture_uploads==1 &&
            d.texture_upload_bytes==16 && d.textured_draws==1,
        1=> d.clears==1 && d.flushes==1 && d.readbacks==1 && d.draws==1 &&
            d.compiled_shaders==2 && d.linked_programs==1 && d.texture_uploads==0 && d.textured_draws==0,
        _=> d.clears==2 && d.flushes==1 && d.readbacks==1 && d.draws==0,
    }
}
impl RenderFixture {
    fn new(pattern:u8,mode:u8)->Self {
        let session=match mode {
            4=>fixture_gl::Session::with_fbos(),
            3=>fixture_gl::Session::with_configs(),
            2=>fixture_gl::Session::with_textures(),
            1=>fixture_gl::Session::with_triangles(),
            _=>fixture_gl::Session::new(),
        };
        Self::with_session(pattern,mode,session)
    }
    fn with_session(pattern:u8,mode:u8,mut session:fixture_gl::Session)->Self {
        let owner=session.create_owner().expect("new isolated renderer owner");
        Self {session,owner,pattern,mode,channels:BTreeMap::new(),complete:false}
    }
    fn receive(&mut self,device:&mut goldfish_pipe::Device,negotiated:bool)->Result<()> {
        let active:Vec<_>=device.channels().collect();
        let detached:Vec<_>=self.channels.iter().filter_map(|(&id,c)|
            (!active.contains(&c.key)).then_some(id)).collect();
        for id in detached {
            let c=self.channels.remove(&id).expect("detached channel");
            self.session.close_pipe(c.pipe);
        }
        let registered:BTreeSet<_>=self.channels.values().filter_map(|c| {
            let (id,end)=c.process?;
            (device.progress(c.key)?.bytes_read>=end).then_some(id)
        }).collect();
        for key in active {
            if !negotiated {device.host_close(key)?;continue;}
            if !self.channels.contains_key(&key.guest_id()) {
                if self.channels.len()>=2 {return Err(invalid("renderer fixture permits two local pipes"));}
                let pipe=self.session.open_pipe(self.owner).map_err(|_|invalid("renderer fixture pipe allocation failed"))?;
                self.channels.insert(key.guest_id(),RendererPipe{key,pipe,written:0,process:None,pixel_end:None,fbo_end:None});
            }
            let c=self.channels.get_mut(&key.guest_id()).expect("renderer fixture pipe");
            let progress=device.progress(key).expect("active Goldfish progress");
            if let Some((end,puid))=c.pixel_end {
                if progress.bytes_read>=end && registered.contains(&puid) &&
                    self.session.bound_puid(c.pipe)==Some(puid) &&
                    (self.mode!=4 || c.fbo_end.is_some_and(|n|progress.bytes_read>=n)) {
                    let d=self.session.diagnostics(c.pipe).ok_or_else(||invalid("renderer fixture diagnostics missing"))?;
                    if matches_counts(self.mode,d) {self.complete=true;}
                }
            }
            // Feed actual guest stream input. Only a decoded real readback can
            // set the pixel target; merely seeing an arbitrary 60-byte reply
            // or a guest PIO receipt does not suffice.
            let mut input=[0;4096];
            for _ in 0..16 {
                let n=device.take_guest_input(key,&mut input)?;
                if n==0 {break;}
                for &byte in &input[..n] {
                    let before=self.session.diagnostics(c.pipe);
                    let reply=self.session.feed(c.pipe,&[byte]).map_err(|_|invalid("renderer fixture wire rejected"))?;
                    if reply.is_empty(){continue;}
                    device.enqueue_guest_output(key,&reply)?;
                    c.written=c.written.checked_add(reply.len() as u64).ok_or_else(||invalid("renderer reply counter overflow"))?;
                    let after=self.session.diagnostics(c.pipe);
                    if reply.len()==8 && c.process.is_none() && self.session.bound_puid(c.pipe).is_none() {
                        c.process=Some((u64::from_le_bytes(reply.as_slice().try_into().expect("eight-byte PUID")),c.written));
                    }
                    if let (Some(old),Some(new))=(before,after) {
                        if self.mode==4 && new.fbo_readbacks>old.fbo_readbacks {
                            if c.fbo_end.is_some() || reply.as_slice()!=expected_fbo_source(self.pattern) ||
                                new.fbo_clears!=2 || new.fbo_readback_bytes!=16 {
                                return Err(invalid("renderer fixture produced wrong actual FBO source pixels"));
                            }
                            c.fbo_end=Some(c.written);
                        }
                        if new.readbacks>old.readbacks {
                            let puid=self.session.bound_puid(c.pipe).filter(|id|registered.contains(id)).ok_or_else(||invalid("renderer read lacked a consumed live PUID"))?;
                            let exact=match self.mode {5=>reply.as_slice()==expected_triangle(self.pattern),4=>reply.as_slice()==expected_fbo_output(self.pattern),2=>reply.as_slice()==expected_texture(self.pattern),1=>reply.as_slice()==expected_triangle(self.pattern),_=>reply.as_slice()==expected_scene(self.pattern)};
                            if c.pixel_end.is_some() || !exact || !matches_counts(self.mode,new) {
                                return Err(invalid("renderer fixture produced unexpected real pixels or operation counts"));
                            }
                            c.pixel_end=Some((c.written,puid));
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_receipt_requires_line_boundary_and_cannot_create_transport_evidence() {
        let mut run=Run::new(false);
        run.out_port(DEBUG_PORT,1,b"xNATIVE_GOLDFISH_PIPE=1\n").unwrap();
        run.out_port(DEBUG_PORT,2,b"NATIVE_GOLDFISH_PIPE=1\n!").unwrap();
        run.out_port(0x32,1,b"NATIVE_GOLDFISH_PIPE=1\n").unwrap();
        assert!(run.receipt.is_none());
        run.out_port(DEBUG_PORT,1,RECEIPT).unwrap();
        assert!(run.receipt.is_none());
        run.out_port(DEBUG_PORT,1,b"\n").unwrap();
        assert_eq!(run.receipt,Some(false));
        assert!(!run.evidence_complete(Some(goldfish_pipe::Progress {
            waited_after_empty_read:true, read_wake_signals:1, bytes_read:29,
        })));
        for &byte in HOLDOUT_RECEIPT {run.accept(byte).unwrap();}
        assert!(run.accept(b'\n').is_err());
    }

    #[test]
    fn render_receipt_alone_cannot_create_pixel_proof_and_holdout_uses_real_a() {
        let mut run=Run::render(2);
        run.out_port(DEBUG_PORT,1,b"NATIVE_GOLDFISH_DRIVER=1\n").unwrap();
        run.out_port(DEBUG_PORT,1,b"NATIVE_GOLDFISH_RENDER_HOLDOUT=1\n").unwrap();
        assert_eq!(run.render_receipt,Some(2));
        assert!(!run.renderer.as_ref().unwrap().complete);
        let a=expected_scene(0);
        let b=expected_scene(1);
        assert_eq!(a,expected_scene(2));
        assert_ne!(a,b);
        assert_eq!(&a[56..60],&[255,0,0,255]);
        assert_eq!(&a[4..8],&[0,255,0,255]);
        assert_eq!(&b[56..60],&[255,255,255,255]);
    }

    #[test]
    fn triangle_exact_receipt_and_independent_pixel_oracle() {
        let mut run=Run::triangle(2);
        run.out_port(DEBUG_PORT,1,b"NATIVE_GOLDFISH_DRIVER=1\n").unwrap();
        run.out_port(DEBUG_PORT,1,b"NATIVE_GOLDFISH_TRIANGLE_HOLDOUT=1\n").unwrap();
        assert_eq!(run.render_receipt,Some(2));
        assert!(!run.renderer.as_ref().unwrap().complete);
        let a=expected_triangle(0);
        let b=expected_triangle(1);
        assert_eq!(a,expected_triangle(2));
        assert_ne!(a,b);
        assert_eq!(a.chunks_exact(4).filter(|p|*p==[255,0,0,255]).count(),15);
        assert_eq!(b.chunks_exact(4).filter(|p|*p==[0,255,0,255]).count(),15);
        assert_eq!(&a[188..192],&[0,0,255,255]);
    }

    #[test]
    fn texture_oracle_has_independent_quadrants_and_receipt_is_not_pixel_proof() {
        let mut run=Run::texture(2);
        run.out_port(DEBUG_PORT,1,b"NATIVE_GOLDFISH_DRIVER=1\n").unwrap();
        run.out_port(DEBUG_PORT,1,b"NATIVE_GOLDFISH_TEXTURE_HOLDOUT=1\n").unwrap();
        assert_eq!(run.render_receipt,Some(2));
        assert!(!run.renderer.as_ref().unwrap().complete);
        let a=expected_texture(0);
        let b=expected_texture(1);
        assert_eq!(a,expected_texture(2));
        assert_ne!(a,b);
        assert_eq!(&a[0..4],&[240,40,100,255]);
        assert_eq!(&a[28..32],&[20,110,217,255]);
        assert_eq!(&a[160..164],&[28,18,254,255]);
        assert_eq!(&a[188..192],&[0,0,255,255]);
        assert_eq!(&b[0..4],&[147,237,217,255]);
        assert_eq!(&b[188..192],&[219,209,254,255]);
    }

    #[test]
    fn config_fixture_receipt_alone_cannot_replace_real_selected_clear_counts() {
        let mut run=Run::config(2);
        run.out_port(DEBUG_PORT,1,b"NATIVE_GOLDFISH_DRIVER=1\n").unwrap();
        run.out_port(DEBUG_PORT,1,b"NATIVE_GOLDFISH_CONFIG_HOLDOUT=1\n").unwrap();
        assert_eq!(run.render_receipt,Some(2));
        assert!(!run.renderer.as_ref().unwrap().complete);
        assert!(!matches_counts(3,fixture_gl::Progress::default()));
        assert_eq!(expected_scene(2),expected_scene(0));
    }

    #[test]
    fn fbo_oracle_requires_both_real_passes_and_receipt_is_not_pixel_proof() {
        let mut run=Run::fbo(2);
        run.out_port(DEBUG_PORT,1,b"NATIVE_GOLDFISH_DRIVER=1\n").unwrap();
        run.out_port(DEBUG_PORT,1,b"NATIVE_GOLDFISH_FBO_HOLDOUT=1\n").unwrap();
        assert_eq!(run.render_receipt,Some(2));
        assert!(!run.renderer.as_ref().unwrap().complete);
        assert!(!matches_counts(4,fixture_gl::Progress::default()));
        let a=expected_fbo_output(0);
        let b=expected_fbo_output(1);
        assert_eq!(a,expected_fbo_output(2));
        assert_ne!(a,b);
        assert_eq!(&a[0..4],&[0,255,0,255]);
        assert_eq!(&a[188..192],&[255,0,0,255]);
        assert_eq!(&b[160..164],&[255,0,255,255]);
        assert_eq!(&b[188..192],&[0,255,255,255]);
    }

    #[test]
    fn authored_test_replies_have_one_byte_difference() {
        let changed:Vec<_>=REPLY.iter().zip(HOLDOUT_REPLY).enumerate()
            .filter(|(_, (a,b))| a!=b).collect();
        assert_eq!(changed, [(27, (&b'1',&b'0'))]);
    }

    #[test]
    fn driver_receipt_requires_its_exact_separate_pio_line() {
        let mut run=Run::new(false);
        run.out_port(DEBUG_PORT,1,b"xNATIVE_GOLDFISH_DRIVER=1\n").unwrap();
        assert!(!run.driver_seen);
        run.out_port(DEBUG_PORT,1,b"NATIVE_GOLDFISH_DRIVER=1\n").unwrap();
        assert!(run.driver_seen);
        assert!(run.out_port(DEBUG_PORT,1,b"NATIVE_GOLDFISH_DRIVER=1\n").is_err());
    }
}
