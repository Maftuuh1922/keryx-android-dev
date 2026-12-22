// Oracle derives values from the current native driver/FBO, independently of the wire bridge.
const RB:u32=0x8d41;
fn session()->Session{Session::with_host_color_buffers_for_display(DisplayProfile::new(640,480,160,160).unwrap()).unwrap()}
fn word_at(b:&[u8],off:usize)->u32{u32::from_le_bytes(b[off..off+4].try_into().unwrap())}
#[test]
#[ignore="actual system GLES/FBO state and PUID-scoped guest object names required"]
fn stock_mesa_framebuffer_queries_match_direct_driver(){
    let mut s=session();let id=open(&mut s);let isolated=open(&mut s);
    let before=s.state_query_progress();
    for case in 0..4{
        let(t,f)=create_target(&mut s,id,4,2);
        let mut rb=0;
        if case!=0{
            let(fmt,attach)=[(0x81a5,0x8d00),(0x8d48,0x8d20),(0x8d62,COLOR)][case-1];
            rb=value(&mut s,id,2100,&[1,4]);send(&mut s,id,2053,&[RB,rb]);
            send(&mut s,id,2142,&[RB,fmt,4,2]);send(&mut s,id,2094,&[FBO,attach,RB,rb]);
        }
        assert_eq!(value(&mut s,id,2062,&[FBO]),0x8cd5);
        for (name,expected) in [(0x8ca6,f),(0x8069,t),(0x8ca7,rb)]{
            assert_eq!(value(&mut s,id,2111,&[name,4]),expected,"guest binding name {name:#x}");
            assert_eq!(value(&mut s,isolated,2111,&[name,4]),0,"another guest context saw a foreign binding");
        }
        let vbo=value(&mut s,id,2097,&[1,4]);send(&mut s,id,2051,&[0x8892,vbo]);
        assert_eq!(value(&mut s,id,2111,&[0x8894,4]),vbo);assert_eq!(value(&mut s,isolated,2111,&[0x8894,4]),0);
        // Start each viewport/scissor/write-mask trial from a freshly painted color.
        s.feed(id,&packet(2067,&[],&[1;4])).unwrap();send(&mut s,id,2064,&[1f32.to_bits(),0,0,1f32.to_bits()]);send(&mut s,id,2063,&[0x4000]);
        send(&mut s,id,2189,&[(-2i32)as u32,1,3,2]);send(&mut s,id,2144,&[1,(-2i32)as u32,2,1]);
        send(&mut s,id,2084,&[0.25f32.to_bits(),0.75f32.to_bits()]);s.feed(id,&packet(2067,&[],&[1,0,1,0])).unwrap();
        let mut stream=packet(2083,&[],&[0]);assert_eq!(stream.len(),9); // following header is unaligned
        for name in [0xd52,0xd53,0xd54,0xd55,0xd56,0xd57,0x80a9,0x80a8]{stream.extend(packet(2111,&[name,4],&[]));}
        for(name,n,op)in[(0xba2,16,2111),(0xc10,16,2111),(0xb70,8,2109),(0xc23,4,2106),(0x8b9b,4,2111),(0x8b9a,4,2111)]{
            stream.extend(packet(op,&[name,n],&[]));
        }
        let mut got=vec![];
        if case%2==0{got=s.feed(id,&stream).unwrap();}else{for c in stream.chunks(7){got.extend(s.feed(id,c).unwrap());}}
        assert_eq!(got.len(),84);
        let native=std::process::Command::new("python3").arg(concat!(env!("CARGO_MANIFEST_DIR"),"/../tests/native-vmm-mesa-query-reference.py"))
            .arg(case.to_string()).output().unwrap();assert!(native.status.success(),"direct EGL failed: {}",String::from_utf8_lossy(&native.stderr));
        let d=native.stdout;assert_eq!(d.len(),92);assert_eq!(&got[..76],&d[..76],"wrong current FBO state, signed/vector query or type conversion");
        // The driver can physically prefer RGB/565 on a 565 target. The bounded virtual
        // driver exposes only its real GLES2-guaranteed RGBA8 path, never a bogus pair.
        let (fmt,ty)=(word_at(&got,76),word_at(&got,80));assert_eq!((fmt,ty),(RGBA,BYTE));
        let rgba=send(&mut s,id,2140,&[0,0,1,1,fmt,ty,4]);assert_eq!(&rgba[..],&d[88..92]);assert_eq!(rgba,[255,0,0,255]);
        if (fmt,ty)==(word_at(&d,76),word_at(&d,80)){assert_eq!(&rgba[..],&d[84..88]);}
        else{assert_ne!(&d[76..84],&got[76..84],"claimed native preference when transport projected fallback");}
        let(z,st)=(word_at(&got,16),word_at(&got,20));
        assert_eq!((z,st),[(0,0),(16,0),(0,8),(0,0)][case],"attachment mutation must affect reported bits");
        assert_eq!(value(&mut s,id,2108,&[]),0);
        // Explicit release: avoid hitting bounded per-context live-name limits in later cases.
        send(&mut s,id,2052,&[FBO,0]);send(&mut s,id,2077,&[1,4,f]);send(&mut s,id,2081,&[1,4,t]);
        if rb!=0{send(&mut s,id,2079,&[1,4,rb]);}send(&mut s,id,2076,&[1,4,vbo]);
    }
    let stats=s.state_query_progress();assert!(stats.integer>before.integer && stats.boolean>before.boolean && stats.float>before.float);
    // Complete rejected commands report exact typed shape; malformed wire must never invent one.
    for (op,name,n) in [(2111,0xba2,4),(2111,0xd56,8),(2106,0xc23,3),(2109,0xb70,4),(2111,0xfedcba98,4)]{
        let mut s=session();let p=open(&mut s);
        assert!(s.feed(p,&packet(op,&[name,n],&[])).is_err());assert_eq!(s.last_refused_query(p),Some((op,name,n)));
    }
    let mut s=session();let p=open(&mut s);let empty=value(&mut s,p,2099,&[1,4]);
    send(&mut s,p,2052,&[FBO,empty]);assert_eq!(value(&mut s,p,2062,&[FBO]),0x8cd7);
    assert!(s.feed(p,&packet(2111,&[0x8b9b,4],&[])).is_err(),"incomplete framebuffer has no supported read preference");
    assert_eq!(s.last_refused_query(p),Some((2111,0x8b9b,4)));
    let mut s=session();let p=open(&mut s);assert!(s.feed(p,&packet(2111,&[0xd56],&[])).is_err());
    assert_eq!(s.last_refused_query(p),None);
}
