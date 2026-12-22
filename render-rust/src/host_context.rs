//! Trusted process lease owns a persistent, thread-affine system driver.
//! One ES2 context/pbuffer per lease, four live leases max. Guest thread
//! bindings cannot steal another thread's current context; no machine or
//! host-pointer handles are exposed to the guest.
use crate::{bootstrap::{PipeId,Fault},host_draw::Lane};
use std::{io,collections::BTreeMap};
const MAX_LEASES:usize=4;
struct Lease{lane:Lane, key:PipeId, binding:Option<PipeId>}
pub(crate) struct Host {
    pub(crate) panel:bool,pub(crate) window_sizes:bool,config:i32,pub(crate) es1:bool,pub(crate) es1_egl_error:u32,
    spare:Option<Lane>,
    leases:BTreeMap<u64,Lease>,
}
impl Host{
    pub(crate) fn new(config:i32)->io::Result<Self>{let spare=Lane::for_config(Some(config))?;Ok(Self{panel:false,window_sizes:false,config,es1:spare.es1,es1_egl_error:spare.es1_egl_error,spare:Some(spare),leases:BTreeMap::new()})}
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
        let (reply,_)=match l.lane.command(l.key,op,body){
            Ok(v)=>v,
            Err(_) if matches!(op,10008|10010|10012|10017)=>return Ok(vec![0;4]),
            Err(_)=>return Err(reject()),
        };
        if op==10017 && reply==1u32.to_le_bytes(){l.binding=(!unbind).then_some(id);}
        Ok(reply)
    }
}
