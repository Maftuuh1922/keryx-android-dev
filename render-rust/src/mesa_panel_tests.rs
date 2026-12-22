// Exercises the real Mesa backend through the stock GLES wire; this is not a stock Android frame.
#[test]
#[cfg(target_os="linux")]
#[ignore="requires a real system EGL/GLES provider"]
fn stock_mesa_panel_sized_targets_match_independent_pixels() {
    const RB:u32=0x8d41;
    fn matches(actual:&[u8],expected:&[u8])->bool{actual.len()==expected.len() && actual==expected}
    for (w,h) in [(640u32,480u32),(321,181),(384,384),(1024,1024)] {
        for (is_rb,format) in [(false,0x1908u32),(true,0x8058),(true,0x8051)] {
            let mut s=Session::with_host_color_buffers_for_display(DisplayProfile::new(w,h,160,160).unwrap()).unwrap();
            let id=open(&mut s); // Host pbuffer is just 4x2, so it cannot supply the expected image.
            assert!(value(&mut s,id,2111,&[0x0d33,4])>=w);
            assert!(value(&mut s,id,2111,&[0x84e8,4])>=w);
            let need=-(value(&mut s,id,10003,&[0x1f03,0,0]) as i32);
            assert_eq!(need,19);
            let ext=send(&mut s,id,10003,&[0x1f03,need as u32,need as u32]);
            assert_eq!(ext.len(),need as usize+4);
            assert_eq!(u32::from_le_bytes(ext[need as usize..].try_into().unwrap()),need as u32);
            assert_eq!(&ext[..need as usize],b"GL_OES_rgb8_rgba8 \0");
            let f=value(&mut s,id,2099,&[1,4]);assert_ne!(f,0);
            send(&mut s,id,2052,&[FBO,f]);
            assert_eq!(value(&mut s,id,2062,&[FBO]),0x8cd7);
            let resource=if is_rb {
                let rb=value(&mut s,id,2100,&[1,4]);assert_ne!(rb,0);
                send(&mut s,id,2053,&[RB,rb]);
                send(&mut s,id,2142,&[RB,format,w,h]);
                assert_eq!(value(&mut s,id,2114,&[RB,0x8d42,4]),w);
                assert_eq!(value(&mut s,id,2114,&[RB,0x8d43,4]),h);
                for pname in [0x8d50,0x8d51,0x8d52] {
                    assert_eq!(value(&mut s,id,2114,&[RB,pname,4]),8);
                }
                send(&mut s,id,2094,&[FBO,COLOR,RB,rb]);
                rb
            } else {
                let t=value(&mut s,id,2101,&[1,4]);assert_ne!(t,0);
                send(&mut s,id,2054,&[TEX,t]);send(&mut s,id,2156,&[TEX,0x2801,0x2600]);
                send(&mut s,id,2153,&[TEX,0,RGBA,w,h,0,RGBA,BYTE,0]); // NULL: never upload reference pixels
                send(&mut s,id,2095,&[FBO,COLOR,TEX,t,0]);t
            };
            assert_eq!(value(&mut s,id,2062,&[FBO]),0x8cd5);
            let (background,accent)=match (is_rb,format) {
                (false,_) => ([255u8,0,0,255],[0u8,255,0,255]),
                (true,0x8058) => ([0,0,255,255],[255,255,0,255]),
                _ => ([0,255,255,255],[255,0,255,255]),
            };
            let clear=|s:&mut Session,color:[u8;4]|{
                let c=color.map(|v| if v==0{0}else{1f32.to_bits()});
                send(s,id,2064,&c);send(s,id,2063,&[0x4000]);
            };
            send(&mut s,id,2086,&[0x0c11]);clear(&mut s,background);
            let (x0,y0,rw,rh)=(w/3,h/5,w/2,h/2);
            send(&mut s,id,2090,&[0x0c11]);send(&mut s,id,2144,&[x0,y0,rw,rh]);clear(&mut s,accent);
            let mut got=Vec::with_capacity((4*w*h)as usize);
            let chunk=(16384/(4*w)).max(1);
            // On the advertised maximum, sample boundaries and a scissor edge
            // to stay under the per-stream command limit. Other cases read every pixel.
            let check_rows=if w==1024{vec![0,y0-1,y0,y0+rh-1,y0+rh,h-1]}else{(0..h).collect()};
            if w==1024 {
                for &y in &check_rows { got.extend(send(&mut s,id,2140,&[0,y,w,1,RGBA,BYTE,w*4])); }
            }else{for y in (0..h).step_by(chunk as usize){
                let n=chunk.min(h-y);
                got.extend(send(&mut s,id,2140,&[0,y,w,n,RGBA,BYTE,w*n*4]));
            }}
            let mut oracle=Vec::with_capacity((4*w*h)as usize);
            for y in check_rows{for x in 0..w{
                oracle.extend_from_slice(if (x0..x0+rw).contains(&x)&&(y0..y0+rh).contains(&y){&accent}else{&background});
            }}
            assert!(matches(&got,&oracle),"panel pixels differ at {}x{} format {:x}",w,h,format);
            // Same dimensions, byte length and resulting image except one pixel at lower-right.
            let holdout=((w-1)*4)as usize;oracle[holdout]^=1;assert!(!matches(&got,&oracle));
            assert_eq!(value(&mut s,id,2108,&[]),0);
            send(&mut s,id,2052,&[FBO,0]);send(&mut s,id,2077,&[1,4,f]);
            send(&mut s,id,if is_rb{2079}else{2081},&[1,4,resource]);
        }
    }
}
