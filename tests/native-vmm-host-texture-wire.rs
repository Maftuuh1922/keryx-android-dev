// Test-only transport for a separate client's exact QPR2 packet bytes.
// Outer [pipe u8, length u16] and [status u8, length u16] are stdio framing,
// not Goldfish or guest data. No socket listener, VM, fallback or pixel oracle.
use keryx_render_rust::bootstrap::{Fault,OwnerId,PipeId,Session};
use std::io::{self,Read,Write};

fn open(s:&mut Session)->(OwnerId,PipeId) {
    let owner=s.create_owner().unwrap();
    let reg=s.open_pipe(owner).unwrap();
    let lease=s.feed(reg,b"pipe:GLProcessPipe\0\x64\0\0\0").unwrap();
    assert!(lease.len()==8 && lease != [0;8]);
    let gl=s.open_pipe(owner).unwrap();
    assert!(s.feed(gl,b"pipe:opengles\0\0\0\0\0").unwrap().is_empty());
    let mut bind=Vec::from(10033u32.to_le_bytes());bind.extend(16u32.to_le_bytes());bind.extend(lease);
    assert!(s.feed(gl,&bind).unwrap().is_empty());assert!(s.bound_puid(gl).is_some());
    (owner,gl)
}
fn main() {
    let mut session=Session::with_host_context().expect("actual system EGL/GLES driver required");
    let pipes=[open(&mut session),open(&mut session)];
    let mut input=io::stdin().lock();let mut output=io::stdout().lock();let mut seen=0;
    loop {
        let mut channel=[0;1];
        if input.read(&mut channel).unwrap()==0{break}
        let (_,pipe)=pipes[usize::from(channel[0])];
        let mut length=[0;2];input.read_exact(&mut length).unwrap();
        let size=u16::from_le_bytes(length) as usize;
        assert!((8..=256).contains(&size)); seen+=1; assert!(seen<=160);
        let mut data=vec![0;size];input.read_exact(&mut data).unwrap();
        let mut result=vec![];let mut status=0;
        for piece in data.chunks(7) {
            match session.feed(pipe,piece) {
                Ok(out)=>result.extend(out),
                Err(e)=>{ assert!(result.is_empty());
                    status=match e{ Fault::Wire(_)=>1,Fault::RendererOpcode{..}=>2,Fault::NoPipe=>3,
                                    _=>panic!("unexpected harness fault: {e:?}")};break }
            }
        }
        assert!(result.len()<=256);
        output.write_all(&[status]).unwrap();output.write_all(&(result.len() as u16).to_le_bytes()).unwrap();
        output.write_all(&result).unwrap();output.flush().unwrap();
    }
    if std::env::args().nth(1).as_deref()==Some("--positive") {
        let stats=session.host_egl_diagnostics(pipes[0].1).unwrap();
        assert_eq!((stats.context_creates,stats.surface_creates,stats.make_currents),(1,1,1));
        assert_eq!((stats.gl_texture_allocations,stats.gl_texture_upload_bytes),(1,8));
        assert_eq!((stats.gl_fbo_status_replies,stats.last_gl_fbo_status),(2,0x8cd5));
        assert_eq!((stats.gl_pixel_read_replies,stats.gl_pixel_read_bytes),(2,96));
    }
    for (owner,_) in pipes {assert!(session.close_owner(owner));}
}
