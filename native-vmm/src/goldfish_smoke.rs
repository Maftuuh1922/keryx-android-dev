//! Explicit ACPI/GSI test fixture and reply-free stock observer. No default device.
use super::{aosp_goldfish, goldfish_acpi, goldfish_pipe, LOW_BOUNDARY};
use super::super::{at, invalid, with_input, File, Mapping, Result, DEBUG_PORT};
use super::{IrqLine, KVM_IRQ_LINE};

pub const MMIO: u32 = 0xd800_0000;
pub const IRQ: u32 = 10;
const REQUEST: &[u8; 27] = b"NATIVE_GOLDFISH_PIPE_REQ=1\n";
const REPLY: &[u8; 29] = b"NATIVE_GOLDFISH_PIPE_REPLY=1\n";
const HOLDOUT_REPLY: &[u8; 29] = b"NATIVE_GOLDFISH_PIPE_REPLY=0\n";
const RECEIPT: &[u8] = b"NATIVE_GOLDFISH_PIPE=1";
const HOLDOUT_RECEIPT: &[u8] = b"NATIVE_GOLDFISH_PIPE_HOLDOUT=1";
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
    pm: goldfish_acpi::Pm1,
    holdout: bool,
    requested: usize,
    sent: bool,
    irq_level: bool,
    irq_succeeded: bool,
    negotiated: bool,
    channel: Option<goldfish_pipe::ChannelKey>,
    proof: [u8;32],
    proof_len: usize,
    bad_line: bool,
    receipt: Option<bool>,
    driver_seen: bool,
}

impl Run {
    pub fn new(holdout: bool) -> Self {
        Self {
            device: goldfish_pipe::Device::default(),
            stock: None,
            pm: goldfish_acpi::Pm1::default(),
            holdout, requested:0, sent:false, irq_level:false, irq_succeeded:false, negotiated:false,
            channel:None, proof:[0;32], proof_len:0, bad_line:false, receipt:None, driver_seen:false,
        }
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
            if self.stock.is_some() && !self.negotiated {
                eprintln!("AOSP Goldfish driver evidence: driver 4 -> device 2");
            }
            self.negotiated=true;
        }
        if write && off==goldfish_pipe::REG_CMD {
            if let Some(stock)=&mut self.stock {
                stock.receive(&mut self.device,self.negotiated)?;
            }
        }
        Ok(())
    }

    fn accept(&mut self, byte:u8)->Result<()> {
        if byte==b'\n' {
            let n=std::mem::take(&mut self.proof_len);
            if !std::mem::take(&mut self.bad_line) {
                if &self.proof[..n]==DRIVER_RECEIPT {
                    if self.driver_seen || self.receipt.is_some() {
                        return Err(invalid("unexpected duplicate or late Goldfish driver receipt"));
                    }
                    self.driver_seen=true;
                    eprintln!("Goldfish fixture PIO: GOLDFISH_FIXTURE_DRIVER=GFSH0003/goldfish_pipe");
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
        let progress=if self.stock.is_none() {self.progress()?} else {None};
        let level=self.device.irq_asserted();
        if level!=self.irq_level {
            with_input(vm,KVM_IRQ_LINE,&IrqLine {irq:IRQ,level:u32::from(level)})
                .map_err(|e|at("KVM_IRQ_LINE (Goldfish ACPI pipe)",e))?;
            self.irq_level=level;
            self.irq_succeeded|=level;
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
