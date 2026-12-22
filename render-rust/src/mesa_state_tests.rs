// Stock-derived reset sequence with an independent direct-EGL driver oracle. Not CTS or a guest frame.
fn profile()->Session {Session::with_host_color_buffers_for_display(DisplayProfile::new(640,480,160,160).unwrap()).unwrap()}
fn trace(mutation:bool)->Vec<u8>{
    let one=1f32.to_bits();let mask=if mutation{[0,1,1,0]}else{[1,0,1,0]};
    let depth=packet(2083,&[],&[0]);assert_eq!(depth,[0x23,8,0,0,9,0,0,0,0]);
    // Android 17 QPR2 Skia GrGLGpu.cpp reset; this source-derived six-call
    // prefix is separate from the deliberate nondefault CW/invalid-enum variations.
    let mut packets=vec![packet(2064,&[0,0,one,one],&[]),packet(2063,&[0x4000],&[]),
        packet(2086,&[0xb71],&[]),depth,packet(2086,&[0xb44],&[]),packet(2096,&[0x901],&[]),
        packet(2136,&[one],&[]),packet(2086,&[0xbd0],&[])];
    for(op,args) in [
        (2086,vec![0xb71]),(2096,vec![0x900]),(2136,vec![one]),(2055,vec![0,0,0,0]),
        (2056,vec![0x8006]),(2057,vec![0x8006,0x8006]),(2058,vec![1,0]),(2059,vec![1,0,1,0]),
        (2065,vec![one]),(2066,vec![3]),(2075,vec![0x405]),(2082,vec![0x203]),(2084,vec![0,one]),
        (2147,vec![0x207,0,0xff]),(2148,vec![0x408,0x207,0,0xff]),(2149,vec![0xff]),
        (2150,vec![0x408,0xff]),(2151,vec![0x1e00;3]),(2152,vec![0x408,0x1e00,0x1e00,0x1e00]),
        (2090,vec![0xc11]),(2144,vec![1,0,2,1])
    ]{packets.push(packet(op,&args,&[]));}
    packets.push(packet(2067,&[],&mask));
    for(op,args) in [(2064,vec![one,one,0,0]),(2063,vec![0x4000]),(2106,vec![0xb72,1]),(2106,vec![0xc23,4]),
        (2108,vec![]),(2096,vec![0]),(2108,vec![]),(2108,vec![]),(2140,vec![0,0,4,2,RGBA,BYTE,32])]{packets.push(packet(op,&args,&[]));}
    packets.concat()
}
#[test]
#[ignore="direct reference EGL driver vs stock QPR2 Rust wire, not an Android screen"]
fn stock_mesa_packed_state_trace_matches_direct_driver(){
    for mutate in [false,true] {
        let mask=if mutate{[0,1,1,0]}else{[1,0,1,0]};
        let mut expected=vec![0];expected.extend_from_slice(&mask);
        for v in [0u32,0x500,0]{expected.extend(v.to_le_bytes());}
        for y in 0..2{for x in 0..4{
            expected.extend_from_slice(if y==0&&(x==1||x==2){
                if mutate{&[0,255,0,255]}else{&[255,0,0,255]}
            }else{&[0,0,255,255]});
        }}
        let oracle=std::process::Command::new("python3").arg(concat!(env!("CARGO_MANIFEST_DIR"),"/../tests/native-vmm-mesa-state-reference.py"))
            .arg(if mutate{"1"}else{"0"}).output().unwrap();
        assert!(oracle.status.success(),"direct EGL oracle failed: {}",String::from_utf8_lossy(&oracle.stderr));
        assert_eq!(oracle.stdout,expected,"reference system driver disagrees with layout, held mask or errors");
        let mut s=profile();let packed=open(&mut s);let chunked=open(&mut s);
        let commands=trace(mutate);let a=s.feed(packed,&commands).unwrap();
        // Isolated second real EGL context must retain defaults after the first trace.
        assert_eq!(send(&mut s,chunked,2106,&[0xb72,1]),[1]);
        assert_eq!(send(&mut s,chunked,2106,&[0xc23,4]),[1;4]);
        let mut b=vec![];let mut off=0;
        for n in [1,7,3,4,11,2,5].iter().cycle(){if off==commands.len(){break}
            let end=(off+*n).min(commands.len());b.extend(s.feed(chunked,&commands[off..end]).unwrap());off=end;
        }
        assert_eq!(a,b,"packet segmentation changed driver behavior");assert_eq!(a,oracle.stdout);
        expected[17+4]^=1;assert_ne!(a,expected,"one-byte pixel holdout incorrectly matched");
    }
    let mut s=profile();let p=open(&mut s);create_target(&mut s,p,4,2);
    s.feed(p,&packet(2067,&[],&[1,0,0,0])).unwrap();send(&mut s,p,2064,&[1f32.to_bits();4]);send(&mut s,p,2063,&[0x4000]);
    assert!(s.feed(p,&packet(2140,&[0,0,1,1,RGBA,BYTE,4],&[])).is_err(),"masked clear disclosed undefined channels");
    let mut s=profile();let p=open(&mut s);
    // Four-byte integer is NOT the QPR2 GLboolean wire, regardless of its value.
    assert!(s.feed(p,&packet(2083,&[1],&[])).is_err(),"invalid 12-byte depth mask accepted");
}
