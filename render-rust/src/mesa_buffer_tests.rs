// Tests the current QPR2 GL buffer wire against an independent native EGL implementation.
const AB:u32=0x8892; const EB:u32=0x8893; const DY:u32=0x88e8; const ST:u32=0x88e4;
fn session()->Session{Session::with_host_color_buffers_for_display(DisplayProfile::new(640,480,160,160).unwrap()).unwrap()}
fn shader(s:&mut Session,id:PipeId,stage:u32,source:&str)->u32{
    let name=value(s,id,2074,&[stage]);
    let mut text=source.as_bytes().to_vec();text.push(0);let n=text.len()as u32;text.extend(n.to_le_bytes());
    s.feed(id,&packet(2254,&[name,n],&text)).unwrap();send(s,id,2068,&[name]);
    assert_eq!(value(s,id,2115,&[name,0x8b81,4]),1);name
}
fn program(s:&mut Session,id:PipeId){
    let v=shader(s,id,0x8b31,"attribute vec2 pos;void main(){gl_Position=vec4(pos,0.,1.);}");
    let f=shader(s,id,0x8b30,"precision mediump float;void main(){gl_FragColor=vec4(1.,0.,0.,1.);}");
    let p=value(s,id,2073,&[]);for sh in [v,f]{send(s,id,2049,&[p,sh]);}
    s.feed(id,&packet(2050,&[p,0,4],b"pos\0")).unwrap();send(s,id,2137,&[p]);
    assert_eq!(value(s,id,2112,&[p,0x8b82,4]),1);send(s,id,2178,&[p]);
}
fn alloc(target:u32,len:u32,src:&[u8],usage:u32)->Vec<u8>{
    let mut data=src.to_vec();data.extend(usage.to_le_bytes());packet(2060,&[target,len,src.len()as u32],&data)
}
fn attrib_at(offset:u32)->Vec<u8>{let mut data=vec![0];data.extend(0u32.to_le_bytes());data.extend(offset.to_le_bytes());
    let wire=packet(2250,&[0,2,0x1406],&data);assert_eq!(wire.len(),29);wire}
fn ids(s:&mut Session,id:PipeId)->(u32,u32){
    let a=send(s,id,2097,&[2,8]);assert_eq!(a.len(),8);
    let (x,y)=(u32::from_le_bytes(a[..4].try_into().unwrap()),u32::from_le_bytes(a[4..].try_into().unwrap()));
    assert!(x!=0&&y!=0&&x!=y);(x,y)
}
fn setup(v:u32,e:u32,filled:u32)->Vec<u8>{
    let mut vertices=vec![];for n in [-1f32,-1.,3.,-1.,-1.,3.]{vertices.extend(n.to_le_bytes());}
    let indices=alloc(EB,5,&[71,0,1,2,99],ST);assert_eq!(indices.len(),29);
    let mut p=vec![packet(2129,&[v],&[]),packet(2051,&[AB,v],&[]),packet(2129,&[v],&[]),alloc(AB,32,&[],DY)];
    if filled>0{p.push(packet(2061,&[AB,8,filled,filled],&vertices[..filled as usize]));}
    p.extend([packet(2091,&[0],&[]),attrib_at(8),packet(2051,&[EB,e],&[]),indices]);
    p.concat()
}
fn draw()->Vec<u8>{packet(2251,&[4,3,0x1401,1],&[])}
#[test]
#[ignore="direct real system EGL/GLES VBO/EBO render across the stock QPR2 protocol"]
fn stock_mesa_indexed_buffers_match_direct_driver(){
    for mutation in [false,true]{
        let mut s=session();let a=open(&mut s);let b=open(&mut s);let mut answers=vec![];
        for (p,fragmented) in [(a,false),(b,true)]{
            program(&mut s,p);let(v,e)=ids(&mut s,p);
            let mut wire=setup(v,e,24);
            for (target,query) in [(AB,0x8764),(AB,0x8765),(EB,0x8764)]{wire.extend(packet(2107,&[target,query,4],&[]));}
            if mutation{wire.extend(packet(2061,&[EB,3,1,1],&[1]));}
            wire.extend(packet(2064,&[0,0,1f32.to_bits(),1f32.to_bits()],&[]));wire.extend(packet(2063,&[0x4000],&[]));
            wire.extend(draw());wire.extend(packet(2140,&[0,0,4,2,RGBA,BYTE,32],&[]));
            wire.extend(packet(2076,&[2,8,v,e],&[]));wire.extend(packet(2129,&[v],&[]));wire.extend(packet(2129,&[e],&[]));wire.extend(packet(2108,&[],&[]));
            let mut answer=vec![];
            if fragmented{let mut pos=0;for n in [1usize,2,7,3,17,5].into_iter().cycle(){if pos==wire.len(){break;}
                let end=(pos+n).min(wire.len());answer.extend(s.feed(p,&wire[pos..end]).unwrap());pos=end;}}
            else{answer=s.feed(p,&wire).unwrap();}
            answers.push(answer);
        }
        let mut expected=vec![0,1];for n in [32u32,DY,5]{expected.extend(n.to_le_bytes());}
        expected.extend((if mutation{[0,0,255,255]}else{[255,0,0,255]}).repeat(8));expected.extend([0;6]);
        let r=std::process::Command::new("python3").arg(concat!(env!("CARGO_MANIFEST_DIR"),"/../tests/native-vmm-mesa-buffer-reference.py")).arg(if mutation{"1"}else{"0"}).output().unwrap();
        assert!(r.status.success(),"independent EGL failed: {}",String::from_utf8_lossy(&r.stderr));
        assert_eq!(r.stdout,expected);assert_eq!(answers[0],expected);assert_eq!(answers[1],expected);
        expected[14]^=1;assert_ne!(answers[1],expected);
    }
    // Real >128 KiB upload, well beyond the old 16 KiB texture packet size.
    // Fetch positions only from the tail; a truncated upload cannot paint red.
    {
        let mut s=session();let p=open(&mut s);program(&mut s,p);let(v,e)=ids(&mut s,p);
        let len=128*1024+8;let mut src=vec![0u8;len-24];
        for coord in [-1f32,-1.,3.,-1.,-1.,3.]{src.extend(coord.to_le_bytes());}
        send(&mut s,p,2051,&[AB,v]);let pkt=alloc(AB,len as u32,&src,DY);
        for chunk in pkt.chunks(4093){assert!(s.feed(p,chunk).unwrap().is_empty());}
        assert_eq!(value(&mut s,p,2107,&[AB,0x8764,4]),len as u32);
        send(&mut s,p,2091,&[0]);s.feed(p,&attrib_at((len-24)as u32)).unwrap();
        send(&mut s,p,2051,&[EB,e]);s.feed(p,&alloc(EB,4,&[0,0,1,2],ST)).unwrap();
        for _ in 0..300{assert_eq!(send(&mut s,p,2129,&[v]),[1]);}
        send(&mut s,p,2064,&[0,0,1f32.to_bits(),1f32.to_bits()]);send(&mut s,p,2063,&[0x4000]);
        s.feed(p,&draw()).unwrap();
        assert_eq!(send(&mut s,p,2140,&[0,0,4,2,RGBA,BYTE,32]),[255,0,0,255].repeat(8));
        let head=[2060u32.to_le_bytes(),(2u32*1024*1024).to_le_bytes()].concat();
        assert!(s.feed(p,&head).is_err(),"oversize header must reject immediately without its body");
    }
    // Negative cases are isolated so a previous channel failure cannot prove anything.
    for case in 0..6{
        let mut s=session();let a=open(&mut s);program(&mut s,a);let(v,e)=ids(&mut s,a);
        let expected=setup(v,e,if case==0{23}else{24});assert_eq!(s.feed(a,&expected).unwrap(),[0,1]);
        let bad=match case{
            0=>draw(), // last byte of third vertex uninitialized
            1=>{s.feed(a,&packet(2061,&[EB,3,1,1],&[3])).unwrap();draw()}, // index 3 is outside VBO
            2=>{s.feed(a,&alloc(EB,5,&[],ST)).unwrap();draw()}, // reallocation discards old index initialization
            3=>packet(2061,&[AB,31,2,2],&[1,2]), // overrun GPU store
            4=>packet(2061,&[AB,0,8,4],&[1,2,3,4]), // wrong declared data length
            _=>{let b=open(&mut s);assert_eq!(send(&mut s,b,2129,&[v]),[0]);
                assert!(s.feed(b,&packet(2051,&[AB,v],&[])).is_err());continue}
        };
        assert!(s.feed(a,&bad).is_err(),"invalid buffer case {case} admitted");
    }
}
