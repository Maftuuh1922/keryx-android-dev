//! Explicit triangle fixture subset, not a GLSL ES implementation.
//! Guest source is parsed into real typed position and constant-color IR;
//! resource lifetimes, coordinates and pixels are independent of the fixture oracle.
//! Wire fields: https://github.com/google/gfxstream/tree/main/guest/GLESv2_enc
use crate::invalid;
use std::{collections::BTreeMap, io::Result};

const VERTEX:u32=0x8b31;
const FRAGMENT:u32=0x8b30;
const MAX_SOURCE:usize=256;
const MAX_NAME:usize=24;
const MAX_SHADERS:usize=8;
const MAX_PROGRAMS:usize=4;
const SEP:i64=256;
pub(super) const MAX_PACKET:usize=20+MAX_SOURCE;

pub(super) fn packet_size(op:u32,n:usize)->Option<usize> {
    let allowed=match op {
        2073=>n==8,
        2068|2074|2078|2080|2087|2091|2137|2178=>n==12,
        2049=>n==16,
        2088|2112|2115=>n==20,
        2189=>n==24,
        2249=>n==57,
        2254=>(22..=MAX_PACKET).contains(&n),
        2050=>(22..=20+MAX_NAME).contains(&n),
        2105=>(18..=16+MAX_NAME).contains(&n),
        _=>false,
    };
    allowed.then_some(n)
}

fn at(p:&[u8],offset:usize)->u32 {u32::from_le_bytes(p[offset..offset+4].try_into().unwrap())}
fn ret(n:u32)->Vec<u8>{n.to_le_bytes().to_vec()}

#[derive(Clone,Debug,PartialEq,Eq)]
enum IR { PositionFromVec2(String), ConstantColor([u8;4]) }
struct Shader { stage:u32, source:Vec<u8>, compiled:Option<IR> }
#[derive(Default)]
struct Program { vertex:Option<u32>, fragment:Option<u32>, binding:Option<String>, linked:Option<Executable> }
#[derive(Clone)]
struct Executable { attribute:String, rgba:[u8;4] }

struct Tokens<'a>(&'a [u8]);
impl<'a> Tokens<'a> {
    fn trim(&mut self) {
        self.0=&self.0[self.0.iter().position(|b|!b.is_ascii_whitespace()).unwrap_or(self.0.len())..];
    }
    fn next(&mut self)->Option<&'a [u8]> {
        self.trim();
        let first=*self.0.first()?;
        let name=|b:u8|b.is_ascii_alphabetic()||b==b'_';
        let decimal=|b:u8|b.is_ascii_digit()||b==b'.';
        let n=if name(first){
            self.0.iter().take_while(|&&b|name(b)||b.is_ascii_digit()).count()
        }else if decimal(first){
            self.0.iter().take_while(|&&b|decimal(b)).count()
        }else {1};
        let (token,left)=self.0.split_at(n);
        self.0=left;
        Some(token)
    }
    fn expect(&mut self,list:&[&[u8]])->Option<()> {
        for &token in list { if self.next()!=Some(token) {return None;} }
        Some(())
    }
    fn decimal(&mut self)->Option<f32> {
        let t=self.next()?;
        if t.len()>12||!t.contains(&b'.')||!t.iter().all(|b|b.is_ascii_digit()||*b==b'.'){return None;}
        let n=std::str::from_utf8(t).ok()?.parse::<f32>().ok()?;
        (0.0..=1.0).contains(&n).then_some(n)
    }
    fn end(&mut self)->bool {self.trim();self.0.is_empty()}
}

fn identifier(bytes:&[u8])->Option<&str> {
    let (&first,tail)=bytes.split_first()?;
    if bytes.len()>=MAX_NAME||!first.is_ascii_alphabetic()&&first!=b'_'
        || !tail.iter().all(|b|b.is_ascii_alphanumeric()||*b==b'_')
        || bytes.starts_with(b"gl_")||bytes.windows(2).any(|w|w==b"__")
        || [b"void".as_slice(),b"main",b"vec2",b"vec4",b"precision",b"float",b"attribute"].contains(&bytes)
    {return None;}
    std::str::from_utf8(bytes).ok()
}

fn compile(stage:u32,src:&[u8])->Option<IR> {
    let mut t=Tokens(src.strip_suffix(&[0])?);
    let ir=if stage==VERTEX {
        t.expect(&[b"attribute",b"vec2"])?;
        let name=t.next()?;
        let attribute=identifier(name)?.to_owned();
        t.expect(&[b";",b"void",b"main",b"(",b")",b"{",b"gl_Position",b"=",b"vec4",b"(",name,b","])?;
        if t.decimal()?!=0.0 {return None;}
        t.expect(&[b","])?;
        if t.decimal()?!=1.0 {return None;}
        IR::PositionFromVec2(attribute)
    }else if stage==FRAGMENT {
        t.expect(&[b"precision",b"mediump",b"float",b";",b"void",b"main",b"(",b")",b"{",b"gl_FragColor",b"=",b"vec4",b"("])?;
        let mut rgba=[0;4];
        for (i,slot) in rgba.iter_mut().enumerate() {
            if i!=0 {t.expect(&[b","])?;}
            *slot=(255.0*t.decimal()?).round() as u8;
        }
        IR::ConstantColor(rgba)
    }else{return None;};
    t.expect(&[b")",b";",b"}"])?;
    t.end().then_some(ir)
}

fn named(payload:&[u8],offset:usize)->Result<&str> {
    let n=at(payload,offset) as usize;
    let name=&payload[offset+4..];
    if !(2..=MAX_NAME).contains(&n)||n!=name.len() {return Err(invalid("fixture attribute name length mismatch"));}
    name.strip_suffix(&[0]).and_then(identifier).ok_or_else(||invalid("unsupported fixture attribute name"))
}

#[derive(Default)]
pub(super) struct Pipeline {
    next:u32,
    shaders:BTreeMap<u32,Shader>,
    programs:BTreeMap<u32,Program>,
    current:Option<u32>,
    attrib:Option<[[f32;2];3]>,
    enabled:bool,
    viewport:Option<[i32;4]>,
}

pub(super) enum Effect { None, Compile, Link, Draw(Draw) }
impl Pipeline {
    fn allocate(&mut self)->Result<u32>{
        self.next=self.next.checked_add(1).ok_or_else(||invalid("fixture shader handle overflow"))?;
        Ok(self.next)
    }
    pub(super) fn execute(&mut self,op:u32,p:&[u8])->Result<(Vec<u8>,Effect)> {
        let arg=|i:usize|at(p,4*i);
        let mut effect=Effect::None;
        let mut result=Vec::new();
        match op {
            2074 if matches!(arg(0),VERTEX|FRAGMENT)&&self.shaders.len()<MAX_SHADERS=>{
                let id=self.allocate()?;
                self.shaders.insert(id,Shader {stage:arg(0),source:Vec::new(),compiled:None});
                result=ret(id);
            }
            2254=>{
                let n=arg(1) as usize;
                if !(2..=MAX_SOURCE).contains(&n)||p.len()!=12+n||at(p,8+n)!=n as u32 {
                    return Err(invalid("fixture shader byte counts do not match"));
                }
                let text=&p[8..8+n];
                if text[n-1]!=0||!text[..n-1].iter().all(|&b|b.is_ascii_graphic()||b.is_ascii_whitespace()){
                    return Err(invalid("fixture shader must be NUL-terminated ASCII source"));
                }
                let s=self.shaders.get_mut(&arg(0)).ok_or_else(||invalid("unknown fixture shader"))?;
                s.source=text.to_vec();
                s.compiled=None;
            }
            2068=>{
                let s=self.shaders.get_mut(&arg(0)).ok_or_else(||invalid("unknown fixture shader"))?;
                s.compiled=compile(s.stage,&s.source);
                if s.compiled.is_some(){effect=Effect::Compile;}
            }
            2115 if arg(1)==0x8b81&&arg(2)==4=>{
                let s=self.shaders.get(&arg(0)).ok_or_else(||invalid("unknown fixture shader status"))?;
                result=ret(u32::from(s.compiled.is_some()));
            }
            2073 if self.programs.len()<MAX_PROGRAMS=>{
                let id=self.allocate()?;
                self.programs.insert(id,Program::default());
                result=ret(id);
            }
            2049=>{
                let id=arg(1);
                let shader=self.shaders.get(&id).ok_or_else(||invalid("unknown fixture attached shader"))?;
                let prog=self.programs.get_mut(&arg(0)).ok_or_else(||invalid("unknown fixture program"))?;
                let slot=if shader.stage==VERTEX {&mut prog.vertex} else {&mut prog.fragment};
                if slot.is_some(){return Err(invalid("fixture only attaches one shader per stage"));}
                *slot=Some(id);
            }
            2050 if arg(1)==0=>{
                let name=named(p,8)?.to_owned();
                self.programs.get_mut(&arg(0)).ok_or_else(||invalid("unknown fixture program"))?.binding=Some(name);
            }
            2137=>{
                let id=arg(0);
                if self.current==Some(id){return Err(invalid("fixture cannot relink a current program"));}
                let prog=self.programs.get_mut(&id).ok_or_else(||invalid("unknown fixture program"))?;
                let vertex=prog.vertex.and_then(|n|self.shaders.get(&n)).and_then(|s|s.compiled.as_ref());
                let fragment=prog.fragment.and_then(|n|self.shaders.get(&n)).and_then(|s|s.compiled.as_ref());
                prog.linked=match (vertex,fragment){
                    (Some(IR::PositionFromVec2(name)),Some(IR::ConstantColor(rgba)))
                        if prog.binding.as_ref().map_or(true,|binding|binding==name)=>
                    {
                        effect=Effect::Link;
                        Some(Executable {attribute:name.clone(),rgba:*rgba})
                    }
                    _=>None,
                };
            }
            2112 if arg(1)==0x8b82&&arg(2)==4=>{
                let p=self.programs.get(&arg(0)).ok_or_else(||invalid("unknown fixture program status"))?;
                result=ret(u32::from(p.linked.is_some()));
            }
            2105=>{
                let name=named(p,4)?;
                let p=self.programs.get(&arg(0)).ok_or_else(||invalid("unknown fixture program attribute"))?;
                result=ret(if p.linked.as_ref().is_some_and(|binary|binary.attribute==name){0}else{u32::MAX});
            }
            2178=>{
                let id=arg(0);
                if id==0 {self.current=None;}
                else if self.programs.get(&id).is_some_and(|p|p.linked.is_some()){self.current=Some(id);}
                else{return Err(invalid("fixture program is not linked"));}
            }
            2078=>{
                if self.current==Some(arg(0))||self.programs.remove(&arg(0)).is_none(){
                    return Err(invalid("unknown or still current fixture program"));
                }
            }
            2080=>{
                let id=arg(0);
                if self.programs.values().any(|p|p.vertex==Some(id)||p.fragment==Some(id))
                    ||self.shaders.remove(&id).is_none()
                {return Err(invalid("unknown or still attached fixture shader"));}
            }
            2091|2087 if arg(0)==0=>self.enabled=op==2091,
            2249 if arg(0)==0&&arg(1)==2&&arg(2)==0x1406&&p[12]==0
                &&at(p,13)==0&&at(p,17)==24&&at(p,45)==24=>
            {
                let mut vertices=[[0f32;2];3];
                for (i,row) in vertices.iter_mut().enumerate(){
                    for (j,coord) in row.iter_mut().enumerate(){
                        *coord=f32::from_bits(at(p,21+i*8+j*4));
                        if !(-1.0..=1.0).contains(coord){return Err(invalid("fixture clip-space vertex exceeds finite NDC range"));}
                    }
                }
                self.attrib=Some(vertices);
            }
            2189=>{
                let viewport=[arg(0) as i32,arg(1) as i32,arg(2) as i32,arg(3) as i32];
                if viewport[..2].iter().any(|n|!(-128..=128).contains(n))
                    ||viewport[2..].iter().any(|n|!(1..=64).contains(n))
                {return Err(invalid("fixture viewport outside bounded region"));}
                self.viewport=Some(viewport);
            }
            2088 if arg(0)==4&&arg(1)==0&&arg(2)==3=>{
                let program=self.current.and_then(|id|self.programs.get(&id)).and_then(|p|p.linked.as_ref())
                    .ok_or_else(||invalid("fixture draw needs a current linked program"))?;
                let [x,y,w,h]=self.viewport.ok_or_else(||invalid("fixture draw needs a viewport"))?;
                let vertices=self.attrib.filter(|_|self.enabled).ok_or_else(||invalid("fixture draw needs three enabled vertices"))?;
                let vertices=vertices.map(|[u,v]|{
                    let screen=|a:f32,origin:i32,scale:i32|((f64::from(origin)+(f64::from(a)+1.0)*0.5*f64::from(scale))*SEP as f64).round() as i64;
                    [screen(u,x,w),screen(v,y,h)]
                });
                effect=Effect::Draw(Draw {vertices,rgba:program.rgba});
            }
            _=>return Err(invalid("unsupported fixture triangle op or arguments")),
        }
        Ok((result,effect))
    }
}

pub(super) struct Draw {vertices:[[i64;2];3],rgba:[u8;4]}
fn edge([ax,ay]:[i64;2],[bx,by]:[i64;2],[x,y]:[i64;2])->i64 {
    (bx-ax)*(y-ay)-(by-ay)*(x-ax)
}
impl Draw {
    pub(super) fn rasterize(mut self,pixels:&mut[u8],w:usize,h:usize,scissor:Option<[i32;4]>)->usize {
        let [a,b,c]=self.vertices;
        match edge(a,b,c).cmp(&0) {
            std::cmp::Ordering::Equal=>return 0,
            std::cmp::Ordering::Less=>self.vertices.swap(1,2),
            _=>{}
        }
        let [a,b,c]=self.vertices;
        let sides=[(a,b),(b,c),(c,a)];
        let included=|[ax,ay]:[i64;2],[bx,by]:[i64;2]|by<ay||(by==ay&&bx<ax);
        let mut covered=0;
        for y in 0..h as i64 {
            for x in 0..w as i64 {
                if let Some([l,b,sw,sh])=scissor {
                    let (l,b,sw,sh)=(i64::from(l),i64::from(b),i64::from(sw),i64::from(sh));
                    if x<l||x>=l+sw||y<b||y>=b+sh {continue;}
                }
                let xy=[x*SEP+SEP/2,y*SEP+SEP/2];
                if sides.iter().all(|&(from,to)|{let z=edge(from,to,xy);z>0||(z==0&&included(from,to))}) {
                    let at=4*(y as usize*w+x as usize);
                    pixels[at..at+4].copy_from_slice(&self.rgba);
                    covered+=1;
                }
            }
        }
        covered
    }
}
