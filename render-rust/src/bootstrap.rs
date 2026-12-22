//! A bounded subset of the stock Gfxstream Goldfish protocol, not a renderer.
//!
//! This implements real process-registration leases and the extension query
//! for this backend's genuinely empty capability set. All EGL, GLES, renderer
//! version and configuration requests are refused with no wire reply.
//!
//! The caller MUST assign both pipes of a process the same trusted owner and
//! give separate principals different owners. Raw Goldfish channel IDs and
//! guest-claimed PUIDs do not authenticate host/guest processes. These leases
//! neither convey OS credentials nor authorize any operation outside the session.
//! This module opens no VM, file, graphics API or socket.
//!
//! Wire references:
//! https://android.googlesource.com/platform/hardware/google/gfxstream/+/refs/heads/android17-qpr2-release/guest/OpenglSystemCommon/QemuPipeStream.cpp
//! https://github.com/google/gfxstream/blob/main/host/render_control.cpp
//! https://github.com/google/gfxstream/blob/main/host/renderControl_dec/renderControl_dec.cpp

use crate::wire::{self, Entry, Event, Ingress, Request};
use std::{collections::BTreeMap, fmt, sync::atomic::{AtomicU64, Ordering}};

pub const MAX_OWNERS: usize = 64;
pub const MAX_PIPES: usize = 128;
pub const MAX_EVENTS_PER_PIPE: usize = 256;
pub const MAX_OUTPUT_PER_FEED: usize = 128 * 1024;
const MAX_TOTAL_OUTPUT_PER_PIPE: usize = 4 * 1024 * 1024;
const EXTENSION_NUL_BYTES: i32 = 1;

// Unique *identifiers*, not secrets or authentication tokens. The typed owner
// assigned through trusted host code, not an incoming numeric PUID, grants scope.
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct OwnerId(u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct PipeId(u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Fault {
    Wire(wire::Fault),
    Unsupported,
    OwnerRequired,
    InvalidPuid,
    DuplicateProcess,
    Limit,
    NoPipe,
    NoOwner,
}
impl Fault {
    pub fn code(self) -> &'static str {
        match self {
            Self::Wire(_) => "WIRE",
            Self::Unsupported => "UNSUPPORTED",
            Self::OwnerRequired => "OWNER_REQUIRED",
            Self::InvalidPuid => "INVALID_PUID",
            Self::DuplicateProcess => "DUPLICATE_PROCESS",
            Self::Limit => "LIMIT",
            Self::NoPipe => "NO_PIPE",
            Self::NoOwner => "NO_OWNER",
        }
    }
}
impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}
impl std::error::Error for Fault {}

fn next_id() -> Result<u64, Fault> {
    let mut current=NEXT_ID.load(Ordering::Relaxed);
    loop {
        let next=current.checked_add(1).filter(|&n|n!=u64::MAX).ok_or(Fault::Limit)?;
        match NEXT_ID.compare_exchange_weak(current,next,Ordering::Relaxed,Ordering::Relaxed) {
            Ok(n)=>return Ok(n),
            Err(actual)=>current=actual,
        }
    }
}

#[derive(Default)]
struct Owner {
    processes: BTreeMap<u64, PipeId>,
}

struct Pipe {
    owner: OwnerId,
    ingress: Ingress,
    bound: Option<u64>,
    events: usize,
    output_bytes: usize,
}

#[derive(Default)]
pub struct Session {
    owners: BTreeMap<OwnerId, Owner>,
    pipes: BTreeMap<PipeId, Pipe>,
}
impl Session {
    pub fn new() -> Self { Self::default() }

    /// Defines a host-owned grouping before any untrusted graphics bytes arrive.
    pub fn create_owner(&mut self) -> Result<OwnerId, Fault> {
        if self.owners.len() >= MAX_OWNERS {
            return Err(Fault::Limit);
        }
        let id = OwnerId(next_id()?);
        self.owners.insert(id, Owner::default());
        Ok(id)
    }

    /// Opens an unselected pipe for the specified owner. Only the two fixed
    /// NUL-terminated services recognized by wire::Ingress can select a role.
    pub fn open_pipe(&mut self, owner: OwnerId) -> Result<PipeId, Fault> {
        if !self.owners.contains_key(&owner) {return Err(Fault::NoOwner);}
        if self.pipes.len() >= MAX_PIPES {return Err(Fault::Limit);}
        let id = PipeId(next_id()?);
        self.pipes.insert(id, Pipe {
            owner, ingress: Ingress::new(Entry::VirtioGpuPipe),
            bound: None, events: 0, output_bytes: 0,
        });
        Ok(id)
    }

    pub fn bound_puid(&self, pipe: PipeId) -> Option<u64> {
        self.pipes.get(&pipe)?.bound
    }

    /// Close a pipe. If it owns a registration lease, revoke the lease and
    /// clear existing same-owner bindings. A later handshake gets a fresh PUID.
    pub fn close_pipe(&mut self, id: PipeId) -> bool {
        let Some(pipe) = self.pipes.remove(&id) else {return false;};
        self.revoke_if_registration_pipe(id, pipe.owner);
        true
    }

    pub fn close_owner(&mut self, owner: OwnerId) -> bool {
        if self.owners.remove(&owner).is_none() {return false;}
        self.pipes.retain(|_, pipe| pipe.owner != owner);
        true
    }

    fn revoke_if_registration_pipe(&mut self, id: PipeId, owner_id: OwnerId) {
        if let Some(owner) = self.owners.get_mut(&owner_id) {
            let matching=owner.processes.iter().find_map(|(&puid,&pipe)|(pipe==id).then_some(puid));
            if let Some(puid)=matching {
                owner.processes.remove(&puid);
                for pipe in self.pipes.values_mut().filter(|pipe| pipe.owner==owner_id && pipe.bound==Some(puid)) {
                    pipe.bound=None;
                }
            }
        }
    }

    /// Consume transport bytes and return actual ordered wire replies, if any.
    /// The result has no envelopes, and each query's reply layout matches
    /// the authenticated guest encoder's reads. An invalid/unsupported frame
    /// discards all replies for this feed and closes this one pipe; callers
    /// must close their matching transport as well, never invent an EGL result.
    pub fn feed(&mut self, id: PipeId, bytes: &[u8]) -> Result<Vec<u8>, Fault> {
        let mut pipe = self.pipes.remove(&id).ok_or(Fault::NoPipe)?;
        let result = self.process(id, &mut pipe, bytes);
        if result.is_ok() {
            self.pipes.insert(id, pipe);
        } else {
            self.revoke_if_registration_pipe(id, pipe.owner);
        }
        result
    }

    fn process(&mut self, id: PipeId, pipe: &mut Pipe, bytes: &[u8]) -> Result<Vec<u8>, Fault> {
        let remaining = MAX_EVENTS_PER_PIPE - pipe.events;
        let mut events = Vec::new();
        let mut excess = false;
        // Decode the entire feed before allocating PUIDs or output. Any extra
        // process bytes coalesced with a confirmation are rejected atomically.
        pipe.ingress.push(bytes, |event| {
            if events.len() < remaining {events.push(event);}
            else {excess = true;}
        }).map_err(Fault::Wire)?;
        if excess {return Err(Fault::Limit);}

        let owner = self.owners.get_mut(&pipe.owner).ok_or(Fault::NoOwner)?;
        let mut reply = Vec::new();
        let mut registration = None;
        let total_events = events.len();
        for event in events {
            match event {
                Event::ProcessRegistrationRequested => {
                    if owner.processes.values().any(|existing| *existing==id) {return Err(Fault::DuplicateProcess);}
                    // The decoder guarantees this isolated terminal process
                    // handshake cannot be batched with renderer requests.
                    let puid = next_id()?;
                    reply.extend_from_slice(&puid.to_le_bytes());
                    registration = Some(puid);
                }
                Event::RenderRequest(Request::HostExtensions {capacity}) => {
                    let capacity = capacity as usize;
                    let out_len = reply.len().checked_add(capacity + 4)
                        .filter(|&n| n <= MAX_OUTPUT_PER_FEED && n <= MAX_TOTAL_OUTPUT_PER_PIPE - pipe.output_bytes)
                        .ok_or(Fault::Limit)?;
                    if capacity == 0 {
                        reply.extend_from_slice(&(-EXTENSION_NUL_BYTES).to_le_bytes());
                    } else {
                        // The actual backend capability list is empty. Emit
                        // exactly the requested output slot size, zeroed, and
                        // a signed LE result including the one NUL byte.
                        reply.resize(out_len - 4, 0);
                        reply.extend_from_slice(&EXTENSION_NUL_BYTES.to_le_bytes());
                    }
                }
                Event::RenderRequest(Request::SetProcessId {guest_claimed_puid}) => {
                    if owner.processes.is_empty() {return Err(Fault::OwnerRequired);}
                    if !owner.processes.contains_key(&guest_claimed_puid)
                        || pipe.bound.is_some_and(|puid|puid!=guest_claimed_puid)
                    {
                        return Err(Fault::InvalidPuid);
                    }
                    pipe.bound = Some(guest_claimed_puid);
                    // rcSetPuid is void: no traffic is returned.
                }
                Event::RenderRequest(_) => return Err(Fault::Unsupported),
            }
        }
        if let Some(puid) = registration {owner.processes.insert(puid,id);}
        pipe.events += total_events;
        pipe.output_bytes += reply.len();
        Ok(reply)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROCESS: &[u8] = b"pipe:GLProcessPipe\0\x64\0\0\0";
    const RENDER: &[u8] = b"pipe:opengles\0\0\0\0\0";
    const VERSION: &[u8] = &[0x10,0x27,0,0,8,0,0,0];

    fn ext(cap:u32)->Vec<u8> {
        [&[0x55,0x27,0,0,16,0,0,0][..],&cap.to_le_bytes(),&cap.to_le_bytes()].concat()
    }
    fn set(puid:u64)->Vec<u8> {
        [&[0x31,0x27,0,0,16,0,0,0][..],&puid.to_le_bytes()].concat()
    }
    fn baseline(s:&mut Session)->(OwnerId,PipeId,u64) {
        let owner=s.create_owner().unwrap();
        let process=s.open_pipe(owner).unwrap();
        let puid=u64::from_le_bytes(s.feed(process,PROCESS).unwrap().try_into().unwrap());
        assert_ne!(puid,0);
        assert_ne!(puid,u64::MAX);
        (owner,process,puid)
    }

    #[test]
    fn multiple_stock_sized_empty_extension_roundtrips_have_real_wire_layout() {
        let mut s=Session::default();
        let (owner,_,puid)=baseline(&mut s);
        let pipe=s.open_pipe(owner).unwrap();
        for &b in RENDER {assert!(s.feed(pipe,&[b]).unwrap().is_empty());}
        assert_eq!(s.feed(pipe,&ext(0)).unwrap(),[255;4]);
        assert_eq!(s.feed(pipe,&ext(1)).unwrap(),[0,1,0,0,0]);
        for _ in 0..64 {
            let answer=s.feed(pipe,&ext(1024)).unwrap();
            assert_eq!(answer.len(),1028);
            assert_eq!(&answer[..1024],&[0;1024]);
            assert_eq!(&answer[1024..],&[1,0,0,0]);
        }
        assert!(s.feed(pipe,&set(puid)).unwrap().is_empty());
        assert_eq!(s.bound_puid(pipe),Some(puid));
        assert_eq!(s.feed(pipe,VERSION),Err(Fault::Unsupported));
        assert_eq!(s.feed(pipe,&ext(1)),Err(Fault::NoPipe));
    }

    #[test]
    fn cross_owner_and_cross_registry_are_isolated_and_close_revokes_bindings() {
        let mut s=Session::default();
        let (a,pa,ida)=baseline(&mut s);
        let (b,_,idb)=baseline(&mut s);
        assert_ne!(ida,idb);
        let pipe=s.open_pipe(a).unwrap();
        s.feed(pipe,RENDER).unwrap();
        assert_eq!(s.feed(pipe,&set(idb)),Err(Fault::InvalidPuid));
        let pipe=s.open_pipe(a).unwrap();
        s.feed(pipe,RENDER).unwrap();
        assert_eq!(s.feed(pipe,&set(ida)).unwrap(),[]);
        assert!(s.close_pipe(pa));
        assert_eq!(s.bound_puid(pipe),None);
        assert_eq!(s.feed(pipe,&set(ida)),Err(Fault::OwnerRequired));
        let mut other=Session::new();
        let (c,_,_)=baseline(&mut other);
        assert_eq!(other.open_pipe(a),Err(Fault::NoOwner));
        assert_eq!(s.open_pipe(c),Err(Fault::NoOwner));
        assert!(s.close_owner(b));
    }

    #[test]
    fn process_confirmation_with_extra_bytes_does_not_allocate_a_live_registration() {
        let mut s=Session::new();
        let owner=s.create_owner().unwrap();
        let pipe=s.open_pipe(owner).unwrap();
        let bad=[PROCESS,b"x"].concat();
        assert_eq!(s.feed(pipe,&bad),Err(Fault::Wire(wire::Fault::ExtraProcessInput)));
        let fresh=s.open_pipe(owner).unwrap();
        assert_eq!(s.feed(fresh,PROCESS).unwrap().len(),8);
        assert_eq!(s.feed(fresh,PROCESS),Err(Fault::Wire(wire::Fault::ExtraProcessInput)));
        let later=s.open_pipe(owner).unwrap();
        assert_eq!(s.feed(later,PROCESS).unwrap().len(),8);
        assert!(s.close_pipe(later));
    }

    #[test]
    fn static_capability_query_needs_no_binding_and_revoke_targets_only_one_lease() {
        let mut s=Session::new();
        let owner=s.create_owner().unwrap();
        let first=s.open_pipe(owner).unwrap();
        s.feed(first,RENDER).unwrap();
        assert_eq!(s.feed(first,&ext(1)).unwrap(),[0,1,0,0,0]);
        assert_eq!(s.bound_puid(first),None);

        let lease_a=s.open_pipe(owner).unwrap();
        let lease_b=s.open_pipe(owner).unwrap();
        let a=u64::from_le_bytes(s.feed(lease_a,PROCESS).unwrap().try_into().unwrap());
        let b=u64::from_le_bytes(s.feed(lease_b,PROCESS).unwrap().try_into().unwrap());
        assert_ne!(a,b);
        s.feed(first,&set(a)).unwrap();
        let second=s.open_pipe(owner).unwrap();
        s.feed(second,RENDER).unwrap();
        s.feed(second,&set(b)).unwrap();
        assert_eq!(s.bound_puid(first),Some(a));
        assert_eq!(s.bound_puid(second),Some(b));
        assert!(s.close_pipe(lease_a));
        assert_eq!(s.bound_puid(first),None);
        assert_eq!(s.bound_puid(second),Some(b));
        assert_eq!(s.feed(first,&set(a)),Err(Fault::InvalidPuid));

        let lease_c=s.open_pipe(owner).unwrap();
        let c=u64::from_le_bytes(s.feed(lease_c,PROCESS).unwrap().try_into().unwrap());
        assert_ne!(b,c);
        assert_eq!(s.feed(second,&set(c)),Err(Fault::InvalidPuid));
    }

    #[test]
    fn malformed_or_unsupported_batch_never_returns_partial_reply() {
        let mut s=Session::new();
        let (owner,_,_)=baseline(&mut s);
        let pipe=s.open_pipe(owner).unwrap();
        s.feed(pipe,RENDER).unwrap();
        let unsupported=[ext(1),VERSION.to_vec()].concat();
        assert_eq!(s.feed(pipe,&unsupported),Err(Fault::Unsupported));
        assert_eq!(s.feed(pipe,&ext(1)),Err(Fault::NoPipe));

        let pipe=s.open_pipe(owner).unwrap();
        s.feed(pipe,RENDER).unwrap();
        let limit=[ext(65536),ext(65536)].concat();
        assert_eq!(s.feed(pipe,&limit),Err(Fault::Limit));
        assert_eq!(s.feed(pipe,&ext(1)),Err(Fault::NoPipe));
    }
}
