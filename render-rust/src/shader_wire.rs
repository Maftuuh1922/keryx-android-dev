//! Bounded QPR2 GLES2 compiler/reflection packet shapes. Only checksummed-off
//! little-endian packets; driver source bytes are never host pointers.
use crate::invalid;
use std::{ffi::CStr,io::Result};
pub(crate) const SOURCE:usize=8192;
pub(crate) const NAME:usize=256;
pub(crate) fn size(op:u32,n:usize)->Option<usize>{
    match op{
        2254 if (22..=20+SOURCE).contains(&n)=>Some(n),
        2102|2103=>Some(36),
        2050 if (22..=20+NAME).contains(&n)=>Some(n),
        2105|2124 if (18..=16+NAME).contains(&n)=>Some(n),
        2159|2161=>Some(16),2171=>Some(28),2177 if (21..=21+16*64).contains(&n)&&(n-21)%64==0=>Some(n),
        _=>None,
    }
}
pub(crate) fn named(p:&[u8],i:usize)->Result<&CStr>{
    let start=(i+1)*4;let n=u32::from_le_bytes(p[i*4..start].try_into().unwrap()) as usize;
    let data=&p[start..];
    if !(2..=NAME).contains(&n)||data.len()!=n||!data[..n-1].iter().all(|c|c.is_ascii_alphanumeric()||matches!(c,b'_'|b'['|b']'|b'.')){
        return Err(invalid("unsupported reflected GLSL identifier or span"));
    }
    CStr::from_bytes_with_nul(data).map_err(|_|invalid("expected one NUL at end of reflected identifier"))
}
pub(crate) fn source(p:&[u8])->Result<&[u8]>{
    if p.len()<14{return Err(invalid("short packed shader source"));}
    let n=u32::from_le_bytes(p[4..8].try_into().unwrap()) as usize;
    if !(2..=SOURCE).contains(&n)||p.len()!=12+n||u32::from_le_bytes(p[8+n..].try_into().unwrap())as usize!=n{
        return Err(invalid("packed shader size mismatch"));
    }
    let data=&p[8..8+n];let body=CStr::from_bytes_with_nul(data).map_err(|_|invalid("expected single terminal NUL in shader"))?.to_bytes();
    if !body.iter().all(|&c|matches!(c,b'\n'|b'\r'|b'\t'|0x20..=0x7e))||body.contains(&b'\\'){
        return Err(invalid("shader contains non-ASCII byte or line splice"));
    }
    let mut budget=0usize;
    // Deliberately admit straight-line GLES 1.00, not arbitrary unbounded guest
    // loops, macros or modern driver-only extensions. Mesa still parses/types,
    // optimizes and links; syntax/semantic compile errors are normal GL results.
    let mut plain=Vec::with_capacity(body.len());let mut i=0;
    while i<body.len(){
        if body[i..].starts_with(b"//"){while i<body.len()&&body[i]!=b'\n'{i+=1;}plain.push(b' ');continue;}
        if body[i..].starts_with(b"/*"){let Some(j)=body[i+2..].windows(2).position(|x|x==b"*/")else{return Err(invalid("unterminated shader comment"));};i+=j+4;plain.push(b' ');continue;}
        plain.push(body[i]);i+=1;
    }
    let plain=std::str::from_utf8(&plain).unwrap();let mut main_count=0;let mut braces=0i32;
    for line in plain.lines(){
        let line=line.trim();if line.is_empty(){continue;}
        if let Some(dir)=line.strip_prefix('#'){
            if dir.split_whitespace().collect::<Vec<_>>()!=["version","100"]{return Err(invalid("GLSL directive outside transport profile"));}continue;
        }
        if line.contains('#'){return Err(invalid("unexpected GLSL preprocessing"));}
        let mut tokens=Vec::new();let mut off=0;let bs=line.as_bytes();
        while off<bs.len(){let a=off;off+=1;if bs[a].is_ascii_whitespace(){continue;}
            if bs[a].is_ascii_alphanumeric()||bs[a]==b'_'{
                while off<bs.len()&&(bs[off].is_ascii_alphanumeric()||bs[off]==b'_'){off+=1;}
            }
            tokens.push(&line[a..off]);
        }
        for t in tokens{
            budget+=1;if budget>2048{return Err(invalid("shader token budget exceeded"));}
            match t{
                "for"|"while"|"do"|"samplerCube"|"samplerExternalOES"|"struct"=>return Err(invalid("shader exceeds bounded execution profile")),
                "main"=>main_count+=1,
                "{"=>{braces+=1;if braces>24{return Err(invalid("shader nesting quota"));}},
                "}"=>braces-=1,
                _=>{},
            }
        }
    }
    // No giant arrays or generated helper call graph. Express arithmetic in
    // main; later versions can expand this profile after measuring real guests.
    let joined=plain.split_whitespace().collect::<Vec<_>>().join(" ");
    if main_count>1||!bounded_shapes(&joined){return Err(invalid("shader declarations exceed resource budget"));}
    Ok(body)
}
fn bounded_shapes(s:&str)->bool{
    let b=s.as_bytes();let mut i=0;let mut depth=0i32;let mut previous=0u8;
    while i<b.len(){let c=b[i];i+=1;
        if c.is_ascii_whitespace(){continue;}
        if c==b'['{
            let Some(n)=b[i..].iter().position(|&x|x==b']')else{return false;};
            let Ok(index)=std::str::from_utf8(&b[i..i+n])else{return false;};
            if !index.trim().parse::<u32>().is_ok_and(|v|v<=64){return false;}i+=n+1;
        }
        if c==b'{'{
            if depth==0&&previous==b')'{
                let before=s[..i-1].trim_end();let Some(open)=before.rfind('(')else{return false;};
                if before[..open].trim_end().split(|c:char|!c.is_ascii_alphanumeric()&&c!='_').next_back()!=Some("main"){return false;}
            }depth+=1;
        }else if c==b'}'{depth-=1;}
        previous=c;
    }
    true
}
