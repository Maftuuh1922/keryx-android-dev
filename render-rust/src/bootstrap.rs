//! A bounded subset of the stock Gfxstream Goldfish protocol, not a renderer.
//!
//! This implements real process-registration leases and the extension query
//! for this backend's genuinely empty capability set. The default refuses
//! version, EGL and configuration requests. An explicit diagnostics mode
//! reports the control ABI, but returns unavailable for EGL version and strings.
//! Host-EGL diagnostics additionally requires actual pbuffer rendering from a
//! system driver before probing display version, strings and constrained configs.
//! This does not implement guest context creation or guest GLES rendering.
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

/// The implemented RenderControl protocol ABI, not an EGL/GLES version.
pub const CONTROL_ABI_VERSION: i32 = 1;
pub use crate::color_registry::ColorBufferProgress;

/// Immutable per-VM primary scanout geometry, supplied by the device owner.
/// Physical density is configured for the virtual panel, never read from host EDID.
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub struct DisplayProfile { width:u32,height:u32,xdpi:u32,ydpi:u32 }
impl DisplayProfile {
    pub fn new(width:u32,height:u32,xdpi:u32,ydpi:u32)->std::io::Result<Self>{
        if !crate::color_registry::surface_size(width,height)||!(1..=4096).contains(&xdpi)||!(1..=4096).contains(&ydpi){
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput,"invalid virtual primary panel geometry"));
        }
        Ok(Self{width,height,xdpi,ydpi})
    }
    pub fn dimensions(self)->(u32,u32){(self.width,self.height)}
    pub fn density(self)->(u32,u32){(self.xdpi,self.ydpi)}
    /// QPR2 renderControl_types.h enum. No measured/nominal frame rate or
    /// swap interval is reported until our backend has an actual timing model.
    pub fn framebuffer_param(self,selector:i32)->i32{
        match selector{1=>self.width as i32,2=>self.height as i32,3=>self.xdpi as i32,4=>self.ydpi as i32,_=>-1}
    }
}
/// A host-owned single virtual display. Creation and pose are device state,
/// not a rendered image. The panel survives individual guest process exits.
#[derive(Clone,Copy,Debug,Default,Eq,PartialEq)]
pub struct PrimaryDisplayProgress{
    pub created:bool,pub posed:bool,pub create_requests:u32,pub created_replies:u32,pub pose_requests:u32,pub pose_replies:u32,
}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
struct PrimaryPose{ x:i32,y:i32,width:u32,height:u32,dpi:u32 }
#[derive(Default)]
struct PrimaryDisplay{progress:PrimaryDisplayProgress,pose:Option<PrimaryPose>}
impl PrimaryDisplay{
    fn request(&mut self,profile:DisplayProfile,op:u32,body:&[u8])->Result<i32,Fault>{
        let word=|i:usize|u32::from_le_bytes(body[i*4..i*4+4].try_into().unwrap());
        let p=&mut self.progress;
        match(op,body.len()){
            (10062,4)=>{
                p.create_requests=p.create_requests.saturating_add(1);
                if word(0)!=0{return Ok(-1);}
                // Only the configured primary id=0 exists; HWC may call
                // create again after a service restart. Never allocate a second display.
                p.created=true;p.created_replies=p.created_replies.saturating_add(1);Ok(0)
            }
            (10063,24)=>{
                p.pose_requests=p.pose_requests.saturating_add(1);
                let pose=PrimaryPose{x:word(1)as i32,y:word(2)as i32,width:word(3),height:word(4),dpi:word(5)};
                if !p.created||word(0)!=0||pose.x!= -1||pose.y!= -1||(pose.width,pose.height)!=profile.dimensions()||pose.dpi!=profile.density().0{return Ok(-1);}
                self.pose=Some(pose);p.posed=true;p.pose_replies=p.pose_replies.saturating_add(1);Ok(0)
            }
            _=>Err(Fault::RendererOpcode{opcode:op})
        }
    }
}
/// Valid stock wire status when no real EGL display is available.
pub const EGL_UNAVAILABLE: i32 = 0;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum BootstrapMode {
    #[default]
    RegistrationOnly,
    ControlDiagnostics,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ControlProgress {
    pub control_version_replies: u32,
    pub egl_version_unavailable_replies: u32,
    pub egl_string_unavailable_replies: u32,
}
use std::{collections::BTreeMap, fmt, sync::atomic::{AtomicU64, Ordering}};

pub const MAX_OWNERS: usize = 64;
pub const MAX_PIPES: usize = 128;
pub const MAX_EVENTS_PER_PIPE: usize = 256;
pub const MAX_OUTPUT_PER_FEED: usize = 128 * 1024;
const MAX_TOTAL_OUTPUT_PER_PIPE: usize = 4 * 1024 * 1024;
const MAX_PENDING_GEOMETRY:usize=8*1024*1024;
const MAX_DIAGNOSTIC_BODY:usize=16*1024;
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
    RendererOpcode{opcode:u32},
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
            Self::RendererOpcode{..}=>"RENDERER_OPCODE",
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
        if let Self::RendererOpcode{opcode}=self{return write!(f,"RENDERER_OPCODE {opcode}");}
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

/// Bounded scalar evidence; no guest byte arrays, pointers or shader text.
/// Flags: explicit SURFACE/RENDERABLE, true RECORDABLE/FB_TARGET, explicit
/// CONFIG_ID, unknown key, present RECORDABLE/FB_TARGET in bits 0 through 7.
#[derive(Debug,Clone,Copy,Default,PartialEq,Eq)]
pub struct SelectionDiagnostics{
    pub attempts:u32,pub with_output:u32,pub count_only:u32,
    pub matches:u32,pub no_matches:u32,pub errors:u32,
    pub pairs:u32,pub surface_mask:u32,pub api_mask:u32,pub flags:u32,pub result:i32,
}
impl SelectionDiagnostics{
    fn observe(&mut self,attrs:&[u32],out_bytes:u32,result:i32){
        self.attempts+=1;
        if out_bytes==0 {self.count_only+=1;} else {self.with_output+=1;}
        match result.cmp(&0){std::cmp::Ordering::Greater=>self.matches+=1,
            std::cmp::Ordering::Equal=>self.no_matches+=1,std::cmp::Ordering::Less=>self.errors+=1}
        self.result=result;self.pairs=(attrs.len()/2) as u32;self.surface_mask=0;self.api_mask=1;self.flags=0;
        for a in attrs.chunks_exact(2){
            match a[0]{
                0x3033=>{self.surface_mask=a[1];self.flags|=1;},
                0x3040=>{self.api_mask=a[1];self.flags|=2;},
                0x3142=>{self.flags|=64;if a[1]==1{self.flags|=4;}},
                0x3147=>{self.flags|=128;if a[1]==1{self.flags|=8;}},
                0x3028=>self.flags|=16,
                id if !crate::host_egl::ATTRIBUTES.contains(&(id as i32))=>self.flags|=32,
                _=>{},
            }
        }
    }
}
#[derive(Debug,Clone,Copy,Default,PartialEq,Eq)]
pub struct HostEglDiagnostics {
    pub selection:SelectionDiagnostics,pub es1_verified:bool,pub es1_egl_error:u32,
    pub last_egl_string_name:u32,pub last_egl_string_capacity:u32,pub last_egl_string_status:i32,
    pub display_create_replies:u32,pub display_pose_replies:u32,
    pub fb_param_replies:u32,pub fb_param_mask:u32,pub last_fb_param:i32,pub last_fb_value:i32,
    pub gl_texture_allocations:u32,pub gl_texture_upload_bytes:u32,pub gl_fbo_status_replies:u32,pub last_gl_fbo_status:u32,
    pub gl_pixel_read_replies:u32,pub gl_pixel_read_bytes:u32,
    pub gl_error_replies:u32,pub gl_nonzero_errors:u32,pub last_gl_error:u32,
    pub gl_integer_replies:u32,pub last_gl_integer_name:u32,pub last_gl_integer_size:u32,
    pub gl_string_replies:u32,pub last_gl_string_name:u32,pub last_gl_string_capacity:u32,pub last_gl_string_status:i32,
    pub driver_major:i32,pub driver_minor:i32,
    pub config_matches:u32,pub context_creates:u32,pub surface_creates:u32,pub make_currents:u32,
    pub current_context:u32,pub current_draw:u32,pub current_read:u32,
    pub egl_versions:u32,pub egl_strings:u32,pub config_counts:u32,pub config_tables:u32,pub config_choices:u32,
}
/// Payload-free bounded tail of fully accepted RenderControl/GLES commands.
/// A successful API call can have a failure status; these are transport facts,
/// not Android app/driver identity, positive results, or proof of a frame.
#[derive(Clone,Copy,Debug,Default,Eq,PartialEq)]
pub struct RenderPipeCheckpoint {
    pub accepted_commands:u32,pub recent_opcodes:[u32;4],pub recent_count:u8,
}
impl RenderPipeCheckpoint {
    fn accept(&mut self,opcode:u32){
        if usize::from(self.recent_count)==self.recent_opcodes.len(){self.recent_opcodes.rotate_left(1);}
        else{self.recent_count+=1;}
        self.recent_opcodes[usize::from(self.recent_count)-1]=opcode;
        self.accepted_commands=self.accepted_commands.saturating_add(1);
    }
}
struct Pipe {
    checkpoint:RenderPipeCheckpoint,
    host_progress:HostEglDiagnostics,
    owner: OwnerId,
    ingress: Ingress,
    bound: Option<u64>,
    events: usize,
    output_bytes: usize,
    diagnostics: ControlProgress,
    last_render_request: Option<Request>,
    last_render_opcode:Option<u32>,
}

/// Accepted real-driver calls for the fixed GLES raster state family.
/// Counts are not GL_NO_ERROR or rendered-frame evidence.
#[derive(Clone,Copy,Debug,Default,Eq,PartialEq)]
pub struct RasterStateProgress {pub depth_mask:u32,pub other_state:u32,pub boolean_queries:u32}
/// Driver-accepted geometry operations, not a rendered/presented frame.
#[derive(Clone,Copy,Debug,Default,Eq,PartialEq)]
pub struct GeometryProgress {
    pub gen_calls:u32,pub generated_names:u32,pub binds:u32,pub allocs:u32,pub subuploads:u32,
    pub upload_bytes:u64,pub attribs:u32,pub draws:u32,
}
/// Successfully dispatched fixed-arity query APIs, not a frame receipt.
#[derive(Clone,Copy,Debug,Default,Eq,PartialEq)]
pub struct StateQueryProgress {pub integer:u32,pub boolean:u32,pub float:u32}
/// Real driver outcomes for complete 2072 requests; coverage is not scanout.
#[derive(Clone,Copy,Debug,Default,Eq,PartialEq)]
pub struct CopyProgress {pub copies:u64,pub noops:u64,pub errors:u64,pub pixels:u64,pub known_pixels:u64}
#[derive(Default)]
pub struct Session {
    context:Option<crate::host_context::Host>,
    raster:RasterStateProgress,
    geometry:GeometryProgress,
    state_queries:StateQueryProgress,
    display:Option<DisplayProfile>,display_state:PrimaryDisplay,
    colors:Option<crate::color_registry::Registry>,
    last_refusal:Option<(PipeId,u32)>,
    last_refused_query:Option<(PipeId,u32,u32,u32)>,
    last_refused_checkpoint:Option<(PipeId,RenderPipeCheckpoint)>,
    host:Option<crate::host_egl::HostEgl>,
    mode: BootstrapMode,
    owners: BTreeMap<OwnerId, Owner>,
    pipes: BTreeMap<PipeId, Pipe>,
}
impl Session {
    pub fn new() -> Self { Self::default() }

    /// Opt in to verified, driver-backed host metadata. Never falls back to a
    /// fabricated success. No host display, C pointers or GL context persist.
    pub fn with_host_egl()->std::io::Result<Self>{
        let host=crate::host_egl::HostEgl::probe()?;
        Ok(Self{host:Some(host),mode:BootstrapMode::ControlDiagnostics,..Self::default()})
    }
    /// Experimental, non-conformant real context/pbuffer path. A Mesa display
    /// must back the same verified config ID. No Android Home/display claim.
    pub fn with_host_context()->std::io::Result<Self>{
        let mut host=crate::host_egl::HostEgl::probe()?;
        let context=crate::host_context::Host::new(host.config_id)?;
        host.enable_live_es2_row(context.es1);
        Ok(Self{host:Some(host),context:Some(context),mode:BootstrapMode::ControlDiagnostics,..Default::default()})
    }
    pub fn with_host_color_buffers()->std::io::Result<Self>{
        let mut s=Self::with_host_context()?;s.context.as_mut().unwrap().window_sizes=true;s.colors=Some(Default::default());Ok(s)
    }
    pub fn with_host_color_buffers_for_display(profile:DisplayProfile)->std::io::Result<Self>{
        let mut s=Self::with_host_color_buffers()?;s.context.as_mut().unwrap().panel=true;s.display=Some(profile);Ok(s)
    }
    pub fn raster_state_progress(&self)->RasterStateProgress{self.raster}
    pub fn geometry_progress(&self)->GeometryProgress{self.geometry}
    pub fn state_query_progress(&self)->StateQueryProgress{self.state_queries}
    pub fn copy_progress(&self)->CopyProgress{self.context.as_ref().map_or(CopyProgress::default(),|h|h.copy_progress)}
    pub fn primary_display_progress(&self)->Option<PrimaryDisplayProgress>{self.display.map(|_|self.display_state.progress)}
    pub fn color_buffer_live(&self,id:u32)->bool{self.colors.as_ref().is_some_and(|r|r.live(id))}
    pub fn color_buffer_progress(&self)->Option<ColorBufferProgress>{Some(self.colors.as_ref()?.progress)}
    pub fn bind_color_ref(&mut self,native_pipe:u32,color_handle:u32)->Result<(),Fault>{self.colors.as_mut().ok_or(Fault::Unsupported)?.bind(native_pipe,color_handle)}
    pub fn close_color_ref(&mut self,native_pipe:u32)->bool{
        let closed=self.colors.as_mut().is_some_and(|r|r.close(native_pipe));
        if closed{self.collect_color_images();}closed
    }
    fn collect_color_images(&mut self){
        if let (Some(h),Some(r))=(&mut self.context,&self.colors){h.retain_color_images(|id|r.live(id));}
    }
    pub fn host_context_es1(&self)->Option<bool>{Some(self.context.as_ref()?.es1)}
    pub fn host_context_renderer(&self)->Option<&str>{self.context.as_ref()?;Some(&self.host.as_ref()?.renderer)}
    pub fn host_context_es1_egl_error(&self)->Option<u32>{Some(self.context.as_ref()?.es1_egl_error)}
    /// Only the latest refusal is retained; no untrusted payload or PUID.
    pub fn last_refused_opcode(&self,id:PipeId)->Option<u32>{
        self.last_refusal.filter(|(pipe,_)|*pipe==id).map(|(_,op)|op)
    }
    /// Only the typed enum and byte span of the latest refused complete
    /// simple-query command. Do not expose guest handles or output buffers.
    pub fn last_refused_query(&self,id:PipeId)->Option<(u32,u32,u32)>{
        self.last_refused_query.filter(|(p,_,_,_)|*p==id).map(|(_,op,name,bytes)|(op,name,bytes))
    }
    pub fn pipe_checkpoint(&self,pipe:PipeId)->Option<RenderPipeCheckpoint>{Some(self.pipes.get(&pipe)?.checkpoint)}
    pub fn refused_pipe_checkpoint(&self,pipe:PipeId)->Option<RenderPipeCheckpoint>{
        self.last_refused_checkpoint.filter(|(p,_)|*p==pipe).map(|(_,pc)|pc)
    }
    pub fn host_egl_diagnostics(&self,pipe:PipeId)->Option<HostEglDiagnostics>{
        self.host.as_ref()?;
        Some(self.pipes.get(&pipe)?.host_progress)
    }

    pub fn with_mode(mode: BootstrapMode) -> Self {
        Self { mode, ..Self::default() }
    }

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
            owner, ingress: if self.colors.is_some(){Ingress::color_live(Entry::VirtioGpuPipe)}else if self.context.is_some(){Ingress::host_live(Entry::VirtioGpuPipe)}else if self.host.is_some(){Ingress::host_configs(Entry::VirtioGpuPipe)}else{Ingress::new(Entry::VirtioGpuPipe)},
            checkpoint:RenderPipeCheckpoint::default(),
            host_progress:self.host.as_ref().map(|h|HostEglDiagnostics{driver_major:h.major,driver_minor:h.minor,es1_verified:self.host_context_es1().unwrap_or(false),es1_egl_error:self.host_context_es1_egl_error().unwrap_or(0),..Default::default()}).unwrap_or_default(),
            bound: None, events: 0, output_bytes: 0,
            diagnostics:ControlProgress::default(), last_render_request:None,last_render_opcode:None,
        });
        Ok(id)
    }

    pub fn bound_puid(&self, pipe: PipeId) -> Option<u64> {
        self.pipes.get(&pipe)?.bound
    }

    /// Successful decoded control replies, not a transport-consumption receipt.
    pub fn diagnostics(&self,pipe:PipeId)->Option<ControlProgress> {
        self.pipes.get(&pipe).map(|p|p.diagnostics)
    }

    pub fn last_render_request(&self,pipe:PipeId)->Option<Request> {
        self.pipes.get(&pipe)?.last_render_request.clone()
    }

    /// Close a pipe. If it owns a registration lease, revoke the lease and
    /// clear existing same-owner bindings. A later handshake gets a fresh PUID.
    pub fn close_pipe(&mut self, id: PipeId) -> bool {
        let Some(pipe) = self.pipes.remove(&id) else {return false;};
        if let Some(h)=&mut self.context{h.close_pipe(id);}
        self.revoke_if_registration_pipe(id, pipe.owner);
        true
    }

    pub fn close_owner(&mut self, owner: OwnerId) -> bool {
        let Some(state)=self.owners.remove(&owner) else{return false;};
        if let Some(h)=&mut self.context {for &puid in state.processes.keys(){h.release(puid);}}
        if let Some(r)=&mut self.colors{for &puid in state.processes.keys(){r.release_creator(puid);}}
        self.pipes.retain(|_, pipe| pipe.owner != owner);
        self.collect_color_images();true
    }

    fn revoke_if_registration_pipe(&mut self, id: PipeId, owner_id: OwnerId) {
        if let Some(owner) = self.owners.get_mut(&owner_id) {
            let matching=owner.processes.iter().find_map(|(&puid,&pipe)|(pipe==id).then_some(puid));
            if let Some(puid)=matching {
                owner.processes.remove(&puid);
                if let Some(h)=&mut self.context{h.release(puid);}
                if let Some(r)=&mut self.colors{r.release_creator(puid);}
                for pipe in self.pipes.values_mut().filter(|pipe| pipe.owner==owner_id && pipe.bound==Some(puid)) {
                    pipe.bound=None;
                    pipe.host_progress.current_context=0;pipe.host_progress.current_draw=0;pipe.host_progress.current_read=0;
                }
            }
        }
        self.collect_color_images();
    }

    /// Consume transport bytes and return actual ordered wire replies, if any.
    /// The result has no envelopes, and each query's reply layout matches
    /// the authenticated guest encoder's reads. An invalid/unsupported frame
    /// discards all replies for this feed and closes this one pipe; callers
    /// must close their matching transport as well, never invent an EGL result.
    pub fn feed(&mut self, id: PipeId, bytes: &[u8]) -> Result<Vec<u8>, Fault> {
        let mut pipe = self.pipes.remove(&id).ok_or(Fault::NoPipe)?;
        let other=self.pipes.values().map(|p|p.ingress.large_pending_bytes()).sum::<usize>();
        pipe.ingress.limit_buffer_packet_bytes(MAX_PENDING_GEOMETRY.saturating_sub(other));
        let epoch=self.colors.as_ref().map(|r|r.collection_epoch);
        let result = self.process(id, &mut pipe, bytes);
        if result.is_ok() {
            self.pipes.insert(id, pipe);
        } else {
            self.last_refused_checkpoint=Some((id,pipe.checkpoint));
            self.last_refused_query=None;
            if let Err(Fault::RendererOpcode{opcode})=&result{
                if matches!(*opcode,2106|2109|2111){
                    if let Some(Request::HostCommand(c))=pipe.last_render_request.as_ref(){
                        let b=c.body();
                        if c.opcode()==*opcode&&b.len()==8{
                            let name=u32::from_le_bytes(b[..4].try_into().unwrap());
                            let span=u32::from_le_bytes(b[4..].try_into().unwrap());
                            self.last_refused_query=Some((id,*opcode,name,span));
                        }
                    }
                }
            }
            if let Some(h)=&mut self.context{
                let op=if matches!(result,Err(Fault::Wire(_))){pipe.ingress.last_opcode()}else{pipe.last_render_opcode};
                self.last_refusal=op.map(|n|(id,n)); h.close_pipe(id);
            }
            self.revoke_if_registration_pipe(id, pipe.owner);
        }
        if self.colors.as_ref().map(|r|r.collection_epoch)!=epoch{self.collect_color_images();}
        result
    }

    fn process(&mut self, id: PipeId, pipe: &mut Pipe, bytes: &[u8]) -> Result<Vec<u8>, Fault> {
        // A persistent real stock GLES channel is not a short diagnostic
        // fixture. Keep a per-feed work bound and native VM time budget,
        // rather than killing a live driver after 256 lifetime operations.
        let remaining = if self.display.is_some(){MAX_EVENTS_PER_PIPE}else{MAX_EVENTS_PER_PIPE-pipe.events};
        let prior=if self.display.is_some(){0}else{pipe.output_bytes};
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
        let mut checkpoint=pipe.checkpoint;
        for event in events {
            if let Event::RenderRequest(request)=&event {
                checkpoint.accept(request.opcode());
                pipe.last_render_opcode=Some(request.opcode());
                pipe.last_render_request=if matches!(request,Request::HostCommand(c) if c.body().len()>MAX_DIAGNOSTIC_BODY){None}else{Some(request.clone())};
            }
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
                    let status=if capacity==0 {-EXTENSION_NUL_BYTES} else {EXTENSION_NUL_BYTES};
                    // Genuine empty backend capability list, padded to the
                    // wire output slot. Includes one NUL if capacity is nonzero.
                    append_status(&mut reply,prior,capacity as usize,status)?;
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
                Event::RenderRequest(Request::RendererVersion)
                    if self.mode==BootstrapMode::ControlDiagnostics =>
                {
                    // Exactly the legacy RenderControl ABI, independent of
                    // renderer or EGL availability. Also needed before stock
                    // HostConnection emits its one-way rcSetPuid.
                    append_status(&mut reply,prior,0,CONTROL_ABI_VERSION)?;
                    pipe.diagnostics.control_version_replies+=1;
                }
                Event::RenderRequest(q @ (Request::EglVersion|Request::EglString{..}|Request::ConfigCount|
                    Request::Configs{..}|Request::ConfigChoice{..})) if self.host.is_some()=>{
                    if !pipe.bound.is_some_and(|puid|owner.processes.contains_key(&puid)){return Err(Fault::OwnerRequired);}
                    let host=self.host.as_ref().unwrap();
                    let start=reply.len();
                    match q {
                        Request::EglVersion=>{
                            append_status(&mut reply,prior,8,1)?;
                            reply[start..start+4].copy_from_slice(&host.major.to_le_bytes());
                            reply[start+4..start+8].copy_from_slice(&host.minor.to_le_bytes());
                            pipe.host_progress.egl_versions+=1;
                        }
                        Request::EglString{name,capacity}=>{
                            let s=host.egl_string(name).unwrap_or("").as_bytes();
                            let cap=capacity as usize;
                            let size=(s.len()+1) as i32;
                            let status=if s.is_empty(){0}else if cap<size as usize{-size}else{size};
                            append_status(&mut reply,prior,cap,status)?;
                            if status>0{reply[start..start+s.len()].copy_from_slice(s);}
                            pipe.host_progress.egl_strings+=1;
                            pipe.host_progress.last_egl_string_name=name;
                            pipe.host_progress.last_egl_string_capacity=capacity;
                            pipe.host_progress.last_egl_string_status=status;
                        }
                        Request::ConfigCount=>{
                            append_status(&mut reply,prior,4,1)?;
                            reply[start..start+4].copy_from_slice(&(crate::host_egl::ATTRIBUTES.len() as u32).to_le_bytes());
                            pipe.host_progress.config_counts+=1;
                        }
                        Request::Configs{capacity}=>{
                            let need=(8*crate::host_egl::ATTRIBUTES.len()) as u32;
                            let status=if capacity<need{-(need as i32)}else{1};
                            append_status(&mut reply,prior,capacity as usize,status)?;
                            if status==1{
                                for (i,value) in host.config_words().enumerate(){
                                    let off=start+i*4;reply[off..off+4].copy_from_slice(&value.to_le_bytes());
                                }
                            }
                            pipe.host_progress.config_tables+=1;
                        }
                        Request::ConfigChoice{words,used,output_bytes}=>{
                            let attrs=&words[..used as usize];
                            let status=if self.context.is_some(){host.choose_live(attrs)}else{host.choose(attrs)};
                            // A single actual host row was selected and proven;
                            // its guest-visible index is zero, not EGL_CONFIG_ID.
                            append_status(&mut reply,prior,output_bytes as usize,status)?;
                            pipe.host_progress.config_choices+=1;
                            if self.context.is_some(){pipe.host_progress.selection.observe(attrs,output_bytes,status);}
                            if output_bytes>0 && status>0{pipe.host_progress.config_matches+=1;}
                        }
                        _=>unreachable!()
                    }
                }
                Event::RenderRequest(req @ (Request::HostCommand(_)|Request::GlString{..})) if self.context.is_some()=>{
                    let puid=pipe.bound.filter(|puid|owner.processes.contains_key(puid)).ok_or(Fault::OwnerRequired)?;
                    let tmp;let (op,body)=match req{
                        Request::HostCommand(c)=>{tmp=c; (tmp.opcode(),tmp.body())}
                        Request::GlString{name,capacity}=>{
                            let mut payload=Vec::with_capacity(12);
                            for v in [name,capacity,capacity]{payload.extend(v.to_le_bytes());}
                            let out=self.context.as_mut().unwrap().execute(puid,id,10003,&payload)?;
                            append_bytes(&mut reply,prior,&out)?;
                            let d=&mut pipe.host_progress;d.gl_string_replies+=1;d.last_gl_string_name=name;
                            d.last_gl_string_capacity=capacity;d.last_gl_string_status=i32::from_le_bytes(out[out.len()-4..].try_into().unwrap());
                            continue;
                        }
                        _=>unreachable!(),
                    };
                    let out=if op==10007 {
                        let panel=self.display.ok_or(Fault::RendererOpcode{opcode:op})?;
                        let param=i32::from_le_bytes(body.try_into().map_err(|_|Fault::RendererOpcode{opcode:op})?);
                        panel.framebuffer_param(param).to_le_bytes().to_vec()
                    }else if matches!(op,10062|10063){
                        let profile=self.display.ok_or(Fault::RendererOpcode{opcode:op})?;
                        self.display_state.request(profile,op,body)?.to_le_bytes().to_vec()
                    }else if let Some(r)=self.colors.as_mut().filter(|_|matches!(op,10012|10035|10023|10024)){
                        r.execute_host(self.context.as_mut().unwrap(),puid,op,body)?
                    }else if let Some(r)=self.colors.as_mut().filter(|_|op==10020){
                        r.texture_op(self.context.as_mut().unwrap(),puid,id,op,body)?
                    }else if let Some(r)=self.colors.as_mut().filter(|_|matches!(op,10015|10016|10031)){
                        r.surface_op(self.context.as_mut().unwrap(),puid,id,op,body)?
                    }else{let out=self.context.as_mut().unwrap().execute(puid,id,op,body)?;
                        match op{
                            2111=>self.state_queries.integer=self.state_queries.integer.saturating_add(1),
                            2106=>self.state_queries.boolean=self.state_queries.boolean.saturating_add(1),
                            2109=>self.state_queries.float=self.state_queries.float.saturating_add(1),
                            _=>{},
                        }
                        if matches!(op,2097|2051|2060|2061|2250|2088|2251) {
                            let g=&mut self.geometry;
                            match op{
                                2097=>{g.gen_calls=g.gen_calls.saturating_add(1);
                                    g.generated_names=g.generated_names.saturating_add(out.chunks_exact(4).filter(|v|v.iter().any(|&b|b!=0)).count() as u32);}
                                2051=>g.binds=g.binds.saturating_add(1),
                                2060|2061=>{
                                    let offset=if op==2060{8}else{12};
                                    if let Some(span)=body.get(offset..offset+4){
                                        g.upload_bytes=g.upload_bytes.saturating_add(u32::from_le_bytes(span.try_into().unwrap()) as u64);
                                    }
                                    if op==2060{g.allocs=g.allocs.saturating_add(1);}else{g.subuploads=g.subuploads.saturating_add(1);}
                                }
                                2250=>g.attribs=g.attribs.saturating_add(1),
                                2088|2251=>g.draws=g.draws.saturating_add(1),
                                _=>{}
                            }
                        }
                        match op {
                            2083=>self.raster.depth_mask=self.raster.depth_mask.saturating_add(1),
                            2106=>self.raster.boolean_queries=self.raster.boolean_queries.saturating_add(1),
                            2055|2056|2057|2058|2059|2065|2066|2067|2075|2082|2084|2096|2136|2147|2148|2149|2150|2151|2152=>
                                self.raster.other_state=self.raster.other_state.saturating_add(1),
                            _=>{},
                        }
                        if op==10011{if let Some(r)=self.colors.as_mut(){r.detach(puid,u32::from_le_bytes(body[..4].try_into().unwrap()));}}
                        out};
                    append_bytes(&mut reply,prior,&out)?;
                    let value=||if out.len()==4 {u32::from_le_bytes(out[..4].try_into().unwrap())}else{0};
                    let d=&mut pipe.host_progress;
                    match op{
                        10062 if value()==0=>d.display_create_replies=d.display_create_replies.saturating_add(1),
                        10063 if value()==0=>d.display_pose_replies=d.display_pose_replies.saturating_add(1),
                        10007=>{
                            let param=i32::from_le_bytes(body.try_into().unwrap());
                            d.fb_param_replies=d.fb_param_replies.saturating_add(1);
                            if (1..=4).contains(&param){d.fb_param_mask|=1<<(param-1);}
                            d.last_fb_param=param;d.last_fb_value=i32::from_le_bytes(out[..].try_into().unwrap());
                        }
                        2153|2158=>{if op==2153{d.gl_texture_allocations+=1;}d.gl_texture_upload_bytes+=u32::from_le_bytes(body[32..36].try_into().unwrap());}
                        2062 if out.len()==4=>{d.gl_fbo_status_replies+=1;d.last_gl_fbo_status=value();}
                        2140=>{d.gl_pixel_read_replies+=1;d.gl_pixel_read_bytes+=out.len() as u32;}
                        2108 if out.len()==4=>{
                            d.gl_error_replies+=1;d.last_gl_error=value();d.gl_nonzero_errors+=u32::from(value()!=0);
                        }
                        2111=>{
                            d.gl_integer_replies+=1;d.last_gl_integer_name=u32::from_le_bytes(body[..4].try_into().unwrap());
                            d.last_gl_integer_size=out.len() as u32;
                        }
                        10008 if value()!=0=>d.context_creates+=1,
                        10010 if value()!=0=>d.surface_creates+=1,
                        10017 if value()==1=>{
                            d.current_context=u32::from_le_bytes(body[0..4].try_into().unwrap());
                            d.current_draw=u32::from_le_bytes(body[4..8].try_into().unwrap());
                            d.current_read=u32::from_le_bytes(body[8..12].try_into().unwrap());
                            if d.current_context!=0{d.make_currents+=1;}
                        }
                        _=>{},
                    }
                }
                Event::RenderRequest(Request::EglVersion)
                    if self.mode==BootstrapMode::ControlDiagnostics =>
                {
                    if !pipe.bound.is_some_and(|puid|owner.processes.contains_key(&puid)) {
                        return Err(Fault::OwnerRequired);
                    }
                    // rcGetEGLVersion reads major (4), minor (4), then status
                    // (4). All initialized to zero in the unavailable case.
                    append_status(&mut reply,prior,8,EGL_UNAVAILABLE)?;
                    pipe.diagnostics.egl_version_unavailable_replies+=1;
                }
                Event::RenderRequest(Request::EglString {capacity,..})
                    if self.mode==BootstrapMode::ControlDiagnostics =>
                {
                    if !pipe.bound.is_some_and(|puid|owner.processes.contains_key(&puid)) {
                        return Err(Fault::OwnerRequired);
                    }
                    // No real EGL string exists. The guest reads the entire
                    // declared slot first, then integer 0 (not even a NUL string
                    // "success" of length 1 as for host-extension responses).
                    append_status(&mut reply,prior,capacity as usize,EGL_UNAVAILABLE)?;
                    pipe.diagnostics.egl_string_unavailable_replies+=1;
                }
                Event::RenderRequest(_) => return Err(Fault::Unsupported),
            }
        }
        if let Some(puid) = registration {owner.processes.insert(puid,id);}
        pipe.checkpoint=checkpoint;
        pipe.events=pipe.events.saturating_add(total_events);
        pipe.output_bytes=pipe.output_bytes.saturating_add(reply.len());
        Ok(reply)
    }
}

fn append_bytes(output:&mut Vec<u8>,prior:usize,bytes:&[u8])->Result<(),Fault>{
    let end=output.len().checked_add(bytes.len()).ok_or(Fault::Limit)?;
    if end>MAX_OUTPUT_PER_FEED || end>MAX_TOTAL_OUTPUT_PER_PIPE-prior{return Err(Fault::Limit);}
    output.extend(bytes);Ok(())
}

fn append_status(output:&mut Vec<u8>,prior:usize,padding:usize,status:i32)->Result<(),Fault> {
    let needed=output.len().checked_add(padding).and_then(|n|n.checked_add(4))
        .filter(|&n|n<=MAX_OUTPUT_PER_FEED && n<=MAX_TOTAL_OUTPUT_PER_PIPE-prior)
        .ok_or(Fault::Limit)?;
    output.resize(needed-4,0);
    output.extend_from_slice(&status.to_le_bytes());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROCESS: &[u8] = b"pipe:GLProcessPipe\0\x64\0\0\0";
    const RENDER: &[u8] = b"pipe:opengles\0\0\0\0\0";
    const VERSION: &[u8] = &[0x10,0x27,0,0,8,0,0,0];
    const EGL_VERSION: &[u8] = &[0x11,0x27,0,0,16,0,0,0,4,0,0,0,4,0,0,0];
    const EGL_STRING_CAP8: &[u8] = &[0x12,0x27,0,0,20,0,0,0,0x55,0x30,0,0,8,0,0,0,8,0,0,0];
    const EGL_CONFIG_COUNT: &[u8] = &[0x14,0x27,0,0,12,0,0,0,4,0,0,0];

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
    fn pipe_checkpoint_tracks_only_accepted_batches_without_payload_or_cross_channel_alias(){
        let mut s=Session::with_mode(BootstrapMode::ControlDiagnostics);let(owner,_,puid)=baseline(&mut s);
        let a=s.open_pipe(owner).unwrap();let b=s.open_pipe(owner).unwrap();
        for id in [a,b]{s.feed(id,RENDER).unwrap();}
        assert_eq!(s.pipe_checkpoint(a),Some(RenderPipeCheckpoint::default()));
        s.feed(a,&set(puid)).unwrap();
        let mut batch=ext(1);batch.extend(VERSION);batch.extend(EGL_VERSION);batch.extend(ext(3));
        for v in batch.chunks(3){s.feed(a,v).unwrap();}
        let tail=RenderPipeCheckpoint{accepted_commands:5,recent_count:4,recent_opcodes:[10069,10000,10001,10069]};
        assert_eq!(s.pipe_checkpoint(a),Some(tail));assert_eq!(s.pipe_checkpoint(b),Some(Default::default()));
        let mut bad=VERSION.to_vec();bad.extend([0xee,0xff,0,0,8,0,0,0]);
        assert!(s.feed(a,&bad).is_err());assert!(s.pipe_checkpoint(a).is_none());
        assert_eq!(s.refused_pipe_checkpoint(a),Some(tail));assert!(s.refused_pipe_checkpoint(b).is_none());
        assert!(s.close_pipe(b));assert!(s.refused_pipe_checkpoint(b).is_none());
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
    fn opt_in_reports_control_abi_before_binding_but_never_an_egl_version() {
        let mut s=Session::with_mode(BootstrapMode::ControlDiagnostics);
        let (owner,process,puid)=baseline(&mut s);
        let pipe=s.open_pipe(owner).unwrap();
        for &b in RENDER {assert!(s.feed(pipe,&[b]).unwrap().is_empty());}
        assert_eq!(s.last_render_request(pipe),None);
        for &b in &VERSION[..7] { assert!(s.feed(pipe,&[b]).unwrap().is_empty()); }
        assert_eq!(s.last_render_request(pipe),None);
        assert_eq!(s.feed(pipe,&VERSION[7..]).unwrap(),[1,0,0,0]);
        assert_eq!(s.last_render_request(pipe),Some(Request::RendererVersion));
        assert_eq!(s.bound_puid(pipe),None);
        assert!(s.feed(pipe,&set(puid)).unwrap().is_empty());
        assert_eq!(s.last_render_request(pipe),Some(Request::SetProcessId {guest_claimed_puid:puid}));
        assert_eq!(s.feed(pipe,EGL_VERSION).unwrap(),[0;12]);
        assert_eq!(s.last_render_request(pipe),Some(Request::EglVersion));
        // Same wire length as 10001, distinct request type and metric.
        assert_eq!(s.feed(pipe,EGL_STRING_CAP8).unwrap(),[0;12]);
        assert_eq!(s.last_render_request(pipe),Some(Request::EglString {name:0x3055,capacity:8}));
        assert_eq!(s.diagnostics(pipe),Some(ControlProgress {
            control_version_replies:1,
            egl_version_unavailable_replies:1,
            egl_string_unavailable_replies:1,
        }));
        assert!(s.close_pipe(process));
        assert_eq!(s.bound_puid(pipe),None);
        assert_eq!(s.feed(pipe,EGL_VERSION),Err(Fault::OwnerRequired));
        assert_eq!(s.diagnostics(pipe),None);
    }

    #[test]
    fn unavailable_is_not_a_fallback_config_or_an_unbound_service() {
        let mut s=Session::with_mode(BootstrapMode::ControlDiagnostics);
        let (owner,_,puid)=baseline(&mut s);
        for query in [EGL_VERSION,EGL_STRING_CAP8] {
            let pipe=s.open_pipe(owner).unwrap();
            s.feed(pipe,RENDER).unwrap();
            assert_eq!(s.feed(pipe,query),Err(Fault::OwnerRequired));
        }
        let pipe=s.open_pipe(owner).unwrap();
        s.feed(pipe,RENDER).unwrap();
        s.feed(pipe,&set(puid)).unwrap();
        let bad=[VERSION,EGL_CONFIG_COUNT].concat();
        assert_eq!(s.feed(pipe,&bad),Err(Fault::Unsupported));
        assert_eq!(s.last_render_request(pipe),None);

        let mut original=Session::default();
        let (owner,_,puid)=baseline(&mut original);
        let pipe=original.open_pipe(owner).unwrap();
        original.feed(pipe,RENDER).unwrap();
        original.feed(pipe,&set(puid)).unwrap();
        assert_eq!(original.feed(pipe,EGL_VERSION),Err(Fault::Unsupported));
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
    #[test]
    #[cfg(target_os="linux")]
    #[ignore="requires an actual EGL driver; no mock or fallback"]
    fn live_scoped_driver_negotiation_and_lease_revocation() {
        let mut s=Session::with_host_egl().unwrap();
        let (owner,registration,puid)=baseline(&mut s);
        let id=s.open_pipe(owner).unwrap();
        s.feed(id,RENDER).unwrap(); s.feed(id,&set(puid)).unwrap();
        let req=|op:u32,words:&[u32]|{
            let mut v=op.to_le_bytes().to_vec();
            v.extend(((8+4*words.len()) as u32).to_le_bytes());
            for w in words {v.extend(w.to_le_bytes());} v
        };
        let w=|a:&[u8],i:usize| i32::from_le_bytes(a[i*4..i*4+4].try_into().unwrap());
        let r=s.feed(id,EGL_VERSION).unwrap();
        assert_eq!(w(&r,2),1); assert!(w(&r,0)>=1);
        let q=s.feed(id,&req(10002,&[0x3053,0,0])).unwrap();
        let needed=-w(&q,0);assert!(needed>1);
        let r=s.feed(id,&req(10002,&[0x3053,needed as u32,needed as u32])).unwrap();
        assert_eq!(&r[..needed as usize-1],s.host.as_ref().unwrap().vendor.as_bytes());
        assert_eq!(&r[needed as usize..],&needed.to_le_bytes());
        assert_eq!(s.feed(id,&req(10002,&[0x3055,4,4])).unwrap(),[0;8]);
        let r=s.feed(id,EGL_CONFIG_COUNT).unwrap();
        let columns=w(&r,0) as usize;assert_eq!(columns,crate::host_egl::ATTRIBUTES.len());assert_eq!(w(&r,1),1);
        let cap=8*columns as u32;
        assert_eq!(w(&s.feed(id,&req(10005,&[4,4])).unwrap(),1),-(cap as i32));
        let r=s.feed(id,&req(10005,&[cap,cap])).unwrap(); assert_eq!(w(&r,2*columns),1);
        for (i,&attr) in crate::host_egl::ATTRIBUTES.iter().enumerate(){
            assert_eq!(w(&r,i),attr);
            let val=w(&r,columns+i);
            match attr {
                0x3021..=0x3024=>assert_eq!(val,8),
                0x3027=>assert_eq!(val,0x3051),
                0x3028=>assert_eq!(val,s.host.as_ref().unwrap().config_id),
                0x3033=>assert_eq!(val,1),
                0x3040|0x3042=>assert_eq!(val,0),
                _=>{}
            }
        }
        for (surface,ret) in [(4,0),(1,1)] {
            let q=req(10006,&[20,0x3033,surface,0x3040,0,0x3038,20,4,1]);
            let mut r=Vec::new();
            for byte in q.chunks(1){r.extend(s.feed(id,byte).unwrap());}
            assert_eq!(w(&r,0),0);assert_eq!(w(&r,1),ret);
        }
        let d=s.host_egl_diagnostics(id).unwrap();
        assert_eq!((d.egl_versions,d.egl_strings,d.config_counts,d.config_tables,d.config_choices),(1,3,1,2,2));
        s.close_pipe(registration);
        assert_eq!(s.feed(id,EGL_VERSION),Err(Fault::OwnerRequired));
    }

    #[test]
    #[cfg(target_os="linux")]
    #[ignore="requires actual system EGL; no emulation fallback"]
    fn stock_context_lease_wire_chooser_and_mesa_pixels(){
        fn packet(op:u32,a:&[u32])->Vec<u8>{
            let mut p=op.to_le_bytes().to_vec();p.extend(((8+4*a.len()) as u32).to_le_bytes());
            for n in a{p.extend(n.to_le_bytes());}p
        }
        fn scalar(s:&mut Session,id:PipeId,op:u32,a:&[u32])->u32{
            u32::from_le_bytes(s.feed(id,&packet(op,a)).unwrap().try_into().unwrap())
        }
        fn choose(s:&mut Session,id:PipeId,attrs:&[u32])->i32{
            let n=4*(attrs.len() as u32+1); let mut a=vec![n];a.extend(attrs);a.extend([0x3038,n,4,1]);
            let r=s.feed(id,&packet(10006,&a)).unwrap();i32::from_le_bytes(r[4..].try_into().unwrap())
        }
        let mut s=Session::with_host_context().unwrap();
        let es1=s.context.as_ref().unwrap().es1;
        eprintln!("real ES1 context + pbuffer + clear/readback available: {es1}");
        let (owner,reg,puid)=baseline(&mut s);
        let open=|s:&mut Session|{let id=s.open_pipe(owner).unwrap();s.feed(id,RENDER).unwrap();s.feed(id,&set(puid)).unwrap();id};
        let id=open(&mut s);let other=open(&mut s);
        assert_eq!(choose(&mut s,id,&[]),es1 as i32);
        assert_eq!(choose(&mut s,id,&[0x3142,1]),0);
        assert_eq!(choose(&mut s,id,&[0x3147,1]),0);
        assert_eq!(choose(&mut s,id,&[0x3033,4,0x3040,4]),0);
        assert_eq!(choose(&mut s,id,&[0x3040,4]),1); // missing surface matched to zero
        assert_eq!(scalar(&mut s,id,10008,&[0,0,3]),0);
        assert_eq!(scalar(&mut s,id,10010,&[0,256,256]),0);
        for api in [2,1] {
            if api==1 && !es1{assert_eq!(scalar(&mut s,id,10008,&[0,0,1]),0);continue;}
            let ctx=scalar(&mut s,id,10008,&[0,0,api]);
            let surf=scalar(&mut s,id,10010,&[0,2,2]);
            let buf=scalar(&mut s,id,10012,&[2,2,0x1908]);
            assert!(ctx>0 && surf>0 && buf>0);
            s.feed(id,&packet(10015,&[surf,buf])).unwrap();
            assert_eq!(scalar(&mut s,id,10017,&[ctx,surf,surf]),1);
            assert_eq!(scalar(&mut s,other,10017,&[ctx,surf,surf]),0,"cannot steal binding");
            let d=s.host_egl_diagnostics(id).unwrap();
            assert_eq!((d.current_context,d.current_draw,d.current_read),(ctx,surf,surf));
            let col=if api==2{[1f32.to_bits(),0,0,1f32.to_bits()]}else{[0,1f32.to_bits(),0,1f32.to_bits()]};
            s.feed(id,&packet(if api==2{2064}else{1025},&col)).unwrap();
            s.feed(id,&packet(if api==2{2063}else{1069},&[0x4000])).unwrap();
            assert_eq!(scalar(&mut s,id,10016,&[surf]),0);
            let rgba=s.feed(id,&packet(10023,&[buf,0,0,2,2,0x1908,0x1401,16])).unwrap();
            assert_eq!(rgba,if api==2{[255,0,0,255]}else{[0,255,0,255]}.repeat(4));
            if api==2 {
                assert_eq!(scalar(&mut s,id,2111,&[0x8869,4]),1);
                assert_eq!(scalar(&mut s,id,2111,&[0x0d33,4]),64);
                for name in [0x8b4d,0x8872]{assert_eq!(scalar(&mut s,id,2111,&[name,4]),1);}
                for name in [0x8dfb,0x8dfd]{assert_eq!(scalar(&mut s,id,2111,&[name,4]),4);}
                for name in [0x851c,0x84e8]{assert_eq!(scalar(&mut s,id,2111,&[name,4]),0);}
                assert_eq!(scalar(&mut s,id,10003,&[0x1f03,0,0]),u32::MAX);
            }
            assert_eq!(scalar(&mut s,id,10017,&[0,0,0]),1);
            let d=s.host_egl_diagnostics(id).unwrap();
            assert_eq!((d.current_context,d.current_draw,d.current_read),(0,0,0));
            for(op,n)in[(10009,ctx),(10011,surf),(10014,buf)]{s.feed(id,&packet(op,&[n])).unwrap();}
        }
        let d=s.host_egl_diagnostics(id).unwrap();
        let total=1+es1 as u32;
        assert_eq!((d.config_matches,d.context_creates,d.surface_creates,d.make_currents),(total,total,total,total));
        assert!(s.close_pipe(reg));
        assert_eq!(s.feed(id,&packet(10008,&[0,0,2])),Err(Fault::OwnerRequired));
        assert_eq!(s.last_refused_opcode(id),Some(10008));
        assert!(s.feed(other,&packet(0x4711,&[])).is_err());
        assert_eq!(s.last_refused_opcode(other),Some(0x4711));
    }

    #[test]
    #[cfg(target_os="linux")]
    #[ignore="requires genuine current system Mesa ES2 context"]
    fn mesa_current_gles_error_state(){
        fn packet(op:u32,args:&[u32])->Vec<u8>{
            let mut r=op.to_le_bytes().to_vec();r.extend((8+args.len() as u32*4).to_le_bytes());
            for n in args{r.extend(n.to_le_bytes());}r
        }
        fn cmd(s:&mut Session,id:PipeId,op:u32,args:&[u32])->Vec<u8>{
            s.feed(id,&packet(op,args)).unwrap()
        }
        fn scalar(s:&mut Session,id:PipeId,op:u32,args:&[u32])->u32{
            u32::from_le_bytes(cmd(s,id,op,args).try_into().unwrap())
        }
        fn open(s:&mut Session)->(PipeId,u32,u32){
            let(owner,_,puid)=baseline(s);let id=s.open_pipe(owner).unwrap();
            s.feed(id,RENDER).unwrap();s.feed(id,&set(puid)).unwrap();
            let c=scalar(s,id,10008,&[0,0,2]);let f=scalar(s,id,10010,&[0,3,2]);
            assert!(c!=0 && f!=0);assert_eq!(scalar(s,id,10017,&[c,f,f]),1);(id,c,f)
        }
        let mut s=Session::with_host_context().unwrap();let(a,c,f)=open(&mut s);let(b,_,_)=open(&mut s);
        assert_eq!(scalar(&mut s,a,2108,&[]),0);
        // Mesa itself raises INVALID_ENUM; a second of the same enum coalesces.
        for _ in 0..2{assert!(cmd(&mut s,a,2090,&[u32::MAX]).is_empty());}
        assert_eq!(scalar(&mut s,b,2108,&[]),0,"separate actual contexts");
        assert!(cmd(&mut s,a,2090,&[0x0c11]).is_empty());
        assert_eq!(scalar(&mut s,a,2111,&[0x0c11,4]),1);
        assert_eq!(cmd(&mut s,a,2111,&[0x0ba2,16]),[0i32,0,3,2].into_iter().flat_map(i32::to_le_bytes).collect::<Vec<_>>());
        assert_eq!(cmd(&mut s,a,2111,&[0x0d3a,8]),[64i32,64].into_iter().flat_map(i32::to_le_bytes).collect::<Vec<_>>());
        let fp=cmd(&mut s,a,2117,&[0x8b31,0x8df2,8,4]);assert_eq!(fp.len(),12);
        let fp:Vec<_>=fp.chunks_exact(4).map(|t|i32::from_le_bytes(t.try_into().unwrap())).collect();
        assert!(fp[0]>=62 && fp[1]>=62 && fp[2]>=16,"actual highp vertex float: {fp:?}");
        assert_eq!(scalar(&mut s,a,10017,&[0,0,0]),1);
        assert_eq!(scalar(&mut s,a,10017,&[c,f,f]),1);
        assert_eq!(scalar(&mut s,a,2108,&[]),0x500,"preserved from real Mesa GLenum validation");
        assert_eq!(scalar(&mut s,a,2108,&[]),0);
        let d=s.host_egl_diagnostics(a).unwrap();
        assert_eq!((d.gl_error_replies,d.gl_nonzero_errors,d.last_gl_error),(3,1,0));
        assert_eq!((d.gl_integer_replies,d.last_gl_integer_name,d.last_gl_integer_size),(3,0x0d3a,8));
        assert!(cmd(&mut s,a,2090,&[u32::MAX]).is_empty());
        assert_eq!(scalar(&mut s,a,10017,&[0,0,0]),1);assert!(cmd(&mut s,a,10009,&[c]).is_empty());
        let c2=scalar(&mut s,a,10008,&[0,0,2]);assert_ne!(c,c2);
        assert_eq!(scalar(&mut s,a,10017,&[c2,f,f]),1);
        assert_eq!(scalar(&mut s,a,2108,&[]),0,"new context cannot inherit stale host flags");
        assert_eq!(scalar(&mut s,a,10017,&[0,0,0]),1);
        assert!(s.feed(a,&packet(2108,&[])).is_err(),"no current context is not GL_NO_ERROR");
        assert!(s.feed(b,&packet(2111,&[0x0d3a,4])).is_err(),"reject undersized output before driver call");
    }

    #[test]
    fn typed_selection_diagnostics_counts_null_outputs_and_outcomes_independently(){
        let mut d=SelectionDiagnostics::default();
        d.observe(&[],0,0);
        assert_eq!((d.api_mask,d.surface_mask,d.flags,d.pairs),(1,0,0,0));
        d.observe(&[0x3033,1,0x3040,4],0,1);
        d.observe(&[0x3033,4,0x3142,1,0x3147,1],4,0);
        assert_eq!((d.surface_mask,d.api_mask,d.flags),(4,1,1|4|8|64|128));
        d.observe(&[0x3028,21,0x1234,0],4,-0x3004);
        assert_eq!((d.attempts,d.with_output,d.count_only,d.matches,d.no_matches,d.errors),(4,2,2,1,2,1));
        assert_eq!((d.pairs,d.flags,d.result),(2,16|32,-0x3004));
    }
    #[test]
    #[cfg(target_os="linux")]
    #[ignore="real driver required"]
    fn stock_chooser_id_ignores_implicit_es1_but_keeps_pbuffer_limits(){
        let mut s=Session::with_host_context().unwrap();
        let es1=s.host_context_es1().unwrap();
        assert!(!s.host_context_renderer().unwrap().is_empty());
        let host=s.host.as_ref().unwrap();
        let real=host.config_id as u32;
        assert_eq!(host.choose_live(&[0x3028,real]),1);
        assert_eq!(host.choose_live(&[0x3028,real+1]),0);
        assert_eq!(host.choose_live(&[]),es1 as i32);
        assert_eq!(host.choose_live(&[0x3033,4,0x3040,4]),0); // native window remains unavailable
        assert_eq!(host.choose_live(&[0x3142,1,0x7777,0]),-0x3004);
        let(owner,_,puid)=baseline(&mut s);let id=s.open_pipe(owner).unwrap();s.feed(id,RENDER).unwrap();s.feed(id,&set(puid)).unwrap();
        let req=|op:u32,args:&[u32]|{
            let mut out=op.to_le_bytes().to_vec();out.extend(((8+4*args.len()) as u32).to_le_bytes());
            for n in args{out.extend(n.to_le_bytes());} out
        };
        for (capacity,slots) in [(0,0),(4,1)]{
            let result=s.feed(id,&req(10006,&[12,0x3028,real,0x3038,12,capacity,slots])).unwrap();
            assert_eq!(&result[capacity as usize..],&1i32.to_le_bytes());
        }
        let ext=s.feed(id,&req(10002,&[0x3055,4,4])).unwrap();
        assert_eq!(ext,[0;8]); // host-only extensions aren't promoted
        let d=s.host_egl_diagnostics(id).unwrap();assert_eq!(d.config_matches,1);
        assert_eq!((d.selection.attempts,d.selection.count_only,d.selection.with_output,d.selection.matches),(2,1,1,2));
        assert_eq!((d.last_egl_string_name,d.last_egl_string_capacity,d.last_egl_string_status),(0x3055,4,0));
    }

}

#[cfg(test)]
mod mesa_object_tests { include!("mesa_object_tests.rs"); }
