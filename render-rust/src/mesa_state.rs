// Core GLES2 scalar state only. Called on the owning, current, real Mesa ES2
// context; no driver state is emulated in this dispatcher. Packet bodies are
// byte slices (QPR2 encodes GLboolean as a single byte, even between headers).
fn raster_body_size(op:u32)->Option<usize>{
    Some(match op {
        2083=>1,
        2056|2065|2066|2067|2075|2082|2096|2136|2149=>4,
        2057|2058|2084|2106|2150=>8,
        2147|2151=>12,
        2055|2059|2148|2152=>16,
        _=>return None,
    })
}

fn raster_state(gl:&Lib,op:u32,p:&[u8])->R<Vec<u8>>{
    if raster_body_size(op)!=Some(p.len()){return Err(fail("invalid scalar GLES2 wire span"));}
    let u=|i|w(p,i);
    let f=|i|f32::from_bits(u(i));
    match op {
        2055=>call!(gl,"glBlendColor",fn(f32,f32,f32,f32)->();f(0),f(1),f(2),f(3)),
        2056=>call!(gl,"glBlendEquation",fn(u32)->();u(0)),
        2057=>call!(gl,"glBlendEquationSeparate",fn(u32,u32)->();u(0),u(1)),
        2058=>call!(gl,"glBlendFunc",fn(u32,u32)->();u(0),u(1)),
        2059=>call!(gl,"glBlendFuncSeparate",fn(u32,u32,u32,u32)->();u(0),u(1),u(2),u(3)),
        2065=>call!(gl,"glClearDepthf",fn(f32)->();f(0)),
        2066=>call!(gl,"glClearStencil",fn(i32)->();u(0) as i32),
        2067=>call!(gl,"glColorMask",fn(u8,u8,u8,u8)->();p[0],p[1],p[2],p[3]),
        2075=>call!(gl,"glCullFace",fn(u32)->();u(0)),
        2082=>call!(gl,"glDepthFunc",fn(u32)->();u(0)),
        2083=>call!(gl,"glDepthMask",fn(u8)->();p[0]),
        2084=>call!(gl,"glDepthRangef",fn(f32,f32)->();f(0),f(1)),
        2096=>call!(gl,"glFrontFace",fn(u32)->();u(0)),
        2106=>{
            // GLES has variable-length queries: reserve the real driver's
            // required number of elements, never the guest's claimed capacity.
            let count=match u(0){0x0b72|0x0b71|0x0b44|0x0bd0|0x0be2|0x0b90|0x0c11=>1,0x0c23=>4,
                _=>return Err(fail("unsupported boolean GLES2 state pname"))};
            if u(1)!=count as u32{return Err(fail("invalid boolean state output span"));}
            let mut result=[0u8;4];
            call!(gl,"glGetBooleanv",fn(u32,*mut u8)->();u(0),result.as_mut_ptr());
            return Ok(result[..count].to_vec());
        }
        2136=>call!(gl,"glLineWidth",fn(f32)->();f(0)),
        2147=>call!(gl,"glStencilFunc",fn(u32,i32,u32)->();u(0),u(1) as i32,u(2)),
        2148=>call!(gl,"glStencilFuncSeparate",fn(u32,u32,i32,u32)->();u(0),u(1),u(2) as i32,u(3)),
        2149=>call!(gl,"glStencilMask",fn(u32)->();u(0)),
        2150=>call!(gl,"glStencilMaskSeparate",fn(u32,u32)->();u(0),u(1)),
        2151=>call!(gl,"glStencilOp",fn(u32,u32,u32)->();u(0),u(1),u(2)),
        2152=>call!(gl,"glStencilOpSeparate",fn(u32,u32,u32,u32)->();u(0),u(1),u(2),u(3)),
        _=>return Err(fail("unsupported GLES2 scalar state")),
    }
    Ok(Vec::new())
}
