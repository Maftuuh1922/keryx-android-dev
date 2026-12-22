// Inside the audited system EGL ABI boundary. Caller owns a current ES2
// context. No string, address, array span or object from the guest is trusted.
#[derive(Default)]
struct Compiler{
    verified:bool,
    locations:BTreeMap<u32,BTreeSet<i32>>,
    samplers:BTreeMap<u32,BTreeSet<i32>>,
}
fn prove_es100(gl:&Lib)->R<()>{
    // GL_VERSION alone is insufficient: compile *and link* actual ES 1.00
    // shaders without binding a new program or disturbing guest GL objects.
    let vs=call!(gl,"glCreateShader",fn(u32)->u32;0x8b31);
    let fs=call!(gl,"glCreateShader",fn(u32)->u32;0x8b30);
    let pr=call!(gl,"glCreateProgram",fn()->u32;);
    let result=(||->R<()>{
        if vs==0||fs==0||pr==0{return Err(fail("cannot allocate driver compiler proof"));}
        for (sh,src) in [(vs,&b"#version 100\nattribute vec2 p;void main(){gl_Position=vec4(p,0.,1.);}"[..]),
                         (fs,&b"#version 100\nprecision mediump float;void main(){gl_FragColor=vec4(1.);}"[..])]{
            let srcp=src.as_ptr().cast();let n=src.len() as i32;
            call!(gl,"glShaderSource",fn(u32,i32,*const *const c_char,*const i32)->();sh,1,&srcp,&n);
            call!(gl,"glCompileShader",fn(u32)->();sh);
            let mut good=0;call!(gl,"glGetShaderiv",fn(u32,u32,*mut i32)->();sh,0x8b81,&mut good);
            if good==0{return Err(fail("driver rejected actual ES 1.00 compiler proof"));}
            call!(gl,"glAttachShader",fn(u32,u32)->();pr,sh);
        }
        call!(gl,"glLinkProgram",fn(u32)->();pr);
        let mut good=0;call!(gl,"glGetProgramiv",fn(u32,u32,*mut i32)->();pr,0x8b82,&mut good);
        if good==0{return Err(fail("driver rejected actual ES 1.00 linker proof"));}actual_ok(gl)
    })();
    if pr!=0{call!(gl,"glDeleteProgram",fn(u32)->();pr);}
    if vs!=0{call!(gl,"glDeleteShader",fn(u32)->();vs);}
    if fs!=0{call!(gl,"glDeleteShader",fn(u32)->();fs);}
    result
}
fn version_ceiling(gl:&Lib,compiler:&mut Compiler,name:u32)->R<String>{
    if !compiler.verified{
        let raw=call!(gl,"glGetString",fn(u32)->*const c_char;0x1f02);let native=unsafe{text(raw)?};
        let raw=call!(gl,"glGetString",fn(u32)->*const c_char;0x8b8c);let shading=unsafe{text(raw)?};
        fn major(s:&str,prefix:&str)->Option<u32>{s.strip_prefix(prefix)?.split_once('.')?.0.parse().ok()}
        if major(&native,"OpenGL ES ").unwrap_or(0)<2||major(&shading,"OpenGL ES GLSL ES ").unwrap_or(0)<1{
            return Err(fail("current system driver does not support ES2 compiler profile"));
        }
        prove_es100(gl)?;compiler.verified=true;
    }
    Ok(if name==0x1f02{"OpenGL ES 2.0 Keryx experimental transport (non-conformant)"}
        else{"OpenGL ES GLSL ES 1.00 Keryx experimental transport"}.into())
}
fn reflection(gl:&Lib,r:&Resources,op:u32,p:&[u8])->R<Vec<u8>>{
    let a=|i|w(p,i);let (prog,index,cap)=(a(0),a(1),a(2));
    if !r.programs.contains(&prog)||cap>crate::shader_wire::NAME as u32||!(3..=5).all(|i|matches!(a(i),0|4))||
        !(a(6)==0||a(6)==cap){return Err(fail("invalid program reflection output shape"));}
    let(mut length,mut size,mut ty)=(0i32,0i32,0u32);let mut bytes=vec![0u8;cap.max(1) as usize];
    if op==2102{call!(gl,"glGetActiveAttrib",fn(u32,u32,i32,*mut i32,*mut i32,*mut u32,*mut c_char)->();prog,index,cap as i32,&mut length,&mut size,&mut ty,bytes.as_mut_ptr().cast());}
    else{call!(gl,"glGetActiveUniform",fn(u32,u32,i32,*mut i32,*mut i32,*mut u32,*mut c_char)->();prog,index,cap as i32,&mut length,&mut size,&mut ty,bytes.as_mut_ptr().cast());}
    let mut out=Vec::new();for (i,value) in [(3,length as u32),(4,size as u32),(5,ty)]{if a(i)==4{out.extend(value.to_le_bytes());}}
    if a(6)>0{out.extend(&bytes[..cap as usize]);}Ok(out)
}
fn inspect_samplers(gl:&Lib,prog:u32)->R<BTreeSet<i32>>{
    let mut count=0;call!(gl,"glGetProgramiv",fn(u32,u32,*mut i32)->();prog,0x8b86,&mut count);
    if !(0..=256).contains(&count){return Err(fail("active uniform budget exceeded"));}
    let mut samplers=BTreeSet::new();
    for i in 0..count{let mut ty=0;let mut sz=0;let mut len=0;let mut name=[0u8;crate::shader_wire::NAME];
        call!(gl,"glGetActiveUniform",fn(u32,u32,i32,*mut i32,*mut i32,*mut u32,*mut c_char)->();prog,i as u32,name.len() as i32,&mut len,&mut sz,&mut ty,name.as_mut_ptr().cast());
        if ty==0x8b60{return Err(fail("cube sampler not implemented on guest wire"));}
        if ty==0x8b5e{
            if !(1..=64).contains(&sz)||len<=0||len as usize>=name.len()-1{return Err(fail("sampler reflection outside limits"));}
            let n=std::str::from_utf8(&name[..len as usize]).map_err(|_|fail("non-UTF8 sampler name"))?;
            for idx in 0..sz{
                let elem=if sz>1{format!("{}[{idx}]",n.strip_suffix("[0]").ok_or_else(||fail("invalid sampler array name"))?)}else{n.to_owned()};
                let q=std::ffi::CString::new(elem).map_err(|_|fail("invalid sampler name"))?;
                let loc=call!(gl,"glGetUniformLocation",fn(u32,*const c_char)->i32;prog,q.as_ptr());
                if loc<0{return Err(fail("missing driver sampler location"));}samplers.insert(loc);
            }
        }
    }
    actual_ok(gl)?;Ok(samplers)
}
