//! Native Rust VMM milestones: fixed x86 guest and trusted Linux PID 1 fixture via KVM.
use std::{
    env,
    ffi::{OsStr,OsString},
    path::Path,
    process, thread,
    time::{Duration, Instant},
};

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod linux_kvm;

const HELP: &str = "\
Android Agent native VMM (Linux x86-64)
  doctor  Verify /dev/kvm access and API version.
  smoke   Execute a fixed x86 guest; verify its port write(s) and halt.
  linux-smoke --kernel BZIMAGE --initramfs NEWC
          Direct-boot the trusted Linux fixture and verify PID 1.
  aosp-init-smoke --kernel BZIMAGE --initramfs NEWC
          Observe the trusted AOSP /init first-stage startup line on guest COM1.
  storage-smoke --kernel BZIMAGE --initramfs NEWC --disk RAW
          Prove guest reads from a bounded read-only VirtIO MMIO block fixture.
  pci-storage-smoke --kernel BZIMAGE --initramfs NEWC --disk RAW
          Prove guest reads through modern VirtIO PCI from a bounded read-only file.
  pci-address-space-smoke --kernel BZIMAGE --initramfs NEWC
  pci-gpu-smoke --kernel BZIMAGE --initramfs NEWC [--output NEW_RGBA]
          Verify a real Linux DRM page flip and exact VirtIO GPU scanout.
  goldfish-host-draw-smoke --kernel BZIMAGE --initramfs NEWC --pattern-a|--pattern-b|--holdout
  goldfish-fbo-smoke --kernel BZIMAGE --initramfs NEWC --pattern-a|--pattern-b|--holdout
  goldfish-config-smoke --kernel BZIMAGE --initramfs NEWC --pattern-a|--pattern-b|--holdout
  goldfish-texture-smoke --kernel BZIMAGE --initramfs NEWC --pattern-a|--pattern-b|--holdout
  goldfish-triangle-smoke --kernel BZIMAGE --initramfs NEWC --pattern-a|--pattern-b|--holdout
  goldfish-render-smoke --kernel BZIMAGE --initramfs NEWC --pattern-a|--pattern-b|--holdout
  goldfish-pipe-smoke --kernel BZIMAGE --initramfs NEWC [--holdout]
          Verify Goldfish v2 transport and IRQ through a dedicated Linux test service (no graphics).
  pci-touch-smoke --kernel BZIMAGE --initramfs NEWC [--holdout]
          Verify one fixed VirtIO PCI touch gesture through Linux guest evdev.
  pci-console-smoke --kernel BZIMAGE --initramfs NEWC
          Verify diagnostic output on a Linux guest's second VirtIO PCI console.
  aosp-pci-probe --kernel BZIMAGE --initramfs NEWC --disk RAW
          Observe AOSP /init and a genuine read of the system disk GPT over VirtIO PCI.

  pci-dual-storage-smoke --kernel BZIMAGE --initramfs NEWC --disk RAW --metadata SCRATCH
          Prove read-only stock disk plus independent scratch read/write/flush.
  aosp-mount-probe --kernel BZIMAGE --initramfs BOOTCONFIG_NEWC --disk RAW --metadata SCRATCH
          Observe stock first-stage AOSP metadata, system, and vendor filesystem mount logs.
  aosp-second-stage-probe --kernel BZIMAGE --initramfs BOOTCONFIG_NEWC --disk RAW --metadata SCRATCH
          Observe stock AOSP init reach its second stage, independently of exact mount logs.
  aosp-data-probe --kernel BZIMAGE --initramfs BOOTCONFIG_NEWC --disk RAW --metadata SCRATCH --userdata SCRATCH --cache SCRATCH
          Continue stock boot and look for a successful late /data mount via device mapper.
  aosp-hvc-data-probe --kernel BZIMAGE --initramfs BOOTCONFIG_NEWC --disk RAW --metadata SCRATCH --userdata SCRATCH --cache SCRATCH
          Verify an exact successful /data mount logged by stock vold over output-only HVC1.
  aosp-gpu-probe --kernel BZIMAGE --initramfs BOOTCONFIG_NEWC --disk RAW --metadata SCRATCH --userdata SCRATCH --cache SCRATCH
          Verify stock AOSP HVC1 /data and actual GPU control I/O; observe bounded graphics diagnostics.
  aosp-host-gles-probe --kernel BZIMAGE --initramfs BOOTCONFIG_NEWC --disk RAW --metadata SCRATCH --userdata SCRATCH --cache SCRATCH
  aosp-host-context-probe --kernel BZIMAGE --initramfs BOOTCONFIG_NEWC --disk RAW --metadata SCRATCH --userdata SCRATCH --cache SCRATCH
  aosp-host-egl-probe --kernel BZIMAGE --initramfs BOOTCONFIG_NEWC --disk RAW --metadata SCRATCH --userdata SCRATCH --cache SCRATCH
  aosp-address-service-probe --kernel BZIMAGE --initramfs BOOTCONFIG_NEWC --disk RAW --metadata SCRATCH --userdata SCRATCH --cache SCRATCH
  aosp-address-space-probe --kernel BZIMAGE --initramfs BOOTCONFIG_NEWC --disk RAW --metadata SCRATCH --userdata SCRATCH --cache SCRATCH
  aosp-host-visual-probe --kernel BZIMAGE --initramfs BOOTCONFIG_NEWC --disk RAW --metadata SCRATCH --userdata SCRATCH --cache SCRATCH --output NEW_RGBA
  aosp-visual-probe --kernel BZIMAGE --initramfs BOOTCONFIG_NEWC --disk RAW --metadata SCRATCH --userdata SCRATCH --cache SCRATCH --output NEW_RGBA
  aosp-egl-bootstrap-probe --kernel BZIMAGE --initramfs BOOTCONFIG_NEWC --disk RAW --metadata SCRATCH --userdata SCRATCH --cache SCRATCH
  aosp-render-bootstrap-probe --kernel BZIMAGE --initramfs BOOTCONFIG_NEWC --disk RAW --metadata SCRATCH --userdata SCRATCH --cache SCRATCH
  aosp-goldfish-probe --kernel BZIMAGE --initramfs BOOTCONFIG_NEWC --disk RAW --metadata SCRATCH --userdata SCRATCH --cache SCRATCH
          Add ACPI and observe the exact stock opengles pipe request with zero service replies.

Only the explicit regular scratch image is writable. No complete Android boot,
network, hardware passthrough, or third-party emulator runtime.";

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn doctor() -> Result<(), String> {
    let version = linux_kvm::doctor().map_err(|e| e.to_string())?;
    println!("KVM_API_VERSION={version}");
    Ok(())
}
#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
fn doctor() -> Result<(), String> {
    Err("native VMM is supported only on Linux x86-64".into())
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn worker() -> Result<(), String> {
    linux_kvm::arm_deadline(4);
    linux_kvm::smoke().map_err(|e| e.to_string())
}
#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
fn worker() -> Result<(), String> { doctor() }

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn linux_worker(kernel:&OsStr,initramfs:&OsStr) -> Result<(), String> {
    linux_kvm::arm_deadline(44);
    linux_kvm::boot_fixture(Path::new(kernel),Path::new(initramfs)).map_err(|e|e.to_string())
}
#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
fn linux_worker(_kernel:&OsStr,_initramfs:&OsStr) -> Result<(), String> { doctor() }

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn aosp_worker(kernel: &OsStr, initramfs: &OsStr) -> Result<(), String> {
    linux_kvm::arm_deadline(54);
    linux_kvm::boot_aosp_fixture(Path::new(kernel), Path::new(initramfs))
        .map_err(|e| e.to_string())
}
#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
fn aosp_worker(_kernel: &OsStr, _initramfs: &OsStr) -> Result<(), String> { doctor() }

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn storage_worker(kernel: &OsStr, initramfs: &OsStr, disk: &OsStr) -> Result<(), String> {
    linux_kvm::arm_deadline(64);
    linux_kvm::boot_storage_fixture(Path::new(kernel), Path::new(initramfs), Path::new(disk))
        .map_err(|e| e.to_string())
}
#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
fn storage_worker(_kernel: &OsStr, _initramfs: &OsStr, _disk: &OsStr) -> Result<(), String> {
    doctor()
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn pci_storage_worker(kernel: &OsStr, initramfs: &OsStr, disk: &OsStr) -> Result<(), String> {
    linux_kvm::arm_deadline(64);
    linux_kvm::boot_pci_storage_fixture(Path::new(kernel), Path::new(initramfs), Path::new(disk))
        .map_err(|e| e.to_string())
}
#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
fn pci_storage_worker(_kernel: &OsStr, _initramfs: &OsStr, _disk: &OsStr) -> Result<(), String> {
    doctor()
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn aosp_pci_worker(kernel: &OsStr, initramfs: &OsStr, disk: &OsStr) -> Result<(), String> {
    linux_kvm::arm_deadline(64);
    linux_kvm::boot_aosp_pci_probe(Path::new(kernel), Path::new(initramfs), Path::new(disk))
        .map_err(|e| e.to_string())
}
#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
fn aosp_pci_worker(_kernel: &OsStr, _initramfs: &OsStr, _disk: &OsStr) -> Result<(), String> {
    doctor()
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn dual_worker(kernel: &OsStr, initramfs: &OsStr, disk: &OsStr, scratch: &OsStr, mode: &str) -> Result<(), String> {
    linux_kvm::arm_deadline(if mode != "linux" { 104 } else { 64 });
    let (kernel, initramfs, disk, scratch) = (Path::new(kernel),Path::new(initramfs),Path::new(disk),Path::new(scratch));
    match mode {
        "mount" => linux_kvm::boot_aosp_mount_probe(kernel,initramfs,disk,scratch,false),
        "second" => linux_kvm::boot_aosp_mount_probe(kernel,initramfs,disk,scratch,true),
        _ => linux_kvm::boot_pci_dual_storage(kernel,initramfs,disk,scratch),
    }.map_err(|e| e.to_string())
}
#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
fn dual_worker(_kernel: &OsStr, _initramfs: &OsStr, _disk: &OsStr, _scratch: &OsStr, _mode: &str) -> Result<(), String> {
    doctor()
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn visual_worker(k:&OsStr,i:&OsStr,d:&OsStr,m:&OsStr,u:&OsStr,c:&OsStr,out:&OsStr,host:bool)->Result<(),String> {
    linux_kvm::arm_deadline(194);
    let [k,i,d,m,u,c,out]=[k,i,d,m,u,c,out].map(Path::new);
    if host {linux_kvm::boot_aosp_host_visual_probe(k,i,d,m,u,c,out)}else{linux_kvm::boot_aosp_visual_probe(k,i,d,m,u,c,out)}.map_err(|e|e.to_string())
}
#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
fn visual_worker(_k:&OsStr,_i:&OsStr,_d:&OsStr,_m:&OsStr,_u:&OsStr,_c:&OsStr,_out:&OsStr,_host:bool)->Result<(),String> {doctor()}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn data_worker(k:&OsStr,i:&OsStr,d:&OsStr,m:&OsStr,u:&OsStr,c:&OsStr,mode:&str)->Result<(),String> {
    linux_kvm::arm_deadline(194);
    let [k,i,d,m,u,c]=[k,i,d,m,u,c].map(Path::new);
    if mode=="address-service" {linux_kvm::boot_aosp_address_service_probe(k,i,d,m,u,c)}
    else if mode=="address-space" {linux_kvm::boot_aosp_address_space_probe(k,i,d,m,u,c)}
    else if mode=="host-gles" {linux_kvm::boot_aosp_host_gles_probe(k,i,d,m,u,c)}
    else if mode=="host-context" {linux_kvm::boot_aosp_host_context_probe(k,i,d,m,u,c)}
    else if mode=="host-egl" {linux_kvm::boot_aosp_host_egl_probe(k,i,d,m,u,c)}
    else if mode=="egl-bootstrap" {linux_kvm::boot_aosp_egl_bootstrap_probe(k,i,d,m,u,c)}
    else if mode=="render-bootstrap" {linux_kvm::boot_aosp_render_bootstrap_probe(k,i,d,m,u,c)}
    else if mode=="goldfish" {linux_kvm::boot_aosp_goldfish_probe(k,i,d,m,u,c)}
    else if mode=="gpu" {linux_kvm::boot_aosp_gpu_probe(k,i,d,m,u,c)}
    else {linux_kvm::boot_aosp_data_probe(k,i,d,m,u,c,mode=="hvc")}
        .map_err(|e|e.to_string())
}
#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
fn data_worker(_k:&OsStr,_i:&OsStr,_d:&OsStr,_m:&OsStr,_u:&OsStr,_c:&OsStr,_mode:&str)->Result<(),String> {
    doctor()
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn address_space_worker(kernel:&OsStr,initramfs:&OsStr)->Result<(),String> {
    linux_kvm::arm_deadline(64);
    linux_kvm::boot_pci_address_space_smoke(Path::new(kernel),Path::new(initramfs)).map_err(|e|e.to_string())
}
#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
fn address_space_worker(_kernel:&OsStr,_initramfs:&OsStr)->Result<(),String> {doctor()}
fn address_space_bounded(kernel:&OsStr,initramfs:&OsStr)->Result<(),String> {
    bounded("--internal-pci-address-space-smoke-worker",&[kernel,initramfs],66)?;
    println!("GOLDFISH_ADDRESS_SPACE_SMOKE=PASS");
    Ok(())
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn console_worker(kernel:&OsStr,initramfs:&OsStr)->Result<(),String> {
    linux_kvm::arm_deadline(44);
    linux_kvm::boot_pci_console_smoke(Path::new(kernel),Path::new(initramfs)).map_err(|e|e.to_string())
}
#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
fn console_worker(_kernel:&OsStr,_initramfs:&OsStr)->Result<(),String> {doctor()}

fn console_bounded(kernel:&OsStr,initramfs:&OsStr)->Result<(),String> {
    bounded("--internal-pci-console-smoke-worker",&[kernel,initramfs],46)?;
    println!("GUEST_VIRTIO_PCI_CONSOLE_HVC1=PASS");
    println!("PCI_CONSOLE_SMOKE=PASS");
    Ok(())
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn gpu_worker(kernel:&OsStr,initramfs:&OsStr,output:Option<&OsStr>)->Result<(),String> {
    linux_kvm::arm_deadline(64);
    linux_kvm::boot_pci_gpu_smoke(Path::new(kernel),Path::new(initramfs),output.map(Path::new))
        .map_err(|e|e.to_string())
}
#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
fn gpu_worker(_kernel:&OsStr,_initramfs:&OsStr,_output:Option<&OsStr>)->Result<(),String> {doctor()}

fn gpu_bounded(values:&[OsString])->Result<(),String> {
    let (base,output)=match values {
        [base @ ..,flag,out] if flag=="--output" => (base,Some(out.as_os_str())),
        _=>(values,None),
    };
    let (k,i)=fixture_args(base)?;
    let mut args=vec![k,i];
    args.extend(output);
    bounded("--internal-pci-gpu-smoke-worker",&args,66)?;
    println!("GUEST_VIRTIO_PCI_GPU_FRAME=PASS");
    println!("PCI_GPU_SMOKE=PASS");
    Ok(())
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn touch_worker(kernel:&OsStr,initramfs:&OsStr,holdout:bool)->Result<(),String> {
    linux_kvm::arm_deadline(44);
    linux_kvm::boot_pci_touch_smoke(Path::new(kernel),Path::new(initramfs),holdout).map_err(|e|e.to_string())
}
#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
fn touch_worker(_kernel:&OsStr,_initramfs:&OsStr,_holdout:bool)->Result<(),String> {doctor()}

fn touch_bounded(values:&[OsString])->Result<(),String> {
    let (base,holdout)=match values {
        [base @ ..,flag] if flag=="--holdout" => (base,Some(flag.as_os_str())),
        _=>(values,None),
    };
    let (k,i)=fixture_args(base)?;
    let mut args=vec![k,i];
    args.extend(holdout);
    bounded("--internal-pci-touch-smoke-worker",&args,46)?;
    if holdout.is_some() {return Err("VirtIO touch negative fixture unexpectedly passed".into());}
    println!("GUEST_VIRTIO_PCI_TOUCH=PASS");
    println!("PCI_TOUCH_SMOKE=PASS");
    Ok(())
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn goldfish_worker(kernel:&OsStr,initramfs:&OsStr,holdout:bool)->Result<(),String> {
    linux_kvm::arm_deadline(64);
    linux_kvm::boot_goldfish_pipe_smoke(Path::new(kernel),Path::new(initramfs),holdout).map_err(|e|e.to_string())
}
#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
fn goldfish_worker(_kernel:&OsStr,_initramfs:&OsStr,_holdout:bool)->Result<(),String> {doctor()}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn goldfish_render_worker(kernel:&OsStr,initramfs:&OsStr,flag:&OsStr)->Result<(),String> {
    let pattern=if flag=="--pattern-a" {0} else if flag=="--pattern-b" {1} else if flag=="--holdout" {2} else {return Err("invalid renderer fixture pattern".into());};
    linux_kvm::arm_deadline(64);
    linux_kvm::boot_goldfish_render_smoke(Path::new(kernel),Path::new(initramfs),pattern).map_err(|e|e.to_string())
}
#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
fn goldfish_render_worker(_kernel:&OsStr,_initramfs:&OsStr,_flag:&OsStr)->Result<(),String> {doctor()}

fn goldfish_render_bounded(values:&[OsString])->Result<(),String> {
    let [base @ ..,flag]=values else {return Err("select an explicit renderer fixture pattern".into());};
    if flag!="--pattern-a" && flag!="--pattern-b" && flag!="--holdout" {return Err("invalid renderer fixture pattern".into());}
    let (k,i)=fixture_args(base)?;
    bounded("--internal-goldfish-render-smoke-worker",&[k,i,flag.as_os_str()],66)?;
    if flag=="--holdout" {return Err("Goldfish renderer holdout unexpectedly passed".into());}
    println!("GOLDFISH_RENDER_SMOKE=PASS");
    Ok(())
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn goldfish_triangle_worker(kernel:&OsStr,initramfs:&OsStr,flag:&OsStr)->Result<(),String> {
    let pattern=if flag=="--pattern-a" {0} else if flag=="--pattern-b" {1} else if flag=="--holdout" {2} else {return Err("invalid triangle fixture pattern".into());};
    linux_kvm::arm_deadline(64);
    linux_kvm::boot_goldfish_triangle_smoke(Path::new(kernel),Path::new(initramfs),pattern).map_err(|e|e.to_string())
}
#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
fn goldfish_triangle_worker(_kernel:&OsStr,_initramfs:&OsStr,_flag:&OsStr)->Result<(),String> {doctor()}

fn goldfish_triangle_bounded(values:&[OsString])->Result<(),String> {
    let [base @ ..,flag]=values else {return Err("select an explicit triangle fixture pattern".into());};
    if flag!="--pattern-a" && flag!="--pattern-b" && flag!="--holdout" {return Err("invalid triangle fixture pattern".into());}
    let (k,i)=fixture_args(base)?;
    bounded("--internal-goldfish-triangle-smoke-worker",&[k,i,flag.as_os_str()],66)?;
    if flag=="--holdout" {return Err("Goldfish triangle holdout unexpectedly passed".into());}
    println!("GOLDFISH_TRIANGLE_SMOKE=PASS");
    Ok(())
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn goldfish_texture_worker(kernel:&OsStr,initramfs:&OsStr,flag:&OsStr)->Result<(),String> {
    let pattern=if flag=="--pattern-a" {0} else if flag=="--pattern-b" {1} else if flag=="--holdout" {2} else {return Err("invalid texture fixture pattern".into());};
    linux_kvm::arm_deadline(64);
    linux_kvm::boot_goldfish_texture_smoke(Path::new(kernel),Path::new(initramfs),pattern).map_err(|e|e.to_string())
}
#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
fn goldfish_texture_worker(_kernel:&OsStr,_initramfs:&OsStr,_flag:&OsStr)->Result<(),String> {doctor()}

fn goldfish_texture_bounded(values:&[OsString])->Result<(),String> {
    let [base @ ..,flag]=values else {return Err("select an explicit texture fixture pattern".into());};
    if flag!="--pattern-a" && flag!="--pattern-b" && flag!="--holdout" {return Err("invalid texture fixture pattern".into());}
    let (k,i)=fixture_args(base)?;
    bounded("--internal-goldfish-texture-smoke-worker",&[k,i,flag.as_os_str()],66)?;
    if flag=="--holdout" {return Err("Goldfish texture holdout unexpectedly passed".into());}
    println!("GOLDFISH_TEXTURE_SMOKE=PASS");
    Ok(())
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn goldfish_config_worker(kernel:&OsStr,initramfs:&OsStr,flag:&OsStr)->Result<(),String> {
    let pattern=if flag=="--pattern-a" {0} else if flag=="--pattern-b" {1} else if flag=="--holdout" {2} else {return Err("invalid config fixture pattern".into());};
    linux_kvm::arm_deadline(64);
    linux_kvm::boot_goldfish_config_smoke(Path::new(kernel),Path::new(initramfs),pattern).map_err(|e|e.to_string())
}
#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
fn goldfish_config_worker(_kernel:&OsStr,_initramfs:&OsStr,_flag:&OsStr)->Result<(),String> {doctor()}

fn goldfish_config_bounded(values:&[OsString])->Result<(),String> {
    let [base @ ..,flag]=values else {return Err("select an explicit config fixture pattern".into());};
    if flag!="--pattern-a" && flag!="--pattern-b" && flag!="--holdout" {return Err("invalid config fixture pattern".into());}
    let (k,i)=fixture_args(base)?;
    bounded("--internal-goldfish-config-smoke-worker",&[k,i,flag.as_os_str()],66)?;
    if flag=="--holdout" {return Err("Goldfish config holdout unexpectedly passed".into());}
    println!("GOLDFISH_CONFIG_SMOKE=PASS");
    Ok(())
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn goldfish_fbo_worker(kernel:&OsStr,initramfs:&OsStr,flag:&OsStr)->Result<(),String> {
    let pattern=if flag=="--pattern-a" {0} else if flag=="--pattern-b" {1} else if flag=="--holdout" {2} else {return Err("invalid FBO fixture pattern".into());};
    linux_kvm::arm_deadline(64);
    linux_kvm::boot_goldfish_fbo_smoke(Path::new(kernel),Path::new(initramfs),pattern).map_err(|e|e.to_string())
}
#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
fn goldfish_fbo_worker(_kernel:&OsStr,_initramfs:&OsStr,_flag:&OsStr)->Result<(),String> {doctor()}

fn goldfish_fbo_bounded(values:&[OsString])->Result<(),String> {
    let [base @ ..,flag]=values else {return Err("select an explicit FBO fixture pattern".into());};
    if flag!="--pattern-a" && flag!="--pattern-b" && flag!="--holdout" {return Err("invalid FBO fixture pattern".into());}
    let (k,i)=fixture_args(base)?;
    bounded("--internal-goldfish-fbo-smoke-worker",&[k,i,flag.as_os_str()],66)?;
    if flag=="--holdout" {return Err("Goldfish FBO holdout unexpectedly passed".into());}
    println!("GOLDFISH_FBO_SMOKE=PASS");
    Ok(())
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn goldfish_host_draw_worker(kernel:&OsStr,initramfs:&OsStr,flag:&OsStr)->Result<(),String> {
    let pattern=if flag=="--pattern-a" {0} else if flag=="--pattern-b" {1} else if flag=="--holdout" {2} else {return Err("invalid host draw fixture pattern".into());};
    linux_kvm::arm_deadline(64);
    linux_kvm::boot_goldfish_host_draw_smoke(Path::new(kernel),Path::new(initramfs),pattern).map_err(|e|e.to_string())
}
#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
fn goldfish_host_draw_worker(_kernel:&OsStr,_initramfs:&OsStr,_flag:&OsStr)->Result<(),String> {doctor()}

fn goldfish_host_draw_bounded(values:&[OsString])->Result<(),String> {
    let [base @ ..,flag]=values else {return Err("select an explicit host draw fixture pattern".into());};
    if flag!="--pattern-a" && flag!="--pattern-b" && flag!="--holdout" {return Err("invalid host draw fixture pattern".into());}
    let (k,i)=fixture_args(base)?;
    bounded("--internal-goldfish-host-draw-smoke-worker",&[k,i,flag.as_os_str()],66)?;
    if flag=="--holdout" {return Err("Goldfish host draw holdout unexpectedly passed".into());}
    println!("GOLDFISH_HOST_DRAW_SMOKE=PASS");
    Ok(())
}

fn goldfish_bounded(values:&[OsString])->Result<(),String> {
    let (base,holdout)=match values {
        [base @ ..,flag] if flag=="--holdout" => (base,Some(flag.as_os_str())),
        _=>(values,None),
    };
    let (k,i)=fixture_args(base)?;
    let mut args=vec![k,i];
    args.extend(holdout);
    bounded("--internal-goldfish-pipe-smoke-worker",&args,66)?;
    if holdout.is_some() {return Err("Goldfish negative fixture unexpectedly passed".into());}
    println!("GUEST_GOLDFISH_PIPE=PASS");
    println!("GOLDFISH_PIPE_SMOKE=PASS");
    Ok(())
}

fn bounded(worker:&str,args:&[&OsStr],seconds:u64)->Result<(),String>{
    // No external emulator executable: this binary's own worker invokes KVM_RUN.
    let exe=env::current_exe().map_err(|e|format!("cannot locate native VMM executable: {e}"))?;
    let mut child=process::Command::new(exe).arg(worker).args(args).stdin(process::Stdio::null())
        .spawn().map_err(|e|format!("cannot start native VMM worker: {e}"))?;
    let deadline=Instant::now()+Duration::from_secs(seconds);
    loop {
        match child.try_wait(){
            Ok(Some(status)) if status.success()=>return Ok(()),
            Ok(Some(status))=>return Err(format!("native KVM worker failed ({status})")),
            Err(e)=>{
                let _=child.kill();let _=child.try_wait();
                return Err(format!("cannot observe native VMM worker: {e}"));
            },
            Ok(None)=>{}
        }
        if Instant::now()>=deadline{
            let _=child.kill();let _=child.try_wait();
            return Err(format!("native KVM worker timed out ({seconds}s)"));
        }
        thread::sleep(Duration::from_millis(15));
    }
}
fn smoke_bounded()->Result<(),String>{
    bounded("--internal-fixed-smoke-worker",&[],5)?;
    println!("GUEST_PIO_MARKER=RUST");
    println!("GUEST_EXIT=HLT");
    println!("KVM_SMOKE=PASS");
    Ok(())
}
fn linux_bounded(kernel:&OsStr,initramfs:&OsStr)->Result<(),String>{
    bounded("--internal-linux-smoke-worker",&[kernel,initramfs],46)?;
    println!("GUEST_PID1=1");
    println!("LINUX_BOOT_SMOKE=PASS");
    Ok(())
}
fn aosp_bounded(kernel: &OsStr, initramfs: &OsStr) -> Result<(), String> {
    bounded("--internal-aosp-init-smoke-worker", &[kernel, initramfs], 56)?;
    println!("AOSP_FIRST_STAGE_INIT=SEEN");
    println!("AOSP_INIT_SMOKE=PASS");
    Ok(())
}
fn storage_bounded(kernel:&OsStr,initramfs:&OsStr,disk:&OsStr)->Result<(),String> {
    bounded("--internal-storage-smoke-worker", &[kernel, initramfs, disk], 66)?;
    println!("GUEST_VIRTIO_BLOCK_READ=PASS");
    println!("STORAGE_SMOKE=PASS");
    Ok(())
}

fn pci_storage_bounded(kernel:&OsStr,initramfs:&OsStr,disk:&OsStr)->Result<(),String> {
    bounded("--internal-pci-storage-smoke-worker", &[kernel, initramfs, disk], 66)?;
    println!("GUEST_VIRTIO_PCI_BLOCK_READ=PASS");
    println!("PCI_STORAGE_SMOKE=PASS");
    Ok(())
}

fn aosp_pci_bounded(kernel: &OsStr, initramfs: &OsStr, disk: &OsStr) -> Result<(), String> {
    bounded("--internal-aosp-pci-probe-worker", &[kernel, initramfs, disk], 66)?;
    println!("AOSP_FIRST_STAGE_INIT=SEEN");
    println!("AOSP_PCI_SYSTEM_GPT_READ=PASS");
    println!("AOSP_PCI_PROBE=PASS");
    Ok(())
}

fn dual_bounded(kernel: &OsStr, initramfs: &OsStr, disk: &OsStr, scratch: &OsStr, command: &OsStr) -> Result<(), String> {
    let args = &[kernel, initramfs, disk, scratch];
    if command == "aosp-mount-probe" {
        bounded("--internal-aosp-mount-probe-worker", args, 106)?;
        println!("AOSP_FIRST_STAGE_INIT=SEEN");
        println!("AOSP_PCI_SYSTEM_GPT_READ=PASS");
        println!("AOSP_PCI_METADATA_IO=SEEN");
        println!("AOSP_METADATA_MOUNT=SEEN");
        println!("AOSP_SYSTEM_MOUNT=SEEN");
        println!("AOSP_VENDOR_MOUNT=SEEN");
        println!("AOSP_MOUNT_PROBE=PASS");
    } else if command == "aosp-second-stage-probe" {
        bounded("--internal-aosp-second-stage-probe-worker", args, 106)?;
        println!("AOSP_FIRST_STAGE_INIT=SEEN");
        println!("AOSP_PCI_SYSTEM_GPT_READ=PASS");
        println!("AOSP_PCI_METADATA_IO=SEEN");
        println!("AOSP_SECOND_STAGE_INIT=SEEN");
        println!("AOSP_SECOND_STAGE_PROBE=PASS");
    } else {
        bounded("--internal-pci-dual-storage-worker", args, 66)?;
        println!("GUEST_VIRTIO_PCI_DUAL_IO=PASS");
        println!("PCI_DUAL_STORAGE_SMOKE=PASS");
    }
    Ok(())
}

fn dual_args(values: &[OsString]) -> Result<(&OsStr,&OsStr,&OsStr,&OsStr), String> {
    let err = || "expected --kernel BZIMAGE --initramfs NEWC --disk RAW --metadata SCRATCH".to_owned();
    let [storage @ .., flag, scratch] = values else { return Err(err()); };
    if flag != "--metadata" { return Err(err()); }
    let (kernel, initramfs, disk) = storage_args(storage).map_err(|_|err())?;
    Ok((kernel,initramfs,disk,scratch))
}

fn data_bounded(values: &[OsString],mode:&str) -> Result<(), String> {
    let err = || "expected --kernel BZIMAGE --initramfs NEWC --disk RAW --metadata SCRATCH --userdata SCRATCH --cache SCRATCH".to_owned();
    let [fixed @ .., userdata_flag, userdata, cache_flag, cache] = values else { return Err(err()); };
    if userdata_flag != "--userdata" || cache_flag != "--cache" { return Err(err()); }
    let (k,i,d,m) = dual_args(fixed).map_err(|_|err())?;
    let worker=match mode {
        "address-service"=>"--internal-aosp-address-service-probe-worker",
        "address-space"=>"--internal-aosp-address-space-probe-worker",
        "host-gles"=>"--internal-aosp-host-gles-probe-worker",
        "host-context"=>"--internal-aosp-host-context-probe-worker",
        "host-egl"=>"--internal-aosp-host-egl-probe-worker",
        "egl-bootstrap"=>"--internal-aosp-egl-bootstrap-probe-worker",
        "render-bootstrap"=>"--internal-aosp-render-bootstrap-probe-worker",
        "goldfish"=>"--internal-aosp-goldfish-probe-worker",
        "gpu"=>"--internal-aosp-gpu-probe-worker",
        "hvc"=>"--internal-aosp-hvc-data-probe-worker",
        _=>"--internal-aosp-data-probe-worker",
    };
    bounded(worker, &[k,i,d,m,userdata,cache], 196)?;
    println!("AOSP_FIRST_STAGE_INIT=SEEN");
    println!("AOSP_PCI_SYSTEM_GPT_READ=PASS");
    println!("AOSP_PCI_METADATA_IO=SEEN");
    println!("AOSP_SECOND_STAGE_INIT=SEEN");
    println!("AOSP_PCI_USERDATA_IO=SEEN");
    println!("AOSP_DATA_MOUNT=SEEN");
    if mode=="address-service" {
        println!("AOSP_DATA_HVC1_EVIDENCE=SEEN");
        println!("AOSP_GPU_CONTROL_QUEUE=PASS");
        println!("AOSP_ADDRESS_SERVICE=PASS");
    } else if mode=="address-space" {
        println!("AOSP_DATA_HVC1_EVIDENCE=SEEN");
        println!("AOSP_GPU_CONTROL_QUEUE=PASS");
        println!("AOSP_ADDRESS_SPACE_DRIVER=PASS");
    } else if mode=="host-gles" {
        println!("AOSP_DATA_HVC1_EVIDENCE=SEEN");
        println!("AOSP_GPU_CONTROL_QUEUE=PASS");
        println!("AOSP_HOST_GLES_ERROR_READ=PASS");
    } else if mode=="host-context" {
        println!("AOSP_DATA_HVC1_EVIDENCE=SEEN");
        println!("AOSP_GPU_CONTROL_QUEUE=PASS");
        println!("AOSP_HOST_EGL_CONTEXT_READ=PASS");
    } else if mode=="host-egl" {
        println!("AOSP_DATA_HVC1_EVIDENCE=SEEN");
        println!("AOSP_GPU_CONTROL_QUEUE=PASS");
        println!("AOSP_HOST_EGL_CONFIG_READ=PASS");
    } else if mode=="egl-bootstrap" {
        println!("AOSP_DATA_HVC1_EVIDENCE=SEEN");
        println!("AOSP_GPU_CONTROL_QUEUE=PASS");
        println!("AOSP_EGL_DIAGNOSTIC_READ=PASS");
    } else if mode=="render-bootstrap" {
        println!("AOSP_DATA_HVC1_EVIDENCE=SEEN");
        println!("AOSP_GPU_CONTROL_QUEUE=PASS");
        println!("AOSP_RENDER_BOOTSTRAP_EXTENSION_READ=PASS");
    } else if mode=="goldfish" {
        println!("AOSP_DATA_HVC1_EVIDENCE=SEEN");
        println!("AOSP_GPU_CONTROL_QUEUE=PASS");
        println!("AOSP_GOLDFISH_REQUEST=SEEN");
        println!("AOSP_GOLDFISH_REPLY_BYTES=0");
        println!("AOSP_GOLDFISH_PROBE=PASS");
    } else if mode=="gpu" {
        println!("AOSP_DATA_HVC1_EVIDENCE=SEEN");
        println!("AOSP_GPU_CONTROL_QUEUE=PASS");
        println!("AOSP_GPU_PROBE=PASS");
    } else if mode=="hvc" {
        println!("AOSP_DATA_HVC1_EVIDENCE=SEEN");
        println!("AOSP_HVC_DATA_PROBE=PASS");
    } else {
        println!("AOSP_DATA_PROBE=PASS");
    }
    Ok(())
}

fn visual_bounded(values:&[OsString],host:bool)->Result<(),String> {
    let err=||"expected --kernel BZIMAGE --initramfs NEWC --disk RAW --metadata SCRATCH --userdata SCRATCH --cache SCRATCH --output NEW_RGBA".to_owned();
    let [fixed @ .., userdata_flag,userdata,cache_flag,cache,out_flag,output]=values else {return Err(err());};
    if userdata_flag!="--userdata" || cache_flag!="--cache" || out_flag!="--output" {return Err(err());}
    let (k,i,d,m)=dual_args(fixed).map_err(|_|err())?;
    let worker=if host {"--internal-aosp-host-visual-probe-worker"}else{"--internal-aosp-visual-probe-worker"};
    bounded(worker,&[k,i,d,m,userdata,cache,output],196)?;
    println!("AOSP_FIRST_STAGE_INIT=SEEN");
    println!("AOSP_PCI_SYSTEM_GPT_READ=PASS");
    println!("AOSP_PCI_METADATA_IO=SEEN");
    println!("AOSP_SECOND_STAGE_INIT=SEEN");
    println!("AOSP_PCI_USERDATA_IO=SEEN");
    println!("AOSP_DATA_MOUNT=SEEN");
    println!("AOSP_DATA_HVC1_EVIDENCE=SEEN");
    println!("AOSP_GPU_CONTROL_QUEUE=PASS");
    println!("AOSP_VISUAL_PROBE=PASS");
    Ok(())
}

fn storage_args(values: &[OsString])->Result<(&OsStr,&OsStr,&OsStr),String>{
    let [kf,kernel,rf,initramfs,df,disk]=values else {
        return Err("expected --kernel BZIMAGE --initramfs NEWC --disk RAW".into());
    };
    if kf!="--kernel" || rf!="--initramfs" || df!="--disk" {
        return Err("expected --kernel BZIMAGE --initramfs NEWC --disk RAW".into());
    }
    Ok((kernel,initramfs,disk))
}

fn fixture_args(values:&[OsString])->Result<(&OsStr,&OsStr),String>{
    match values {
        [k, kernel, i, initramfs] if k=="--kernel" && i=="--initramfs" => Ok((kernel,initramfs)),
        [i, initramfs, k, kernel] if k=="--kernel" && i=="--initramfs" => Ok((kernel,initramfs)),
        _=>Err("expected --kernel BZIMAGE --initramfs NEWC".into()),
    }
}
fn main() -> process::ExitCode {
    let args:Vec<_>=env::args_os().skip(1).collect();
    let answer=match args.as_slice(){
        []=>{println!("{HELP}");Ok(())},
        [p] if p=="help" || p=="--help" || p=="-h"=>{println!("{HELP}");Ok(())},
        [p] if p=="doctor"=>doctor(),
        [p] if p=="smoke"=>smoke_bounded(),
        [p] if p=="--internal-fixed-smoke-worker"=>worker(),
        [p,tail @ ..] if p=="linux-smoke"=>fixture_args(tail).and_then(|(k,i)|linux_bounded(k,i)),
        [p,k,i] if p=="linux-boot"=>linux_bounded(k,i),
        [p,tail @ ..] if p=="aosp-init-smoke"=>fixture_args(tail).and_then(|(k,i)|aosp_bounded(k,i)),
        [p,k,i] if p=="--internal-aosp-init-smoke-worker"=>aosp_worker(k,i),
        [p,k,i] if p=="--internal-linux-smoke-worker"=>linux_worker(k,i),
        [p,tail @ ..] if p=="storage-smoke"=>storage_args(tail).and_then(|(k,i,d)|storage_bounded(k,i,d)),
        [p,k,i,d] if p=="--internal-storage-smoke-worker"=>storage_worker(k,i,d),
        [p,tail @ ..] if p=="pci-storage-smoke"=>
            storage_args(tail).and_then(|(k,i,d)|pci_storage_bounded(k,i,d)),
        [p,k,i,d] if p=="--internal-pci-storage-smoke-worker"=>pci_storage_worker(k,i,d),
        [p,tail @ ..] if p=="aosp-pci-probe"=>
            storage_args(tail).and_then(|(k,i,d)|aosp_pci_bounded(k,i,d)),
        [p,k,i,d] if p=="--internal-aosp-pci-probe-worker"=>aosp_pci_worker(k,i,d),
        [p,tail @ ..] if p=="pci-dual-storage-smoke" || p=="aosp-mount-probe" || p=="aosp-second-stage-probe" =>
            dual_args(tail).and_then(|(k,i,d,s)|dual_bounded(k,i,d,s,p)),
        [p,k,i,d,s] if p=="--internal-pci-dual-storage-worker" => dual_worker(k,i,d,s,"linux"),
        [p,k,i,d,s] if p=="--internal-aosp-mount-probe-worker" => dual_worker(k,i,d,s,"mount"),
        [p,k,i,d,s] if p=="--internal-aosp-second-stage-probe-worker" => dual_worker(k,i,d,s,"second"),
        [p,tail @ ..] if p=="aosp-data-probe" => data_bounded(tail,"serial"),
        [p,tail @ ..] if p=="aosp-hvc-data-probe" => data_bounded(tail,"hvc"),
        [p,tail @ ..] if p=="aosp-visual-probe" => visual_bounded(tail,false),
        [p,tail @ ..] if p=="aosp-host-visual-probe" => visual_bounded(tail,true),
        [p,k,i,d,m,u,c,out] if p=="--internal-aosp-visual-probe-worker" => visual_worker(k,i,d,m,u,c,out,false),
        [p,k,i,d,m,u,c,out] if p=="--internal-aosp-host-visual-probe-worker" => visual_worker(k,i,d,m,u,c,out,true),
        [p,tail @ ..] if p=="aosp-address-service-probe" => data_bounded(tail,"address-service"),
        [p,tail @ ..] if p=="aosp-address-space-probe" => data_bounded(tail,"address-space"),
        [p,tail @ ..] if p=="aosp-host-gles-probe" => data_bounded(tail,"host-gles"),
        [p,tail @ ..] if p=="aosp-host-context-probe" => data_bounded(tail,"host-context"),
        [p,tail @ ..] if p=="aosp-host-egl-probe" => data_bounded(tail,"host-egl"),
        [p,tail @ ..] if p=="aosp-egl-bootstrap-probe" => data_bounded(tail,"egl-bootstrap"),
        [p,tail @ ..] if p=="aosp-render-bootstrap-probe" => data_bounded(tail,"render-bootstrap"),
        [p,tail @ ..] if p=="aosp-goldfish-probe" => data_bounded(tail,"goldfish"),
        [p,tail @ ..] if p=="aosp-gpu-probe" => data_bounded(tail,"gpu"),
        [p,k,i,d,m,u,c] if p=="--internal-aosp-data-probe-worker" =>data_worker(k,i,d,m,u,c,"serial"),
        [p,k,i,d,m,u,c] if p=="--internal-aosp-hvc-data-probe-worker" =>data_worker(k,i,d,m,u,c,"hvc"),
        [p,k,i,d,m,u,c] if p=="--internal-aosp-address-service-probe-worker" =>data_worker(k,i,d,m,u,c,"address-service"),
        [p,k,i,d,m,u,c] if p=="--internal-aosp-address-space-probe-worker" =>data_worker(k,i,d,m,u,c,"address-space"),
        [p,k,i,d,m,u,c] if p=="--internal-aosp-host-gles-probe-worker" =>data_worker(k,i,d,m,u,c,"host-gles"),
        [p,k,i,d,m,u,c] if p=="--internal-aosp-host-context-probe-worker" =>data_worker(k,i,d,m,u,c,"host-context"),
        [p,k,i,d,m,u,c] if p=="--internal-aosp-host-egl-probe-worker" =>data_worker(k,i,d,m,u,c,"host-egl"),
        [p,k,i,d,m,u,c] if p=="--internal-aosp-egl-bootstrap-probe-worker" =>data_worker(k,i,d,m,u,c,"egl-bootstrap"),
        [p,k,i,d,m,u,c] if p=="--internal-aosp-render-bootstrap-probe-worker" =>data_worker(k,i,d,m,u,c,"render-bootstrap"),
        [p,k,i,d,m,u,c] if p=="--internal-aosp-goldfish-probe-worker" =>data_worker(k,i,d,m,u,c,"goldfish"),
        [p,k,i,d,m,u,c] if p=="--internal-aosp-gpu-probe-worker" =>data_worker(k,i,d,m,u,c,"gpu"),
        [p,tail @ ..] if p=="pci-address-space-smoke"=>fixture_args(tail).and_then(|(k,i)|address_space_bounded(k,i)),
        [p,k,i] if p=="--internal-pci-address-space-smoke-worker"=>address_space_worker(k,i),
        [p,tail @ ..] if p=="pci-console-smoke"=>fixture_args(tail).and_then(|(k,i)|console_bounded(k,i)),
        [p,k,i] if p=="--internal-pci-console-smoke-worker"=>console_worker(k,i),
        [p,tail @ ..] if p=="goldfish-host-draw-smoke" => goldfish_host_draw_bounded(tail),
        [p,k,i,flag] if p=="--internal-goldfish-host-draw-smoke-worker" => goldfish_host_draw_worker(k,i,flag),
        [p,tail @ ..] if p=="goldfish-fbo-smoke" => goldfish_fbo_bounded(tail),
        [p,k,i,flag] if p=="--internal-goldfish-fbo-smoke-worker" => goldfish_fbo_worker(k,i,flag),
        [p,tail @ ..] if p=="goldfish-config-smoke" => goldfish_config_bounded(tail),
        [p,k,i,flag] if p=="--internal-goldfish-config-smoke-worker" => goldfish_config_worker(k,i,flag),
        [p,tail @ ..] if p=="goldfish-texture-smoke" => goldfish_texture_bounded(tail),
        [p,k,i,flag] if p=="--internal-goldfish-texture-smoke-worker" => goldfish_texture_worker(k,i,flag),
        [p,tail @ ..] if p=="goldfish-triangle-smoke" => goldfish_triangle_bounded(tail),
        [p,k,i,flag] if p=="--internal-goldfish-triangle-smoke-worker" => goldfish_triangle_worker(k,i,flag),
        [p,tail @ ..] if p=="goldfish-render-smoke" => goldfish_render_bounded(tail),
        [p,k,i,flag] if p=="--internal-goldfish-render-smoke-worker" => goldfish_render_worker(k,i,flag),
        [p,tail @ ..] if p=="goldfish-pipe-smoke" => goldfish_bounded(tail),
        [p,k,i] if p=="--internal-goldfish-pipe-smoke-worker" => goldfish_worker(k,i,false),
        [p,k,i,holdout] if p=="--internal-goldfish-pipe-smoke-worker" && holdout=="--holdout" => goldfish_worker(k,i,true),
        [p,tail @ ..] if p=="pci-touch-smoke" => touch_bounded(tail),
        [p,k,i] if p=="--internal-pci-touch-smoke-worker" => touch_worker(k,i,false),
        [p,k,i,holdout] if p=="--internal-pci-touch-smoke-worker" && holdout=="--holdout" => touch_worker(k,i,true),
        [p,tail @ ..] if p=="pci-gpu-smoke" => gpu_bounded(tail),
        [p,k,i] if p=="--internal-pci-gpu-smoke-worker" => gpu_worker(k,i,None),
        [p,k,i,out] if p=="--internal-pci-gpu-smoke-worker" => gpu_worker(k,i,Some(out)),
        _=>Err("unknown command; run --help".into()),
    };
    match answer{
        Ok(())=>process::ExitCode::SUCCESS,
        Err(msg)=>{eprintln!("android-agent-native-vmm: {msg}");process::ExitCode::FAILURE}
    }
}
