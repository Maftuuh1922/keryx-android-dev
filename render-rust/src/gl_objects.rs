//! GLES2 object-transfer subset of Android gfxstream QPR2's unchecksummed
//! generated gl2_enc.cpp. Decode explicit byte counts before touching EGL.
//! No guest pointer, PBO offset, shared context or vendor extension accepted.
use crate::invalid;
use std::io::Result;
pub(crate) const SIDE:u32=64;
pub(crate) const PANEL:u32=1024;
pub(crate) const NAMES:usize=8;
pub(crate) const MAX_PACKET:usize=44+4*SIDE as usize*SIDE as usize;
pub(crate) const TEX:u32=0x0de1;
pub(crate) const FBO:u32=0x8d40;
pub(crate) const COLOR:u32=0x8ce0;
pub(crate) const RGBA:u32=0x1908;
pub(crate) const BYTE:u32=0x1401;
#[derive(Clone,Copy,Debug,PartialEq,Eq)]pub(crate) enum Kind{Texture,Framebuffer,Renderbuffer}
pub(crate) enum Command<'a>{
    Copy2D([u32;8]),
    Gen(Kind,usize),Delete(Kind,Vec<u32>),Active,Bind(Kind,u32),Parameter(u32,u32),
    Image(u32,u32,Option<&'a[u8]>),Sub(u32,u32,u32,u32,&'a[u8]),
    Attach(u32),RbStorage(u32,u32,u32),RbAttach(u32,u32),RbQuery(u32),IsRb(u32),Status,Read(u32,u32,u32,u32),
}
pub(crate) fn size(op:u32,n:usize)->Option<usize>{
    match op{
        2072=>Some(40),
        2048|2062|2133=>Some(12),2052|2053|2054|2099|2100|2101=>Some(16),2156|2114=>Some(20),2094|2142=>Some(24),2095=>Some(28),2140=>Some(36),
        2077|2079|2081 if (16..=16+4*NAMES).contains(&n)&&n%4==0=>Some(n),
        2153|2158 if (44..=MAX_PACKET).contains(&n)&&n%4==0=>Some(n),
        _=>None,
    }
}
pub(crate) fn decode(op:u32,p:&[u8])->Result<Command<'_>>{
    decode_with_side(op,p,SIDE)
}
pub(crate) fn decode_with_side(op:u32,p:&[u8],side:u32)->Result<Command<'_>>{
    use Command::*;
    let err=||invalid("unsupported GLES2 object format, name count, dimensions or byte span");
    if size(op,p.len()+8)!=Some(p.len()+8){return Err(err());}
    let a=|i:usize|u32::from_le_bytes(p[4*i..4*i+4].try_into().unwrap());
    let k=if matches!(op,2052|2099|2077){Kind::Framebuffer}else if matches!(op,2053|2100|2079){Kind::Renderbuffer}else{Kind::Texture};
    let dims=|w,h|(1..=side).contains(&w)&&(1..=side).contains(&h);
    if !matches!(side,SIDE|PANEL)||side==SIDE&&matches!(op,2053|2079|2094|2100|2114|2133|2142){return Err(err());}
    Ok(match op{
        2072=>Copy2D(std::array::from_fn(a)),
        2142 if a(0)==0x8d41&&matches!(a(1),0x8051|0x8058|0x8056|0x8057|0x8d62|0x81a5|0x8d48)&&dims(a(2),a(3))=>RbStorage(a(1),a(2),a(3)),
        2094 if a(0)==FBO&&matches!(a(1),COLOR|0x8d00|0x8d20)&&a(2)==0x8d41=>RbAttach(a(1),a(3)),
        2114 if a(0)==0x8d41&&matches!(a(1),0x8d42..=0x8d44|0x8d50..=0x8d55)&&a(2)==4=>RbQuery(a(1)),
        2133=>IsRb(a(0)),
        2099|2100|2101 if a(0)<=NAMES as u32&&a(1)==4*a(0)=>Gen(k,a(0) as usize),
        2077|2079|2081 if a(0)<=NAMES as u32&&a(1)==4*a(0)&&p.len()==8+a(1) as usize=>Delete(k,(0..a(0) as usize).map(|i|a(i+2)).collect()),
        2048 if a(0)==0x84c0=>Active,
        2052|2053|2054 if a(0)==match k{Kind::Texture=>TEX,Kind::Framebuffer=>FBO,Kind::Renderbuffer=>0x8d41}=>Bind(k,a(1)),
        2156 if a(0)==TEX&&match a(1){0x2800|0x2801=>matches!(a(2),0x2600|0x2601),0x2802|0x2803=>matches!(a(2),0x812f|0x2901|0x8370),_=>false}=>Parameter(a(1),a(2)),
        2153 if a(0)==TEX&&a(1)==0&&a(2)==RGBA&&dims(a(3),a(4))&&a(5)==0&&a(6)==RGBA&&a(7)==BYTE
            &&(a(8)==0||a(8)==4*a(3)*a(4))&&p.len()==36+a(8) as usize=>Image(a(3),a(4),(a(8)!=0).then_some(&p[36..])),
        2158 if a(0)==TEX&&a(1)==0&&a(2)<=side&&a(3)<=side&&dims(a(4),a(5))&&a(6)==RGBA&&a(7)==BYTE
            &&a(8)==4*a(4)*a(5)&&p.len()==36+a(8) as usize=>Sub(a(2),a(3),a(4),a(5),&p[36..]),
        2095 if a(0)==FBO&&a(1)==COLOR&&a(2)==TEX&&a(4)==0=>Attach(a(3)),
        2062 if a(0)==FBO=>Status,
        2140 if a(0)<=side&&a(1)<=side&&dims(a(2),a(3))&&a(4)==RGBA&&a(5)==BYTE&&a(6)==4*a(2)*a(3)&&a(6)<=16*1024=>Read(a(0),a(1),a(2),a(3)),
        _=>return Err(err()),
    })
}
