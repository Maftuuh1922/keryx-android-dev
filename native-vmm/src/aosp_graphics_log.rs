//! Bounded stock AOSP graphics diagnostics. It cannot drive the guest.
//! Boot filter is an exact, opt-in string understood by ranchu goldfish-logcat.
pub const PROPERTY_LINE: &[u8] = b"androidboot.logcat = \"*:S,vold:I,SurfaceFlinger:I,RenderEngine:I,HostConnection:I,hwc:I,gfxstream:I,GFXSTREAM:E,AndroidRuntime:W,vulkan:I,EGL:I,EGL_emulation:I,libEGL:V,DEBUG:F,servicemanager:I,RanchuHwc:I,mapper.ranchu:I,allocator-service.ranchu:I,init:I,skia:E\"\n";
const MAX_LINE:usize=1024;


pub fn fixed_property_present(text:&[u8])->bool{
    let mut declarations=text.split_inclusive(|b|*b==b'\n').filter(|line|{
        let i=line.iter().position(|b|*b!=b' '&&*b!=b'\t').unwrap_or(line.len());
        line[i..].strip_prefix(b"androidboot.logcat").is_some_and(|tail|
            tail.first().is_some_and(|b|matches!(b,b' '|b'\t'|b'=')))
    });
    declarations.next()==Some(PROPERTY_LINE)&&declarations.next().is_none()
}

fn word<'a>(input:&mut &'a str)->Option<&'a str>{
    let s=input.trim_start_matches(' ');
    if s.is_empty(){return None;}
    let end=s.find(' ').unwrap_or(s.len());
    *input=&s[end..];
    Some(&s[..end])
}

fn digits(s:&str)->bool{!s.is_empty()&&s.as_bytes().iter().all(u8::is_ascii_digit)}
fn ids(s:&str)->bool{s.len()<=10&&digits(s)&&s.parse::<u32>().is_ok_and(|v|v!=0)}
fn time(s:&str)->bool{
    let Some((clock,ms))=s.split_once('.') else {return false;};
    let mut parts=clock.split(':');
    clock.len()==8 && ms.len()==3&&digits(ms)&&[23u32,59,60].into_iter().all(|cap|{
        parts.next().is_some_and(|v|v.len()==2&&digits(v)&&v.parse::<u32>().is_ok_and(|n|n<=cap))
    })&&parts.next().is_none()
}
fn date(s:&str)->bool{
    let Some((m,d))=s.split_once('-') else{return false;};
    m.len()==2&&d.len()==2&&digits(m)&&digits(d)&&
        m.parse::<u32>().is_ok_and(|v|(1..=12).contains(&v))&&
        d.parse::<u32>().is_ok_and(|v|(1..=31).contains(&v))
}
fn safe(b:&[u8])->bool{b.len()<=MAX_LINE&&b.iter().all(|b|(b' '..=b'~').contains(b))}
fn contains_any(s:&str,list:&[&str])->bool{list.iter().any(|p|s.contains(p))}
fn graphics_name(s:&str)->bool{
    contains_any(s,&["surfaceflinger","renderengine","render engine","hwcomposer","graphics.composer",
        "graphics.allocator","graphics.mapper","gralloc","icomposer","gfxstream","vulkan","egl"])
}
fn progress(s:&str)->bool{
    contains_any(s,&["failed","failure","unavailable","not available","unable","cannot","initializ",
        "starting","started","created","succeeded","unsupported","not supported","not found","missing",
        "fatal","waiting","couldn't","connected","exited","killed","composer","renderengine","driver"])
}

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum Finding { Trace, HardFailure }

fn hvc_row(raw:&[u8])->Option<(&str,&str,String)>{
    let raw=raw.strip_suffix(b"\r").unwrap_or(raw);
    if !safe(raw){return None;}
    let row=std::str::from_utf8(raw).ok()?;
    let mut rest=row;
    if !date(word(&mut rest)?)||!time(word(&mut rest)?)||
        !ids(word(&mut rest)?)||!ids(word(&mut rest)?){return None;}
    let priority=word(&mut rest)?;
    if !matches!(priority,"V"|"D"|"I"|"W"|"E"|"F"){return None;}
    // liblog FORMAT_THREADTIME uses %-8.*s: a minimum width, so
    // long names such as SurfaceFlinger have no space before the colon.
    // Parse the actual delimiter, not a whitespace-separated tag token.
    let (tag,body)=rest.trim_start_matches(' ').split_once(':')?;
    let tag=tag.trim_end_matches(' ');
    if tag.is_empty()||!tag.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'_'|b'-'|b'.'|b'/')){return None;}
    let body=body.trim_start_matches(' ');
    if body.is_empty(){return None;}
    Some((priority,tag,body.to_ascii_lowercase()))
}

// Fixed category strings only: never expose arbitrary message text, IDs,
// addresses or paths into the CI diagnostic artifact.
fn failure_category(raw:&[u8])->Option<&'static str>{
    let (priority,tag,lower)=hvc_row(raw)?;
    let msg=lower.as_str();
    let debug=tag=="DEBUG" && priority=="F" && msg.starts_with("abort message:");
    let core=matches!(tag,"SurfaceFlinger"|"RenderEngine"|"EGL"|"EGL_emulation"|"libEGL") || debug;
    let error=matches!(priority,"E"|"F"|"W");
    if tag=="init" {return service_exit_category(msg);}
    if !error {return None;}
    if tag=="skia" {
        // Pinned QPR2 AHardwareBufferGL.cpp SKIA_LOG_E messages.
        if msg.contains("unsupported texture target type:"){return Some("skia_import_target");}
        if msg.contains("could not create egl image, err ="){return Some("skia_import_egl_image");}
        if msg.contains("gleglimagetargettexture2does failed ("){return Some("skia_import_image_target");}
        if contains_any(msg,&["glbindtexture failed (","glbindtexture("]){return Some("skia_import_bind_texture");}
    }
    if core {
        if contains_any(msg,&["hwc did not hotplug","initial display configuration failed"]) {return Some("hwc_hotplug_missing");}
        if msg.contains("failed to configure the primary display"){return Some("primary_display_config");}
        if msg.contains("primary display is disconnected"){return Some("primary_display_disconnected");}
        if msg.contains("grglmakenativeinterface() failed"){return Some("skia_gl_interface");}
        if msg.contains("grdirectcontext creation failed"){return Some("skia_direct_context");}
        if msg.contains("failed to create a valid texture"){return Some("skia_texture");}
        if contains_any(msg,&["eglcreatewindowsurface","egl_bad_native_window","egl_bad_match","bad native window"]) &&
            contains_any(msg,&["fail","error","bad","unable","cannot"]) {return Some("egl_native_window");}
        if contains_any(msg,&["eglcreateimage","eglimagetarget","egl_bad_parameter","native buffer import"]) &&
            contains_any(msg,&["fail","error","bad","unable","cannot"]) {return Some("egl_image_import");}
        if contains_any(msg,&["no suitable eglconfig found, trying","no suitable eglconfig found; trying"]) {return Some("config_retry");}
        if contains_any(msg,&["no suitable eglconfig","no eglconfig","failed to find egl config","could not find egl config","couldn't find egl config"]) {return Some("config_missing");}
        if msg.contains("eglquerystring")&&contains_any(msg,&["failed","failure","null"]) {return Some("egl_query");}
        if contains_any(msg,&["eglcontext creation failed","failed to create egl context","failed to create context","eglcreatecontext failed","could not create context"]) {return Some("context_create");}
        if contains_any(msg,&["can't create placeholder pbuffer","failed to create pbuffer","eglcreatepbuffersurface failed"]) {return Some("pbuffer_create");}
        if contains_any(msg,&["can't make placeholder pbuffer current","eglmakecurrent failed","failed to make current"]) {return Some("make_current");}
        if contains_any(msg,&["glgetstring failed","glgetstring returned null","failed to query gl string"]) {return Some("gl_string");}
        if contains_any(msg,&["failed to initialize egl","couldn't initialize egl","unable to initialize egl","eglinitialize failed"]) {return Some("egl_init");}
        if contains_any(msg,&["failed to initialize renderengine","failed to create renderengine","renderengine initialization failure","failed to initialize surfaceflinger"]) {return Some("renderengine");}
    }
    if matches!(tag,"HostConnection"|"GFXSTREAM"|"gfxstream"|"EGL_emulation")&&
        contains_any(msg,&["failed to establish connection with the host","failed to connect to opengles pipe","failed to get rendercontrol encoder","host connection failed"]) {
        return Some("host_connection");
    }
    let hwc=matches!(tag,"hwc"|"RanchuHwc");
    let allocator=matches!(tag,"mapper.ranchu"|"allocator-service.ranchu");
    if hwc&&contains_any(msg,&["failed","failure","unable","cannot","could not"]) {
        if contains_any(msg,&["failed to allocate drm ahb","swapchain","swap chain"]) {return Some("hwc_swapchain");}
        if contains_any(msg,&["set display pose","setdisplaypose","setting host display pose"]) {return Some("hwc_pose");}
        if contains_any(msg,&["create display","createdisplay","creating host display"]) {return Some("hwc_display_create");}
    }
    if allocator&&contains_any(msg,&["failed","failure","unable","cannot","could not","error"]) {
        if contains_any(msg,&["import","map buffer","mapping buffer"]) {return Some("gralloc_import");}
        if contains_any(msg,&["allocat","buffer"]) {return Some("gralloc_allocate");}
    }
    if debug&&graphics_name(msg){return Some("graphics_abort");}
    if (core||hwc||allocator||tag=="servicemanager"||tag=="AndroidRuntime")&&
        contains_any(msg,&["failed","failure","unable","cannot","not found","unavailable"]) {
        if contains_any(msg,&["graphics.allocator","graphics.mapper","gralloc"]) {return Some("gralloc");}
        if contains_any(msg,&["graphics.composer","hwcomposer","icomposer","composer service"]) {return Some("composer");}
    }
    None
}

// Distinguish service exit from successful start or normal shutdown. We do
// not infer a crash from repeated host color-buffer allocations.
fn service_exit_category(lower:&str)->Option<&'static str>{
    if !lower.contains("service ") {return None;}
    let nonzero=lower.split_once("exited with status ").is_some_and(|(_,tail)|
        tail.split_ascii_whitespace().next().is_some_and(|n|n.trim_end_matches(',').parse::<i32>().is_ok_and(|v|v!=0)));
    let signalled=lower.contains("killed by signal ")||lower.contains("received signal ");
    if !(nonzero||signalled){return None;}
    if contains_any(lower,&["'surfaceflinger'","\"surfaceflinger\""]){return Some("surfaceflinger_exit");}
    if contains_any(lower,&["hwcomposer","graphics.composer","vendor.hwcomposer","composer3-service"]){return Some("hwc_service_exit");}
    if contains_any(lower,&["graphics.allocator","allocator-service.ranchu","graphics.mapper","mapper.ranchu"]){return Some("allocator_service_exit");}
    None
}
// Exact QPR2 GaneshBackendTexture fatal. Retain dimensions/format only,
/// never the pointer or other arbitrary guest message text.
fn skia_texture_detail(raw:&[u8])->Option<(u32,u32,u32,u32,u32)>{
    let (priority,tag,lower)=hvc_row(raw)?;
    if priority!="F"||!matches!(tag,"RenderEngine"|"SurfaceFlinger"|"DEBUG"){return None;}
    let msg=if tag=="DEBUG"{lower.strip_prefix("abort message: '")?.strip_suffix("'")?}else{lower.as_str()};
    let a=msg.strip_prefix("failed to create a valid texture. [")?;
    let (address,tail)=a.split_once("]:[")?;
    if !(address=="(nil)"||address.strip_prefix("0x").is_some_and(|v|!v.is_empty()&&v.len()<=16&&v.bytes().all(|b|b.is_ascii_hexdigit()))){return None;}
    let (wh,tail)=tail.split_once("] isprotected:")?;
    let (width,height)=wh.split_once(',')?;
    let (protected,tail)=tail.split_once(" iswriteable:")?;
    let (writable,format)=tail.split_once(" format:")?;
    let parse=|v:&str|if digits(v)&&v.len()<=10{v.parse::<u32>().ok()}else{None};
    let (w,h,p,u,f)=(parse(width)?,parse(height)?,parse(protected)?,parse(writable)?,parse(format)?);
    (w<=65536&&h<=65536&&p<=1&&u<=1).then_some((w,h,p,u,f))
}
fn milestone(raw:&[u8])->Option<&'static str>{
    let (priority,tag,lower)=hvc_row(raw)?;
    if priority!="I"{return None;}
    match tag {
        "RenderEngine" if lower.starts_with("opengl es informations:")=>Some("renderengine_gl_info"),
        "RanchuHwc" if lower.starts_with("primary display config:")=>Some("hwc_primary_config"),
        _=>None,
    }
}
fn hvc_finding(raw:&[u8])->Option<Finding>{
    let (priority,tag,lower)=hvc_row(raw)?;
    if tag=="init" {
        return service_exit_category(&lower).map(|c|if c=="surfaceflinger_exit"{Finding::HardFailure}else{Finding::Trace});
    }
    if tag=="DEBUG" {
        return (priority=="F"&&lower.starts_with("abort message: ")&&graphics_name(&lower))
            .then_some(Finding::Trace);
    }
    if matches!(priority,"V"|"D") {
        return (tag=="libEGL"&&contains_any(&lower,&["loaded /","unable to load","failed to load"]))
            .then_some(Finding::Trace);
    }
    let dedicated=matches!(tag,"SurfaceFlinger"|"RenderEngine"|"HostConnection"|"hwc"|"gfxstream"|"GFXSTREAM"|
        "vulkan"|"EGL"|"EGL_emulation"|"libEGL"|"RanchuHwc"|"mapper.ranchu"|"allocator-service.ranchu");
    if !(dedicated || (matches!(tag,"AndroidRuntime"|"servicemanager") && graphics_name(&lower))) ||
        !progress(&lower)
    {return None;}
    // Expected fallback warnings (e.g. an unavailable optional Vulkan extension)
    // are useful diagnostics but cannot terminate the bounded observation early.
    let core=matches!(tag,"SurfaceFlinger"|"RenderEngine");
    let terminal=core&&(priority=="F" || (priority=="E"&&contains_any(&lower,&[
        "failed to initialize egl","failed to initialize renderengine","failed to create renderengine",
        "couldn't initialize egl","unable to initialize egl","failed to initialize surfaceflinger",
    ])));
    Some(if terminal{Finding::HardFailure}else{Finding::Trace})
}
fn com1_finding(body:&str)->Option<Finding>{
    if !safe(body.as_bytes()){return None;}
    let lower=body.to_ascii_lowercase();
    if !body.starts_with("init: ")||!graphics_name(&lower)||
        !contains_any(&lower,&["starting service ","started service ","service ","interface_start"])
    {return None;}
    let compositor=contains_any(&lower,&["'surfaceflinger'","\"surfaceflinger\""]);
    let nonzero=lower.split_once("exited with status ").is_some_and(|(_,tail)|
        tail.split_ascii_whitespace().next().is_some_and(|n|n.parse::<i32>().is_ok_and(|v|v!=0)));
    let hard=compositor&&(nonzero||lower.contains("killed by signal "));
    Some(if hard{Finding::HardFailure}else{Finding::Trace})
}

#[derive(Default)]
pub struct Graphics{
    line:Vec<u8>,
    overflow:bool,
    hvc_bytes:u64,
    hvc_lines:u64,
    parsed:u64,
    selected:u64,
    overlong:u64,
    com1_lines:u64,
    failed:bool,
    categories:std::collections::BTreeSet<&'static str>,
    milestones:std::collections::BTreeSet<&'static str>,
    texture_failures:std::collections::BTreeSet<(u32,u32,u32,u32,u32)>,
}
impl Graphics{
    fn category(&mut self,category:&'static str) {
        if self.categories.insert(category) {
            eprintln!("AOSP stock graphics failure category: {category}");
        }
    }
    pub fn hvc(&mut self,b:&[u8]){
        self.hvc_bytes=self.hvc_bytes.saturating_add(b.len() as u64);
        for &v in b{
            if v==b'\n'{
                self.hvc_lines=self.hvc_lines.saturating_add(1);
                if self.overflow {self.overlong=self.overlong.saturating_add(1);}
                else {
                    if hvc_row(&self.line).is_some(){self.parsed=self.parsed.saturating_add(1);}
                    let category=failure_category(&self.line);
                    let finding=hvc_finding(&self.line);
                    if let Some(detail)=skia_texture_detail(&self.line){
                        if self.texture_failures.len()<16&&self.texture_failures.insert(detail){
                            let (width,height,protected,writable,format)=detail;
                            eprintln!("AOSP stock Skia texture failure: width={width} height={height} protected={protected} writable={writable} format={format}");
                        }
                    }
                    let stage=milestone(&self.line);
                    if let Some(stage)=stage{if self.milestones.insert(stage){eprintln!("AOSP stock graphics milestone: {stage}");}}
                    if category.is_some()||finding.is_some()||stage.is_some(){self.selected=self.selected.saturating_add(1);}
                    if let Some(category)=category{self.category(category);}
                    if let Some(event)=finding{self.failed|=event==Finding::HardFailure;}
                }
                self.line.clear();self.overflow=false;
            }else if self.line.len()<MAX_LINE {self.line.push(v);}
            else{self.overflow=true;}
        }
    }
    pub fn com1(&mut self,body:&str){
        self.com1_lines=self.com1_lines.saturating_add(1);
        if safe(body.as_bytes())&&body.starts_with("init: "){
            if let Some(category)=service_exit_category(&body.to_ascii_lowercase()){self.category(category);}
        }
        if let Some(event)=com1_finding(body){
            if event==Finding::HardFailure{self.category("surfaceflinger_exit");}
            self.failed|=event==Finding::HardFailure;
        }
    }
    pub fn report(&self){
        eprintln!("AOSP stock graphics log diagnostic: hvc-bytes={} hvc-lines={} parsed={} selected={} overlong={} com1-lines={}",
            self.hvc_bytes,self.hvc_lines,self.parsed,self.selected,self.overlong,self.com1_lines);
    }
    pub fn hard_failure_seen(&self)->bool{self.failed}
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn exact_filter_distinct_from_vold_only_and_rejects_duplicate(){
        assert!(fixed_property_present(PROPERTY_LINE));
        assert!(!fixed_property_present(b"androidboot.logcat = \"*:S,vold:I\"\n"));
        let mut duplicate=PROPERTY_LINE.to_vec();
        duplicate.extend_from_slice(b" androidboot.logcat=\"*:V\"\n");
        assert!(!fixed_property_present(&duplicate));
    }
    #[test]
    fn selected_real_graphics_messages_separate_hard_failure_from_optional_warning(){
        let fmt=|tag:&str,priority:&str,msg:&str| format!("12-20 00:12:17.291   712   717 {priority} {tag:8}: {msg}");
        let hard=fmt("SurfaceFlinger","E","Failed to initialize EGL");
        assert_eq!(hvc_finding(hard.as_bytes()),Some(Finding::HardFailure));
        let backend=fmt("GFXSTREAM","E","Failed to connect to opengles pipe");
        assert_eq!(hvc_finding(backend.as_bytes()),Some(Finding::Trace));
        assert_eq!(hvc_finding(fmt("DEBUG","F","Abort message: 'Failed to initialize EGL'").as_bytes()),Some(Finding::Trace));
        assert!(hvc_finding(fmt("DEBUG","F","unrelated abort detail EGL").as_bytes()).is_none());
        let runtime=fmt("AndroidRuntime","E","RenderEngine initialization failure");
        assert_eq!(hvc_finding(runtime.as_bytes()),Some(Finding::Trace));
        let warning=fmt("vulkan","W","optional feature not supported");
        assert_eq!(hvc_finding(warning.as_bytes()),Some(Finding::Trace));
        assert!(hvc_finding(fmt("vold","I","No EGL available").as_bytes()).is_none());
        assert!(hvc_finding(fmt("AndroidRuntime","E","private app failure").as_bytes()).is_none());
        assert!(hvc_finding(fmt("SurfaceFlinger","E","EGL error\x1b").as_bytes()).is_none());
        assert_eq!(failure_category(fmt("RenderEngine","W","no suitable EGLConfig found, trying a simpler query").as_bytes()),Some("config_retry"));
        assert_eq!(failure_category(fmt("RenderEngine","F","no suitable EGLConfig found, giving up").as_bytes()),Some("config_missing"));
        assert_eq!(failure_category(fmt("DEBUG","F","Abort message: 'EGLContext creation failed'").as_bytes()),Some("context_create"));
        assert_eq!(failure_category(fmt("RenderEngine","F","can't create placeholder pbuffer").as_bytes()),Some("pbuffer_create"));
        assert_eq!(failure_category(fmt("RenderEngine","F","can't make placeholder pbuffer current").as_bytes()),Some("make_current"));
        assert_eq!(failure_category(fmt("vold","I","no suitable EGLConfig found, giving up").as_bytes()),None);
        assert_eq!(failure_category(fmt("RenderEngine","I","no suitable EGLConfig found, giving up").as_bytes()),None);
        let mut g=Graphics::default();
        g.hvc(hard.as_bytes());
        assert!(!g.hard_failure_seen());
        g.hvc(b"\r\n");
        assert!(g.hard_failure_seen());
        assert_eq!(g.categories.iter().copied().collect::<Vec<_>>(),vec!["egl_init"]);
        g.hvc(hard.as_bytes());g.hvc(b"\n");assert_eq!(g.categories.len(),1);
        assert_eq!(com1_finding("init: Service 'surfaceflinger' (pid 71) exited with status 1"),Some(Finding::HardFailure));
        assert_eq!(com1_finding("init: Service 'surfaceflinger' (pid 71) exited with status 0"),Some(Finding::Trace));
        assert!(com1_finding("init: starting service 'unrelated'").is_none());
        assert_eq!(failure_category(fmt("SurfaceFlinger","F","Initial display configuration failed: HWC did not hotplug").as_bytes()),Some("hwc_hotplug_missing"));
        assert_eq!(failure_category(fmt("RanchuHwc","E","Failed to create swapchain").as_bytes()),Some("hwc_swapchain"));
        assert_eq!(failure_category(fmt("allocator-service.ranchu","E","Failed to allocate buffer").as_bytes()),Some("gralloc_allocate"));
        assert_eq!(failure_category(fmt("mapper.ranchu","E","Failed to import buffer").as_bytes()),Some("gralloc_import"));
        assert_eq!(failure_category(fmt("EGL_emulation","E","eglCreateWindowSurface failed").as_bytes()),Some("egl_native_window"));
        assert_eq!(failure_category(fmt("init","I","Service 'vendor.hwcomposer' (pid 81) killed by signal 6").as_bytes()),Some("hwc_service_exit"));
        assert_eq!(failure_category(fmt("init","I","Service 'vendor.hwcomposer' (pid 81) exited with status 0").as_bytes()),None);
        assert!(hvc_row(b"12-20 00:12:17.291   712   717 E Fake Tag: no suitable EGLConfig").is_none());
        assert_eq!(g.hvc_lines,2);assert_eq!(g.parsed,2);assert_eq!(g.selected,2);
        assert_eq!(failure_category(fmt("RenderEngine","F","GrGLMakeNativeInterface() failed").as_bytes()),Some("skia_gl_interface"));
        assert_eq!(failure_category(fmt("DEBUG","F","Abort message: 'GrDirectContext creation failed'").as_bytes()),Some("skia_direct_context"));
        assert_eq!(failure_category(fmt("RanchuHwc","E","Failed to allocate drm ahb").as_bytes()),Some("hwc_swapchain"));
        let mut long=vec![b'x';MAX_LINE+1];long.push(b'\n');g.hvc(&long);
        assert_eq!(g.overlong,1);assert_eq!(g.parsed,2);
        assert_eq!(milestone(fmt("RenderEngine","I","OpenGL ES informations:").as_bytes()),Some("renderengine_gl_info"));
        assert_eq!(milestone(fmt("RanchuHwc","I","primary display config: ...").as_bytes()),Some("hwc_primary_config"));
        assert!(milestone(fmt("unrelated","I","primary display config: ...").as_bytes()).is_none());
        let fat="Failed to create a valid texture. [0x1234]:[128,128] isProtected:0 isWriteable:1 format:1";
        assert_eq!(skia_texture_detail(fmt("RenderEngine","F",fat).as_bytes()),Some((128,128,0,1,1)));
        assert_eq!(skia_texture_detail(fmt("DEBUG","F",&format!("Abort message: '{fat}'")).as_bytes()),Some((128,128,0,1,1)));
        assert!(skia_texture_detail(fmt("vold","F",fat).as_bytes()).is_none());
        assert!(skia_texture_detail(fmt("RenderEngine","F",&format!("{fat} raw")).as_bytes()).is_none());
        assert_eq!(failure_category(fmt("skia","E","[skia] ** ERROR ** Could not create EGL image, err = (0x300c)").as_bytes()),Some("skia_import_egl_image"));
        assert_eq!(failure_category(fmt("skia","E","glEGLImageTargetTexture2DOES failed (0x502)").as_bytes()),Some("skia_import_image_target"));
        assert_eq!(failure_category(fmt("skia","E","glBindTexture failed (0x502)").as_bytes()),Some("skia_import_bind_texture"));
        assert!(failure_category(fmt("unrelated","E","glBindTexture failed (0x502)").as_bytes()).is_none());

    }
}

