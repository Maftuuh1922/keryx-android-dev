//! Explicit triangle fixture subset, not a GLSL ES implementation.
//! Guest source is parsed into real typed position and constant-color IR;
//! resource lifetimes, coordinates and pixels are independent of the fixture oracle.
//! Wire fields: https://github.com/google/gfxstream/tree/main/guest/GLESv2_enc
use crate::{fixture_texture as tex, invalid};
use std::{collections::BTreeMap, io::Result};

const VERTEX:u32=0x8b31;
const FRAGMENT:u32=0x8b30;
const MAX_SOURCE:usize=256;
const MAX_NAME:usize=24;
const MAX_SHADERS:usize=8;
const MAX_PROGRAMS:usize=4;
const SEP:i64=256;
pub(super) const MAX_PACKET:usize=20+MAX_SOURCE;

pub(super) fn packet_size(op:u32,n:usize,textures:bool)->Option<usize> {
    let allowed=match op {
        2073=>n==8,
        2068|2074|2078|2080|2087|2091|2137|2178=>n==12,
        2049=>n==16,
        2088|2112|2115=>n==20,
        2189=>n==24,
        2249=>n==57||textures&&n==81,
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
enum IR {
    PositionFromVec2(String),
    ConstantColor([u8;4]),
    TexturedVertex {position:String,uv:String,varying:String},
    TexturedFragment {sampler:String,varying:String},
}
struct Shader { stage:u32, source:Vec<u8>, compiled:Option<IR> }
#[derive(Default)]
struct Program { vertex:Option<u32>, fragment:Option<u32>, bindings:[Option<String>;2], linked:Option<Executable> }
#[derive(Clone)]
struct Executable { position:String, material:Material }
#[derive(Clone)]
enum Material { Solid([u8;4]), Sampled {uv:String,sampler:String} }
impl Executable {
    fn attribute(&self,name:&str)->u32 {
        if self.position==name {0}
        else if matches!(&self.material,Material::Sampled {uv,..} if uv==name) {1}
        else {u32::MAX}
    }
}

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
        || [b"void".as_slice(),b"main",b"vec2",b"vec4",b"precision",b"float",b"attribute",b"mediump",b"varying",b"uniform",b"sampler2D",b"texture2D",b"if",b"else",b"return",b"const",b"int",b"bool",b"for",b"while",b"struct",b"break",b"continue",b"highp",b"lowp",b"mat2",b"mat3",b"mat4",b"vec3",b"true",b"false",b"discard",b"do",b"in",b"out",b"inout"].contains(&bytes)
    {return None;}
    std::str::from_utf8(bytes).ok()
}

fn compile_texture(stage:u32,mut t:Tokens<'_>)->Option<IR> {
    if stage==VERTEX {
        t.expect(&[b"attribute",b"vec2"])?;
        let pos=t.next()?;
        t.expect(&[b";",b"attribute",b"vec2"])?;
        let uv=t.next()?;
        t.expect(&[b";",b"varying",b"vec2"])?;
        let vary=t.next()?;
        if pos==uv||pos==vary||uv==vary {return None;}
        t.expect(&[b";",b"void",b"main",b"(",b")",b"{",b"gl_Position",b"=",b"vec4",b"(",pos,b","])?;
        if t.decimal()?!=0.0 {return None;}
        t.expect(&[b","])?;
        if t.decimal()?!=1.0 {return None;}
        t.expect(&[b")",b";",vary,b"=",uv,b";",b"}"])?;
        let validated=IR::TexturedVertex {position:identifier(pos)?.to_owned(),uv:identifier(uv)?.to_owned(),varying:identifier(vary)?.to_owned()};
        t.end().then_some(validated)
    }else if stage==FRAGMENT {
        t.expect(&[b"precision",b"mediump",b"float",b";",b"varying",b"vec2"])?;
        let vary=t.next()?;
        t.expect(&[b";",b"uniform",b"sampler2D"])?;
        let sampler=t.next()?;
        if vary==sampler {return None;}
        let validated=IR::TexturedFragment {sampler:identifier(sampler)?.to_owned(),varying:identifier(vary)?.to_owned()};
        t.expect(&[b";",b"void",b"main",b"(",b")",b"{",b"gl_FragColor",b"=",b"texture2D",b"(",sampler,b",",vary,b")",b";",b"}"])?;
        t.end().then_some(validated)
    }else{None}
}

pub(super) fn driver_source_allowed(stage:u32,src:&[u8])->bool {src.len()<=MAX_SOURCE && compile(stage,src,false).is_some()}
fn compile(stage:u32,src:&[u8],textures:bool)->Option<IR> {
    if textures{return compile_texture(stage,Tokens(src.strip_suffix(&[0])?));}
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
    attrib:[Option<Vec<[f32;2]>>;2],
    enabled:[bool;2],
    pub(super) texture:tex::State,
    viewport:Option<[i32;4]>,
}

pub(super) enum Effect { None, Compile, Link, Draw(Draw), Upload(usize), TexturedDraw(tex::Draw) }
impl Pipeline {
    fn allocate(&mut self)->Result<u32>{
        self.next=self.next.checked_add(1).ok_or_else(||invalid("fixture shader handle overflow"))?;
        Ok(self.next)
    }
    pub(super) fn execute(&mut self,op:u32,p:&[u8],textures:bool)->Result<(Vec<u8>,Effect)> {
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
                s.compiled=compile(s.stage,&s.source,textures);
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
            2050 if arg(1)==0||textures&&arg(1)==1=>{
                let name=named(p,8)?.to_owned();
                self.programs.get_mut(&arg(0)).ok_or_else(||invalid("unknown fixture program"))?.bindings[arg(1) as usize]=Some(name);
            }
            2137=>{
                let id=arg(0);
                if self.current==Some(id){return Err(invalid("fixture cannot relink a current program"));}
                let prog=self.programs.get_mut(&id).ok_or_else(||invalid("unknown fixture program"))?;
                let vertex=prog.vertex.and_then(|n|self.shaders.get(&n)).and_then(|s|s.compiled.as_ref());
                let fragment=prog.fragment.and_then(|n|self.shaders.get(&n)).and_then(|s|s.compiled.as_ref());
                let bound=|i:usize,name:&str|prog.bindings[i].as_ref().map_or(true,|binding|binding==name);
                prog.linked=match (vertex,fragment){
                    (Some(IR::PositionFromVec2(name)),Some(IR::ConstantColor(rgba))) if bound(0,name)=>
                        Some(Executable {position:name.clone(),material:Material::Solid(*rgba)}),
                    (Some(IR::TexturedVertex{position,uv,varying}),Some(IR::TexturedFragment{sampler,varying:input}))
                        if varying==input&&bound(0,position)&&bound(1,uv)=>
                        Some(Executable {position:position.clone(),material:Material::Sampled {uv:uv.clone(),sampler:sampler.clone()}}),
                    _=>None,
                };
                if prog.linked.is_some(){effect=Effect::Link;}
            }
            2112 if arg(1)==0x8b82&&arg(2)==4=>{
                let p=self.programs.get(&arg(0)).ok_or_else(||invalid("unknown fixture program status"))?;
                result=ret(u32::from(p.linked.is_some()));
            }
            2105=>{
                let name=named(p,4)?;
                let p=self.programs.get(&arg(0)).ok_or_else(||invalid("unknown fixture program attribute"))?;
                result=ret(p.linked.as_ref().map_or(u32::MAX,|binary|binary.attribute(name)));
            }
            2124 if textures=>{
                let name=named(p,4)?;
                let p=self.programs.get(&arg(0)).ok_or_else(||invalid("unknown fixture program uniform"))?;
                result=ret(if matches!(p.linked.as_ref().map(|bin|&bin.material),Some(Material::Sampled {sampler,..}) if sampler==name){0}else{u32::MAX});
            }
            2161 if textures&&arg(0)==0&&arg(1)==0=>{
                let executable=self.current.and_then(|id|self.programs.get(&id)).and_then(|p|p.linked.as_ref());
                if !matches!(executable.map(|bin|&bin.material),Some(Material::Sampled {..})){
                    return Err(invalid("fixture sampler needs a current textured program"));
                }
                // GLSL sampler default and only supported explicit value: unit 0.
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
            2091|2087 if arg(0)==0||textures&&arg(0)==1=>self.enabled[arg(0) as usize]=op==2091,
            2249 if (arg(0)==0||textures&&arg(0)==1)&&arg(1)==2&&arg(2)==0x1406&&p[12]==0&&at(p,13)==0=>{
                let index=arg(0) as usize;
                let count=at(p,17) as usize;
                if !matches!(count,24|48)||!textures&&count!=24||p.len()!=25+count||at(p,21+count) as usize!=count{
                    return Err(invalid("fixture attribute RGBA vertex-data byte bounds"));
                }
                let mut vertices=Vec::with_capacity(count/8);
                for bytes in p[21..21+count].chunks_exact(8) {
                    let row=[f32::from_bits(at(bytes,0)),f32::from_bits(at(bytes,4))];
                    let range=if index==0 {-1.0..=1.0}else{-16.0..=16.0};
                    if row.iter().any(|coord|!range.contains(coord)){
                        return Err(invalid("fixture bounded finite NDC or UV coordinates required"));
                    }
                    vertices.push(row);
                }
                self.attrib[index]=Some(vertices);
            }
            2189=>{
                let viewport=[arg(0) as i32,arg(1) as i32,arg(2) as i32,arg(3) as i32];
                if viewport[..2].iter().any(|n|!(-128..=128).contains(n))
                    ||viewport[2..].iter().any(|n|!(1..=64).contains(n))
                {return Err(invalid("fixture viewport outside bounded region"));}
                self.viewport=Some(viewport);
            }
            2088 if arg(0)==4&&arg(1)==0&&(arg(2)==3||textures&&arg(2)==6)=>{
                let program=self.current.and_then(|id|self.programs.get(&id)).and_then(|p|p.linked.as_ref())
                    .ok_or_else(||invalid("fixture draw needs a current linked program"))?;
                let [x,y,w,h]=self.viewport.ok_or_else(||invalid("fixture draw needs a viewport"))?;
                let count=arg(2) as usize;
                let attrib=|i:usize|self.attrib[i].as_ref().filter(|a|self.enabled[i]&&a.len()==count)
                    .ok_or_else(||invalid("fixture draw needs matching enabled attribute arrays"));
                let vertices:Vec<_>=attrib(0)?.iter().map(|&[u,v]|{
                    let screen=|a:f32,origin:i32,scale:i32|((f64::from(origin)+(f64::from(a)+1.0)*0.5*f64::from(scale))*SEP as f64).round() as i64;
                    [screen(u,x,w),screen(v,y,h)]
                }).collect();
                effect=match &program.material {
                    Material::Solid(rgba)=>Effect::Draw(Draw {vertices:vertices.try_into().map_err(|_|invalid("fixture solid draw requires three vertices"))?,rgba:*rgba}),
                    Material::Sampled{..}=>Effect::TexturedDraw(self.texture.draw(vertices,attrib(1)?.clone())?),
                };
            }
            _ if textures&&(tex::packet_size(op,p.len()+8).is_some()
                ||matches!(op,2086|2090)&&arg(0)==tex::BLEND)=>{
                let (bytes,uploaded)=self.texture.execute(op,p)?;
                result=bytes;
                if uploaded {effect=Effect::Upload(p.len()-36);}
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
pub(super) fn raster_triangle(
    mut vertices:[[i64;2];3],w:usize,h:usize,scissor:Option<[i32;4]>,
    mut fill:impl FnMut(usize,[i64;3],i64),
)->usize {
    let [a,b,c]=vertices;
    let area=edge(a,b,c);
    if area==0{return 0;}
    if area<0 {vertices.swap(1,2);}
    let [a,b,c]=vertices;
    // Each weight's edge is opposite its vertex in the normalized winding.
    let sides=[(b,c),(c,a),(a,b)];
    let included=|[ax,ay]:[i64;2],[bx,by]:[i64;2]|by<ay||(by==ay&&bx<ax);
    let mut covered=0;
    for y in 0..h as i64 {
        for x in 0..w as i64 {
            if let Some([l,b,sw,sh])=scissor {
                let (l,b,sw,sh)=(i64::from(l),i64::from(b),i64::from(sw),i64::from(sh));
                if x<l||x>=l+sw||y<b||y>=b+sh {continue;}
            }
            let xy=[x*SEP+SEP/2,y*SEP+SEP/2];
            let mut weight=sides.map(|(from,to)|edge(from,to,xy));
            if sides.iter().zip(weight).all(|(&(from,to),z)|z>0||(z==0&&included(from,to))) {
                if area<0 {weight.swap(1,2);}
                fill(4*(y as usize*w+x as usize),weight,area.abs());
                covered+=1;
            }
        }
    }
    covered
}
impl Draw {
    pub(super) fn rasterize(self,pixels:&mut[u8],w:usize,h:usize,scissor:Option<[i32;4]>)->usize {
        raster_triangle(self.vertices,w,h,scissor,|i,_,_|pixels[i..i+4].copy_from_slice(&self.rgba))
    }
}
