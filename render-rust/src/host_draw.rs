//! One bounded worker keeps the EGL context thread-affine. Neither native
//! function pointers nor driver-owned handles cross the message boundary.
use crate::{bootstrap::PipeId, fixture_gl::Progress, invalid};
use std::{io::{self,Result},sync::mpsc::{self,SyncSender},thread::JoinHandle};
type Answer=Result<(Vec<u8>,Progress)>;
enum Command { Packet(PipeId,u32,Vec<u8>,SyncSender<Answer>),Close(PipeId),Stop }
pub(crate) struct Lane{tx:SyncSender<Command>,worker:Option<JoinHandle<()>>}
impl Lane {
    pub(crate) fn new()->Result<Self>{
        #[cfg(target_os="linux")] {
            let (tx,rx)=mpsc::sync_channel(2);
            let (ready,opened)=mpsc::sync_channel(1);
            let worker=std::thread::Builder::new().name("gles-wire".into()).spawn(move||{
                let mut driver=match crate::host_egl::ffi::live::Driver::open(){
                    Ok(v)=>v,Err(e)=>{let _=ready.send(Err(e));return;}
                };
                if ready.send(Ok(())).is_err(){return;}
                let mut owner=None;
                while let Ok(c)=rx.recv(){ match c {
                    Command::Packet(id,op,body,ret)=>{
                        if owner.is_some_and(|o|o!=id){let _=ret.send(Err(invalid("another render pipe owns this driver lane")));continue;}
                        owner=Some(id);
                        let _=ret.send(driver.execute(op,&body));
                    }
                    Command::Close(id) if owner==Some(id)=>{driver.reset();owner=None;}
                    Command::Close(_)=>{},Command::Stop=>break,
                }}
            })?;
            opened.recv().map_err(|_|io::Error::other("host graphics worker initialization failed"))??;
            Ok(Self{tx,worker:Some(worker)})
        }
        #[cfg(not(target_os="linux"))]{Err(io::Error::other("system-EGL drawing requires Linux"))}
    }
    pub(crate) fn command(&self,id:PipeId,op:u32,p:&[u8])->Answer{
        let (tx,rx)=mpsc::sync_channel(1);
        self.tx.send(Command::Packet(id,op,p.to_vec(),tx)).map_err(|_|invalid("host draw worker unavailable"))?;
        rx.recv().map_err(|_|invalid("host draw worker failed"))?
    }
    pub(crate) fn close(&self,id:PipeId){let _=self.tx.send(Command::Close(id));}
}
impl Drop for Lane {fn drop(&mut self){let _=self.tx.send(Command::Stop);if let Some(w)=self.worker.take(){let _=w.join();}}}
