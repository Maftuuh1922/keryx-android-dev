//! Goldfish fast-pipe v2 transport for the x86-64 Android16/6.12 virtual-device
//! driver's wire ABI. This core opens no host files, devices, sockets, services,
//! or renderer. An explicit, separately scoped caller may consume staged data
//! and queue actual replies. No replies are synthesized here.
//!
//! Source of truth (including command field order, not the older overview):
//! https://android.googlesource.com/kernel/common-modules/virtual-device/+/refs/heads/android16-6.12/goldfish_drivers/goldfish_pipe.c
//! GFSH0003 platform enumeration, IRQ routing, and an actual guest test are
//! external to this module. Only serialized, paused-vCPU RAM access is modeled.

use std::{
    collections::{BTreeMap, VecDeque},
    io,
    ops::Range,
    sync::atomic::{fence, Ordering},
};

pub const MMIO_BYTES: usize = 4096;
pub const DRIVER_VERSION: u32 = 4;
pub const DEVICE_VERSION: u32 = 2;
pub const REG_CMD: usize = 0x00;
pub const REG_SIGNAL_HI: usize = 0x04;
pub const REG_SIGNAL_LO: usize = 0x08;
pub const REG_SIGNAL_COUNT: usize = 0x0c;
pub const REG_OPEN_HI: usize = 0x14;
pub const REG_OPEN_LO: usize = 0x18;
pub const REG_VERSION: usize = 0x24;
pub const REG_GET_SIGNALLED: usize = 0x30;

const CMD_OPEN: u32 = 1;
const CMD_CLOSE: u32 = 2;
const CMD_POLL: u32 = 3;
const CMD_WRITE: u32 = 4;
const CMD_WAKE_WRITE: u32 = 5;
const CMD_READ: u32 = 6;
const CMD_WAKE_READ: u32 = 7;
const ERR_INVAL: i32 = -1;
const ERR_AGAIN: i32 = -2;
const ERR_NOMEM: i32 = -3;
const ERR_IO: i32 = -4;
const POLL_IN: i32 = 1;
const POLL_OUT: i32 = 2;
const POLL_HUP: i32 = 4;
const WAKE_CLOSED: u32 = 1;
const WAKE_READ: u32 = 2;
const WAKE_WRITE: u32 = 4;

const PAGE: usize = 4096;
const MAX_REGISTRATION: usize = 64;
const MAX_CHANNELS: usize = 128;
const MAX_CHANNEL_ID: u32 = 4095;
pub const MAX_BUFFER_COUNT: usize = 336;
pub const MAX_STAGED_PER_DIRECTION: usize = 64 * 1024;
const MAX_TRANSFER: usize = PAGE * MAX_BUFFER_COUNT;
const OPEN_BYTES: usize = 16;
const COMMAND_HEAD: usize = 24;
const STATUS_OFF: u64 = 8;
const CONSUMED_OFF: u64 = 20;
const PTR_OFF: usize = COMMAND_HEAD;
const SIZE_OFF: usize = PTR_OFF + 8 * MAX_BUFFER_COUNT;
const COMMAND_BYTES: usize = SIZE_OFF + 4 * MAX_BUFFER_COUNT;

/// The adapter must admit only stable registered guest RAM, not MMIO or host
/// addresses. A successful check must remain valid for this serialized access.
pub trait GuestMemory {
    fn contains(&self, gpa: u64, len: usize) -> bool;
    fn read(&self, gpa: u64, out: &mut [u8]) -> io::Result<()>;
    fn write(&mut self, gpa: u64, data: &[u8]) -> io::Result<()>;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ChannelKey {
    id: u32,
    generation: u64,
}

impl ChannelKey {
    pub fn guest_id(self) -> u32 {
        self.id
    }
}

/// Evidence from actual guest transfer commands and IRQ acknowledgement, not
/// guest proof strings or the presence of bytes in the emulated host queue.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Progress {
    pub waited_after_empty_read: bool,
    pub read_wake_signals: u32,
    pub bytes_read: u64,
}

#[derive(Default)]
struct Channel {
    generation: u64,
    command: u64,
    tx: VecDeque<u8>,
    rx: VecDeque<u8>,
    wanted: u32,
    signalled: u32,
    closed: bool,
    write_only: bool,
    read_was_empty: bool,
    progress: Progress,
}

impl Channel {
    fn readiness(&self) -> i32 {
        if self.closed {
            POLL_HUP
        } else {
            (if self.write_only || self.rx.is_empty() { 0 } else { POLL_IN })
                | (if self.tx.len() < MAX_STAGED_PER_DIRECTION { POLL_OUT } else { 0 })
        }
    }

    fn notice_ready(&mut self) {
        let flags = self.readiness();
        let ready = (if flags & POLL_IN != 0 { WAKE_READ } else { 0 })
            | (if flags & POLL_OUT != 0 { WAKE_WRITE } else { 0 });
        let signals = self.wanted & ready;
        self.wanted &= !signals;
        self.signalled |= signals;
    }
}

#[derive(Default)]
pub struct Device {
    negotiated: bool,
    signal_addr: u64,
    signal_count: usize,
    open_addr: u64,
    generation: u64,
    channels: BTreeMap<u32, Channel>,
}

impl Device {
    pub fn irq_asserted(&self) -> bool {
        self.channels.values().any(|channel| channel.signalled != 0)
    }

    /// Only active keys are yielded. An integration can compare keys between
    /// exits to dispose of services for detached channels.
    pub fn channels(&self) -> impl Iterator<Item = ChannelKey> + '_ {
        self.channels.iter().filter_map(|(&id, channel)| {
            (!channel.closed).then_some(ChannelKey { id, generation: channel.generation })
        })
    }

    fn channel(&mut self, key: ChannelKey) -> io::Result<&mut Channel> {
        self.channels.get_mut(&key.id).filter(|p| p.generation == key.generation && !p.closed)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotConnected, "inactive Goldfish channel"))
    }

    pub fn progress(&self, key: ChannelKey) -> Option<Progress> {
        self.channels.get(&key.id)
            .filter(|p| p.generation == key.generation)
            .map(|p|p.progress)
    }

    /// Drain genuine guest-written stream bytes, not command-block metadata.
    pub fn take_guest_input(&mut self, key: ChannelKey, output: &mut [u8]) -> io::Result<usize> {
        let channel = self.channel(key)?;
        let count = output.len().min(channel.tx.len());
        for (slot, received) in output[..count].iter_mut().zip(channel.tx.drain(..count)) {
            *slot = received;
        }
        channel.notice_ready();
        Ok(count)
    }

    /// A local write-only endpoint never publishes read readiness or read data.
    pub fn set_write_only(&mut self,key:ChannelKey)->io::Result<()>{
        let c=self.channel(key)?;
        if !c.rx.is_empty(){return Err(invalid("write-only service already has queued output"));}
        c.write_only=true;
        c.wanted &= !WAKE_READ;
        c.signalled &= !WAKE_READ;
        Ok(())
    }

    /// Queue bytes actually produced by a separately scoped local service. A
    /// full queue returns WouldBlock without partially enqueueing a response.
    pub fn enqueue_guest_output(&mut self, key: ChannelKey, bytes: &[u8]) -> io::Result<()> {
        let channel = self.channel(key)?;
        if channel.write_only{return Err(invalid("output on write-only Goldfish channel"));}
        if bytes.len() > MAX_STAGED_PER_DIRECTION - channel.rx.len() {
            return Err(io::Error::new(io::ErrorKind::WouldBlock, "Goldfish guest output queue is full"));
        }
        channel.rx.extend(bytes);
        channel.notice_ready();
        Ok(())
    }

    pub fn host_close(&mut self, key: ChannelKey) -> io::Result<()> {
        let channel = self.channel(key)?;
        channel.closed = true;
        channel.tx.clear();
        channel.rx.clear();
        channel.wanted = 0;
        channel.signalled = WAKE_CLOSED;
        Ok(())
    }

    /// Read or write one full little-endian MMIO register. Return the updated
    /// level through irq_asserted() after each call and each host-side action.
    pub fn access(&mut self, memory: &mut impl GuestMemory, off: usize, write: bool, data: &mut [u8]) -> io::Result<()> {
        if off % 4 != 0 || off >= MMIO_BYTES || data.len() != 4 {
            return Err(invalid("invalid Goldfish v2 MMIO width or offset"));
        }
        if write {
            let value = u32::from_le_bytes(data.try_into().unwrap());
            match off {
                REG_CMD if self.negotiated => self.command(memory, value),
                REG_VERSION if self.channels.is_empty() => {
                    self.negotiated = value == DRIVER_VERSION;
                    self.signal_addr = 0;
                    self.signal_count = 0;
                    self.open_addr = 0;
                    Ok(())
                }
                REG_SIGNAL_HI | REG_SIGNAL_LO | REG_SIGNAL_COUNT | REG_OPEN_HI | REG_OPEN_LO
                    if self.negotiated && self.channels.is_empty() => {
                    match off {
                        REG_SIGNAL_HI => set_hi(&mut self.signal_addr, value),
                        REG_SIGNAL_LO => set_lo(&mut self.signal_addr, value),
                        REG_SIGNAL_COUNT => {
                            self.signal_count = if value as usize <= MAX_REGISTRATION {value as usize} else {0};
                        }
                        REG_OPEN_HI => set_hi(&mut self.open_addr, value),
                        REG_OPEN_LO => set_lo(&mut self.open_addr, value),
                        _ => unreachable!(),
                    }
                    Ok(())
                }
                _ => Ok(()),
            }
        } else {
            let value = match off {
                REG_VERSION if self.negotiated => DEVICE_VERSION,
                REG_GET_SIGNALLED if self.negotiated => self.get_signalled(memory)?,
                _ => 0,
            };
            data.copy_from_slice(&value.to_le_bytes());
            Ok(())
        }
    }

    fn control(&self, m: &impl GuestMemory) -> io::Result<(Range<u64>, Range<u64>)> {
        let open = control_range(m, self.open_addr, OPEN_BYTES)?;
        let sig = control_range(m, self.signal_addr, 8 * self.signal_count)?;
        if overlap(&open, &sig) {
            return Err(invalid("Goldfish open and signal buffers overlap"));
        }
        Ok((open, sig))
    }

    fn open(&mut self, m: &mut impl GuestMemory, id: u32) -> io::Result<()> {
        let Ok((open, sig)) = self.control(m) else {
            // The driver initializes status to INVAL before ringing the doorbell.
            return Ok(());
        };
        let params = read::<OPEN_BYTES>(m, open.start)?;
        let command = u64::from_le_bytes(params[..8].try_into().unwrap());
        let max = u32::from_le_bytes(params[8..12].try_into().unwrap()) as usize;
        let Ok(range) = checked_range(m, command, PAGE) else {return Ok(());};
        if command % PAGE as u64 != 0
            || overlap(&range, &control_page(&open))
            || overlap(&range, &control_page(&sig))
            || self.channels.values().any(|other| other.command == command)
        {
            return Ok(());
        }
        let header = read::<COMMAND_HEAD>(m, command)?;
        if word(&header, 0) != CMD_OPEN || word(&header, 4) != id {
            return Ok(());
        }
        if max != MAX_BUFFER_COUNT || id > MAX_CHANNEL_ID {
            return complete(m, command, ERR_INVAL, None);
        }
        if self.channels.len() == MAX_CHANNELS {
            return complete(m, command, ERR_NOMEM, None);
        }
        let Some(generation) = self.generation.checked_add(1) else {
            return complete(m, command, ERR_NOMEM, None);
        };
        complete(m, command, 0, None)?;
        self.generation = generation;
        self.channels.insert(id, Channel { generation, command, ..Channel::default() });
        Ok(())
    }

    fn command(&mut self, m: &mut impl GuestMemory, id: u32) -> io::Result<()> {
        fence(Ordering::Acquire);
        let Some(current) = self.channels.get(&id) else {
            return self.open(m, id);
        };
        let command = current.command;
        if !m.contains(command, PAGE) {
            return Err(invalid("active Goldfish command page is no longer registered"));
        }
        let header = read::<COMMAND_HEAD>(m, command)?;
        if word(&header, 4) != id {
            return Ok(());
        }
        let opcode = word(&header, 0);
        if opcode == CMD_CLOSE {
            complete(m, command, 0, None)?;
            self.channels.remove(&id);
            return Ok(());
        }
        if matches!(opcode, CMD_READ | CMD_WRITE) {
            return self.transfer(m, id, command, opcode, word(&header, 16) as usize);
        }
        let channel = self.channels.get_mut(&id).expect("existing channel");
        let status = match opcode {
            CMD_POLL => channel.readiness(),
            CMD_WAKE_READ if channel.write_only => ERR_IO,
            CMD_WAKE_READ | CMD_WAKE_WRITE if channel.closed => {
                channel.signalled = WAKE_CLOSED;
                ERR_IO
            }
            CMD_WAKE_READ | CMD_WAKE_WRITE => {
                if opcode == CMD_WAKE_READ && channel.read_was_empty {
                    channel.progress.waited_after_empty_read = true;
                    channel.read_was_empty = false;
                }
                channel.wanted |= if opcode == CMD_WAKE_READ { WAKE_READ } else { WAKE_WRITE };
                channel.notice_ready();
                0
            }
            _ => ERR_INVAL,
        };
        complete(m, command, status, None)
    }

    fn buffers(&self, m: &impl GuestMemory, command: u64, count: usize) -> io::Result<(Vec<Range<u64>>, usize)> {
        if count == 0 || count > MAX_BUFFER_COUNT {
            return Err(invalid("Goldfish scatter buffer count out of range"));
        }
        let (open, sig) = self.control(m)?;
        let open = control_page(&open);
        let sig = control_page(&sig);
        // Snapshot all bounds-bearing fields while the owner vCPU is stopped.
        let packet = read::<COMMAND_BYTES>(m, command)?;
        let mut ranges: Vec<Range<u64>> = Vec::with_capacity(count);
        let mut total = 0usize;
        for i in 0..count {
            let p = PTR_OFF + 8 * i;
            let addr = u64::from_le_bytes(packet[p..p + 8].try_into().unwrap());
            let len = word(&packet, SIZE_OFF + 4 * i) as usize;
            let range = checked_range(m, addr, len)?;
            if overlap(&open, &range) || overlap(&sig, &range)
                || self.channels.values().any(|ch| overlap(&(ch.command..ch.command + PAGE as u64), &range))
            {
                return Err(invalid("Goldfish transfer overlaps a device control page"));
            }
            total = total.checked_add(len).filter(|n| *n <= MAX_TRANSFER)
                .ok_or_else(|| invalid("Goldfish transfer exceeds the page budget"))?;
            ranges.push(range);
        }
        let mut sorted = ranges.clone();
        sorted.sort_unstable_by_key(|r| r.start);
        if sorted.windows(2).any(|r| overlap(&r[0], &r[1])) {
            return Err(invalid("Goldfish transfer buffers overlap"));
        }
        Ok((ranges, total))
    }

    fn transfer(&mut self, m: &mut impl GuestMemory, id: u32, command: u64, opcode: u32, count: usize) -> io::Result<()> {
        if self.channels[&id].closed {
            return complete(m, command, ERR_IO, Some(0));
        }
        let Ok((ranges, len)) = self.buffers(m, command, count) else {
            return complete(m, command, ERR_INVAL, Some(0));
        };
        let channel = self.channels.get_mut(&id).expect("existing channel");
        let is_write = opcode == CMD_WRITE;
        if !is_write && channel.write_only{return complete(m,command,ERR_IO,Some(0));}
        let capacity = if is_write {
            MAX_STAGED_PER_DIRECTION - channel.tx.len()
        } else {
            channel.rx.len()
        };
        let n = len.min(capacity);
        if n == 0 {
            complete(m, command, ERR_AGAIN, Some(0))?;
            channel.read_was_empty |= !is_write;
            return Ok(());
        }
        let mut bytes = if is_write { vec![0; n] } else { channel.rx.iter().take(n).copied().collect() };
        let mut done = 0;
        for range in ranges {
            let chunk = ((range.end - range.start) as usize).min(n - done);
            if is_write {
                m.read(range.start, &mut bytes[done..done + chunk])?;
            } else {
                m.write(range.start, &bytes[done..done + chunk])?;
            }
            done += chunk;
            if done == n { break; }
        }
        complete(m, command, n as i32, Some(n as u32))?;
        if is_write {
            channel.tx.extend(bytes);
        } else {
            channel.rx.drain(..n);
            channel.progress.bytes_read = channel.progress.bytes_read.saturating_add(n as u64);
        }
        Ok(())
    }

    fn get_signalled(&mut self, m: &mut impl GuestMemory) -> io::Result<u32> {
        if !self.irq_asserted() {return Ok(0);}
        let (_, signal) = self.control(m)?;
        let mut bytes = [0; MAX_REGISTRATION * 8];
        let mut ids = [0; MAX_REGISTRATION];
        let mut count = 0;
        for (&id, channel) in self.channels.iter().filter(|(_, c)| c.signalled != 0).take(self.signal_count) {
            ids[count] = id;
            bytes[count * 8..count * 8 + 4].copy_from_slice(&id.to_le_bytes());
            bytes[count * 8 + 4..count * 8 + 8].copy_from_slice(&channel.signalled.to_le_bytes());
            count += 1;
        }
        m.write(signal.start, &bytes[..count * 8])?;
        fence(Ordering::Release);
        for id in &ids[..count] {
            let channel=self.channels.get_mut(id).expect("signalled channel");
            if channel.signalled & WAKE_READ != 0 {
                channel.progress.read_wake_signals = channel.progress.read_wake_signals.saturating_add(1);
            }
            channel.signalled = 0;
        }
        Ok(count as u32)
    }
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn set_hi(dst: &mut u64, v: u32) { *dst = (*dst & 0xffff_ffff) | (u64::from(v) << 32); }
fn set_lo(dst: &mut u64, v: u32) { *dst = (*dst & (u64::MAX << 32)) | u64::from(v); }

fn overlap(a: &Range<u64>, b: &Range<u64>) -> bool {
    a.start < b.end && b.start < a.end
}

fn checked_range(m: &impl GuestMemory, addr: u64, len: usize) -> io::Result<Range<u64>> {
    let end = addr.checked_add(len as u64).ok_or_else(|| invalid("Goldfish GPA range overflow"))?;
    if addr == 0 || len == 0 || !m.contains(addr, len) {
        return Err(invalid("Goldfish GPA outside registered guest RAM"));
    }
    Ok(addr..end)
}

fn control_range(m: &impl GuestMemory, addr: u64, len: usize) -> io::Result<Range<u64>> {
    let range = checked_range(m, addr, len)?;
    if addr % 8 != 0 || addr / PAGE as u64 != (range.end - 1) / PAGE as u64
        || control_page(&range).start.checked_add(PAGE as u64).is_none()
    {
        return Err(invalid("Goldfish control buffer is unaligned or crosses a guest page"));
    }
    Ok(range)
}

fn control_page(range: &Range<u64>) -> Range<u64> {
    let start = range.start & !(PAGE as u64 - 1);
    start..start.saturating_add(PAGE as u64)
}

fn read<const N: usize>(m: &impl GuestMemory, addr: u64) -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    m.read(addr, &mut bytes)?;
    Ok(bytes)
}

fn word(bytes: &[u8], pos: usize) -> u32 {
    u32::from_le_bytes(bytes[pos..pos + 4].try_into().unwrap())
}

fn complete(m: &mut impl GuestMemory, command: u64, status: i32, count: Option<u32>) -> io::Result<()> {
    if let Some(count) = count {
        m.write(command + CONSUMED_OFF, &count.to_le_bytes())?;
    }
    fence(Ordering::Release);
    m.write(command + STATUS_OFF, &status.to_le_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Ram(Vec<u8>);
    impl Default for Ram {
        fn default() -> Self {Self(vec![0; 0x40000])}
    }
    impl GuestMemory for Ram {
        fn contains(&self, addr: u64, len: usize) -> bool {
            addr.checked_add(len as u64).is_some_and(|end| end <= self.0.len() as u64)
        }
        fn read(&self, addr: u64, out: &mut [u8]) -> io::Result<()> {
            if !self.contains(addr, out.len()) {return Err(invalid("fixture out of RAM"));}
            let a = addr as usize;
            out.copy_from_slice(&self.0[a..a + out.len()]);
            Ok(())
        }
        fn write(&mut self, addr: u64, bytes: &[u8]) -> io::Result<()> {
            if !self.contains(addr, bytes.len()) {return Err(invalid("fixture out of RAM"));}
            let a = addr as usize;
            self.0[a..a + bytes.len()].copy_from_slice(bytes);
            Ok(())
        }
    }

    const OPEN: u64 = 0x1000;
    const SIGNAL: u64 = 0x1010;
    const COMMAND: u64 = 0x2000;
    const COMMAND_2: u64 = 0x3000;

    fn wr(d: &mut Device, r: &mut Ram, reg: usize, value: u32) {
        d.access(r, reg, true, &mut value.to_le_bytes()).unwrap();
    }
    fn rd(d: &mut Device, r: &mut Ram, reg: usize) -> u32 {
        let mut data = [0; 4];
        d.access(r, reg, false, &mut data).unwrap();
        u32::from_le_bytes(data)
    }
    fn put(r: &mut Ram, addr: u64, value: u32) { r.write(addr, &value.to_le_bytes()).unwrap(); }
    fn get(r: &Ram, addr: u64) -> u32 { u32::from_le_bytes(read(r, addr).unwrap()) }
    fn hooked(signal_count: u32) -> (Device, Ram) {
        let (mut d, mut r) = (Device::default(), Ram::default());
        wr(&mut d, &mut r, REG_VERSION, 4);
        wr(&mut d, &mut r, REG_SIGNAL_HI, 0);
        wr(&mut d, &mut r, REG_SIGNAL_LO, SIGNAL as u32);
        wr(&mut d, &mut r, REG_SIGNAL_COUNT, signal_count);
        wr(&mut d, &mut r, REG_OPEN_HI, 0);
        wr(&mut d, &mut r, REG_OPEN_LO, OPEN as u32);
        (d, r)
    }
    fn cmd(d: &mut Device, r: &mut Ram, id: u32, at: u64, code: u32) -> i32 {
        put(r, at, code);
        put(r, at + 4, id);
        put(r, at + 8, u32::MAX); // driver's initial INVAL
        wr(d, r, 0, id);
        get(r, at + 8) as i32
    }
    fn open(d: &mut Device, r: &mut Ram, id: u32, at: u64) -> ChannelKey {
        r.write(OPEN, &at.to_le_bytes()).unwrap();
        put(r, OPEN + 8, 336);
        assert_eq!(cmd(d, r, id, at, 1), 0);
        d.channels().find(|key| key.guest_id() == id).unwrap()
    }
    fn sg(r: &mut Ram, command: u64, buffers: &[(u64, u32)]) {
        put(r, command + 16, buffers.len() as u32);
        put(r, command + 20, 0xbeef); // prior state must be replaced on any RW
        for (i, (addr, len)) in buffers.iter().enumerate() {
            r.write(command + 24 + 8 * i as u64, &addr.to_le_bytes()).unwrap();
            put(r, command + 2712 + 4 * i as u64, *len);
        }
    }

    #[test]
    fn exact_v2_negotiation_and_mmio_width() {
        let (mut d, mut r) = (Device::default(), Ram::default());
        assert_eq!(rd(&mut d, &mut r, 0x24), 0);
        wr(&mut d, &mut r, 0x24, 3);
        assert_eq!(rd(&mut d, &mut r, 0x24), 0);
        wr(&mut d, &mut r, 0x24, 4);
        assert_eq!(rd(&mut d, &mut r, 0x24), 2);
        assert_eq!(rd(&mut d, &mut r, 0x30), 0);
        assert!(d.access(&mut r, 0x24, false, &mut [0]).is_err());
        assert!(d.access(&mut r, 0x25, false, &mut [0; 4]).is_err());
        assert!(d.access(&mut r, 0x1000, false, &mut [0; 4]).is_err());
    }

    #[test]
    fn write_only_service_refuses_reads_and_preserves_exact_scatter_write(){
        let (mut d,mut r)=hooked(64);
        let key=open(&mut d,&mut r,0,COMMAND);
        d.set_write_only(key).unwrap();
        assert_eq!(cmd(&mut d,&mut r,0,COMMAND,CMD_POLL),POLL_OUT);
        assert!(d.enqueue_guest_output(key,b"no").is_err());
        r.write(0x4000,&[0x11,0x22]).unwrap();
        r.write(0x5000,&[0x33,0x44]).unwrap();
        sg(&mut r,COMMAND,&[(0x4000,2),(0x5000,2)]);
        assert_eq!(cmd(&mut d,&mut r,0,COMMAND,CMD_WRITE),4);
        let mut bytes=[0u8;4];assert_eq!(d.take_guest_input(key,&mut bytes).unwrap(),4);
        assert_eq!(bytes,[0x11,0x22,0x33,0x44]);
        sg(&mut r,COMMAND,&[(0x6000,4)]);
        assert_eq!(cmd(&mut d,&mut r,0,COMMAND,CMD_READ),ERR_IO);
        assert_eq!(get(&r,COMMAND+20),0);
        assert_eq!(cmd(&mut d,&mut r,0,COMMAND,CMD_WAKE_READ),ERR_IO);
        assert_eq!(read::<4>(&r,0x6000).unwrap(),[0;4]);
        assert_eq!(cmd(&mut d,&mut r,0,COMMAND,CMD_CLOSE),0);
        assert!(d.progress(key).is_none());
    }

    #[test]
    fn scatter_write_and_partial_read_do_not_invent_a_service() {
        let (mut d, mut r) = hooked(64);
        let key = open(&mut d, &mut r, 0, COMMAND);
        assert_eq!(cmd(&mut d, &mut r, 0, COMMAND, 3), POLL_OUT);
        r.write(0x4003, b"graph").unwrap();
        r.write(0x5000, b"ics").unwrap();
        sg(&mut r, COMMAND, &[(0x4003, 5), (0x5000, 3)]);
        assert_eq!(cmd(&mut d, &mut r, 0, COMMAND, 4), 8);
        assert_eq!(get(&r, COMMAND + 20), 8);
        let mut received = [0; 16];
        assert_eq!(d.take_guest_input(key, &mut received).unwrap(), 8);
        assert_eq!(&received[..8], b"graphics");
        sg(&mut r, COMMAND, &[(0x6000, 4), (0x8000, 5)]);
        assert_eq!(cmd(&mut d, &mut r, 0, COMMAND, 6), ERR_AGAIN);
        assert_eq!(get(&r, COMMAND + 20), 0);
        assert_eq!(read::<4>(&r, 0x6000).unwrap(), [0; 4]);
        d.enqueue_guest_output(key, b"actual").unwrap();
        assert_eq!(cmd(&mut d, &mut r, 0, COMMAND, 3), POLL_OUT | POLL_IN);
        assert_eq!(cmd(&mut d, &mut r, 0, COMMAND, 6), 6);
        assert_eq!(get(&r, COMMAND + 20), 6);
        assert_eq!(&read::<4>(&r, 0x6000).unwrap(), b"actu");
        assert_eq!(&read::<4>(&r, 0x8000).unwrap(), b"al\0\0");
        assert_eq!(cmd(&mut d, &mut r, 0, COMMAND, 6), ERR_AGAIN);
    }

    #[test]
    fn wakes_follow_real_capacity_and_irq_ack_batches() {
        let (mut d, mut r) = hooked(1);
        let left = open(&mut d, &mut r, 0, COMMAND);
        let right = open(&mut d, &mut r, 1, COMMAND_2);
        sg(&mut r, COMMAND, &[(0x4000, 1)]);
        assert_eq!(cmd(&mut d, &mut r, 0, COMMAND, 6), ERR_AGAIN);
        assert_eq!(d.progress(left), Some(Progress::default()));
        assert_eq!(cmd(&mut d, &mut r, 0, COMMAND, 7), 0);
        assert!(d.progress(left).unwrap().waited_after_empty_read);
        assert_eq!(cmd(&mut d, &mut r, 1, COMMAND_2, 7), 0);
        assert!(!d.irq_asserted());
        d.enqueue_guest_output(left, b"A").unwrap();
        d.host_close(right).unwrap();
        assert!(d.irq_asserted());
        assert_eq!(rd(&mut d, &mut r, 0x30), 1);
        assert_eq!(get(&r, SIGNAL), 0);
        assert_eq!(get(&r, SIGNAL + 4), WAKE_READ);
        assert_eq!(d.progress(left).unwrap().read_wake_signals, 1);
        assert_eq!(cmd(&mut d, &mut r, 0, COMMAND, 6), 1);
        assert_eq!(d.progress(left).unwrap().bytes_read, 1);
        assert_eq!(read::<1>(&r, 0x4000).unwrap(), *b"A");
        assert!(d.irq_asserted());
        assert_eq!(rd(&mut d, &mut r, 0x30), 1);
        assert_eq!(get(&r, SIGNAL), 1);
        assert_eq!(get(&r, SIGNAL + 4), WAKE_CLOSED);
        assert!(!d.irq_asserted());
        assert_eq!(cmd(&mut d, &mut r, 1, COMMAND_2, 3), POLL_HUP);
        sg(&mut r, COMMAND, &[(0x8000, (MAX_STAGED_PER_DIRECTION + 16) as u32)]);
        assert_eq!(cmd(&mut d, &mut r, 0, COMMAND, 4), MAX_STAGED_PER_DIRECTION as i32);
        assert_eq!(cmd(&mut d, &mut r, 0, COMMAND, 4), ERR_AGAIN);
        assert_eq!(cmd(&mut d, &mut r, 0, COMMAND, 5), 0);
        assert!(!d.irq_asserted());
        assert_eq!(d.take_guest_input(left, &mut [0]).unwrap(), 1);
        assert!(d.irq_asserted());
        assert_eq!(rd(&mut d, &mut r, 0x30), 1);
        assert_eq!(get(&r, SIGNAL + 4), WAKE_WRITE);
        assert!(!d.irq_asserted());
    }

    #[test]
    fn stale_keys_cannot_touch_reopened_ids_and_replies_are_atomic() {
        let (mut d, mut r) = hooked(64);
        let first = open(&mut d, &mut r, 0, COMMAND);
        assert_eq!(cmd(&mut d, &mut r, 0, COMMAND, 2), 0);
        let later = open(&mut d, &mut r, 0, COMMAND_2);
        assert_ne!(first, later);
        assert_eq!(d.enqueue_guest_output(first, b"stale").unwrap_err().kind(), io::ErrorKind::NotConnected);
        let oversized = vec![1; MAX_STAGED_PER_DIRECTION + 1];
        assert_eq!(d.enqueue_guest_output(later, &oversized).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(cmd(&mut d, &mut r, 0, COMMAND_2, 3), POLL_OUT);
        assert_eq!(d.channels().count(), 1);
    }

    #[test]
    fn rejects_high_addresses_aliases_and_bad_scatter_without_partial_output() {
        let (mut d, mut r) = hooked(64);
        let key = open(&mut d, &mut r, 0, COMMAND);
        let _other = open(&mut d, &mut r, 1, COMMAND_2);
        d.enqueue_guest_output(key, b"two parts").unwrap();
        let invalid = [
            (COMMAND_2, 4), // another channel's command page
            (SIGNAL, 4), // IRQ records
            (OPEN + 700, 4), // another location in device control page
            (0x7003, 4), // overlapping the previous payload
            (r.0.len() as u64 + 1, 4),
            (u64::MAX - 3, 8),
            (0x8000, 0),
        ];
        for buffer in invalid {
            sg(&mut r, COMMAND, &[(0x7000, 4), buffer]);
            assert_eq!(cmd(&mut d, &mut r, 0, COMMAND, 6), ERR_INVAL);
            assert_eq!(get(&r, COMMAND + 20), 0);
            assert_eq!(get(&r, 0x7000), 0);
        }
        put(&mut r, COMMAND + 16, 337);
        assert_eq!(cmd(&mut d, &mut r, 0, COMMAND, 6), ERR_INVAL);
        sg(&mut r, COMMAND, &[(0x7000, 4), (0x8000, 5)]);
        assert_eq!(cmd(&mut d, &mut r, 0, COMMAND, 6), 9);
        assert_eq!(&read::<4>(&r, 0x7000).unwrap(), b"two ");
        assert_eq!(&read::<5>(&r, 0x8000).unwrap(), b"parts");
    }

    #[test]
    fn invalid_open_buffer_never_creates_a_channel_or_writes_foreign_ram() {
        let (mut d, mut r) = hooked(64);
        r.write(OPEN, &COMMAND.to_le_bytes()).unwrap();
        put(&mut r, OPEN + 8, 337);
        assert_eq!(cmd(&mut d, &mut r, 0, COMMAND, 1), ERR_INVAL);
        assert_eq!(d.channels().count(), 0);
        wr(&mut d, &mut r, REG_SIGNAL_LO, OPEN as u32);
        put(&mut r, OPEN + 8, 336);
        assert_eq!(cmd(&mut d, &mut r, 0, COMMAND, 1), ERR_INVAL);
        assert_eq!(d.channels().count(), 0);
        assert_eq!(get(&r, OPEN + 8), 336);
    }
}
