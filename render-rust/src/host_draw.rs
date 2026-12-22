//! Each EGL context stays thread-affine. A VM-private EGLImage token can be
//! passed between workers on the same display, never to the guest.
use crate::{bootstrap::PipeId, fixture_gl::Progress, invalid};
use std::{io::{self,Result},sync::mpsc::{self,SyncSender},thread::JoinHandle};
include!("image_storage.rs");
type Answer=Result<(Vec<u8>,Progress)>;
enum Command {
    CreateImage(u32,u32,u32,Option<Vec<u8>>,SyncSender<Result<SharedImage>>),
    Import(PipeId,SharedImage,SyncSender<Result<()>>),
    Pixels(u32,[u32;4],Option<Vec<u8>>,SyncSender<Result<Vec<u8>>>),DropImage(u32,SyncSender<()>),
    ProvePanel(SyncSender<bool>),Packet(PipeId,u32,Vec<u8>,SyncSender<Answer>),Surface(PipeId,u32,Option<(u32,u32)>,SyncSender<Result<Vec<u8>>>),Close(PipeId),Stop }
pub(crate) struct Lane{pub(crate) es1:bool,pub(crate) es1_egl_error:u32,tx:SyncSender<Command>,worker:Option<JoinHandle<()>>}
impl Lane {
    pub(crate) fn new()->Result<Self>{Self::for_config(None)}
    pub(crate) fn for_config(expected:Option<i32>)->Result<Self>{
        #[cfg(target_os="linux")] {
            let (tx,rx)=mpsc::sync_channel(2);
            let (ready,opened)=mpsc::sync_channel(1);
            let worker=std::thread::Builder::new().name("gles-wire".into()).spawn(move||{
                let mut driver=match crate::host_egl::ffi::live::Driver::open(){
                    Ok(v)=>v,Err(e)=>{let _=ready.send(Err(e));return;}
                };
                if let Some(id)=expected{if driver.config_id().ok()!=Some(id){let _=ready.send(Err(invalid("persistent driver config mismatch")));return;}}
                let es1=expected.is_some() && driver.prove_es1();
                if ready.send(Ok((es1,driver.es1_egl_error))).is_err(){return;}
                let mut owner=None;
                while let Ok(c)=rx.recv(){ match c {
                    Command::CreateImage(id,w,h,src,ret)=>{let _=ret.send(if owner.is_none(){driver.create_image(id,w,h,src.as_deref())}else{Err(invalid("not a keeper"))});}
                    Command::Pixels(id,rect,data,ret)=>{let _=ret.send(if owner.is_none(){driver.image_pixels(id,rect,data.as_deref())}else{Err(invalid("not a keeper"))});}
                    Command::DropImage(id,ret)=>{if owner.is_none(){driver.drop_image(id);}let _=ret.send(());}
                    Command::Import(pipe,img,ret)=>{let _=ret.send(if owner==Some(pipe){driver.import_image(&img)}else{Err(invalid("wrong worker for image"))});}
                    Command::ProvePanel(reply)=>{let _=reply.send(owner.is_none()&&driver.prove_panel());}
                    Command::Packet(id,op,body,ret)=>{
                        if owner.is_some_and(|o|o!=id){let _=ret.send(Err(invalid("another render pipe owns this driver lane")));continue;}
                        owner=Some(id);
                        let _=ret.send(driver.execute(op,&body));
                    }
                    Command::Surface(id,surf,dimensions,ret)=>{
                        let result=if owner!=Some(id){Err(invalid("wrong driver lease"))}else{driver.shared_surface(surf,dimensions)};
                        let _=ret.send(result);
                    }
                    Command::Close(id) if owner==Some(id)=>{driver.reset();owner=None;}
                    Command::Close(_)=>{},Command::Stop=>break,
                }}
                driver.drop_all_images();
            })?;
            let (es1,es1_egl_error)=opened.recv().map_err(|_|io::Error::other("host graphics worker initialization failed"))??;
            Ok(Self{es1,es1_egl_error,tx,worker:Some(worker)})
        }
        #[cfg(not(target_os="linux"))]{Err(io::Error::other("system-EGL drawing requires Linux"))}
    }
    pub(crate) fn command(&self,id:PipeId,op:u32,p:&[u8])->Answer{
        let (tx,rx)=mpsc::sync_channel(1);
        self.tx.send(Command::Packet(id,op,p.to_vec(),tx)).map_err(|_|invalid("host draw worker unavailable"))?;
        rx.recv().map_err(|_|invalid("host draw worker failed"))?
    }
    pub(crate) fn panel_profile(&self)->bool{
        let(tx,rx)=mpsc::sync_channel(1);
        self.tx.send(Command::ProvePanel(tx)).is_ok()&&rx.recv().unwrap_or(false)
    }
    pub(crate) fn surface(&self,id:PipeId,surf:u32,dimensions:Option<(u32,u32)>)->Result<Vec<u8>>{
        let(tx,rx)=mpsc::sync_channel(1);
        self.tx.send(Command::Surface(id,surf,dimensions,tx)).map_err(|_|invalid("no driver worker"))?;
        rx.recv().map_err(|_|invalid("driver worker stopped"))?
    }
    pub(crate) fn create_image(&self,id:u32,w:u32,h:u32,src:Option<&[u8]>)->Result<SharedImage>{
        let(tx,rx)=mpsc::sync_channel(1);self.tx.send(Command::CreateImage(id,w,h,src.map(<[u8]>::to_vec),tx)).map_err(|_|invalid("image keeper unavailable"))?;
        rx.recv().map_err(|_|invalid("image keeper stopped"))?
    }
    pub(crate) fn image_pixels(&self,id:u32,rect:[u32;4],data:Option<&[u8]>)->Result<Vec<u8>>{
        let(tx,rx)=mpsc::sync_channel(1);self.tx.send(Command::Pixels(id,rect,data.map(<[u8]>::to_vec),tx)).map_err(|_|invalid("image keeper unavailable"))?;
        rx.recv().map_err(|_|invalid("image keeper stopped"))?
    }
    pub(crate) fn import(&self,pipe:PipeId,img:SharedImage)->Result<()>{
        let(tx,rx)=mpsc::sync_channel(1);self.tx.send(Command::Import(pipe,img,tx)).map_err(|_|invalid("image consumer unavailable"))?;
        rx.recv().map_err(|_|invalid("image consumer stopped"))?
    }
    pub(crate) fn drop_image(&self,id:u32){let(tx,rx)=mpsc::sync_channel(1);if self.tx.send(Command::DropImage(id,tx)).is_ok(){let _=rx.recv();}}
    pub(crate) fn close(&self,id:PipeId){let _=self.tx.send(Command::Close(id));}
}
impl Drop for Lane {fn drop(&mut self){let _=self.tx.send(Command::Stop);if let Some(w)=self.worker.take(){let _=w.join();}}}
