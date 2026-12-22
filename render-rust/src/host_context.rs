//! Trusted process lease owns a persistent, thread-affine system driver.
//! One ES2 context/pbuffer per lease, four live leases max. Guest thread
//! bindings cannot steal another thread's current context; no machine or
//! host-pointer handles are exposed to the guest.
use crate::{bootstrap::{PipeId,Fault,CopyProgress},host_draw::{Lane,SharedImage,Coverage}};
use std::{io,collections::BTreeMap};
const MAX_LEASES:usize=4;
struct Lease{lane:Lane, key:PipeId, binding:Option<PipeId>}
pub(crate) struct Host {
    pub(crate) panel:bool,pub(crate) window_sizes:bool,config:i32,pub(crate) es1:bool,pub(crate) es1_egl_error:u32,
    spare:Option<Lane>,keeper:Option<Lane>,images:BTreeMap<u32,SharedImage>,
    retired:Vec<(std::sync::Weak<std::sync::Mutex<Coverage>>,usize)>,
    leases:BTreeMap<u64,Lease>,
    pub(crate) copy_progress:CopyProgress,
}
impl Host{
    pub(crate) fn new(config:i32)->io::Result<Self>{let spare=Lane::for_config(Some(config))?;Ok(Self{panel:false,window_sizes:false,config,es1:spare.es1,es1_egl_error:spare.es1_egl_error,spare:Some(spare),keeper:None,images:BTreeMap::new(),retired:Vec::new(),leases:BTreeMap::new(),copy_progress:CopyProgress::default()})}
    pub(crate) fn release(&mut self,puid:u64){self.leases.remove(&puid);}
    pub(crate) fn close_pipe(&mut self,id:PipeId){
        for l in self.leases.values_mut(){
            if l.binding==Some(id){
                // A failed cleanup must not leave resources reusable as current.
                if l.lane.command(l.key,10017,&[0;12]).is_err(){l.lane.close(l.key);}
                l.binding=None;
            }
        }
    }
    pub(crate) fn shared_surface(&mut self,puid:u64,pipe:PipeId,surf:u32,dimensions:Option<(u32,u32)>)->std::io::Result<Vec<u8>>{
        let lease=self.leases.get(&puid).ok_or_else(||crate::invalid("no owned driver surface"))?;
        if dimensions.is_none()&&lease.binding!=Some(pipe)||dimensions.is_some()&&lease.binding.is_some_and(|p|p!=pipe){
            return Err(crate::invalid("surface belongs to another current render thread"));
        }
        lease.lane.surface(lease.key,surf,dimensions)
    }
    pub(crate) fn bind_color_texture(&mut self,puid:u64,pipe:PipeId,cb:u32,width:u32,height:u32,initial:Option<&[u8]>)->io::Result<()>{
        let err=||crate::invalid("invalid color import or non-current lease");
        if !self.panel||cb==0||!(1..=crate::gl_objects::PANEL).contains(&width)||!(1..=crate::gl_objects::PANEL).contains(&height){return Err(err());}
        let lease=self.leases.get(&puid).filter(|l|l.binding==Some(pipe)).ok_or_else(err)?;
        if let Some(im)=self.images.get(&cb){
            if (im.width,im.height)!=(width,height)||initial.is_some(){return Err(err());}
            return lease.lane.import(lease.key,im.clone());
        }
        let bytes=(width*height*4) as usize;
        if initial.is_some_and(|s|s.len()!=bytes){return Err(err());}
        self.retired.retain(|(weak,_)|weak.strong_count()>0);
        let used=self.images.values().map(|v|(v.width*v.height*4)as usize).sum::<usize>()+
            self.retired.iter().map(|(_,n)|*n).sum::<usize>();
        if self.images.len()+self.retired.len()>=32||used+bytes>64*1024*1024{return Err(crate::invalid("VM EGLImage quota"));}
        if self.keeper.is_none(){self.keeper=Some(Lane::new()?);}
        let keeper=self.keeper.as_ref().unwrap();let view=keeper.create_image(cb,width,height,initial)?;
        if let Err(e)=lease.lane.import(lease.key,view.clone()){keeper.drop_image(cb);return Err(e);}
        self.images.insert(cb,view);Ok(())
    }
    fn color_io(&mut self,cb:u32,rect:[u32;4],data:Option<&[u8]>)->io::Result<Vec<u8>>{
        let im=self.images.get(&cb).ok_or_else(||crate::invalid("no live imported color handle"))?;
        let[x,y,w,h]=rect;
        if w==0||h==0||!crate::host_draw::contains_rect(Some((im.width,im.height)),x,y,w,h)||
            data.is_some_and(|s|s.len()!=(w*h*4)as usize){return Err(crate::invalid("invalid shared color span"));}
        self.keeper.as_ref().ok_or_else(||crate::invalid("image keeper missing"))?.image_pixels(cb,rect,data)
    }
    pub(crate) fn read_color(&mut self,cb:u32,x:u32,y:u32,w:u32,h:u32)->io::Result<Vec<u8>>{self.color_io(cb,[x,y,w,h],None)}
    pub(crate) fn write_color(&mut self,cb:u32,x:u32,y:u32,w:u32,h:u32,data:&[u8])->io::Result<()>{self.color_io(cb,[x,y,w,h],Some(data)).map(|_|())}
    pub(crate) fn drop_color(&mut self,cb:u32){
        if let Some(im)=self.images.remove(&cb){
            if let Some(k)=&self.keeper{k.drop_image(cb);}
            let size=(im.width*im.height*4)as usize;let weak=std::sync::Arc::downgrade(&im.coverage);drop(im);
            if weak.strong_count()>0{self.retired.push((weak,size));}
        }
    }
    pub(crate) fn retain_color_images(&mut self,mut live:impl FnMut(u32)->bool){
        for id in self.images.keys().copied().filter(|id|!live(*id)).collect::<Vec<_>>(){self.drop_color(id);}
        self.retired.retain(|(weak,_)|weak.strong_count()>0);
    }
    pub(crate) fn execute(&mut self,puid:u64,id:PipeId,op:u32,body:&[u8])->Result<Vec<u8>,Fault>{
        let reject=||Fault::RendererOpcode{opcode:op};
        let at=|i:usize|u32::from_le_bytes(body[4*i..4*i+4].try_into().unwrap());
        let unbind=op==10017 && body==[0;12];
        // Valid-but-unsupported resource requests return the real API failure
        // shape (zero handle/EGL_FALSE), not a success or an unrelated handle.
        if op==10008 && (at(0)!=0||at(1)!=0||at(2)!=2 && !(self.es1&&at(2)==1)) {return Ok(vec![0;4]);}
        if op==10010 && (at(0)!=0||if self.window_sizes{!crate::color_registry::surface_size(at(1),at(2))}else{!(1..=64).contains(&at(1))||!(1..=64).contains(&at(2))}) {return Ok(vec![0;4]);}
        if !self.leases.contains_key(&puid){
            if unbind{return Ok(1u32.to_le_bytes().to_vec());}
            if !matches!(op,10008|10010|10012){return Err(reject());}
            if self.leases.len()>=MAX_LEASES{return Ok(vec![0;4]);}
            let lane=match self.spare.take(){Some(v)=>v,None=>Lane::for_config(Some(self.config)).map_err(|_|reject())?};
            if self.panel{let _proved=lane.panel_profile();} // failed proof leaves legacy limits; never expose unsupported driver capabilities
            self.leases.insert(puid,Lease{lane,key:id,binding:None});
        }
        let l=self.leases.get_mut(&puid).unwrap();
        if op==10017 && l.binding.is_some_and(|owner|owner!=id){
            // An all-zero unbind on another thread without a current context is
            // a no-op. Never remove another guest thread's actual EGL binding.
            return Ok(u32::from(unbind).to_le_bytes().to_vec());
        }
        if (op<10000 || op==10003 || op==10016) && l.binding!=Some(id){return Err(reject());}
        let (reply,progress)=match l.lane.command(l.key,op,body){
            Ok(v)=>v,
            Err(_) if matches!(op,10008|10010|10012|10017)=>return Ok(vec![0;4]),
            Err(_)=>return Err(reject()),
        };
        if op==10017 && reply==1u32.to_le_bytes(){l.binding=(!unbind).then_some(id);}
        if op==2072{
            let p=&mut self.copy_progress;
            match (progress.copy_last_outcome,progress.copy_last_pixels,progress.copy_last_known_pixels){
                (1,n,k) if n>0&&k<=n=>{p.copies=p.copies.saturating_add(1);p.pixels=p.pixels.saturating_add(n);p.known_pixels=p.known_pixels.saturating_add(k);}
                (2,0,0)=>p.noops=p.noops.saturating_add(1),
                (3,0,0)=>p.errors=p.errors.saturating_add(1),
                _=>return Err(reject()),
            }
        }
        Ok(reply)
    }
}
