fn compile(s:&mut Session,id:PipeId,stage:u32,body:&str)->(u32,u32){
    let sh=value(s,id,2074,&[stage]);let mut data=body.as_bytes().to_vec();data.push(0);
    let n=data.len() as u32;data.extend(n.to_le_bytes());s.feed(id,&packet(2254,&[sh,n],&data)).unwrap();
    send(s,id,2068,&[sh]);(sh,value(s,id,2115,&[sh,0x8b81,4]))
}
fn locate(s:&mut Session,id:PipeId,p:u32,name:&str)->u32{
    let mut q=name.as_bytes().to_vec();q.push(0);u32::from_le_bytes(s.feed(id,&packet(2124,&[p,q.len() as u32],&q)).unwrap().try_into().unwrap())
}
fn projected(s:&mut Session,id:PipeId,name:u32)->String{
    let n=-(value(s,id,10003,&[name,0,0]) as i32);assert!(n>1&&n<200);
    let r=send(s,id,10003,&[name,n as u32,n as u32]);assert_eq!(r.len(),n as usize+4);
    assert_eq!(i32::from_le_bytes(r[r.len()-4..].try_into().unwrap()),n);
    std::ffi::CStr::from_bytes_with_nul(&r[..n as usize]).unwrap().to_str().unwrap().into()
}
#[test]
#[ignore="requires real current GLES driver compiler and reflection"]
fn mesa_es100_reflection_uniform_sampler_changes_guest_pixel(){
    let mut s=Session::with_host_context().unwrap();let id=open(&mut s);
    let v=projected(&mut s,id,0x1f02);assert!(v.starts_with("OpenGL ES 2.0 ")&&v.contains("experimental"));
    let v=projected(&mut s,id,0x8b8c);assert!(v.starts_with("OpenGL ES GLSL ES 1.00 "));
    let (bad,b)=compile(&mut s,id,0x8b30,"precision mediump float; void main(){ gl_FragColor = variableThatDoesNotExist; }");
    assert_eq!(b,0,"true driver compile status on invalid source");assert!(value(&mut s,id,2115,&[bad,0x8b84,4])>0);
    let (vs,ok)=compile(&mut s,id,0x8b31,"#version 100\nattribute vec2 position;uniform mat4 projection;void main(){gl_Position=projection*vec4(position,0.,1.);}");assert_eq!(ok,1);
    let (fs,ok)=compile(&mut s,id,0x8b30,"#version 100\nprecision mediump float;uniform vec4 shade[2];uniform float amount;uniform sampler2D sourceTex;void main(){gl_FragColor=texture2D(sourceTex,vec2(0.5))*amount+shade[0]+shade[1];}");assert_eq!(ok,1);
    let p=value(&mut s,id,2073,&[]);for sh in [vs,fs]{send(&mut s,id,2049,&[p,sh]);}
    s.feed(id,&packet(2050,&[p,0,9],b"position\0")).unwrap();send(&mut s,id,2137,&[p]);
    assert_eq!(value(&mut s,id,2112,&[p,0x8b82,4]),1);
    let n=value(&mut s,id,2112,&[p,0x8b86,4]);assert_eq!(n,4);assert_eq!(value(&mut s,id,2112,&[p,0x8b89,4]),1);
    let attr=send(&mut s,id,2102,&[p,0,32,4,4,4,32]);assert_eq!(attr.len(),44);
    assert_eq!(&attr[12..21],b"position\0");assert_eq!(&attr[8..12],&0x8b50u32.to_le_bytes());
    let mut found=false;
    for idx in 0..n{let a=send(&mut s,id,2103,&[p,idx,64,0,4,4,64]);assert_eq!(a.len(),72);
        let z=a[8..].iter().position(|x|*x==0).unwrap();if &a[8..8+z]==b"shade[0]"{found=true;assert_eq!(&a[..4],&2u32.to_le_bytes());assert_eq!(&a[4..8],&0x8b52u32.to_le_bytes());}
    }assert!(found);
    let sampler=locate(&mut s,id,p,"sourceTex");let amount=locate(&mut s,id,p,"amount");let shade=locate(&mut s,id,p,"shade[0]");let matrix=locate(&mut s,id,p,"projection");
    assert_eq!(locate(&mut s,id,p,"absent"),u32::MAX);
    for q in [sampler,amount,shade,matrix]{assert_ne!(q,u32::MAX);}
    send(&mut s,id,2178,&[p]);send(&mut s,id,2161,&[sampler,0]);
    send(&mut s,id,2159,&[amount,1f32.to_bits()]);send(&mut s,id,2171,&[shade,0,0,1f32.to_bits(),0]);
    let mut m=vec![0];m.extend(64u32.to_le_bytes());
    for i in 0..16{m.extend((if i%5==0{1f32}else{0f32}).to_le_bytes());}
    s.feed(id,&packet(2177,&[matrix,1],&m)).unwrap();
    let t=value(&mut s,id,2101,&[1,4]);send(&mut s,id,2054,&[TEX,t]);for k in [0x2800,0x2801]{send(&mut s,id,2156,&[TEX,k,0x2600]);}
    s.feed(id,&packet(2153,&[TEX,0,RGBA,1,1,0,RGBA,BYTE,4],&[255,0,0,255])).unwrap();
    send(&mut s,id,2091,&[0]);let mut at=vec![0];at.extend(0u32.to_le_bytes());at.extend(24u32.to_le_bytes());
    for f in [-1f32,-1.,1.,-1.,-1.,1.]{at.extend(f.to_le_bytes());}at.extend(24u32.to_le_bytes());
    s.feed(id,&packet(2249,&[0,2,0x1406],&at)).unwrap();
    send(&mut s,id,2064,&[0,0,0,1f32.to_bits()]);send(&mut s,id,2063,&[0x4000]);send(&mut s,id,2088,&[4,0,3]);
    assert_eq!(send(&mut s,id,2140,&[0,0,1,1,RGBA,BYTE,4]),[255,0,255,255]);
    send(&mut s,id,2171,&[shade,0,1f32.to_bits(),0,0]);send(&mut s,id,2088,&[4,0,3]);
    assert_eq!(send(&mut s,id,2140,&[0,0,1,1,RGBA,BYTE,4]),[255,255,0,255]);
    assert_eq!(value(&mut s,id,2108,&[]),0);
    assert!(s.feed(id,&packet(2161,&[sampler,1],&[])).is_err(),"no unowned texture units");
}

#[test]
fn compiler_wire_rejects_bad_arithmetic_spans_and_unbounded_sources(){
    for source in ["#define LOOP while\nvoid main(){LOOP(true){}}","void main(){for(;;){}}","vec4 f(){return vec4(1.);} void main(){gl_FragColor=f();}","uniform vec4 huge[9999999];void main(){}", "void main(){ /****/while(true){} }"]{
        let mut p=Vec::new();p.extend(1u32.to_le_bytes());let n=source.len() as u32+1;p.extend(n.to_le_bytes());p.extend(source.as_bytes());p.push(0);p.extend(n.to_le_bytes());
        assert!(crate::shader_wire::source(&p).is_err(),"{source}");
    }
}
