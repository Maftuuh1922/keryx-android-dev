// Real Mesa, one VM; every open() performs a separate GLProcessPipe handshake.
// A passed test proves native-color/texture coherence, not guest composition.
const SIDE:u32=384;
fn session()->Session {
    Session::with_host_color_buffers_for_display(DisplayProfile::new(640,480,160,160).unwrap()).unwrap()
}
fn allocate(s:&mut Session,creator:PipeId)->u32 {
    let cb=value(s,creator,10035,&[SIDE,SIDE,0x8058,0]);assert_ne!(cb,0);cb
}
fn bind(s:&mut Session,p:PipeId,cb:u32)->(u32,u32) {
    let t=value(s,p,2101,&[1,4]);assert_ne!(t,0);send(s,p,2054,&[TEX,t]);
    send(s,p,2156,&[TEX,0x2801,0x2600]);
    // QPR2 rcBindTexture is a 12-byte no-reply command. NO glTexImage2D or upload.
    let raw=packet(10020,&[cb],&[]);assert_eq!(raw.len(),12);
    for frag in raw.chunks(5){assert!(s.feed(p,frag).unwrap().is_empty());}
    assert_eq!(value(s,p,2108,&[]),0,"real immediate glGetError following rcBindTexture");
    let fb=value(s,p,2099,&[1,4]);send(s,p,2052,&[FBO,fb]);
    send(s,p,2095,&[FBO,COLOR,TEX,t,0]);assert_eq!(value(s,p,2062,&[FBO]),0x8cd5);
    (t,fb)
}
fn clear(s:&mut Session,p:PipeId,c:[u8;4]){
    send(s,p,2064,&c.map(|v|if v==0{0}else{1f32.to_bits()}));send(s,p,2063,&[0x4000]);
}
fn pixel(s:&mut Session,p:PipeId,x:u32,y:u32)->Vec<u8>{
    send(s,p,2140,&[x,y,1,1,RGBA,BYTE,4])
}
fn region(cb:u32,x:u32,y:u32,w:u32,h:u32)->[u32;8]{[cb,x,y,w,h,RGBA,BYTE,4*w*h]}
#[test]
#[cfg(target_os="linux")]
#[ignore="needs system Mesa, actual texture/image siblings on separate guest processes"]
fn stock_mesa_color_texture_alias_cross_puid(){
    let(mut s,(blue,lime,cyan))=(session(),([0,0,255,255],[0,255,0,255],[0,255,255,255]));
    let creator=open(&mut s);let cb=allocate(&mut s,creator);
    s.bind_color_ref(81,cb).unwrap();
    let x=open(&mut s);let y=open(&mut s);
    let (_,fx)=bind(&mut s,x,cb);let (_,fy)=bind(&mut s,y,cb);
    assert_ne!(fx,0);assert_ne!(fy,0);
    // Both images were imported *before* the first write; an upload-at-bind copy is not sufficient.
    clear(&mut s,x,blue);
    assert_eq!(pixel(&mut s,y,383,383),blue);
    assert_eq!(send(&mut s,creator,10023,&region(cb,382,0,2,1)),blue.repeat(2));
    send(&mut s,y,2090,&[0x0c11]);send(&mut s,y,2144,&[13,97,77,42]);clear(&mut s,y,lime);
    // Change one texel through rcUpdateColorBuffer; immediately visible in BOTH existing siblings.
    let patch=[9,121,63,255];assert_eq!(s.feed(creator,&packet(10024,&region(cb,383,383,1,1),&patch)).unwrap(),[0;4]);
    assert_eq!(pixel(&mut s,y,383,383),patch);
    let mut actual=Vec::new();let mut oracle=Vec::new();
    for row in (0..SIDE).step_by(8){
        actual.extend(send(&mut s,x,2140,&[0,row,SIDE,8,RGBA,BYTE,SIDE*8*4]));
    }
    for row in 0..SIDE{for col in 0..SIDE{
        oracle.extend_from_slice(if (col,row)==(383,383){&patch}
            else if (13..90).contains(&col)&&(97..139).contains(&row){&lime}else{&blue});
    }}
    assert_eq!(actual.len(),589824);
    assert!(actual==oracle,"Mesa sibling readback mismatches the independent full-frame oracle");
    oracle[4*(SIDE as usize*97+13)]^=1;assert!(actual!=oracle,"one-byte holdout was accepted");
    // Deleting the public native reference invalidates the guest color ID but not existing GL siblings.
    assert!(s.close_color_ref(81));assert_eq!(s.color_buffer_progress().unwrap().live_buffers,0);
    assert!(s.feed(creator,&packet(10023,&region(cb,13,97,1,1),&[])).is_err());
    send(&mut s,y,2144,&[0,0,1,1]);clear(&mut s,y,cyan);
    assert_eq!(pixel(&mut s,x,0,0),cyan);
    // Redefining x as a new 2x2 texture disconnects it from y's 384x384 backing.
    send(&mut s,x,2153,&[TEX,0,RGBA,2,2,0,RGBA,BYTE,0]);
    clear(&mut s,x,[255,0,0,255]);
    assert_eq!(pixel(&mut s,x,0,0),[255,0,0,255]);assert_eq!(pixel(&mut s,y,0,0),cyan);
    assert_eq!(pixel(&mut s,y,383,383),patch);
    for p in [x,y]{assert_eq!(value(&mut s,p,2108,&[]),0);}
    drop(s);
    // Each refusal gets an independent stream/session. No accidentally reused GL error state.
    for case in 0..4{
        let mut s=session();let a=open(&mut s);let cb=allocate(&mut s,a);let g=open(&mut s);
        if case!=1{s.bind_color_ref(86,cb).unwrap();}
        let t=value(&mut s,g,2101,&[1,4]);if case!=2{send(&mut s,g,2054,&[TEX,t]);}
        if case==3{assert!(s.close_color_ref(86));}
        let requested=if case==0{cb+1}else{cb};
        assert!(s.feed(g,&packet(10020,&[requested],&[])).is_err(),"invalid import case {case}");
    }
    // Initial export of completely defined native storage preserves its pixels. An
    // incomplete CPU-side image may not be promoted as a fully defined source.
    for partial in [false,true]{
        let mut s=session();let a=open(&mut s);let cb=value(&mut s,a,10035,&[2,2,RGBA,0]);
        let native=[1,3,5,7,9,11,13,15,17,19,21,23,25,27,29,31];let h=if partial{1}else{2};
        assert_eq!(s.feed(a,&packet(10024,&region(cb,0,0,2,h),&native[..8*h as usize])).unwrap(),[0;4]);
        s.bind_color_ref(88,cb).unwrap();let g=open(&mut s);
        if partial{
            let t=value(&mut s,g,2101,&[1,4]);send(&mut s,g,2054,&[TEX,t]);
            assert!(s.feed(g,&packet(10020,&[cb],&[])).is_err());
        }else{
            bind(&mut s,g,cb);assert_eq!(send(&mut s,g,2140,&[0,0,2,2,RGBA,BYTE,16]),native);
        }
    }
    // A valid FBO attachment from a new allocation is not initialized pixel data.
    let mut s=session();let a=open(&mut s);let cb=allocate(&mut s,a);s.bind_color_ref(91,cb).unwrap();
    let x=open(&mut s);let y=open(&mut s);bind(&mut s,x,cb);bind(&mut s,y,cb);
    let dot=[1,62,203,255];assert!(s.feed(x,&packet(2158,&[TEX,0,12,15,1,1,RGBA,BYTE,4],&dot)).unwrap().is_empty());
    assert_eq!(pixel(&mut s,y,12,15),dot);
    assert!(s.feed(y,&packet(2140,&[11,15,2,1,RGBA,BYTE,8],&[])).is_err(),
        "adjacent undefined texture memory escaped its provenance guard");
}
