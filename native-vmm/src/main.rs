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
  aosp-pci-probe --kernel BZIMAGE --initramfs NEWC --disk RAW
          Observe AOSP /init and a genuine read of the system disk GPT over VirtIO PCI.

No complete Android boot, writable disk, network, or third-party emulator runtime.";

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
        _=>Err("expected doctor, smoke, linux-smoke, aosp-init-smoke, storage-smoke, pci-storage-smoke, or aosp-pci-probe; run --help".into()),
    };
    match answer{
        Ok(())=>process::ExitCode::SUCCESS,
        Err(msg)=>{eprintln!("android-agent-native-vmm: {msg}");process::ExitCode::FAILURE}
    }
}
