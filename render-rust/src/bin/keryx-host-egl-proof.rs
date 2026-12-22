//! Developer smoke tool for the system-driver backend. Its pixels come from a
//! disposable HOST pbuffer, never from the Android display. No socket/listener.
#[cfg(target_os = "linux")]
mod linux {
    use keryx_render_rust::{bootstrap::Session, host_egl::HostEgl};
    use std::io::{self, Read, Write};
    fn invalid() -> io::Error { io::Error::new(io::ErrorKind::InvalidData,"invalid bounded control input") }
    fn hex(buf: &[u8]) -> String { buf.iter().map(|b|format!("{b:02x}")).collect() }

    pub fn run() -> io::Result<()> {
        let args: Vec<_> = std::env::args().skip(1).collect();
        match args.as_slice() {
            [s] if s=="scene-a" || s=="scene-b" => {
                let p=HostEgl::probe_scene(s=="scene-b")?;
                println!("major={}\nminor={}\nconfig_id={}\nvendor_hex={}\nversion_hex={}\nrenderer_hex={}\npixels={}",
                         p.major,p.minor,p.config_id,hex(p.vendor.as_bytes()),hex(p.version.as_bytes()),
                         hex(p.renderer.as_bytes()),hex(&p.probe_rgba));
            }
            [s] if s=="control" => {
                // The audit driver writes raw no-checksum RenderControl packets.
                // Returned records are [u32 LE response length][wire response].
                let mut input=vec![];
                io::stdin().lock().take(8193).read_to_end(&mut input)?;
                if input.is_empty() || input.len()>8192 {return Err(invalid());}
                let mut session=Session::with_host_egl()?;
                let owner=session.create_owner().map_err(|_|invalid())?;
                let lease=session.open_pipe(owner).map_err(|_|invalid())?;
                let stream=session.open_pipe(owner).map_err(|_|invalid())?;
                let puid=session.feed(lease,b"pipe:GLProcessPipe\0\x64\0\0\0").map_err(|_|invalid())?;
                if puid.len()!=8 || puid==[0;8] {return Err(invalid());}
                session.feed(stream,b"pipe:opengles\0\0\0\0\0").map_err(|_|invalid())?;
                let mut bind=vec![];bind.extend(10033u32.to_le_bytes());bind.extend(16u32.to_le_bytes());bind.extend(puid);
                session.feed(stream,&bind).map_err(|_|invalid())?;
                let mut pos=0; let mut records=0;
                let mut output=vec![];
                while pos<input.len() {
                    let mut hdr=input.get(pos..pos+8).ok_or_else(invalid)?.chunks_exact(4);
                    let op=u32::from_le_bytes(hdr.next().unwrap().try_into().unwrap());
                    let size=u32::from_le_bytes(hdr.next().unwrap().try_into().unwrap()) as usize;
                    if !matches!(op,10001|10002|10004|10005|10006) || !(8..=1024).contains(&size) || records==32 {
                        return Err(invalid());
                    }
                    let frame=input.get(pos..pos+size).ok_or_else(invalid)?;
                    let mut response=vec![];
                    // Exercise the streaming boundary rather than invoking any
                    // underlying config or string helpers on the guest's behalf.
                    for part in frame.chunks(7) {response.extend(session.feed(stream,part).map_err(|_|invalid())?);}
                    if response.len()>8192{return Err(invalid());}
                    output.extend((response.len() as u32).to_le_bytes());output.extend(response);
                    pos+=size;records+=1;
                }
                if !session.close_owner(owner) {return Err(invalid());}
                io::stdout().lock().write_all(&output)?;
            }
            _ => return Err(io::Error::new(io::ErrorKind::InvalidInput,"expected scene-a | scene-b | control")),
        }
        Ok(())
    }
}
#[cfg(target_os = "linux")]
fn main() {
    if linux::run().is_err() {eprintln!("System EGL proof failed (unsupported driver, operation, or input).");std::process::exit(1);}
}
#[cfg(not(target_os = "linux"))]
fn main(){eprintln!("Linux system EGL backend required.");std::process::exit(1);}
