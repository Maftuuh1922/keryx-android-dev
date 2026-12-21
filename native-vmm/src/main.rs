//! Native VMM milestone: real fixed x86 machine-code execution through Linux KVM.
use std::{
    env, process, thread,
    time::{Duration, Instant},
};

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod linux_kvm;

const HELP: &str = "\
Android Agent native VMM (Linux x86-64)
  doctor  Verify /dev/kvm access and API version.
  smoke   Execute a fixed x86 guest; verify its port write(s) and halt.

No Android boot, disk, network, or third-party emulator runtime in this milestone.";
const SMOKE_LIMIT: Duration = Duration::from_secs(5);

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
    // Keep an independent process deadline even if someone invokes the hidden worker directly.
    linux_kvm::arm_deadline();
    linux_kvm::smoke().map_err(|e| e.to_string())
}
#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
fn worker() -> Result<(), String> {
    doctor()
}

fn smoke_bounded() -> Result<(), String> {
    // No external program: this same binary does the KVM_RUN loop in a subprocess.
    let exe =
        env::current_exe().map_err(|e| format!("cannot locate native VMM executable: {e}"))?;
    let mut child = process::Command::new(exe)
        .arg("--internal-fixed-smoke-worker")
        .stdin(process::Stdio::null())
        .spawn()
        .map_err(|e| format!("cannot start native VMM worker: {e}"))?;
    let deadline = Instant::now() + SMOKE_LIMIT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => {
                println!("GUEST_PIO_MARKER=RUST");
                println!("GUEST_EXIT=HLT");
                println!("KVM_SMOKE=PASS");
                return Ok(());
            }
            Ok(Some(status)) => return Err(format!("native KVM smoke worker failed ({status})")),
            Err(e) => {
                let _ = child.kill();
                let _ = child.try_wait();
                return Err(format!("cannot observe native VMM worker: {e}"));
            }
            Ok(None) => {}
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.try_wait();
            return Err("native KVM smoke timed out".into());
        }
        thread::sleep(Duration::from_millis(15));
    }
}

fn main() -> process::ExitCode {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let answer = match args.as_slice() {
        [] => {
            println!("{HELP}");
            Ok(())
        }
        [p] if p == "help" || p == "--help" || p == "-h" => {
            println!("{HELP}");
            Ok(())
        }
        [p] if p == "doctor" => doctor(),
        [p] if p == "smoke" => smoke_bounded(),
        [p] if p == "--internal-fixed-smoke-worker" => worker(),
        _ => Err("expected doctor or smoke, with no image or other arguments".into()),
    };
    match answer {
        Ok(()) => process::ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("android-agent-native-vmm: {msg}");
            process::ExitCode::FAILURE
        }
    }
}
