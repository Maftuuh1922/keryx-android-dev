//! Config description for CPU-backed offscreen RGBA8 images, never exposed to
//! the stock guest. Public EGL tokens describe storage, not GLES conformance.
//! RenderControl (no checksum): gfxstream guest/renderControl_enc; host
//! gl/emulated_egl_config.cpp::packConfigs. All sizes except slots are bytes.
use super::{invalid, scalar, word, MAX_SIDE};
use std::io::Result;

const EGL_NONE: u32 = 0x3038;
const EGL_BAD_ATTRIBUTE: i32 = 0x3004;
const SURFACE_TYPE: u32 = 0x3033;
const RENDERABLE_TYPE: u32 = 0x3040;
const PBUFFER: u32 = 1;
const MAX_PAIRS: usize = 32;
const MAX_REPLY_WORDS: usize = 256;
pub(super) const MAX_CHOOSE_FRAME: usize = 24 + (2 * MAX_PAIRS + 1) * 4;

#[derive(Clone, Copy)]
enum Rule { Minimum, Exact, Mask, QueryOnly }
use Rule::*;
const ATTRS: &[(u32, u32, Rule)] = &[
    (0x3020,32,Minimum), // BUFFER_SIZE
    (0x3021,8,Minimum), (0x3022,8,Minimum), (0x3023,8,Minimum), (0x3024,8,Minimum),
    (0x3025,0,Minimum), (0x3026,0,Minimum), // depth, stencil
    (0x3027,0x3051,Exact), // NON_CONFORMANT_CONFIG
    (0x3028,1,Exact), // CONFIG_ID; RenderControl uses the table index, zero
    (0x302a,MAX_SIDE as u32,QueryOnly),
    (0x302b,(MAX_SIDE*MAX_SIDE) as u32,QueryOnly),
    (0x302c,MAX_SIDE as u32,QueryOnly),
    (0x3031,0,Minimum), (0x3032,0,Minimum), // samples, sample buffers
    (SURFACE_TYPE,PBUFFER,Mask), (0x303f,0x308e,Exact), // RGB_BUFFER
    (RENDERABLE_TYPE,0,Mask), (0x3042,0,Mask), // No general client API or conformance
];

pub(super) enum Selection { Selected(u32), NoMatch, Unchanged }

fn respond(mut data:Vec<u8>, ret:i32, state:Selection)->(Vec<u8>,Selection) {
    data.extend(ret.to_le_bytes());
    (data,state)
}
pub(super) fn query(op:u32,p:&[u8])->Result<(Vec<u8>,Selection)> {
    match op {
        10004 if p==4u32.to_le_bytes() => Ok(respond(scalar(ATTRS.len() as u32),1,Selection::Unchanged)),
        10005 if p.len()==8 && word(p,0)==word(p,1) => {
            let cap=word(p,0) as usize;
            if cap>MAX_REPLY_WORDS*4 || cap%4!=0 {return Err(invalid("fixture config matrix capacity"));}
            let need=8*ATTRS.len();
            let mut data=vec![0;cap];
            if cap<need {return Ok(respond(data,-(need as i32),Selection::Unchanged));}
            for (i,&(attr,value,_)) in ATTRS.iter().enumerate() {
                data[4*i..4*i+4].copy_from_slice(&attr.to_le_bytes());
                let j=4*(ATTRS.len()+i);
                data[j..j+4].copy_from_slice(&value.to_le_bytes());
            }
            Ok(respond(data,1,Selection::Unchanged))
        }
        10006 if p.len()>=16 => {
            let n=word(p,0) as usize;
            if n%4!=0 || n>(2*MAX_PAIRS+1)*4 || p.len()!=16+n {
                return Err(invalid("fixture config attribute span"));
            }
            let k=1+n/4;
            let bytes=word(p,k+1) as usize;
            let slots=word(p,k+2) as usize;
            if word(p,k) as usize!=n || slots>MAX_REPLY_WORDS || (bytes!=0 && bytes!=4*slots) {
                return Err(invalid("fixture choose config packed capacities"));
            }
            let data=vec![0;bytes];
            let list=&p[4..4+n];
            // An empty list is legal on the wire. EGL defaults request both a
            // native window and ES1, neither of which this profile promises.
            let pairs=if list.is_empty(){list} else {
                if n%8!=4 || word(list,n/4-1)!=EGL_NONE {
                    return Err(invalid("fixture choose config missing terminal EGL_NONE"));
                }
                &list[..n-4]
            };
            let (mut surface,mut render)=(None,None);
            let mut seen=0u32;
            let mut compatible=true;
            for pair in pairs.chunks_exact(8) {
                let (key,req)=(word(pair,0),word(pair,1));
                let Some((i,&(_,have,rule)))=ATTRS.iter().enumerate().find(|(_,a)|a.0==key) else {
                    return Ok(respond(data,-EGL_BAD_ATTRIBUTE,Selection::Unchanged));
                };
                if seen&(1<<i)!=0 || matches!(rule,QueryOnly) || ((req as i32)<0 && req!=u32::MAX) {
                    return Ok(respond(data,-EGL_BAD_ATTRIBUTE,Selection::Unchanged));
                }
                seen|=1<<i;
                let matched=req==u32::MAX || match rule {
                    Minimum=>have>=req, Exact=>have==req, Mask=>have&req==req, QueryOnly=>false,
                };
                if key==SURFACE_TYPE {surface=Some(matched);}
                if key==RENDERABLE_TYPE {render=Some(matched);}
                compatible &= matched;
            }
            // This deliberately bounded profile checks all supplied constraints:
            // never issue an index for an unsupported window, depth or API.
            compatible &= surface.unwrap_or(false) && render.unwrap_or(false);
            if compatible {
                // The only config is zero-based index zero. A null output
                // pointer receives just the count, not a usable selected index.
                let state=if bytes>0 {Selection::Selected(0)}else{Selection::Unchanged};
                Ok(respond(data,1,state))
            } else {Ok(respond(data,0,Selection::NoMatch))}
        }
        _=>Err(invalid("unsupported fixture configuration request")),
    }
}
