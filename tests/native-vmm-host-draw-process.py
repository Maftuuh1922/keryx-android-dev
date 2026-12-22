#!/usr/bin/env python3
"""Run the actual KVM guest's renderer protocol against the Rust/Mesa adapter without KVM.

This is a host socket interoperability test, not a guest boot or stock Android screenshot.
Requires local Rust and a C compiler plus a usable Linux EGL/GLES driver. No downloads.
"""
import json
from pathlib import Path
import subprocess
import tempfile

ROOT=Path(__file__).resolve().parents[1]
CLIENT=r"""
#define main kvm_linux_pid1
#include "native-vmm-goldfish-host-draw-pid1.c"
#undef main
int main(void) {
    alarm(6); /* Fail quickly if an invalid command or pixel leaves PID1's fail() paused. */
    run_host_draw_probe(STDIN_FILENO);
    return 0;
}
"""
HOST=r"""
use keryx_render_rust::fixture_gl::Session;
use std::{io::{Read,Write},os::{fd::OwnedFd,unix::net::UnixStream},process::{Command,Stdio},time::Duration};
fn main() {
    let (mut s,guest)=(Session::with_host_driver().expect("actual host EGL driver unavailable"),
                       std::env::args_os().nth(1).unwrap());
    let owner=s.create_owner().unwrap();
    let lease=s.open_pipe(owner).unwrap(); let gl=s.open_pipe(owner).unwrap();
    let puid=s.feed(lease,b"pipe:GLProcessPipe\0\x64\0\0\0").unwrap();
    assert_eq!(puid.len(),8); assert_ne!(puid,[0;8]);
    assert!(s.feed(gl,b"pipe:opengles\0\0\0\0\0").unwrap().is_empty());
    let mut bind=vec![];bind.extend(10033u32.to_le_bytes());bind.extend(16u32.to_le_bytes());bind.extend(puid);
    assert!(s.feed(gl,&bind).unwrap().is_empty()); assert!(s.bound_puid(gl).is_some());
    let(mut wire,child)=UnixStream::pair().unwrap();
    wire.set_read_timeout(Some(Duration::from_secs(7))).unwrap();
    wire.set_write_timeout(Some(Duration::from_secs(7))).unwrap();
    let mut c=Command::new(guest).stdin(Stdio::from(OwnedFd::from(child))).spawn().unwrap();
    let(mut count, mut chunk)=(0usize,[0;7]);
    loop {
        let n=wire.read(&mut chunk).unwrap(); if n==0 {break}
        let reply=s.feed(gl,&chunk[..n]).expect("unexpected or invalid restricted protocol");
        count+=reply.len(); wire.write_all(&reply).unwrap();
    }
    assert!(c.wait().unwrap().success(),"guest rejected actual shader, link, pixels, or wrong-byte oracle");
    let p=s.diagnostics(gl).unwrap();
    assert_eq!((p.driver_draws,p.driver_clears,p.driver_readback_bytes),(1,1,192));
    assert_eq!((p.compiled_shaders,p.linked_programs,p.clears,p.draws,p.flushes,p.readbacks),(2,1,1,1,1,1));
    assert_eq!((p.texture_uploads,p.texture_upload_bytes),(0,0));
    assert!(s.close_owner(owner));
    println!("{count}");
}
"""

def main():
    with tempfile.TemporaryDirectory(prefix="keryx-host-draw-") as temp:
        d=Path(temp)
        (d/"client.c").write_text(CLIENT); (d/"server.rs").write_text(HOST)
        target=d/"target"
        subprocess.run(["cargo","build","--quiet","--locked","--offline","--release","--lib",
                        "--manifest-path",ROOT/"render-rust/Cargo.toml","--target-dir",target],check=True,timeout=120)
        subprocess.run(["rustc","--edition=2021","--extern",
                        "keryx_render_rust="+str(target/"release/libkeryx_render_rust.rlib"),
                        d/"server.rs","-o",d/"server"],check=True,timeout=60)
        sums=[]
        for n in range(3):
            exe=d/("guest"+str(n))
            subprocess.run(["cc","-std=c11","-Wall","-Wextra","-Werror","-Os","-I",ROOT/"tests",
                            f"-DGOLDFISH_HOST_DRAW_VARIANT={n}",d/"client.c","-o",exe],check=True,timeout=30)
            result=subprocess.run([d/"server",exe],check=True,timeout=12,stdout=subprocess.PIPE)
            sums.append(int(result.stdout))
        if len(set(sums))!=1 or sums[0]<192:raise RuntimeError("inconsistent graphics response lengths")
        print(json.dumps({"scope":"real system EGL via socket-fed guest commands; not a KVM boot",
                          "variants":["a","b","wrong-byte-holdout"],"actual_wire_bytes_per_variant":sums[0],
                          "mesa_readback_bytes_per_variant":192,"uploaded_pixel_bytes":0}))


if __name__=="__main__":
    main()
