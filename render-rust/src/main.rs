use std::{env, fs::OpenOptions, io::{self,Write}, path::Path};
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
fn run()->io::Result<()> {
    let args:Vec<_>=env::args_os().skip(1).collect();
    let (path,holdout)=match args.as_slice(){
        [flag,path] if flag=="--output"=>(path,false),
        [flag,path,hold] if flag=="--output"&&hold=="--holdout"=>(path,true),
        _=>return Err(io::Error::new(io::ErrorKind::InvalidInput,"usage: keryx-raster-smoke --output NEW_RGBA [--holdout]")),
    };
    let image=keryx_render_rust::fixture(holdout)?;
    let mut options=OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)] options.mode(0o600);
    let mut output=options.open(Path::new(path))?;
    let mut bytes=Vec::with_capacity(image.pixels().len()*4);
    for p in image.pixels(){bytes.extend_from_slice(p);}
    output.write_all(&bytes)?;output.sync_data()?;
    println!("RUST_RASTER_FRAME=COMPLETE");
    Ok(())
}
fn main(){if let Err(e)=run(){eprintln!("keryx-raster-smoke: {e}");std::process::exit(1);}}
