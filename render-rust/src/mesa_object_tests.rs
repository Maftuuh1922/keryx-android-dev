use super::*;
use crate::gl_objects::{self as obj,TEX,FBO,COLOR,RGBA,BYTE};
#[test]
fn copy2072_exact_body(){
    let raw=packet(2072,&[TEX,0,0,0,0,0,1,1],&[]);assert_eq!(raw.len(),40);
    for n in 0..=64 {let mut body=raw[8..].to_vec();body.resize(n,0);
        assert_eq!(obj::decode(2072,&body).is_ok(),n==32); }
}
#[cfg(target_os="linux")]
#[test]
#[ignore="real Mesa"]
fn copy2072_differential(){
    let path=std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../tests/native-vmm-mesa-copy-reference.py");
    let oracle=std::process::Command::new("python3").arg("-IB").arg(path).output().unwrap();
    assert!(oracle.status.success(),"{:?}",oracle.stderr);
    assert_eq!(oracle.stdout.len(),44);
    let mut s=Session::with_host_context().unwrap();
    let id=open(&mut s);
    let (src,_)=create_target(&mut s,id,4,2);
    let data:Vec<u8>=(0..32).collect();
    s.feed(id,&packet(2158,&[TEX,0,0,0,4,2,RGBA,BYTE,32],&data)).unwrap();
    let dst=value(&mut s,id,2101,&[1,4]);
    send(&mut s,id,2054,&[TEX,dst]);
    s.feed(id,&packet(2153,&[TEX,0,RGBA,4,2,0,RGBA,BYTE,32],&[211;32])).unwrap();
    let mut bytes=packet(2083,&[],&[1]);
    bytes.extend(packet(2072,&[TEX,0,0,0,1,1,2,1],&[]));
    bytes.extend(packet(2108,&[],&[]));
    for b in &bytes[..48]{assert!(s.feed(id,&[*b]).unwrap().is_empty());}
    assert_eq!(s.feed(id,&bytes[48..]).unwrap(),[0;4]);
    let mut got=Vec::new();
    for (dx,w) in [(3,2),(0,u32::MAX),(0,0)]{
        let mut q=packet(2072,&[TEX,0,dx,0,0,0,w,1],&[]);
        q.extend(packet(2108,&[],&[]));
        got.extend(s.feed(id,&q).unwrap());
        assert_eq!(value(&mut s,id,2108,&[]),0);
    }
    let c=s.copy_progress();assert_eq!((c.copies,c.noops,c.errors,c.pixels,c.known_pixels),(1,1,2,2,2));
    send(&mut s,id,2081,&[1,4,src]);
    send(&mut s,id,2095,&[FBO,COLOR,TEX,dst,0]);
    got.extend(send(&mut s,id,2140,&[0,0,4,2,RGBA,BYTE,32]));
    assert_eq!(got,oracle.stdout);
    // Negative comparison differs only in one copied texel; a request count cannot pass it.
    let mut holdout=oracle.stdout.clone();holdout[12]^=1;assert_ne!(got,holdout);
    assert!(s.feed(id,&packet(2072,&[TEX,0,0,0,0,0,1,1],&[])).is_err());
}
#[cfg(target_os="linux")]
#[test]
#[ignore="real Mesa"]
fn copy2072_provenance(){
    for case in 0..5 {
        let mut s=Session::with_host_context().unwrap();
        let id=open(&mut s);
        let (src,_)=create_target(&mut s,id,4,2);
        if case==0 {
            let other=open(&mut s);
            assert!(s.feed(other,&packet(2054,&[TEX,src],&[])).is_err());
            continue;
        }
        if case!=1 {send(&mut s,id,2064,&[1f32.to_bits(),0,1f32.to_bits(),1f32.to_bits()]);send(&mut s,id,2063,&[0x4000]);}
        let dst=value(&mut s,id,2101,&[1,4]);
        send(&mut s,id,2054,&[TEX,dst]);
        send(&mut s,id,2153,&[TEX,0,RGBA,4,2,0,RGBA,BYTE,0]);
        if case==2 {send(&mut s,id,2081,&[1,4,dst]);}
        let mut q=packet(2072,&[TEX,0,1,0,0,0,1,1],&[]);
        if case==3 {q[4]=39;}
        let reply=s.feed(id,&q);
        if case==2||case==3 {assert!(reply.is_err());continue;}
        assert!(reply.unwrap().is_empty());
        send(&mut s,id,2095,&[FBO,COLOR,TEX,dst,0]);
        if case==1 {assert!(s.feed(id,&packet(2140,&[1,0,1,1,RGBA,BYTE,4],&[])).is_err());continue;}
        assert_eq!(send(&mut s,id,2140,&[1,0,1,1,RGBA,BYTE,4]),[255,0,255,255]);
        assert!(s.feed(id,&packet(2140,&[0,0,2,1,RGBA,BYTE,8],&[])).is_err());
    }
}
#[cfg(target_os="linux")]
#[test]
#[ignore="actual Mesa and guest EGLImage siblings"]
fn copy2072_default_surface_sibling_and_coverage(){
    let mut s=Session::with_host_color_buffers_for_display(DisplayProfile::new(384,384,160,160).unwrap()).unwrap();
    let a=open_size(&mut s,384,384);let b=open(&mut s);
    let color=value(&mut s,a,10035,&[384,384,0x8058,0]);assert_ne!(color,0);s.bind_color_ref(83,color).unwrap();
    let mut reader_texture=0;
    for p in [a,b]{
        let t=value(&mut s,p,2101,&[1,4]);send(&mut s,p,2054,&[TEX,t]);send(&mut s,p,2156,&[TEX,0x2801,0x2600]);
        assert!(send(&mut s,p,10020,&[color]).is_empty());assert_eq!(value(&mut s,p,2108,&[]),0);
        if p==b{reader_texture=t;}
    }
    let fb=value(&mut s,b,2099,&[1,4]);send(&mut s,b,2052,&[FBO,fb]);send(&mut s,b,2095,&[FBO,COLOR,TEX,reader_texture,0]);
    assert_eq!(value(&mut s,b,2062,&[FBO]),0x8cd5);
    assert_eq!(value(&mut s,a,2111,&[0x8ca6,4]),0,"source really is the bound default framebuffer");
    let one=1f32.to_bits();send(&mut s,a,2064,&[0,0,one,one]);send(&mut s,a,2063,&[0x4000]);
    send(&mut s,a,2090,&[0xc11]);send(&mut s,a,2144,&[112,79,4,2]);send(&mut s,a,2064,&[0,one,0,one]);send(&mut s,a,2063,&[0x4000]);
    // Both 384x384 sibling textures were bound before either copy. Drop the original handle
    // between two copies; no rebind, native upload or fabricated readback is permitted.
    let mut previous=vec![];
    for shift in 0..2{
        if shift==1{assert!(s.close_color_ref(83));}
        let q=packet(2072,&[TEX,0,337,379,110+shift,78,8,3],&[]);
        for c in q.chunks(3){assert!(s.feed(a,c).unwrap().is_empty());}
        assert_eq!(value(&mut s,a,2108,&[]),0);
        let mut expect=vec![];
        for y in 78..81{for x in (110+shift)..(118+shift){expect.extend(
            if (112..116).contains(&x)&&(79..81).contains(&y){[0,255,0,255]}else{[0,0,255,255]});}}
        let actual=send(&mut s,b,2140,&[337,379,8,3,RGBA,BYTE,96]);assert_eq!(actual,expect);
        if shift==0{assert_eq!(send(&mut s,b,10023,&[color,337,379,8,3,RGBA,BYTE,96]),expect);}
        else{assert_ne!(actual,previous,"moving the source must move the stripe");}
        previous=actual;
    }
    let count=s.copy_progress();assert_eq!((count.copies,count.pixels,count.known_pixels),(2,48,48));
    assert!(s.feed(b,&packet(2140,&[336,379,2,1,RGBA,BYTE,8],&[])).is_err(),"untouched destination neighbors remain undefined");
}
#[cfg(target_os="linux")]
#[test]
#[ignore="actual partial copy, coverage replacement and incomplete Mesa framebuffer"]
fn copy2072_replaces_coverage_and_preserves_invalid_destination(){
    for unknown in [false,true]{
        let mut s=Session::with_host_context().unwrap();let p=open(&mut s);
        let (_src,_)=create_target(&mut s,p,4,2);
        let distinct=[1,17,231,255];s.feed(p,&packet(2158,&[TEX,0,1,0,1,1,RGBA,BYTE,4],&distinct)).unwrap();
        let dest=value(&mut s,p,2101,&[1,4]);send(&mut s,p,2054,&[TEX,dest]);
        let old=[79,29,101,255];s.feed(p,&packet(2153,&[TEX,0,RGBA,4,2,0,RGBA,BYTE,32],&old.repeat(8))).unwrap();
        if unknown{
            // Source x=0 is unknown, x=1 is known. Copy overrides a *previously defined*
            // destination. Merely ORing new coverage would admit an uninitialized texel.
            assert!(send(&mut s,p,2072,&[TEX,0,1,1,0,0,2,1]).is_empty());assert_eq!(value(&mut s,p,2108,&[]),0);
            let c=s.copy_progress();assert_eq!((c.copies,c.pixels,c.known_pixels),(1,2,1));
            send(&mut s,p,2095,&[FBO,COLOR,TEX,dest,0]);
            assert_eq!(send(&mut s,p,2140,&[2,1,1,1,RGBA,BYTE,4]),distinct);
            assert_eq!(send(&mut s,p,2140,&[0,1,1,1,RGBA,BYTE,4]),old);
            assert!(s.feed(p,&packet(2140,&[1,1,1,1,RGBA,BYTE,4],&[])).is_err());
        }else{
            let empty=value(&mut s,p,2099,&[1,4]);send(&mut s,p,2052,&[FBO,empty]);
            assert_eq!(value(&mut s,p,2062,&[FBO]),0x8cd7);
            assert!(send(&mut s,p,2072,&[TEX,0,0,0,0,0,1,1]).is_empty());
            assert_eq!(value(&mut s,p,2108,&[]),0x506);assert_eq!(value(&mut s,p,2108,&[]),0);
            send(&mut s,p,2095,&[FBO,COLOR,TEX,dest,0]);
            assert_eq!(send(&mut s,p,2140,&[0,0,4,2,RGBA,BYTE,32]),old.repeat(8));
        }
    }
}
fn packet(op:u32,args:&[u32],data:&[u8])->Vec<u8>{
    let mut b=op.to_le_bytes().to_vec();b.extend((8+4*args.len() as u32+data.len() as u32).to_le_bytes());
    for v in args{b.extend(v.to_le_bytes());}b.extend(data);b
}
fn send(s:&mut Session,id:PipeId,op:u32,a:&[u32])->Vec<u8>{s.feed(id,&packet(op,a,&[])).unwrap()}
fn value(s:&mut Session,id:PipeId,op:u32,a:&[u32])->u32{u32::from_le_bytes(send(s,id,op,a).try_into().unwrap())}
fn open(s:&mut Session)->PipeId{open_size(s,4,2)}
fn open_size(s:&mut Session,w:u32,h:u32)->PipeId{
    let owner=s.create_owner().unwrap();let reg=s.open_pipe(owner).unwrap();
    let mut b=b"pipe:GLProcessPipe\0".to_vec();b.extend(100u32.to_le_bytes());
    let puid=u64::from_le_bytes(s.feed(reg,&b).unwrap().try_into().unwrap());
    let id=s.open_pipe(owner).unwrap();let mut b=b"pipe:opengles\0".to_vec();b.extend([0;4]);
    s.feed(id,&b).unwrap();s.feed(id,&packet(10033,&[puid as u32,(puid>>32) as u32],&[])).unwrap();
    let c=value(s,id,10008,&[0,0,2]);let f=value(s,id,10010,&[0,w,h]);assert!(c!=0&&f!=0);
    assert_eq!(value(s,id,10017,&[c,f,f]),1);id
}
fn create_target(s:&mut Session,id:PipeId,w:u32,h:u32)->(u32,u32){
    let t=value(s,id,2101,&[1,4]);let f=value(s,id,2099,&[1,4]);assert!(t!=0&&f!=0);
    send(s,id,2048,&[0x84c0]);send(s,id,2054,&[TEX,t]);
    send(s,id,2156,&[TEX,0x2801,0x2600]);send(s,id,2153,&[TEX,0,RGBA,w,h,0,RGBA,BYTE,0]);
    send(s,id,2052,&[FBO,f]);assert_eq!(value(s,id,2062,&[FBO]),0x8cd7);
    send(s,id,2095,&[FBO,COLOR,TEX,t,0]);assert_eq!(value(s,id,2062,&[FBO]),0x8cd5);
    (t,f)
}
#[test]
#[cfg(target_os="linux")]
#[ignore="actual system EGL/GLES device required"]
fn mesa_texture_fbo_lifetime_and_exact_readback(){
    let mut s=Session::with_host_context().unwrap();let id=open(&mut s);
    let (tex,fbo)=create_target(&mut s,id,4,2);
    send(&mut s,id,2064,&[0,0,1f32.to_bits(),1f32.to_bits()]);
    send(&mut s,id,2063,&[0x4000]); // actual blue, no upload of expected output
    let patch=[12,34,56,78,90,100,110,120];
    s.feed(id,&packet(2158,&[TEX,0,1,1,2,1,RGBA,BYTE,8],&patch)).unwrap();
    let raw=[0,0,4,2,RGBA,BYTE,32];let mut expected=[0,0,255,255].repeat(8);expected[20..28].copy_from_slice(&patch);
    assert_eq!(send(&mut s,id,2140,&raw),expected);
    let d=s.host_egl_diagnostics(id).unwrap();
    assert_eq!((d.gl_texture_allocations,d.gl_texture_upload_bytes,d.gl_fbo_status_replies,d.last_gl_fbo_status,d.gl_pixel_read_replies,d.gl_pixel_read_bytes),(1,8,2,0x8cd5,1,32));
    // Deleting a name while its FBO is unbound keeps the actual driver attachment.
    send(&mut s,id,2052,&[FBO,0]);send(&mut s,id,2081,&[1,4,tex]);
    assert_eq!(value(&mut s,id,2111,&[0x8069,4]),0);
    send(&mut s,id,2052,&[FBO,fbo]);assert_eq!(value(&mut s,id,2111,&[0x8ca6,4]),fbo);
    assert_eq!(send(&mut s,id,2140,&raw),expected);
    send(&mut s,id,2095,&[FBO,COLOR,TEX,0,0]);assert_eq!(value(&mut s,id,2062,&[FBO]),0x8cd7);
    send(&mut s,id,2077,&[2,8,fbo,fbo]);assert_eq!(value(&mut s,id,2111,&[0x8ca6,4]),0);
    assert_eq!(value(&mut s,id,2108,&[]),0);
}
#[test]
#[cfg(target_os="linux")]
#[ignore="actual system EGL/GLES device required"]
fn mesa_transfer_fragments_and_never_returns_undefined_texels(){
    let mut s=Session::with_host_context().unwrap();let id=open(&mut s);
    create_target(&mut s,id,64,64);
    let pixels:Vec<_>=(0..64*64u32).flat_map(|n|[n as u8,(n>>6) as u8,0,255]).collect();
    let pkt=packet(2153,&[TEX,0,RGBA,64,64,0,RGBA,BYTE,pixels.len() as u32],&pixels);
    assert_eq!(pkt.len(),obj::MAX_PACKET);
    for bytes in pkt.chunks(127){assert!(s.feed(id,bytes).unwrap().is_empty());}
    assert_eq!(send(&mut s,id,2140,&[14,4,1,1,RGBA,BYTE,4]),[14,4,0,255]);
    // Reallocation with NULL must invalidate the provenance of the old pixels.
    send(&mut s,id,2153,&[TEX,0,RGBA,64,64,0,RGBA,BYTE,0]);
    send(&mut s,id,2090,&[0x0c11]);send(&mut s,id,2144,&[7,1,2,1]);
    send(&mut s,id,2064,&[1.0f32.to_bits(),0,0,1.0f32.to_bits()]);send(&mut s,id,2063,&[0x4000]);
    assert_eq!(send(&mut s,id,2140,&[7,1,2,1,RGBA,BYTE,8]),[255,0,0,255].repeat(2));
    assert!(s.feed(id,&packet(2140,&[6,1,2,1,RGBA,BYTE,8],&[])).is_err());
}
#[test]
fn rejects_corrupt_transfer_shapes_before_ffi(){
    let args=[TEX,0,0,0,2,1,RGBA,BYTE,8];
    assert!(obj::decode(2158,&packet(2158,&args,&[3;4])[8..]).is_err());
    assert!(obj::decode(2158,&packet(2158,&args,&[3;12])[8..]).is_err());
    assert!(obj::decode(2101,&packet(2101,&[9,36],&[])[8..]).is_err());
    assert!(obj::decode(2153,&packet(2153,&[TEX,0,RGBA,u32::MAX,4,0,RGBA,BYTE,0],&[])[8..]).is_err());
    assert!(obj::size(2158,obj::MAX_PACKET+4).is_none());
}

#[cfg(target_os="linux")]
mod compiler { use super::*; include!("mesa_compiler_tests.rs"); }
#[test]
#[cfg(target_os="linux")]
#[ignore="actual system EGL initialization required"]
fn stock_shared_color_creation_transfer_ref_fd_and_close(){
    let mut s=Session::with_host_color_buffers().unwrap();
    fn process(s:&mut Session)->(PipeId,PipeId){
        let owner=s.create_owner().unwrap();let reg=s.open_pipe(owner).unwrap();
        let mut b=b"pipe:GLProcessPipe\0".to_vec();b.extend(100u32.to_le_bytes());
        let puid=u64::from_le_bytes(s.feed(reg,&b).unwrap().try_into().unwrap());
        let id=s.open_pipe(owner).unwrap();let mut b=b"pipe:opengles\0".to_vec();b.extend([0;4]);s.feed(id,&b).unwrap();
        s.feed(id,&packet(10033,&[puid as u32,(puid>>32)as u32],&[])).unwrap();(reg,id)
    }
    let(reg,a)=process(&mut s);let(_,b)=process(&mut s);
    // Allocator has no current EGL context. Storage belongs to this VM.
    let cb=value(&mut s,a,10035,&[1024,1024,0x8058,0]);assert_ne!(cb,0);
    let orphan=value(&mut s,a,10035,&[8,9,0x1908,0]);assert_ne!(cb,orphan);
    s.bind_color_ref(31,cb).unwrap();
    let region=[cb,1,2,2,1,0x1908,0x1401,8];let patch=[0x65,4,22,25,3,23,53,77];
    let bytes=packet(10024,&region,&patch);let mut reply=vec![];
    for frag in bytes.chunks(3){reply.extend(s.feed(a,frag).unwrap());}assert_eq!(reply,[0;4]);
    assert!(s.close_pipe(reg));assert_eq!(send(&mut s,b,10023,&region),patch);
    let p=s.color_buffer_progress().unwrap();assert_eq!((p.creates,p.storage_bytes,p.ref_binds,p.orphan_releases,p.live_buffers),(2,4*1024*1024,1,1,1));
    assert!(s.close_color_ref(31));assert!(!s.close_color_ref(31));assert_eq!(s.color_buffer_progress().unwrap().storage_bytes,0);
    assert!(s.feed(b,&packet(10023,&region,&[])).is_err());
}

#[test]
#[cfg(target_os="linux")]
#[ignore="actual system EGL surface, default framebuffer readback, and native color lifetime"]
fn stock_mesa_shared_surface_attach_flush_and_rotation(){
    fn proc(s:&mut Session)->(PipeId,PipeId,PipeId){
        let own=s.create_owner().unwrap();let reg=s.open_pipe(own).unwrap();
        let mut hello=b"pipe:GLProcessPipe\0".to_vec();hello.extend(100u32.to_le_bytes());
        let puid=u64::from_le_bytes(s.feed(reg,&hello).unwrap().try_into().unwrap());
        let mut thread=||{let p=s.open_pipe(own).unwrap();let mut h=b"pipe:opengles\0".to_vec();h.extend([0;4]);s.feed(p,&h).unwrap();
            send(s,p,10033,&[puid as u32,(puid>>32)as u32]);p};
        (reg,thread(),thread())
    }
    let mut s=Session::with_host_color_buffers().unwrap();
    let(alloc_reg,allocator,_)=proc(&mut s);let(_,gl,other_thread)=proc(&mut s);let(_,reader,_)=proc(&mut s);
    let c=value(&mut s,gl,10008,&[0,0,2]);let f=value(&mut s,gl,10010,&[0,4,4]);
    let a=value(&mut s,allocator,10035,&[65,3,RGBA,0]);let b=value(&mut s,allocator,10035,&[65,3,RGBA,0]);
    assert!(c>0 && f>0 && a>0 && b>a);
    s.bind_color_ref(51,a).unwrap();s.bind_color_ref(52,b).unwrap();
    assert!(send(&mut s,gl,10015,&[f,a]).is_empty()); // genuine resize from 4×4, before makeCurrent
    assert!(s.close_pipe(alloc_reg)); // only FDs and attached surface retain the allocator targets
    assert_eq!(value(&mut s,gl,10017,&[c,f,f]),1);
    assert_eq!(value(&mut s,other_thread,10016,&[f]),u32::MAX); // not the surface's bound render thread
    assert_eq!(value(&mut s,gl,10016,&[f]),u32::MAX); // no defined driver pixels yet
    let one=1f32.to_bits();
    send(&mut s,gl,2090,&[0x0c11]);send(&mut s,gl,2144,&[63,0,2,1]);
    send(&mut s,gl,2064,&[one,0,0,one]);send(&mut s,gl,2063,&[0x4000]);
    assert_eq!(value(&mut s,gl,10016,&[f]),u32::MAX); // partial defined pixels, crosses coverage word
    send(&mut s,gl,2086,&[0x0c11]);send(&mut s,gl,2064,&[0,one,0,one]);send(&mut s,gl,2063,&[0x4000]);
    send(&mut s,gl,2090,&[0x0c11]);send(&mut s,gl,2064,&[one,0,0,one]);send(&mut s,gl,2063,&[0x4000]);
    // Leave an actual nondefault FBO bound. The readback must sample default and restore the real guest FBO.
    let(_,fb)=create_target(&mut s,gl,2,2);
    assert!(send(&mut s,gl,10031,&[f]).is_empty());
    assert_eq!(value(&mut s,gl,2111,&[0x8ca6,4]),fb);
    let rect=|cb|[cb,0,0,65,3,RGBA,BYTE,65*3*4];
    let mut expected=[0,255,0,255].repeat(65*3);expected[63*4..65*4].copy_from_slice(&[255,0,0,255,255,0,0,255]);
    assert_eq!(send(&mut s,reader,10023,&rect(a)),expected);
    assert!(s.close_color_ref(51));assert!(s.color_buffer_live(a),"surface pin retains storage");
    send(&mut s,gl,10015,&[f,b]);assert!(!s.color_buffer_live(a),"rotation releases old pin");
    send(&mut s,gl,2052,&[FBO,0]);send(&mut s,gl,2086,&[0x0c11]);
    send(&mut s,gl,2064,&[0,0,one,one]);send(&mut s,gl,2063,&[0x4000]);
    assert_eq!(value(&mut s,gl,10016,&[f]),0);
    assert_eq!(send(&mut s,reader,10023,&rect(b)),[0,0,255,255].repeat(65*3));
    let d=s.color_buffer_progress().unwrap();assert_eq!((d.surface_bind_requests,d.surface_binds,d.surface_bind_rejections),(2,2,0));
    assert_eq!((d.surface_flush_requests,d.surface_flushes,d.surface_flush_rejections,d.driver_bytes),(5,2,3,2*65*3*4));
    assert_eq!(value(&mut s,gl,10017,&[0,0,0]),1);
    assert!(s.close_color_ref(52));assert!(s.color_buffer_live(b));
    send(&mut s,gl,10011,&[f]);assert!(!s.color_buffer_live(b));assert_eq!(s.color_buffer_progress().unwrap().storage_bytes,0);
}

#[test]
fn validate_vm_display_geometry_and_signed_unknown(){
    for (w,h,x,y) in [(0,480,160,160),(640,0,160,160),(640,480,0,160),(640,480,160,u32::MAX),(u32::MAX,480,160,160)]{
        assert!(DisplayProfile::new(w,h,x,y).is_err());
    }
    let p=DisplayProfile::new(640,480,160,161).unwrap();
    assert_eq!(p.dimensions(),(640,480));assert_eq!(p.density(),(160,161));
    for sel in [i32::MIN,0,5,6,7,i32::MAX]{assert_eq!(p.framebuffer_param(sel),-1);}
}

#[test]
#[cfg(target_os="linux")]
#[ignore="stock render channel with actual system EGL and explicit per-VM primary display"]
fn stock_primary_display_parameters_use_exact_vm_profile(){
    // A real HWC RenderControl channel does not need a current EGL context to
    // discover its primary panel. It still requires a valid process lease.
    fn bound(s:&mut Session)->(PipeId,PipeId){
        let own=s.create_owner().unwrap();let reg=s.open_pipe(own).unwrap();
        let mut b=b"pipe:GLProcessPipe\0".to_vec();b.extend(100u32.to_le_bytes());
        let puid=u64::from_le_bytes(s.feed(reg,&b).unwrap().try_into().unwrap());
        let p=s.open_pipe(own).unwrap();let mut h=b"pipe:opengles\0".to_vec();h.extend([0;4]);s.feed(p,&h).unwrap();
        send(s,p,10033,&[puid as u32,(puid>>32)as u32]);(p,reg)
    }
    for (w,h,x,y) in [(640,480,160,160),(321,654,182,211)]{
        let profile=DisplayProfile::new(w,h,x,y).unwrap();
        let mut s=Session::with_host_color_buffers_for_display(profile).unwrap();let(p,reg)=bound(&mut s);
        for (sel,expected) in [(4,y as i32),(2,h as i32),(1,w as i32),(3,x as i32),(1,w as i32),(5,-1),(6,-1),(7,-1),(-19,-1)]{
            let msg=packet(10007,&[sel as u32],&[]);let mut reply=vec![];
            for chunk in msg.chunks(2){reply.extend(s.feed(p,chunk).unwrap());}
            assert_eq!(reply,expected.to_le_bytes(),"one signed EGLint and no trailing status");
        }
        let e=s.host_egl_diagnostics(p).unwrap();
        assert_eq!((e.fb_param_replies,e.fb_param_mask,e.last_fb_param,e.last_fb_value),(9,15,-19,-1));
        let pose=[0,u32::MAX,u32::MAX,w,h,x];
        assert_eq!(value(&mut s,p,10063,&pose),u32::MAX,"no device creation yet");
        assert_eq!(value(&mut s,p,10062,&[8]),u32::MAX);
        assert_eq!(value(&mut s,p,10062,&[0]),0);
        for (index,bad) in [(0,1),(1,0),(2,2),(3,w+1),(4,h+1),(5,x+1)] {
            let mut fail=pose;fail[index]=bad;
            assert_eq!(value(&mut s,p,10063,&fail),u32::MAX);
        }
        assert!(!s.primary_display_progress().unwrap().posed);
        assert_eq!(value(&mut s,p,10063,&pose),0);
        let e=s.host_egl_diagnostics(p).unwrap();assert_eq!((e.display_create_replies,e.display_pose_replies),(1,1));
        let(q,_)=bound(&mut s);assert_eq!(value(&mut s,q,10062,&[0]),0);
        assert_eq!(value(&mut s,q,10063,&pose),0);
        let d=s.primary_display_progress().unwrap();assert!(d.created&&d.posed);
        assert_eq!((d.create_requests,d.created_replies,d.pose_requests,d.pose_replies),(3,2,9,2));
        assert!(s.close_pipe(reg));assert!(s.feed(p,&packet(10007,&[1],&[])).is_err());
    }
    let mut no=Session::with_host_color_buffers().unwrap();let(p,_)=bound(&mut no);
    assert!(no.feed(p,&packet(10007,&[1],&[])).is_err());
    let mut s=Session::with_host_color_buffers_for_display(DisplayProfile::new(640,480,160,160).unwrap()).unwrap();
    let(p,_)=bound(&mut s);assert!(s.feed(p,&packet(10007,&[1,2],&[])).is_err(),"wrong request size");
}

#[cfg(target_os="linux")]
mod panel {use super::*;include!("mesa_panel_tests.rs");}
#[test]
#[cfg(target_os="linux")]
#[ignore="actual panel storage and attachment lifetimes require Mesa"]
fn mesa_panel_retained_storage_quota_and_initialization(){
    let session=||Session::with_host_color_buffers_for_display(DisplayProfile::new(640,480,160,160).unwrap()).unwrap();
    let mut s=session();let id=open(&mut s);let size=|s:&mut Session,rb:u32,w:u32,h:u32|{
        send(s,id,2053,&[0x8d41,rb]);send(s,id,2142,&[0x8d41,0x8058,w,h]);
    };
    let mut ids=Vec::new();
    for _ in 0..4{
        let b=value(&mut s,id,2100,&[1,4]);assert_ne!(b,0);size(&mut s,b,1024,1024);ids.push(b);
    }
    let f=value(&mut s,id,2099,&[1,4]);send(&mut s,id,2052,&[FBO,f]);send(&mut s,id,2094,&[FBO,COLOR,0x8d41,ids[0]]);
    send(&mut s,id,2052,&[FBO,0]);send(&mut s,id,2079,&[1,4,ids[0]]);
    // Unbound FBO retains its attached renderbuffer even after deletion of its public name.
    let fresh=value(&mut s,id,2100,&[1,4]);send(&mut s,id,2053,&[0x8d41,fresh]);
    assert!(s.feed(id,&packet(2142,&[0x8d41,0x8058,1,1],&[])).is_err(),"charge retained 4th storage");
    let mut s=session();let id=open(&mut s);let b=value(&mut s,id,2100,&[1,4]);
    send(&mut s,id,2053,&[0x8d41,b]);send(&mut s,id,2142,&[0x8d41,0x8058,384,384]);
    let f=value(&mut s,id,2099,&[1,4]);send(&mut s,id,2052,&[FBO,f]);send(&mut s,id,2094,&[FBO,COLOR,0x8d41,b]);
    assert_eq!(value(&mut s,id,2062,&[FBO]),0x8cd5);
    assert!(s.feed(id,&packet(2140,&[0,0,1,1,RGBA,BYTE,4],&[])).is_err(),"complete attachment has no known guest pixels before clear");
}

#[cfg(target_os="linux")]
mod alias { use super::*; include!("mesa_alias_tests.rs"); }

#[cfg(target_os="linux")]
mod state_trace { use super::*; include!("mesa_state_tests.rs"); }

#[cfg(target_os="linux")]
mod buffer_trace { use super::*; include!("mesa_buffer_tests.rs"); }

#[cfg(target_os="linux")]
mod query_trace { use super::*; include!("mesa_query_tests.rs"); }
