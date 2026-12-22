//! GLES2 object-transfer subset of Android gfxstream QPR2's unchecksummed
//! generated gl2_enc.cpp. Decode explicit byte counts before touching EGL.
//! No guest pointer, PBO offset, shared context or vendor extension accepted.
use crate::invalid;
use std::io::Result;
pub(crate) const SIDE:u32=64;
pub(crate) const NAMES:usize=8;
pub(crate) const MAX_PACKET:usize=44+4*SIDE as usize*SIDE as usize;
pub(crate) const TEX:u32=0x0de1;
pub(crate) const FBO:u32=0x8d40;
pub(crate) const COLOR:u32=0x8ce0;
pub(crate) const RGBA:u32=0x1908;
pub(crate) const BYTE:u32=0x1401;
#[derive(Clone,Copy,Debug,PartialEq,Eq)]pub(crate) enum Kind{Texture,Framebuffer}
pub(crate) enum Command<'a>{
    Gen(Kind,usize),Delete(Kind,Vec<u32>),Active,Bind(Kind,u32),Parameter(u32,u32),
    Image(u32,u32,Option<&'a[u8]>),Sub(u32,u32,u32,u32,&'a[u8]),
    Attach(u32),Status,Read(u32,u32,u32,u32),
}
pub(crate) fn size(op:u32,n:usize)->Option<usize>{
    match op{
        2048|2062=>Some(12),2052|2054|2099|2101=>Some(16),2156=>Some(20),2095=>Some(28),2140=>Some(36),
        2077|2081 if (16..=16+4*NAMES).contains(&n)&&n%4==0=>Some(n),
        2153|2158 if (44..=MAX_PACKET).contains(&n)&&n%4==0=>Some(n),
        _=>None,
    }
}
pub(crate) fn decode(op:u32,p:&[u8])->Result<Command<'_>>{
    use Command::*;
    let err=||invalid("unsupported GLES2 object format, name count, dimensions or byte span");
    if size(op,p.len()+8)!=Some(p.len()+8){return Err(err());}
    let a=|i:usize|u32::from_le_bytes(p[4*i..4*i+4].try_into().unwrap());
    let k=if matches!(op,2052|2099|2077){Kind::Framebuffer}else{Kind::Texture};
    let dims=|w,h|(1..=SIDE).contains(&w)&&(1..=SIDE).contains(&h);
    Ok(match op{
        2099|2101 if a(0)<=NAMES as u32&&a(1)==4*a(0)=>Gen(k,a(0) as usize),
        2077|2081 if a(0)<=NAMES as u32&&a(1)==4*a(0)&&p.len()==8+a(1) as usize=>Delete(k,(0..a(0) as usize).map(|i|a(i+2)).collect()),
        2048 if a(0)==0x84c0=>Active,
        2052|2054 if a(0)==if k==Kind::Texture{TEX}else{FBO}=>Bind(k,a(1)),
        2156 if a(0)==TEX&&match a(1){0x2800|0x2801=>matches!(a(2),0x2600|0x2601),0x2802|0x2803=>matches!(a(2),0x812f|0x2901|0x8370),_=>false}=>Parameter(a(1),a(2)),
        2153 if a(0)==TEX&&a(1)==0&&a(2)==RGBA&&dims(a(3),a(4))&&a(5)==0&&a(6)==RGBA&&a(7)==BYTE
            &&(a(8)==0||a(8)==4*a(3)*a(4))&&p.len()==36+a(8) as usize=>Image(a(3),a(4),(a(8)!=0).then_some(&p[36..])),
        2158 if a(0)==TEX&&a(1)==0&&a(2)<=SIDE&&a(3)<=SIDE&&dims(a(4),a(5))&&a(6)==RGBA&&a(7)==BYTE
            &&a(8)==4*a(4)*a(5)&&p.len()==36+a(8) as usize=>Sub(a(2),a(3),a(4),a(5),&p[36..]),
        2095 if a(0)==FBO&&a(1)==COLOR&&a(2)==TEX&&a(4)==0=>Attach(a(3)),
        2062 if a(0)==FBO=>Status,
        2140 if a(0)<=SIDE&&a(1)<=SIDE&&dims(a(2),a(3))&&a(4)==RGBA&&a(5)==BYTE&&a(6)==4*a(2)*a(3)=>Read(a(0),a(1),a(2),a(3)),
        _=>return Err(err()),
    })
}
