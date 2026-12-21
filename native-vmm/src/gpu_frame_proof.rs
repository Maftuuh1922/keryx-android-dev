//! Fixed independently reproducible Linux DRM fixture receipt. No I/O here.
use super::virtio_gpu_2d::{Frame,DEFAULT_WIDTH,DEFAULT_HEIGHT};

pub const PIO_MARKER:&[u8]=b"NATIVE_VIRTIO_GPU_DRM_FLIP=1\n";
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum ResultFrame { Expected, Holdout, Other }

pub fn classify(frame:&Frame<'_>)->ResultFrame {
    let (w,h)=(DEFAULT_WIDTH as usize,DEFAULT_HEIGHT as usize);
    if frame.width!=DEFAULT_WIDTH || frame.height!=DEFAULT_HEIGHT || frame.rgba.len()!=w*h*4{
        return ResultFrame::Other;
    }
    let mut changed=false;
    for (i,px) in frame.rgba.chunks_exact(4).enumerate(){
        let (x,y)=(i%w,i/w);
        let r=(3*x+y+0x35) as u8;
        let g=(x+5*y+0x7b) as u8;
        let b=((x^y)*7+0x2d) as u8;
        if px==[r,g,b,255]{continue;}
        if (x,y)==(320,240) && px==[r^1,g,b,255] {changed=true;}
        else {return ResultFrame::Other;}
    }
    if changed {ResultFrame::Holdout}else{ResultFrame::Expected}
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn exact_pixel_receipt_distinguishes_only_the_one_named_holdout(){
        let(width,height)=(DEFAULT_WIDTH,DEFAULT_HEIGHT);
        let mut rgba=Vec::new();
        for y in 0..height {
            for x in 0..width {
                rgba.extend_from_slice(&[(3*x+y+0x35) as u8,(x+5*y+0x7b) as u8,((x^y)*7+0x2d) as u8,255]);
            }
        }
        let view=|bytes:&[u8]| classify(&Frame{width,height,generation:2,rgba:bytes});
        assert_eq!(view(&rgba),ResultFrame::Expected);
        rgba[((240*width+320)*4) as usize]^=1;
        assert_eq!(view(&rgba),ResultFrame::Holdout);
        rgba[123]^=1;
        assert_eq!(view(&rgba),ResultFrame::Other);
        assert_eq!(view(&rgba[..rgba.len()-1]),ResultFrame::Other);
    }
}
