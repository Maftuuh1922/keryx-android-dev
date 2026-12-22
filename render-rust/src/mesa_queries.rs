// Fixed-cardinality GLES 2.0 state (Khronos ES 2.0 glGet reference).
// Determine output storage before calling the vendor driver; an unrecognized
// name is *never* forwarded to glGet*. Dynamic lists and pointers are excluded.
fn query_arity(pn:u32)->Option<usize>{
    Some(match pn{
        // Width/point ranges, depth range, maximum viewport dimensions.
        0x846e|0x846d|0x0b70|0x0d3a=>2,
        // Blend color, clear color, channel mask, scissor box and viewport.
        0x8005|0x0c22|0x0c23|0x0c10|0x0ba2=>4,
        // Active unit, attachments/buffers/program, pixel packing.
        0x84e0|0x8894|0x8895|0x8b8d|0x8ca6|0x8ca7|0x8069|0x8514|0x0d05|0x0cf5=>1,
        // Current framebuffer component/sample precision and allowed read pair.
        0x0d52..=0x0d57|0x80a8|0x80a9|0x8b9a|0x8b9b=>1,
        // Blend enable, factors, equations; cull mode/front face; depth state.
        0x0be2|0x80c8..=0x80cb|0x8009|0x883d|0x0b44..=0x0b46|0x0b71..=0x0b74=>1,
        // Dither, line width, generate-mipmap hint, polygon offset and fill.
        0x0bd0|0x0b21|0x8192|0x8037|0x8038|0x2a00=>1,
        // Sample state, scissor enable, stencil state, rasterizer subpixel bits.
        0x809e|0x80a0|0x80aa|0x80ab|0x0c11|0x0b90..=0x0b98|
        0x8800..=0x8803|0x8ca3..=0x8ca5|0x0d50=>1,
        // Known fixed-size limits and compiler / import profile counts.
        0x8b4d|0x851c|0x8dfd|0x84e8|0x8872|0x0d33|0x8dfc|0x8869|0x8b4c|0x8dfb|
        0x86a2|0x8df9|0x8dfa=>1,
        _=>return None,
    })
}
fn projected_cap(pn:u32,side:u32,panel:bool)->Option<i32>{
    Some(match pn{
        0x8869|0x8b4d|0x8872=>1, // supported array attribute and sampled unit
        0x8dfb|0x8dfd=>4, // bounded uniform vectors
        0x0d33|0x0d3a=>side as i32,
        0x84e8=>if panel{side as i32}else{0},
        // No cube textures, vertex texture fetch, varying budget, compressed
        // upload or shader-binary import in this experimental ES2 wire profile.
        0x851c|0x8dfc|0x8b4c|0x86a2|0x8df9=>0,
        _=>return None,
    })
}

fn query_state(gl:&Lib,r:&Resources,op:u32,p:&[u8],side:u32,panel:bool)->R<Vec<u8>>{
    if p.len()!=8{return Err(fail("invalid GLES2 state request"));}
    let pn=w(p,0);
    let count=query_arity(pn).ok_or_else(||fail("unsupported GLES2 state pname"))?;
    let width=match op{2106=>1,2109|2111=>4,_=>return Err(fail("invalid state opcode"))};
    if w(p,1)as usize!=width*count{return Err(fail("incorrect GLES2 state result span"));}

    let binding=match pn {
        0x8ca6=>Some((r.objects.fb,r.objects.fb_id(r.objects.fb)?)),
        0x8ca7=>Some((r.objects.rb,r.objects.rb_id(r.objects.rb)?)),
        0x8069=>Some((r.objects.tex,r.objects.tex_id(r.objects.tex)?)),
        0x8894=>Some((r.bufs.array,r.bufs.native(r.bufs.array)?)),
        0x8895=>Some((r.bufs.element,r.bufs.native(r.bufs.element)?)),
        0x8514=>Some((0,0)), // no admitted cubemap-binding operation
        0x8b8d=>{
            if r.program!=0&&!r.programs.contains(&r.program){return Err(fail("unowned current program"));}
            // Programs already use their leased API names; do not return the
            // native driver's integer unless it matches this guest's binding.
            Some((r.program,r.program))
        }
        _=>None,
    };
    let cap=projected_cap(pn,side,panel);
    let read_pair=matches!(pn,0x8b9b|0x8b9a);
    if binding.is_some()||cap.is_some()||read_pair {
        let mut ints=[0i32;4];
        if read_pair{
            if r.objects.fb!=0&&!r.objects.fbos.get(&r.objects.fb).is_some_and(|f|f.color.is_some()){
                return Err(fail("read preference requires a color attachment"));
            }
            let mut bound=0;
            call!(gl,"glGetIntegerv",fn(u32,*mut i32)->();0x8ca6,&mut bound);
            if bound as u32!=r.objects.fb_id(r.objects.fb)?||
                call!(gl,"glCheckFramebufferStatus",fn(u32)->u32;obj::FBO)!=0x8cd5{
                return Err(fail("read preference requires a complete current guest color target"));
            }
            // Query BOTH parts for this framebuffer: a vendor may choose BGRA
            // or packed RGB for one format and RGBA for another. The adapter
            // transports normalized color and implements only the ES2 mandatory
            // RGBA/UNSIGNED_BYTE read path. Never advertise an unsupported
            // pair, nor manufacture a pair for a missing read framebuffer.
            let(mut fmt,mut ty)=(0,0);
            call!(gl,"glGetIntegerv",fn(u32,*mut i32)->();0x8b9b,&mut fmt);
            call!(gl,"glGetIntegerv",fn(u32,*mut i32)->();0x8b9a,&mut ty);
            actual_ok(gl)?;
            if fmt==0||ty==0{return Err(fail("driver returned no preferred read pair"));}
            let pair=if fmt==obj::RGBA as i32&&ty==obj::BYTE as i32{(fmt,ty)}else{(obj::RGBA as i32,obj::BYTE as i32)};
            ints[0]=if pn==0x8b9b{pair.0}else{pair.1};
        }else{
            call!(gl,"glGetIntegerv",fn(u32,*mut i32)->();pn,ints.as_mut_ptr());
            actual_ok(gl)?;
            if let Some((guest,native))=binding{
                if ints[0]as u32!=native{return Err(fail("physical and guest GL binding differ"));}
                ints[0]=guest as i32;
            }else if let Some(max)=cap{for i in &mut ints[..count]{*i=(*i).clamp(0,max);}}
        }
        return Ok(match op{2106=>ints[..count].iter().map(|&v|u8::from(v!=0)).collect(),
            2109=>ints[..count].iter().flat_map(|&v|(v as f32).to_le_bytes()).collect(),
            _=>ints[..count].iter().flat_map(|v|v.to_le_bytes()).collect()});
    }
    // Preserve native type conversion semantics, notably normalized
    // floating color/depth state queried as GLint. Don't cast it in Rust.
    match op{
        2106=>{let mut a=[0u8;4];call!(gl,"glGetBooleanv",fn(u32,*mut u8)->();pn,a.as_mut_ptr());actual_ok(gl)?;Ok(a[..count].to_vec())}
        2109=>{let mut a=[0f32;4];call!(gl,"glGetFloatv",fn(u32,*mut f32)->();pn,a.as_mut_ptr());actual_ok(gl)?;Ok(a[..count].iter().flat_map(|v|v.to_le_bytes()).collect())}
        _=>{let mut a=[0i32;4];call!(gl,"glGetIntegerv",fn(u32,*mut i32)->();pn,a.as_mut_ptr());actual_ok(gl)?;Ok(a[..count].iter().flat_map(|v|v.to_le_bytes()).collect())}
    }
}

#[cfg(test)]mod query_table_test{
    use super::*;
    // Exercise the complete allowlist on a real ES2 pbuffer, not just the
    // selectors currently emitted by SurfaceFlinger. A wrong fixed arity,
    // unknown enum, or accidentally enabled profile extension must not pass.
    #[test]
    #[ignore="needs an actual surfaceless system EGL/GLES2 driver"]
    fn every_admitted_gles2_state_query_has_a_real_driver_result(){
        let mut d=Driver::open().unwrap();
        let words=|x:&[u32]|x.iter().flat_map(|v|v.to_le_bytes()).collect::<Vec<_>>();
        let c=d.run(10008,&words(&[0,0,2])).unwrap();
        let s=d.run(10010,&words(&[0,2,2])).unwrap();
        assert_eq!(d.run(10017,&words(&[w(&c,0),w(&s,0),w(&s,0)])).unwrap(),scalar(1));
        let mut keys=0;
        for pn in 0..=0xffff{
            if let Some(n)=query_arity(pn){
                for (op,stride) in [(2111,4),(2109,4),(2106,1)]{
                    let bytes=n*stride;
                    let result=d.run(op,&words(&[pn,bytes as u32]))
                        .unwrap_or_else(|e|panic!("driver rejected {op} pname {pn:#x}: {e}"));
                    assert_eq!(result.len(),bytes,"{op} pname {pn:#x}");
                }
                keys+=1;
            }
        }
        assert!(keys>=80);
        for pn in [0x86a3,0x8df8,0x8645,0xdeadbeef]{assert_eq!(query_arity(pn),None);}
        d.reset();
    }
}
