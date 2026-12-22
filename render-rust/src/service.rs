//! Bounded, internal offscreen renderer protocol. Not a guest ABI or EGL claim.
use crate::{invalid, session::Device, Vertex};
use std::io::{Read, Result, Write};

const MAX_REQUEST:usize=64;
const MAX_OPERATIONS:usize=128;
const MAX_READ_PIXELS:usize=16383;
const BIND_DRAW_READ:u8=9;
const UNBIND_CONTEXT:u8=10;
fn u16at(p:&[u8],n:usize)->u16{u16::from_le_bytes([p[n],p[n+1]])}
fn u32at(p:&[u8],n:usize)->u32{u32::from_le_bytes(p[n..n+4].try_into().unwrap())}

fn execute(d:&mut Device,op:u8,p:&[u8])->Result<Vec<u8>>{
    let mut out=Vec::new();
    match (op,p.len()){
        (1,4)=>{
            let (w,h)=(u16at(p,0),u16at(p,2));
            if w>512||h>512{return Err(invalid("session surface exceeds 512 pixels per axis"));}
            out.extend_from_slice(&d.create_surface(w.into(),h.into())?.to_le_bytes());
        }
        (2,0)=>out.extend_from_slice(&d.create_context()?.to_le_bytes()),
        (3,8)=>d.bind(u32at(p,0),u32at(p,4))?,
        (4,6)=>d.clear(p[..4].try_into().unwrap(),u16at(p,4))?,
        (5,30)=>{
            let v=std::array::from_fn(|i|{
                let n=i*10;
                Vertex::new(u16at(p,n) as i16 as i32,u16at(p,n+2) as i16 as i32,
                    u16at(p,n+4),p[n+6..n+10].try_into().unwrap(),[0,0])
            });
            let stats=d.triangle(v,None)?;
            out.extend_from_slice(&(stats.covered as u32).to_le_bytes());
            out.extend_from_slice(&(stats.written as u32).to_le_bytes());
        }
        (6,8)=>{
            let (x,y,w,h)=(u16at(p,0),u16at(p,2),u16at(p,4),u16at(p,6));
            let n=usize::from(w).checked_mul(usize::from(h))
                .filter(|&n| (1..=MAX_READ_PIXELS).contains(&n)).ok_or_else(||invalid("readback frame budget exceeded"))?;
            let mut pixels=crate::filled(n,[0;4])?;
            d.read_pixels(x.into(),y.into(),w.into(),h.into(),&mut pixels)?;
            out.reserve(n*4);
            for pixel in pixels {out.extend_from_slice(&pixel);}
        }
        (7,4)=>d.destroy_context(u32at(p,0))?,
        (8,4)=>d.destroy_surface(u32at(p,0))?,
        (BIND_DRAW_READ,12)=>d.bind_surfaces(u32at(p,0),u32at(p,4),u32at(p,8))?,
        (UNBIND_CONTEXT,4)=>d.unbind_context(u32at(p,0))?,
        _=>return Err(invalid("wrong renderer payload length")),
    }
    Ok(out)
}

pub fn serve(mut source:impl Read,mut sink:impl Write)->Result<()>{
    let mut device=Device::default();
    let mut frame=[0;8];
    let mut payload=[0;MAX_REQUEST];
    let mut operations=0;
    loop {
        match source.read(&mut frame[..1]) {
            Ok(0)=>return Ok(()),
            Ok(_)=>{},
            Err(e) if e.kind()==std::io::ErrorKind::Interrupted=>continue,
            Err(e)=>return Err(e),
        }
        if operations==MAX_OPERATIONS{return Err(invalid("session operation budget exhausted"));}
        operations+=1;
        source.read_exact(&mut frame[1..])?;
        if &frame[..4]!=b"KRS1"||frame[5]!=0{return Err(invalid("invalid request header"));}
        let n=usize::from(u16at(&frame,6));
        if n>MAX_REQUEST{return Err(invalid("request exceeds frame budget"));}
        source.read_exact(&mut payload[..n])?;
        let op=frame[4];
        let (status,out)=if !(1..=UNBIND_CONTEXT).contains(&op){(2,Vec::new())} else {
            match execute(&mut device,op,&payload[..n]){
                Ok(out)=>(0,out),Err(_)=>(1,Vec::new())
            }
        };
        let m=u16::try_from(out.len()).map_err(|_|invalid("response exceeds frame budget"))?;
        frame[5]=status;frame[6..8].copy_from_slice(&m.to_le_bytes());
        sink.write_all(&frame)?;
        sink.write_all(&out)?;
        sink.flush()?;
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn split_bindings_control_real_pixels_and_bound_surface_lifetimes(){
        fn words(ids:&[u32])->Vec<u8>{ids.iter().flat_map(|id|id.to_le_bytes()).collect()}
        fn frame(op:u8,status:u8,body:&[u8])->Vec<u8>{
            let mut bytes=b"KRS1".to_vec();
            bytes.extend([op,status]);
            bytes.extend((body.len() as u16).to_le_bytes());
            bytes.extend(body);
            bytes
        }
        let mut requests=Vec::new();
        let mut expected=Vec::new();
        let mut add=|op:u8,payload:&[u8],status:u8,result:&[u8]|{
            requests.extend(frame(op,0,payload));
            expected.extend(frame(op,status,result));
        };
        let blue=[5,17,240,255];
        let red=[249,12,6,255];
        let sample=[0,0,0,0,1,0,1,0];
        add(1,&[4,0,4,0],0,&words(&[1]));
        add(1,&[2,0,2,0],0,&words(&[2]));
        add(2,&[],0,&words(&[3]));
        add(3,&words(&[3,2]),0,&[]);
        add(4,&[blue.as_slice(),&[255,255]].concat(),0,&[]);
        add(9,&words(&[3,1,2]),0,&[]);
        add(4,&[red.as_slice(),&[255,255]].concat(),0,&[]);
        add(6,&sample,0,&blue);
        add(6,&[3,0,0,0,1,0,1,0],1,&[]); // inside draw target, outside read target
        add(8,&words(&[2]),1,&[]); // cannot remove a read-only association
        add(9,&words(&[3,1]),1,&[]);
        add(9,&words(&[3,1,99]),1,&[]);
        add(10,&words(&[99]),1,&[]);
        add(10,&words(&[3,0]),1,&[]);
        add(11,&[],2,&[]);
        add(6,&sample,0,&blue); // all rejected frames left the original binding intact
        add(9,&words(&[3,2,1]),0,&[]);
        add(6,&sample,0,&red);  // original draw changed independently of original read
        add(10,&words(&[3]),0,&[]);
        add(6,&sample,1,&[]); // no current target after unbind
        add(8,&words(&[1]),0,&[]);
        add(8,&words(&[2]),0,&[]);
        add(9,&words(&[3,1,2]),1,&[]); // reclaimed resource handles are invalid
        let mut out=Vec::new();
        serve(requests.as_slice(),&mut out).unwrap();
        assert_eq!(out,expected);
    }
    #[test] fn fragmented_input_and_bounded_failure(){
        struct One<'a>(&'a [u8]);
        impl Read for One<'_>{
            fn read(&mut self,out:&mut [u8])->Result<usize>{
                if self.0.is_empty()||out.is_empty(){return Ok(0);}
                out[0]=self.0[0];self.0=&self.0[1..];Ok(1)
            }
        }
        let mut out=Vec::new();
        serve(One(b"KRS1\x02\x00\x00\x00"),&mut out).unwrap();
        assert_eq!(out,b"KRS1\x02\x00\x04\x00\x01\x00\x00\x00");
        assert!(serve(One(b"KRS1\x01\x00\x41\x00"),Vec::new()).is_err());
        assert!(serve(One(b"KRS1\x01\x00\x04\x00\x01"),Vec::new()).is_err());
        let many=b"KRS1\xff\x00\x00\x00".repeat(129);
        assert!(serve(One(&many),Vec::new()).is_err());
    }
}
