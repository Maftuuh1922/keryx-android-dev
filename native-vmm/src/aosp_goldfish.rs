//! Stock passive selector observer plus a separate opt-in Rust protocol bootstrap.
//! Passive mode produces no replies. Bootstrap remains bounded and does not
//! claim EGL, GLES or rendered Android content.
//! https://android.googlesource.com/platform/hardware/google/gfxstream/+/refs/heads/android17-qpr2-release/guest/OpenglSystemCommon/QemuPipeStream.cpp

use super::goldfish_pipe::{ChannelKey, Device};
use std::{collections::BTreeMap, io};

const OPENGLES: &[u8] = b"pipe:opengles\0";
const GL_PROCESS: &[u8] = b"pipe:GLProcessPipe\0";
const REFCOUNT: &[u8] = b"pipe:refcount\0";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SelectorStatus {
    More,
    Opengles,
    GlProcess,
    Refcount,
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
            if prefix==REFCOUNT {return SelectorStatus::Refcount;}
            if !OPENGLES.starts_with(prefix) && !GL_PROCESS.starts_with(prefix) && !REFCOUNT.starts_with(prefix) {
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
    bootstrap: Option<Bootstrap>,
}
impl StockRequests {
    pub fn bootstrap() -> Self {
        Self { bootstrap:Some(Bootstrap::new()), ..Self::default() }
    }
    pub fn egl_bootstrap() -> Self {
        Self { bootstrap:Some(Bootstrap::with_mode(BootstrapMode::ControlDiagnostics)), ..Self::default() }
    }
    pub fn host_egl() -> io::Result<Self> {
        let session=Session::with_host_egl()?;
        let bootstrap=Bootstrap::with_session(session,true);
        eprintln!("AOSP host EGL evidence: real surfaceless driver initialized and pbuffer readback verified");
        Ok(Self {bootstrap:Some(bootstrap),..Self::default()})
    }
    pub fn host_context() -> io::Result<Self> {
        let session=Session::with_host_context()?;
        let es1=session.host_context_es1().expect("live host context mode");
        let es1_error=session.host_context_es1_egl_error().unwrap_or(0);
        let mut bootstrap=Bootstrap::with_session(session,true);
        bootstrap.context_mode=true;
        eprintln!("AOSP stock EGL driver ES1 pbuffer: verified={es1}");
        eprintln!("AOSP stock EGL driver ES1 error: code={es1_error}");
        eprintln!("AOSP host EGL evidence: real surfaceless driver initialized and pbuffer readback verified");
        Ok(Self {bootstrap:Some(bootstrap),..Self::default()})
    }
    pub fn host_gles() -> io::Result<Self> {
        let mut result=Self::host_context()?;
        result.bootstrap.as_mut().expect("live context").gles_mode=true;
        Ok(result)
    }
    pub fn host_colors()->io::Result<Self>{
        Self::host_colors_with_session(Session::with_host_color_buffers()?,None)
    }
    pub fn host_colors_for_display(profile:DisplayProfile)->io::Result<Self>{
        Self::host_colors_with_session(Session::with_host_color_buffers_for_display(profile)?,Some(profile))
    }
    fn host_colors_with_session(session:Session,display:Option<DisplayProfile>)->io::Result<Self>{
        let es1=session.host_context_es1().expect("live host context mode");
        let es1_error=session.host_context_es1_egl_error().unwrap_or(0);
        let mut b=Bootstrap::with_session(session,true);b.context_mode=true;b.gles_mode=true;b.color_mode=true;b.display=display;
        eprintln!("AOSP stock EGL driver ES1 pbuffer: verified={es1}");
        eprintln!("AOSP stock EGL driver ES1 error: code={es1_error}");
        eprintln!("AOSP host EGL evidence: real surfaceless driver initialized and pbuffer readback verified");
        Ok(Self{bootstrap:Some(b),..Self::default()})
    }
    pub fn color_ref_proof(&self)->bool{
        self.bootstrap.as_ref().is_some_and(|b|b.color_receipts>0&&b.color_bound>0)
    }
    pub fn host_gles_read(&self)->bool {self.bootstrap.as_ref().is_some_and(|b|b.host_gles_read)}
    pub fn host_context_read(&self)->bool {self.bootstrap.as_ref().is_some_and(|b|b.host_current_read)}
    pub fn host_config_read(&self)->bool {self.bootstrap.as_ref().is_some_and(|b|b.host_table_read)}
    pub fn egl_diagnostic_read(&self)->bool {self.bootstrap.as_ref().is_some_and(|b|b.egl_read)}
    pub fn is_bootstrap(&self)->bool {self.bootstrap.is_some()}
    pub fn bootstrap_extension_read(&self)->bool {self.bootstrap.as_ref().is_some_and(|b|b.extension_read)}
    pub fn report_bootstrap(&self) {
        if let Some(b)=&self.bootstrap {
            eprintln!("AOSP Rust bootstrap diagnostic: extension-reply-read={}, PUID-reply-read={}, ABI-read={}, live-binding={}, EGL-unavailable-read={}, refused={}", b.extension_read,b.process_read,b.version_read,b.binding_seen,b.egl_read,b.refused);
            if b.host {eprintln!("AOSP host EGL diagnostic: version-read={}, config-count-read={}, config-table-read={}",b.host_version_read,b.host_count_read,b.host_table_read);}
            if b.context_mode {
                eprintln!("AOSP stock EGL context diagnostic: choose-read={}, context-read={}, pbuffer-read={}, current-read={}",b.host_choose_read,b.host_context_read,b.host_surface_read,b.host_current_read);
                eprintln!("AOSP stock EGL chooser counts: requests={} matched={} zero={} rejected={} output_matches={}",b.choose_requests,b.choose_matches,b.choose_zero,b.choose_errors,b.choose_output_matches);
            }
            if b.color_mode {if let Some(p)=b.session.color_buffer_progress(){
                eprintln!("AOSP stock color-buffer diagnostic: creates={} create-failures={} guest-id-reads={} ref-binds={} ref-closes={} ref-rejections={} live-buffers={} storage-bytes={}",
                    p.creates,p.create_failures,b.color_receipts,p.ref_binds,p.ref_closes,p.ref_rejections,p.live_buffers,p.storage_bytes);
                eprintln!("AOSP stock surface-color diagnostic: bind-requests={} binds={} bind-rejections={} flush-requests={} flushes={} flush-rejections={} flushed-bytes={}",
                    p.surface_bind_requests,p.surface_binds,p.surface_bind_rejections,p.surface_flush_requests,p.surface_flushes,p.surface_flush_rejections,p.driver_bytes);
                eprintln!("AOSP stock color image diagnostic: bind-requests={} binds={} bind-rejections={} imported-reads={} imported-writes={} imported-read-bytes={} imported-write-bytes={}",
                    p.image_bind_requests,p.image_binds,p.image_bind_rejections,p.imported_reads,p.imported_writes,p.imported_read_bytes,p.imported_write_bytes);
                eprintln!("AOSP stock color image error receipt: reads={} zero={}",b.image_error_reads,b.image_error_zero);
            }}
            if let Some(profile)=b.display {
                let (width,height)=profile.dimensions();
                let (xdpi,ydpi)=profile.density();
                eprintln!("AOSP stock framebuffer diagnostic: width={} height={} xdpi={} ydpi={} guest-param-reads={} guest-param-mask={}",width,height,xdpi,ydpi,b.fb_param_reads,b.fb_param_mask);
            }
            if let Some(p)=b.session.primary_display_progress() {
                eprintln!("AOSP stock primary display diagnostic: create-requests={} created-replies={} pose-requests={} pose-replies={} guest-create-reads={} guest-pose-reads={} created={} posed={}",
                    p.create_requests,p.created_replies,p.pose_requests,p.pose_replies,b.display_create_reads,b.display_pose_reads,p.created,p.posed);
            }
            if b.color_mode {
                eprintln!("AOSP stock render lifecycle diagnostic: guest-render-closes={} guest-process-closes={} revoked-render-leases={} host-render-rejections={}", b.guest_render_closes,b.guest_process_closes,b.revoked_render_leases,b.host_render_rejections);
            }
            if b.gles_mode{
                let raster=b.session.raster_state_progress();
                eprintln!("AOSP stock raster state diagnostic: depth-mask={} other-state={} boolean-queries={}",raster.depth_mask,raster.other_state,raster.boolean_queries);
                let g=b.session.geometry_progress();
                eprintln!("AOSP stock geometry diagnostic: gen-calls={} generated-names={} binds={} allocs={} subuploads={} upload-bytes={} attribs={} draws={}",g.gen_calls,g.generated_names,g.binds,g.allocs,g.subuploads,g.upload_bytes,g.attribs,g.draws);
                let q=b.session.state_query_progress();
                eprintln!("AOSP stock GLES state query diagnostic: integer={} boolean={} float={}",q.integer,q.boolean,q.float);
                let c=b.session.copy_progress();
                eprintln!("AOSP stock GLES copy diagnostic: copies={} noops={} errors={} pixels={} known-pixels={}",c.copies,c.noops,c.errors,c.pixels,c.known_pixels);
            }
            if b.gles_mode {eprintln!("AOSP stock GLES diagnostics: error-receipts={}, integer-receipts={}, same-context-proof={}",b.gles_error_receipts,b.gles_integer_receipts,b.host_gles_read);}
        }
    }
    pub fn opengles_seen(&self)->bool { self.opengles }
    pub fn process_seen(&self)->bool { self.process }
    pub fn refused_channels(&self)->u64 { self.refused }

    pub fn receive(&mut self, device:&mut Device, negotiated:bool)->io::Result<()> {
        if let Some(bootstrap)=&mut self.bootstrap {return bootstrap.receive(device,negotiated);}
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

// This separate, explicit probe routes real guest writes into the first-party
// Rust bootstrap state machine. The passive probe above remains reply-free.
use keryx_render_rust::bootstrap::{BootstrapMode, DisplayProfile, Session, OwnerId, PipeId};
use std::collections::{BTreeSet,VecDeque};

struct Live {
    key: ChannelKey,
    pipe: PipeId,
    selector: Selector,
    kind: SelectorStatus,
    queued: u64,
    extension_end: Option<u64>,
    process_end: Option<u64>,
    process_id: Option<u64>,
    version_end: Option<u64>,
    verified_binding: Option<u64>,
    egl_end: Option<u64>,
    host_version_end: Option<u64>,
    host_count_end: Option<u64>,
    host_dimensions: Option<(u32,u32)>,
    host_table_end: Option<u64>,
    host_choose_end: Option<u64>,
    host_context_end: Option<(u32,u64)>,
    host_surface_end: Option<(u32,u64)>,
    host_current_end: Option<u64>,
    host_string_pending:VecDeque<(u64,u32,u32,i32)>,
    gles_pending:VecDeque<(u64,GlesReceipt)>,
    gles_error_read:bool,
    image_awaits_error:bool,
    color_pending:VecDeque<(u64,u32)>,
    fb_param_pending:VecDeque<(u64,i32,i32)>,
    display_pending:VecDeque<(u64,bool)>,
    ref_handle:Option<u32>,

}
#[derive(Clone,Copy,Debug)]
enum GlesReceipt {Error(u32,bool), Integer(u32,u32,Option<(i32,i32)>), Framebuffer(u32,u32), String(u32,u32,i32)}
struct Bootstrap {
    session: Session,
    owner: OwnerId,
    channels: BTreeMap<u32,Live>,
    extension_read: bool,
    process_read: bool,
    render_seen: bool,
    process_seen: bool,
    extension_seen: bool,
    version_read: bool,
    binding_seen: bool,
    egl_read: bool,
    host:bool,
    host_version_read:bool,
    host_count_read:bool,
    host_table_read:bool,
    context_mode:bool,
    gles_mode:bool,
    color_mode:bool,
    image_error_reads:u32,
    image_error_zero:u32,
    framebuffer_query_reads:u32,
    display:Option<DisplayProfile>,
    fb_param_reads:u32,
    fb_param_mask:u32,
    display_create_reads:u32,
    display_pose_reads:u32,
    guest_render_closes:u32,
    guest_process_closes:u32,
    revoked_render_leases:u32,
    host_render_rejections:u32,
    close_checkpoints:u8,
    color_ids_read:BTreeSet<u32>,
    color_receipts:u32,
    color_bound:u32,
    host_gles_read:bool,
    gles_error_receipts:u32,
    gles_integer_receipts:u32,
    gles_string_receipts:u32,
    host_string_receipts:u32,
    choose_requests:u32,
    choose_matches:u32,
    choose_zero:u32,
    choose_errors:u32,
    choose_output_matches:u32,
    host_choose_read:bool,
    host_context_read:bool,
    host_surface_read:bool,
    host_current_read:bool,
    host_table_puids:BTreeSet<u64>,

    refused: u64,
}
fn report_render_close(session:&Session,pipe:PipeId,reason:&'static str,budget:&mut u8){
    if *budget>=16{return;}
    if let Some(p)=session.pipe_checkpoint(pipe).or_else(||session.refused_pipe_checkpoint(pipe)){
        let n=usize::from(p.recent_count).min(p.recent_opcodes.len());
        if p.accepted_commands==0{return;}
        let recent=if n==0{"none".to_owned()}else{
            p.recent_opcodes[..n].iter().map(u32::to_string).collect::<Vec<_>>().join(",")
        };
        eprintln!("AOSP stock render close checkpoint: reason={reason} accepted={} recent={recent}",p.accepted_commands);
        *budget+=1;
    }
}
impl Bootstrap {
    fn new()->Self {
        Self::with_mode(BootstrapMode::RegistrationOnly)
    }
    fn with_mode(mode:BootstrapMode)->Self {
        Self::with_session(Session::with_mode(mode),false)
    }
    fn with_session(mut session:Session,host:bool)->Self {
        let owner=session.create_owner().expect("new isolated VM bootstrap owner");
        Self {session,owner,channels:BTreeMap::new(),extension_read:false,process_read:false,render_seen:false,process_seen:false,extension_seen:false,version_read:false,binding_seen:false,egl_read:false,host,host_version_read:false,host_count_read:false,host_table_read:false,context_mode:false,gles_mode:false,color_mode:false,image_error_reads:0,image_error_zero:0,framebuffer_query_reads:0,display:None,fb_param_reads:0,fb_param_mask:0,display_create_reads:0,display_pose_reads:0,guest_render_closes:0,guest_process_closes:0,revoked_render_leases:0,host_render_rejections:0,close_checkpoints:0,color_ids_read:BTreeSet::new(),color_receipts:0,color_bound:0,host_gles_read:false,gles_error_receipts:0,gles_integer_receipts:0,gles_string_receipts:0,host_string_receipts:0,choose_requests:0,choose_matches:0,choose_zero:0,choose_errors:0,choose_output_matches:0,host_choose_read:false,host_context_read:false,host_surface_read:false,host_current_read:false,host_table_puids:BTreeSet::new(),refused:0}
    }
    fn receive(&mut self,device:&mut Device,negotiated:bool)->io::Result<()> {
        let active:Vec<_>=device.channels().collect();
        let detached:Vec<_>=self.channels.iter().filter_map(|(&id,c)|
            (!active.contains(&c.key)).then_some(id)).collect();
        for id in detached {
            let old=self.channels.remove(&id).expect("detached channel");
            // The device drops the key on actual guest CMD_CLOSE. Host
            // rejection and lease-revocation remove their entries separately.
            if self.color_mode && device.progress(old.key).is_none(){
                if old.kind==SelectorStatus::Opengles {
                    self.guest_render_closes=self.guest_render_closes.saturating_add(1);
                    report_render_close(&self.session,old.pipe,"guest-close",&mut self.close_checkpoints);
                }else if old.kind==SelectorStatus::GlProcess {
                    self.guest_process_closes=self.guest_process_closes.saturating_add(1);
                }
            }
            if let Some(handle)=old.ref_handle{self.session.close_color_ref(id);self.color_ids_read.remove(&handle);}
            self.session.close_pipe(old.pipe);
        }
        self.color_ids_read.retain(|id|self.session.color_buffer_live(*id));
        let consumed_processes:BTreeSet<_>=self.channels.values().filter_map(|c| {
            let progress=device.progress(c.key)?;
            c.process_end.filter(|&end| progress.bytes_read>=end)?;
            c.process_id
        }).collect();
        self.host_table_puids.retain(|id|consumed_processes.contains(id));
        for key in active {
            if !negotiated {
                device.host_close(key)?;
                continue;
            }
            if !self.channels.contains_key(&key.guest_id()) {
                let Ok(pipe)=self.session.open_pipe(self.owner) else {
                    device.host_close(key)?;
                    self.refused=self.refused.saturating_add(1);
                    continue;
                };
                self.channels.insert(key.guest_id(),Live {
                    key,pipe,selector:Selector::default(),kind:SelectorStatus::More,
                    queued:0,extension_end:None,process_end:None,process_id:None,version_end:None,verified_binding:None,egl_end:None,host_version_end:None,host_count_end:None,host_dimensions:None,host_table_end:None,host_choose_end:None,host_context_end:None,host_surface_end:None,host_current_end:None,host_string_pending:VecDeque::new(),gles_pending:VecDeque::new(),gles_error_read:false,image_awaits_error:false,color_pending:VecDeque::new(),fb_param_pending:VecDeque::new(),display_pending:VecDeque::new(),ref_handle:None,
                });
            }
            let c=self.channels.get_mut(&key.guest_id()).expect("live channel");
            // A context proof cannot migrate an already-negotiated stream to
            // a new process lease after the registration pipe disappears.
            // Close the actual transport, rather than reusing old DMA offsets.
            if self.context_mode && c.verified_binding.is_some_and(|id|
                !consumed_processes.contains(&id) || self.session.bound_puid(c.pipe)!=Some(id)) {
                if self.color_mode&&c.kind==SelectorStatus::Opengles{
                    self.revoked_render_leases=self.revoked_render_leases.saturating_add(1);
                    report_render_close(&self.session,c.pipe,"lease-revoked",&mut self.close_checkpoints);
                }
                self.session.close_pipe(c.pipe);
                self.channels.remove(&key.guest_id());
                device.host_close(key)?;
                self.refused=self.refused.saturating_add(1);
                continue;
            }
            let progress=device.progress(key).expect("active device progress");
            if !self.extension_read && c.extension_end.is_some_and(|n|progress.bytes_read>=n) {
                self.extension_read=true;
                eprintln!("AOSP Rust bootstrap extension reply: guest read all 1028 bytes");
            }
            if !self.process_read && c.process_end.is_some_and(|n|progress.bytes_read>=n) {
                self.process_read=true;
                eprintln!("AOSP Rust bootstrap process reply: guest read all 8 PUID bytes");
            }
            // A nonzero color buffer is not guest evidence until its exact
            // reply was read by the guest through DMA.
            while c.color_pending.front().is_some_and(|(end,_)|progress.bytes_read>=*end){
                let (_,id)=c.color_pending.pop_front().unwrap();
                if self.session.color_buffer_live(id)&&self.color_ids_read.len()<128&&self.color_ids_read.insert(id){
                    self.color_receipts=self.color_receipts.saturating_add(1);
                    if self.color_receipts==1{eprintln!("AOSP stock color buffer: guest read a real allocated handle");}
                }
            }
            let has_extension=c.extension_end.is_some_and(|end| progress.bytes_read>=end);
            let has_version=c.version_end.is_some_and(|end| progress.bytes_read>=end);
            if !self.version_read && has_extension && has_version {
                self.version_read=true;
                eprintln!("AOSP Rust control version reply: guest read all 4 ABI bytes");
            }
            if !self.egl_read && has_extension && has_version && c.verified_binding.is_some() &&
                c.egl_end.is_some_and(|end|progress.bytes_read>=end) {
                self.egl_read=true;
                eprintln!("AOSP Rust EGL reply: guest read all 12 unavailable-status bytes");
            }
            let has_host_version=c.host_version_end.is_some_and(|end| progress.bytes_read>=end);
            let has_host_count=c.host_count_end.is_some_and(|end| progress.bytes_read>=end);
            if self.host && has_extension && has_version && c.verified_binding.is_some() {
                if has_host_version && !self.host_version_read {
                    self.host_version_read=true;
                    eprintln!("AOSP host EGL version reply: guest read all 12 initialized-status bytes");
                }
                if has_host_version && has_host_count && !self.host_count_read {
                    self.host_count_read=true;
                    eprintln!("AOSP host EGL config count reply: guest read all 8 bytes");
                }
                if has_host_version && has_host_count && c.host_table_end.is_some_and(|end| progress.bytes_read>=end)
                    && !self.host_table_read {
                    self.host_table_read=true;
                    eprintln!("AOSP host EGL config table reply: guest read complete driver-backed table");
                }
            }
            // Context evidence is tied to consumed replies on the same live
            // process lease. A table may have been negotiated on another
            // render thread of that process; actual context/surface/current
            // must be consumed on the same channel, not unrelated pipes.
            if self.context_mode && has_extension && has_version {
                if let Some(puid)=c.verified_binding.filter(|id|consumed_processes.contains(id)) {
                    // A queued reply is not evidence until all four bytes reach this bound guest.
                    while c.fb_param_pending.front().is_some_and(|(end,_,_)|progress.bytes_read>=*end) {
                        let (_,selector,value)=c.fb_param_pending.pop_front().unwrap();
                        let mask=1u32<<(selector-1);
                        if self.fb_param_mask&mask==0 {
                            eprintln!("AOSP stock framebuffer param reply: selector={selector} value={value}");
                        }
                        self.fb_param_reads=self.fb_param_reads.saturating_add(1);
                        self.fb_param_mask|=mask;
                    }
                    while c.display_pending.front().is_some_and(|(end,_)|progress.bytes_read>=*end) {
                        let (_,posed)=c.display_pending.pop_front().unwrap();
                        if posed {self.display_pose_reads=self.display_pose_reads.saturating_add(1);}
                        else {self.display_create_reads=self.display_create_reads.saturating_add(1);}
                    }
                    while c.host_string_pending.front().is_some_and(|(end,_,_,_)|progress.bytes_read>=*end) {
                        let (_,name,capacity,status)=c.host_string_pending.pop_front().unwrap();
                        self.host_string_receipts=self.host_string_receipts.saturating_add(1);
                        if self.host_string_receipts<=16 {
                            eprintln!("AOSP stock EGL string reply: name={name} capacity={capacity} status={status}");
                        }
                    }
                    if has_host_version && has_host_count && c.host_table_end.is_some_and(|end|progress.bytes_read>=end) {
                        self.host_table_puids.insert(puid);
                    }
                    if self.host_table_puids.contains(&puid) {
                        let choose=c.host_choose_end.is_some_and(|end|progress.bytes_read>=end);
                        let ctx=c.host_context_end.is_some_and(|(_,end)|progress.bytes_read>=end);
                        let surf=c.host_surface_end.is_some_and(|(_,end)|progress.bytes_read>=end);
                        let current=c.host_current_end.is_some_and(|end|progress.bytes_read>=end);
                        if choose && !self.host_choose_read {
                            self.host_choose_read=true;
                            eprintln!("AOSP stock EGL choose reply: guest read matching driver configuration");
                        }
                        if ctx && !self.host_context_read {
                            self.host_context_read=true;
                            eprintln!("AOSP stock EGL context reply: guest read nonzero driver-backed context handle");
                        }
                        if surf && !self.host_surface_read {
                            self.host_surface_read=true;
                            eprintln!("AOSP stock EGL surface reply: guest read nonzero driver-backed pbuffer handle");
                        }
                        if ctx && surf && current && !self.host_current_read {
                            self.host_current_read=true;
                            eprintln!("AOSP stock EGL current reply: guest read successful driver binding");
                        }
                        // A completed GLES reply is evidence only on this
                        // same verified context/pbuffer binding and process lease.
                        // Actual GPU results are queued with no guest pointers.
                        if self.gles_mode && ctx && surf && current {
                            while c.gles_pending.front().is_some_and(|(end,_)|progress.bytes_read>=*end) {
                                let (_,receipt)=c.gles_pending.pop_front().unwrap();
                                match receipt {
                                    GlesReceipt::Error(code,image)=>{
                                        if image{
                                            self.image_error_reads=self.image_error_reads.saturating_add(1);
                                            if code==0{self.image_error_zero=self.image_error_zero.saturating_add(1);}
                                        }
                                        c.gles_error_read=true;
                                        self.gles_error_receipts=self.gles_error_receipts.saturating_add(1);
                                        if self.gles_error_receipts<=16 {
                                            eprintln!("AOSP stock GLES error reply: guest read driver glGetError code={code}");
                                        }
                                    }
                                    GlesReceipt::Integer(name,bytes,limit)=>{
                                        self.gles_integer_receipts=self.gles_integer_receipts.saturating_add(1);
                                        if self.gles_integer_receipts<=16 {
                                            eprintln!("AOSP stock GLES integer reply: name={name} bytes={bytes}");
                                            if let Some((first,second))=limit{
                                                eprintln!("AOSP stock GLES limit value: name={name} first={first} second={second}");
                                            }
                                        }
                                        if c.gles_error_read && matches!(name,0x8869|0x8b4d|0x0d33|0x851c|0x84e8|0x8872|0x8dfb|0x8dfc|0x8dfd|0x0d3a) {
                                            self.host_gles_read=true;
                                        }
                                    }
                                    GlesReceipt::Framebuffer(name,value)=>{
                                        self.framebuffer_query_reads=self.framebuffer_query_reads.saturating_add(1);
                                        if self.framebuffer_query_reads<=16{
                                            eprintln!("AOSP stock GLES framebuffer query receipt: name={name} value={value}");
                                        }
                                    }
                                    GlesReceipt::String(name,capacity,status)=>{
                                        self.gles_string_receipts=self.gles_string_receipts.saturating_add(1);
                                        if self.gles_string_receipts<=16 {
                                            eprintln!("AOSP stock GLES string reply: name={name} capacity={capacity} status={status}");
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            // Drain bounded blocks; no guest data is logged. Render decoder
            // owns selectors, stream flags, process confirmation and framing.
            let mut refused=false;
            let mut buffer=[0;4096];
            for _ in 0..16 {
                let n=device.take_guest_input(key,&mut buffer)?;
                if n==0 {break;}
                if c.kind==SelectorStatus::Refcount{
                    // The real kernel delivers one scatter write per receive.
                    // The stock refcount service accepts exactly one u32, no reply.
                    if !self.color_mode||n!=4||c.ref_handle.is_some(){refused=true;break;}
                    let handle=u32::from_le_bytes(buffer[..4].try_into().unwrap());
                    if !self.color_ids_read.contains(&handle)||self.session.bind_color_ref(key.guest_id(),handle).is_err(){refused=true;break;}
                    c.ref_handle=Some(handle);self.color_bound=self.color_bound.saturating_add(1);
                    if self.color_bound==1{eprintln!("AOSP stock color buffer: guest bound the same handle on a separate refcount pipe");}
                    continue;
                }
                for (index,&byte) in buffer[..n].iter().enumerate() {
                    let mut selector_completed=false;
                    if c.kind==SelectorStatus::More {
                        c.kind=c.selector.inspect(&[byte]);
                        match c.kind {
                            SelectorStatus::Opengles if !self.render_seen=>{self.render_seen=true;eprintln!("AOSP Goldfish bootstrap request: opengles");},
                            SelectorStatus::GlProcess if !self.process_seen=>{self.process_seen=true;eprintln!("AOSP Goldfish bootstrap request: GLProcessPipe");},
                            _=>{},
                        }
                        match c.kind{
                            SelectorStatus::More=>continue,
                            SelectorStatus::Refused=>{refused=true;break;},
                            SelectorStatus::Refcount=>{
                                if !self.color_mode||index+1!=n||device.set_write_only(key).is_err(){refused=true;}
                                else{eprintln!("AOSP stock color buffer: guest opened refcount pipe");}
                                break;
                            },
                            _=>selector_completed=true,
                        }
                    }
                    let before=self.session.diagnostics(c.pipe);
                    let colors_before=self.session.color_buffer_progress();
                    let command_before=self.session.pipe_checkpoint(c.pipe).map_or(0,|p|p.accepted_commands);
                    let host_before=self.session.host_egl_diagnostics(c.pipe);
                    let previous_binding=self.session.bound_puid(c.pipe);
                    let input=if selector_completed{&c.selector.bytes[..c.selector.len]}else{std::slice::from_ref(&byte)};
                    let reply=match self.session.feed(c.pipe,input) {
                        Ok(reply)=>reply,
                        Err(_err)=>{
                            if self.context_mode && self.refused<16 {
                                eprintln!("AOSP stock EGL decoder refused channel: opcode={:?}",self.session.last_refused_opcode(c.pipe));
                                if let Some((opcode,name,bytes))=self.session.last_refused_query(c.pipe){
                                    eprintln!("AOSP stock GLES refused query: opcode={opcode} name={name} bytes={bytes}");
                                }
                            }
                            refused=true;break;
                        }
                    };
                    let after=self.session.diagnostics(c.pipe);
                    let host_after=self.session.host_egl_diagnostics(c.pipe);
                    let binding=self.session.bound_puid(c.pipe);
                    if self.context_mode && previous_binding.is_some() && binding!=previous_binding {
                        refused=true;break;
                    }
                    if binding!=previous_binding && has_extension && has_version {
                        if let Some(puid)=binding.filter(|id|consumed_processes.contains(id)) {
                            c.verified_binding=Some(puid);
                            if !self.binding_seen {
                                self.binding_seen=true;
                                eprintln!("AOSP Rust control binding: live guest PUID accepted");
                            }
                        }
                    }
                    // Count only an actual decoded chooser invocation on a live
                    // guest binding, independently of success or DMA consumption.
                    // No raw attributes, process IDs, handles or payloads are logged.
                    if self.context_mode && c.verified_binding.is_some() && c.verified_binding==binding {
                        if let (Some(old),Some(new))=(host_before,host_after) {
                            let a=old.selection;
                            let b=new.selection;
                            if b.attempts>a.attempts {
                                self.choose_requests=self.choose_requests.saturating_add(b.attempts-a.attempts);
                                self.choose_matches=self.choose_matches.saturating_add(b.matches.saturating_sub(a.matches));
                                self.choose_zero=self.choose_zero.saturating_add(b.no_matches.saturating_sub(a.no_matches));
                                self.choose_errors=self.choose_errors.saturating_add(b.errors.saturating_sub(a.errors));
                                self.choose_output_matches=self.choose_output_matches.saturating_add(new.config_matches.saturating_sub(old.config_matches));
                                if self.choose_requests<=16 {
                                    eprintln!("AOSP stock EGL chooser attempt: pairs={} surface={} api={} flags={} status={} output={}",
                                        b.pairs,b.surface_mask,b.api_mask,b.flags,b.result,b.with_output>a.with_output);
                                }
                            }
                        }
                    }
                    // An image bind is void. Link only the immediately following
                    // accepted glGetError on this same live pipe, never another
                    // thread's error or an earlier queued value.
                    let mut image_error=false;
                    if let Some(p)=self.session.pipe_checkpoint(c.pipe).filter(|p|p.accepted_commands>command_before) {
                        let op=usize::from(p.recent_count).checked_sub(1).map(|i|p.recent_opcodes[i]);
                        image_error=c.image_awaits_error&&op==Some(2108);
                        c.image_awaits_error=false;
                    }
                    // 10015 and 10031 are void: proof is the successful real
                    // operation, not an invented response read by the guest.
                    if let (Some(old),Some(now))=(colors_before,self.session.color_buffer_progress()){
                        if now.image_binds>old.image_binds{c.image_awaits_error=true;}
                        if old.surface_binds==0 && now.surface_binds>0 {
                            eprintln!("AOSP stock surface color: actual shared buffer attached to a real surface");
                        }
                        if old.surface_flushes==0 && now.surface_flushes>0 && now.driver_bytes>0 {
                            eprintln!("AOSP stock surface color: actual Mesa pixels copied into the attached buffer");
                        }
                    }
                    if reply.is_empty() {continue;}
                    if device.enqueue_guest_output(key,&reply).is_err() {refused=true;break;}
                    c.queued=c.queued.checked_add(reply.len() as u64).ok_or_else(||
                        io::Error::new(io::ErrorKind::InvalidData,"bootstrap reply counter overflow"))?;
                    if let (Some(old),Some(now))=(colors_before,self.session.color_buffer_progress()){
                        if now.creates>old.creates && now.last_created!=0 && reply==now.last_created.to_le_bytes(){
                            if c.color_pending.len()>=128{refused=true;break;}
                            c.color_pending.push_back((c.queued,now.last_created));
                        }
                    }
                    // The codec returns an entire validated reply in one feed.
                    // These evidence counters are populated only from bytes
                    // enqueued successfully, then gated by real DMA read counts.
                    if c.kind==SelectorStatus::Opengles && reply.len()==1028 &&
                        reply[..1024].iter().all(|&b| b==0) && reply[1024..]==1i32.to_le_bytes() &&
                        c.extension_end.is_none() {
                        c.extension_end=Some(c.queued);
                        if !self.extension_seen {
                            self.extension_seen=true;
                            eprintln!("AOSP Rust bootstrap extension request: rcGetHostExtensionsString capacity=1024");
                        }
                    }
                    if c.kind==SelectorStatus::GlProcess && reply.len()==8 && c.process_end.is_none() {
                        c.process_end=Some(c.queued);
                        c.process_id=Some(u64::from_le_bytes(reply.as_slice().try_into().expect("eight byte process id")));
                    }
                    if self.host && c.kind==SelectorStatus::Opengles && has_extension && has_version &&
                        c.verified_binding.is_some() && c.verified_binding==binding {
                        if let (Some(old),Some(new))=(host_before,host_after) {
                            if let Some(profile)=self.display {
                                let selector=new.last_fb_param;
                                let expected=match selector {
                                    1=>Some(profile.dimensions().0),2=>Some(profile.dimensions().1),
                                    3=>Some(profile.density().0),4=>Some(profile.density().1),_=>None,
                                };
                                if new.fb_param_replies>old.fb_param_replies &&
                                    expected.is_some_and(|v|i32::try_from(v)==Ok(new.last_fb_value)) &&
                                    reply==new.last_fb_value.to_le_bytes() {
                                    if c.fb_param_pending.len()>=32 {refused=true;break;}
                                    c.fb_param_pending.push_back((c.queued,selector,new.last_fb_value));
                                }
                            }
                            if self.display.is_some() && reply==[0;4] {
                                let create=new.display_create_replies>old.display_create_replies;
                                let pose=new.display_pose_replies>old.display_pose_replies;
                                if create || pose {
                                    if create==pose || c.display_pending.len()>=32 {refused=true;break;}
                                    c.display_pending.push_back((c.queued,pose));
                                }
                            }
                            // Record typed string metadata after the reply is queued,
                            // but only emit it when this same guest pipe reads all bytes.
                            if self.context_mode && new.egl_strings>old.egl_strings &&
                                matches!(new.last_egl_string_name,0x3053|0x3054|0x3055|0x308d) &&
                                new.last_egl_string_capacity<=65536 &&
                                reply.len()==new.last_egl_string_capacity as usize+4 &&
                                reply[reply.len()-4..]==new.last_egl_string_status.to_le_bytes() &&
                                c.host_string_pending.len()<16 {
                                c.host_string_pending.push_back((c.queued,new.last_egl_string_name,new.last_egl_string_capacity,new.last_egl_string_status));
                            }
                            if new.egl_versions>old.egl_versions && reply.len()==12 &&
                                reply[8..]==1i32.to_le_bytes() &&
                                reply[..4]==(new.driver_major as i32).to_le_bytes() &&
                                reply[4..8]==(new.driver_minor as i32).to_le_bytes() &&
                                c.host_version_end.is_none() {
                                c.host_version_end=Some(c.queued);
                            }
                            if self.context_mode && c.verified_binding.is_some_and(|id|self.host_table_puids.contains(&id)) {
                                if new.current_context==0 && old.current_context!=0 {
                                    c.host_current_end=None;c.gles_pending.clear();c.gles_error_read=false;c.image_awaits_error=false;
                                }
                                let same_current=self.gles_mode &&
                                    c.host_current_end.is_some_and(|end|progress.bytes_read>=end) &&
                                    c.host_context_end.is_some_and(|(id,end)|id==new.current_context && progress.bytes_read>=end) &&
                                    c.host_surface_end.is_some_and(|(id,end)|id==new.current_draw && id==new.current_read && progress.bytes_read>=end);
                                if same_current && c.gles_pending.len()<32 {
                                    if new.gl_error_replies>old.gl_error_replies && reply.len()==4 &&
                                        reply==new.last_gl_error.to_le_bytes() &&
                                        matches!(new.last_gl_error,0|0x0500..=0x0507) {
                                        c.gles_pending.push_back((c.queued,GlesReceipt::Error(new.last_gl_error,image_error)));
                                    }
                                    if new.gl_integer_replies>old.gl_integer_replies &&
                                        matches!((new.last_gl_integer_name,new.last_gl_integer_size),
                                            (0x8869|0x8b4d|0x0d33|0x851c|0x84e8|0x8872|0x8dfb|0x8dfc|0x8dfd|0x0c11|0x0be2|0x0d05|0x0cf5,4)|(0x0d3a,8)|(0x0ba2|0x0c10,16)) &&
                                        reply.len()==new.last_gl_integer_size as usize {
                                        let name=new.last_gl_integer_name;
                                        // Only exact, public GLES implementation limits. Never
                                        // log arbitrary binding handles/pointers or pixel data.
                                        let n=if matches!(name,0x8869|0x8b4d|0x0d33|0x851c|0x84e8|0x8872|0x8dfb|0x8dfc|0x8dfd|0x0d3a){
                                            let first=i32::from_le_bytes(reply[..4].try_into().unwrap());
                                            let second=if name==0x0d3a{i32::from_le_bytes(reply[4..8].try_into().unwrap())}else{0};
                                            Some((first,second))
                                        }else{None};
                                        c.gles_pending.push_back((c.queued,GlesReceipt::Integer(name,new.last_gl_integer_size,n)));
                                    }
                                    // Public framebuffer capabilities, not private GL object names.
                                    // Unlike generic first-16 limits this has its own bounded evidence cap.
                                    if new.gl_integer_replies>old.gl_integer_replies &&
                                        matches!(new.last_gl_integer_name,0x0d52..=0x0d57|0x80a8|0x80a9|0x8b9a|0x8b9b) &&
                                        new.last_gl_integer_size==4 && reply.len()==4 {
                                        c.gles_pending.push_back((c.queued,GlesReceipt::Framebuffer(new.last_gl_integer_name,u32::from_le_bytes(reply[..4].try_into().unwrap()))));
                                    }
                                    if new.gl_string_replies>old.gl_string_replies &&
                                        matches!(new.last_gl_string_name,0x1f00|0x1f01|0x1f02|0x1f03|0x8b8c) &&
                                        new.last_gl_string_capacity<=65536 &&
                                        reply.len()==new.last_gl_string_capacity as usize+4 &&
                                        reply[reply.len()-4..]==new.last_gl_string_status.to_le_bytes() {
                                        c.gles_pending.push_back((c.queued,GlesReceipt::String(new.last_gl_string_name,new.last_gl_string_capacity,new.last_gl_string_status)));
                                    }
                                }
                                if new.config_matches>old.config_matches && reply.len()>=8
                                    && u32::from_le_bytes(reply[reply.len()-4..].try_into().unwrap())>0 {
                                    c.host_choose_end.get_or_insert(c.queued);
                                }
                                if reply.len()==4 && reply!=[0;4] {
                                    if new.context_creates>old.context_creates {
                                        c.host_current_end=None;c.gles_pending.clear();c.gles_error_read=false;c.image_awaits_error=false;
                                        c.host_context_end=Some((u32::from_le_bytes(reply[..4].try_into().unwrap()),c.queued));
                                    }
                                    if new.surface_creates>old.surface_creates {
                                        c.host_current_end=None;c.gles_pending.clear();c.gles_error_read=false;c.image_awaits_error=false;
                                        c.host_surface_end=Some((u32::from_le_bytes(reply[..4].try_into().unwrap()),c.queued));
                                    }
                                    if new.make_currents>old.make_currents && reply==1u32.to_le_bytes()
                                        && c.host_context_end.is_some_and(|(id,end)|id==new.current_context && progress.bytes_read>=end)
                                        && c.host_surface_end.is_some_and(|(id,end)|id==new.current_draw && id==new.current_read && progress.bytes_read>=end) {
                                        c.host_current_end.get_or_insert(c.queued);
                                    }
                                }
                            }
                            if has_host_version && new.config_counts>old.config_counts && reply.len()==8 {
                                let attrs=u32::from_le_bytes(reply[..4].try_into().unwrap());
                                let rows=u32::from_le_bytes(reply[4..].try_into().unwrap());
                                if (1..=64).contains(&attrs) && (1..=128).contains(&rows) {
                                    c.host_dimensions=Some((attrs,rows));
                                    c.host_count_end=Some(c.queued);
                                }
                            }
                            if has_host_version && has_host_count && new.config_tables>old.config_tables && reply.len()>=4 {
                                if let Some((attrs,rows))=c.host_dimensions {
                                    let needed=4usize*(attrs as usize)*(1+rows as usize)+4;
                                    if reply.len()==needed && reply[needed-4..]==rows.to_le_bytes() {
                                        c.host_table_end=Some(c.queued);
                                    }
                                }
                            }
                        }
                    }
                    if let (Some(before),Some(after))=(before,after) {
                        if c.kind==SelectorStatus::Opengles && has_extension &&
                            after.control_version_replies>before.control_version_replies &&
                            reply==1i32.to_le_bytes() && c.version_end.is_none() {
                            c.version_end=Some(c.queued);
                        }
                        // Identify the specific EGL version command semantically,
                        // not merely by a coincidental equal-sized zero reply.
                        if c.kind==SelectorStatus::Opengles && has_extension && has_version &&
                            c.verified_binding.is_some() && c.verified_binding==binding &&
                            after.egl_version_unavailable_replies>before.egl_version_unavailable_replies &&
                            reply==[0;12] && c.egl_end.is_none() {
                            c.egl_end=Some(c.queued);
                        }
                    }
                }
                if refused {break;}
            }
            if refused {
                if self.color_mode&&c.kind==SelectorStatus::Opengles{
                    self.host_render_rejections=self.host_render_rejections.saturating_add(1);
                    report_render_close(&self.session,c.pipe,"host-rejected",&mut self.close_checkpoints);
                }
                if let Some(handle)=c.ref_handle{self.session.close_color_ref(key.guest_id());self.color_ids_read.remove(&handle);}
                self.session.close_pipe(c.pipe);
                self.channels.remove(&key.guest_id());
                device.host_close(key)?;
                self.refused=self.refused.saturating_add(1);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    include!("aosp_display_param_tests.rs");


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
    fn bootstrap_counts_real_guest_reads_not_just_queued_bytes() {
        let mut device=Device::default();
        let mut ram=Ram(vec![0;0x9000]);
        let mut stock=StockRequests::bootstrap();
        for (reg,value) in [(0x24,4u32),(8,0x1010),(12,64),(24,0x1000)] {
            device.access(&mut ram,reg,true,&mut value.to_le_bytes()).unwrap();
        }
        ram.0[0x1000..0x1008].copy_from_slice(&0x2000u64.to_le_bytes());
        ram.0[0x1008..0x100c].copy_from_slice(&336u32.to_le_bytes());
        assert_eq!(command(&mut device,&mut ram,1),0);
        let frame=[10069u32,16,1024,1024].into_iter().flat_map(u32::to_le_bytes).collect::<Vec<_>>();
        for bytes in [OPENGLES, &[0;4], &frame[..5], &frame[5..]] {
            assert_eq!(write_device(&mut device,&mut ram,bytes),bytes.len() as i32);
            stock.receive(&mut device,true).unwrap();
        }
        assert!(!stock.bootstrap_extension_read());
        ram.0[0x2a98..0x2a9c].copy_from_slice(&1027u32.to_le_bytes());
        assert_eq!(command(&mut device,&mut ram,6),1027);
        assert!(ram.0[0x4000..0x4400].iter().all(|&b|b==0));
        assert_eq!(&ram.0[0x4400..0x4403],&[1,0,0]);
        stock.receive(&mut device,true).unwrap();
        assert!(!stock.bootstrap_extension_read());
        ram.0[0x2a98..0x2a9c].copy_from_slice(&1u32.to_le_bytes());
        assert_eq!(command(&mut device,&mut ram,6),1);
        assert_eq!(ram.0[0x4000],0);
        stock.receive(&mut device,true).unwrap();
        assert!(stock.bootstrap_extension_read());
    }

    #[test]
    fn bootstrap_rejects_unknown_wire_and_never_counts_it_as_evidence() {
        let mut device=Device::default();
        let mut ram=Ram(vec![0;0x9000]);
        let mut stock=StockRequests::bootstrap();
        for (reg,value) in [(0x24,4u32),(8,0x1010),(12,64),(24,0x1000)] {
            device.access(&mut ram,reg,true,&mut value.to_le_bytes()).unwrap();
        }
        ram.0[0x1000..0x1008].copy_from_slice(&0x2000u64.to_le_bytes());
        ram.0[0x1008..0x100c].copy_from_slice(&336u32.to_le_bytes());
        assert_eq!(command(&mut device,&mut ram,1),0);
        let key=device.channels().next().unwrap();
        let request=[OPENGLES,&[0;4],&10000u32.to_le_bytes(),&8u32.to_le_bytes()].concat();
        assert_eq!(write_device(&mut device,&mut ram,&request),request.len() as i32);
        stock.receive(&mut device,true).unwrap();
        assert!(device.channels().next().is_none());
        assert_eq!(device.progress(key).unwrap().bytes_read,0);
        assert!(!stock.bootstrap_extension_read());
    }

    #[test]
    fn diagnostic_gate_requires_actual_version_binding_and_specific_complete_egl_read() {
        let mut d=Device::default();
        let mut r=Ram(vec![0;0x9000]);
        let mut stock=StockRequests::egl_bootstrap();
        fn cmd(d:&mut Device,r:&mut Ram,id:u32,code:u32)->i32 {
            let at=0x2000+id as usize*0x1000;
            for (off,value) in [(0,code),(4,id),(8,u32::MAX)] {
                r.0[at+off..at+off+4].copy_from_slice(&value.to_le_bytes());
            }
            d.access(r,0,true,&mut id.to_le_bytes()).unwrap();
            i32::from_le_bytes(r.0[at+8..at+12].try_into().unwrap())
        }
        fn open(d:&mut Device,r:&mut Ram,id:u32) {
            r.0[0x1000..0x1008].copy_from_slice(&(0x2000+id as u64*0x1000).to_le_bytes());
            r.0[0x1008..0x100c].copy_from_slice(&336u32.to_le_bytes());
            assert_eq!(cmd(d,r,id,1),0);
        }
        fn transfer(d:&mut Device,r:&mut Ram,id:u32,write:bool,n:usize)->i32 {
            let at=0x2000+id as usize*0x1000;
            r.0[at+16..at+20].copy_from_slice(&1u32.to_le_bytes());
            r.0[at+24..at+32].copy_from_slice(&0x4000u64.to_le_bytes());
            r.0[at+2712..at+2716].copy_from_slice(&(n as u32).to_le_bytes());
            cmd(d,r,id,if write {4} else {6})
        }
        fn write(d:&mut Device,r:&mut Ram,s:&mut StockRequests,id:u32,bytes:&[u8]) {
            r.0[0x4000..0x4000+bytes.len()].copy_from_slice(bytes);
            assert_eq!(transfer(d,r,id,true,bytes.len()),bytes.len() as i32);
            s.receive(d,true).unwrap();
        }
        fn read(d:&mut Device,r:&mut Ram,s:&mut StockRequests,id:u32,n:usize)->Vec<u8> {
            assert_eq!(transfer(d,r,id,false,n),n as i32);
            s.receive(d,true).unwrap();
            r.0[0x4000..0x4000+n].to_vec()
        }
        fn words(w:&[u32])->Vec<u8> {w.iter().flat_map(|v|v.to_le_bytes()).collect()}
        for (reg,value) in [(0x24,4u32),(8,0x1010),(12,64),(24,0x1000)] {
            d.access(&mut r,reg,true,&mut value.to_le_bytes()).unwrap();
        }
        open(&mut d,&mut r,0);
        open(&mut d,&mut r,1);
        write(&mut d,&mut r,&mut stock,0,&[GL_PROCESS,&100u32.to_le_bytes()].concat());
        let puid=read(&mut d,&mut r,&mut stock,0,8);
        write(&mut d,&mut r,&mut stock,1,&[OPENGLES,&[0;4]].concat());
        write(&mut d,&mut r,&mut stock,1,&words(&[10069,16,1024,1024]));
        assert!(!stock.egl_diagnostic_read());
        assert_eq!(read(&mut d,&mut r,&mut stock,1,1028),[vec![0;1024],1u32.to_le_bytes().to_vec()].concat());
        write(&mut d,&mut r,&mut stock,1,&words(&[10000,8]));
        assert_eq!(read(&mut d,&mut r,&mut stock,1,4),1u32.to_le_bytes());
        write(&mut d,&mut r,&mut stock,1,&[words(&[10033,16]),puid].concat());
        assert!(stock.bootstrap.as_ref().unwrap().binding_seen);
        // Same 12 zero bytes, but 10002 is an unavailable string, not EGL version.
        write(&mut d,&mut r,&mut stock,1,&words(&[10002,20,0x3053,8,8]));
        assert_eq!(read(&mut d,&mut r,&mut stock,1,12),[0;12]);
        assert!(!stock.egl_diagnostic_read());
        write(&mut d,&mut r,&mut stock,1,&words(&[10001,16,4,4]));
        assert!(!stock.egl_diagnostic_read());
        assert_eq!(read(&mut d,&mut r,&mut stock,1,11),[0;11]);
        assert!(!stock.egl_diagnostic_read());
        assert_eq!(read(&mut d,&mut r,&mut stock,1,1),[0]);
        assert!(stock.egl_diagnostic_read());
    }

    #[test]
    #[ignore = "requires real system EGL and GLES libraries"]
    fn host_context_gate_requires_complete_dma_receipt_for_exact_driver_binding() {
        exercise_driver_dma_gate(false,false);
    }

    #[test]
    #[ignore = "requires real system EGL and GLES libraries"]
    fn stock_gles_error_requires_completed_dma_on_live_current_driver() {
        exercise_driver_dma_gate(true,false);
    }

    #[test]
    #[ignore = "requires real system EGL and GLES libraries"]
    fn stock_color_refcount_needs_dma_read_and_survives_creator_until_fd_close(){
        exercise_driver_dma_gate(true,true);
    }

    fn exercise_driver_dma_gate(gles:bool,colors:bool) {
        for revoke in [false,true] {
        let mut d=Device::default();
        let mut r=Ram(vec![0;0x9000]);
        let mut stock=if colors{StockRequests::host_colors()}else if gles{StockRequests::host_gles()}else{StockRequests::host_context()}.expect("real driver");
        fn cmd(d:&mut Device,r:&mut Ram,id:u32,code:u32)->i32 {
            let at=0x2000+id as usize*0x1000;
            for (off,value) in [(0,code),(4,id),(8,u32::MAX)] {
                r.0[at+off..at+off+4].copy_from_slice(&value.to_le_bytes());
            }
            d.access(r,0,true,&mut id.to_le_bytes()).unwrap();
            i32::from_le_bytes(r.0[at+8..at+12].try_into().unwrap())
        }
        fn open(d:&mut Device,r:&mut Ram,id:u32) {
            r.0[0x1000..0x1008].copy_from_slice(&(0x2000+id as u64*0x1000).to_le_bytes());
            r.0[0x1008..0x100c].copy_from_slice(&336u32.to_le_bytes());
            assert_eq!(cmd(d,r,id,1),0);
        }
        fn transfer(d:&mut Device,r:&mut Ram,id:u32,write:bool,n:usize)->i32 {
            let at=0x2000+id as usize*0x1000;
            r.0[at+16..at+20].copy_from_slice(&1u32.to_le_bytes());
            r.0[at+24..at+32].copy_from_slice(&0x4000u64.to_le_bytes());
            r.0[at+2712..at+2716].copy_from_slice(&(n as u32).to_le_bytes());
            cmd(d,r,id,if write {4} else {6})
        }
        fn write(d:&mut Device,r:&mut Ram,s:&mut StockRequests,id:u32,bytes:&[u8]) {
            r.0[0x4000..0x4000+bytes.len()].copy_from_slice(bytes);
            assert_eq!(transfer(d,r,id,true,bytes.len()),bytes.len() as i32);
            s.receive(d,true).unwrap();
        }
        fn read(d:&mut Device,r:&mut Ram,s:&mut StockRequests,id:u32,n:usize)->Vec<u8> {
            assert_eq!(transfer(d,r,id,false,n),n as i32);
            s.receive(d,true).unwrap();
            r.0[0x4000..0x4000+n].to_vec()
        }
        fn words(w:&[u32])->Vec<u8> {w.iter().flat_map(|v|v.to_le_bytes()).collect()}
        fn word(bytes:&[u8])->u32 {u32::from_le_bytes(bytes.try_into().unwrap())}
        for (reg,value) in [(0x24,4u32),(8,0x1010),(12,64),(24,0x1000)] {
            d.access(&mut r,reg,true,&mut value.to_le_bytes()).unwrap();
        }
        open(&mut d,&mut r,0);
        open(&mut d,&mut r,1);
        write(&mut d,&mut r,&mut stock,0,&[GL_PROCESS,&100u32.to_le_bytes()].concat());
        let puid=read(&mut d,&mut r,&mut stock,0,8);
        write(&mut d,&mut r,&mut stock,1,&[OPENGLES,&[0;4]].concat());
        write(&mut d,&mut r,&mut stock,1,&words(&[10069,16,1024,1024]));
        read(&mut d,&mut r,&mut stock,1,1028);
        write(&mut d,&mut r,&mut stock,1,&words(&[10000,8]));
        assert_eq!(word(&read(&mut d,&mut r,&mut stock,1,4)),1);
        write(&mut d,&mut r,&mut stock,1,&[words(&[10033,16]),puid].concat());
        if colors{
            open(&mut d,&mut r,3);
            write(&mut d,&mut r,&mut stock,3,REFCOUNT);
            write(&mut d,&mut r,&mut stock,1,&words(&[10035,24,4,4,0x1908,0]));
            assert!(!stock.color_ref_proof());
            let handle=stock.bootstrap.as_ref().unwrap().session.color_buffer_progress().unwrap().last_created;
            assert_ne!(handle,0);
            if revoke{
                // Guessing a genuine token before the guest has read it still fails.
                write(&mut d,&mut r,&mut stock,3,&handle.to_le_bytes());
                assert!(!stock.color_ref_proof());
                assert!(!stock.bootstrap.as_ref().unwrap().channels.contains_key(&3));
                continue;
            }
            assert_eq!(word(&read(&mut d,&mut r,&mut stock,1,4)),handle);
            write(&mut d,&mut r,&mut stock,3,&handle.to_le_bytes());
            assert!(stock.color_ref_proof());
            // The guest attaches the real shared buffer BEFORE make-current.
            write(&mut d,&mut r,&mut stock,1,&words(&[10008,20,0,0,2]));
            let ctx=word(&read(&mut d,&mut r,&mut stock,1,4));assert_ne!(ctx,0);
            write(&mut d,&mut r,&mut stock,1,&words(&[10010,20,0,4,4]));
            let surface=word(&read(&mut d,&mut r,&mut stock,1,4));assert_ne!(surface,0);
            write(&mut d,&mut r,&mut stock,1,&words(&[10015,16,surface,handle]));
            assert_eq!(stock.bootstrap.as_ref().unwrap().session.color_buffer_progress().unwrap().surface_binds,1);
            write(&mut d,&mut r,&mut stock,1,&words(&[10017,20,ctx,surface,surface]));
            assert_eq!(word(&read(&mut d,&mut r,&mut stock,1,4)),1);
            write(&mut d,&mut r,&mut stock,1,&words(&[2064,24,0,1f32.to_bits(),0,1f32.to_bits()]));
            write(&mut d,&mut r,&mut stock,1,&words(&[2063,12,0x4000]));
            write(&mut d,&mut r,&mut stock,1,&words(&[10031,12,surface]));
            let p=stock.bootstrap.as_ref().unwrap().session.color_buffer_progress().unwrap();
            assert_eq!((p.surface_flushes,p.driver_bytes),(1,64));
            // Async 10031 has no payload. A subsequent read returns exactly
            // the independently predicted driver-rendered pixels, not a status.
            write(&mut d,&mut r,&mut stock,1,&words(&[10023,40,handle,0,0,4,4,0x1908,0x1401,64]));
            assert_eq!(read(&mut d,&mut r,&mut stock,1,64),[0,255,0,255].repeat(16));
            assert_eq!(cmd(&mut d,&mut r,0,2),0);
            stock.receive(&mut d,true).unwrap();
            assert!(stock.bootstrap.as_ref().unwrap().session.color_buffer_live(handle));
            assert_eq!(cmd(&mut d,&mut r,3,2),0);
            stock.receive(&mut d,true).unwrap();
            assert!(!stock.bootstrap.as_ref().unwrap().session.color_buffer_live(handle));
            continue;
        }
        write(&mut d,&mut r,&mut stock,1,&words(&[10001,16,4,4]));
        let version=read(&mut d,&mut r,&mut stock,1,12);
        assert_eq!(word(&version[8..]),1);
        write(&mut d,&mut r,&mut stock,1,&words(&[10004,12,4]));
        let counts=read(&mut d,&mut r,&mut stock,1,8);
        let cap=4*word(&counts[..4])*(1+word(&counts[4..]));
        write(&mut d,&mut r,&mut stock,1,&words(&[10005,16,cap,cap]));
        let table=read(&mut d,&mut r,&mut stock,1,cap as usize+4);
        assert_eq!(word(&table[cap as usize..]),word(&counts[4..]));
        assert!(stock.host_config_read());
        // Query receipt is not counted until the whole return value reaches guest memory.
        write(&mut d,&mut r,&mut stock,1,&words(&[10002,20,0x3053,0,0]));
        assert_eq!(stock.bootstrap.as_ref().unwrap().host_string_receipts,0);
        let length=read(&mut d,&mut r,&mut stock,1,4);
        assert!(i32::from_le_bytes(length.try_into().unwrap())<0);
        assert_eq!(stock.bootstrap.as_ref().unwrap().host_string_receipts,1);
        // Count-only successful choose is not evidence of a selected index.
        write(&mut d,&mut r,&mut stock,1,&words(&[10006,44,20,0x3033,1,0x3040,4,0x3038,20,0,0]));
        assert_eq!(word(&read(&mut d,&mut r,&mut stock,1,4)),1);
        assert_eq!(stock.bootstrap.as_ref().unwrap().choose_output_matches,0);
        assert!(!stock.bootstrap.as_ref().unwrap().host_choose_read);
        // A valid requested Android-only capability must be a non-match.
        write(&mut d,&mut r,&mut stock,1,&words(&[10006,36,12,0x3142,1,0x3038,12,4,1]));
        assert_eq!(read(&mut d,&mut r,&mut stock,1,8),[0;8]);
        // Actual row index zero plus positive count is a selected config.
        write(&mut d,&mut r,&mut stock,1,&words(&[10006,44,20,0x3033,1,0x3040,4,0x3038,20,4,1]));
        assert!(!stock.bootstrap.as_ref().unwrap().host_choose_read);
        assert_eq!(read(&mut d,&mut r,&mut stock,1,8),words(&[0,1]));
        let b=stock.bootstrap.as_ref().unwrap();
        assert_eq!((b.choose_requests,b.choose_matches,b.choose_zero,b.choose_errors,b.choose_output_matches),(3,2,1,0,1));
        assert!(b.host_choose_read);
        write(&mut d,&mut r,&mut stock,1,&words(&[10008,20,0,0,2]));
        assert!(!stock.bootstrap.as_ref().unwrap().host_context_read);
        let context=word(&read(&mut d,&mut r,&mut stock,1,4));
        assert_ne!(context,0);assert!(stock.bootstrap.as_ref().unwrap().host_context_read);
        write(&mut d,&mut r,&mut stock,1,&words(&[10010,20,0,8,6]));
        let surface=word(&read(&mut d,&mut r,&mut stock,1,4));
        assert_ne!(surface,0);assert!(stock.bootstrap.as_ref().unwrap().host_surface_read);
        if revoke && !gles {
            // Close the real registration transport; outstanding old context
            // receipts must not be reusable for a subsequent process lease.
            assert_eq!(cmd(&mut d,&mut r,0,2),0);
            stock.receive(&mut d,true).unwrap();
            assert!(!stock.host_context_read());
            assert!(!stock.bootstrap.as_ref().unwrap().channels.contains_key(&1));
            assert!(stock.bootstrap.as_ref().unwrap().host_table_puids.is_empty());
            continue;
        }
        write(&mut d,&mut r,&mut stock,1,&words(&[10017,20,context,surface,surface]));
        assert!(!stock.host_context_read());
        assert_eq!(read(&mut d,&mut r,&mut stock,1,3),[1,0,0]);
        assert!(!stock.host_context_read());
        assert_eq!(read(&mut d,&mut r,&mut stock,1,1),[0]);
        assert!(stock.host_context_read());
        if gles {
            // Ask Mesa to enable an invalid enum: the wire's actual OpenGL
            // error must survive until the guest consumes it, and clear once.
            write(&mut d,&mut r,&mut stock,1,&words(&[2090,12,0xdead]));
            write(&mut d,&mut r,&mut stock,1,&words(&[2108,8]));
            assert_eq!(stock.bootstrap.as_ref().unwrap().gles_error_receipts,0);
            assert_eq!(read(&mut d,&mut r,&mut stock,1,3),[0,5,0]);
            assert_eq!(stock.bootstrap.as_ref().unwrap().gles_error_receipts,0);
            assert!(!stock.host_gles_read());
            if revoke {
                assert_eq!(cmd(&mut d,&mut r,0,2),0);
                stock.receive(&mut d,true).unwrap();
                assert!(!stock.host_gles_read());
                assert_eq!(stock.bootstrap.as_ref().unwrap().gles_error_receipts,0);
                assert!(!stock.bootstrap.as_ref().unwrap().channels.contains_key(&1));
                continue;
            }
            assert_eq!(read(&mut d,&mut r,&mut stock,1,1),[0]);
            assert_eq!(stock.bootstrap.as_ref().unwrap().gles_error_receipts,1);
            write(&mut d,&mut r,&mut stock,1,&words(&[2108,8]));
            assert_eq!(read(&mut d,&mut r,&mut stock,1,4),[0;4]);
            assert_eq!(stock.bootstrap.as_ref().unwrap().gles_error_receipts,2);
            // Same live context, actual driver integer query. Guest needs
            // the full result, not a partial read or preflight query.
            write(&mut d,&mut r,&mut stock,1,&words(&[2111,16,0x8869,4]));
            assert!(!stock.host_gles_read());
            assert_eq!(read(&mut d,&mut r,&mut stock,1,3),[1,0,0]);
            assert!(!stock.host_gles_read());
            assert_eq!(read(&mut d,&mut r,&mut stock,1,1),[0]);
            assert!(stock.host_gles_read());
            assert_eq!(stock.bootstrap.as_ref().unwrap().gles_integer_receipts,1);
        }
        }
    }

    #[test]
    fn only_exact_first_nul_terminated_selector_counts() {
        for (selector,expected) in [(OPENGLES,SelectorStatus::Opengles),(GL_PROCESS,SelectorStatus::GlProcess),(REFCOUNT,SelectorStatus::Refcount)] {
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
