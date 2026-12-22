//! Isolated stdin/stdout driver for checking the library's byte contract.
//! It starts no emulator, opens no VM or network endpoint, and serves no apps.
#![forbid(unsafe_code)]

use keryx_render_rust::{bootstrap::{BootstrapMode, OwnerId, PipeId, Session}, wire::MAX_INPUT_CHUNK};
use std::{collections::BTreeMap, io::{self, BufRead, Write}, process::ExitCode};

const LINE_MAX: usize = 2 * MAX_INPUT_CHUNK + 64;
const MAX_CONTROL_LINES: usize = 512;

#[derive(Default)]
struct Driver {
    bootstrap: Session,
    owners: BTreeMap<u32, OwnerId>,
    pipes: BTreeMap<u32, (u32, PipeId)>,
    next: u32,
}
impl Driver {
    fn issue_id(&mut self) -> u32 {
        self.next += 1;
        self.next
    }
    fn command(&mut self, row: &str, out: &mut impl Write) -> io::Result<()> {
        let fields: Vec<_> = row.split_ascii_whitespace().take(4).collect();
        match fields.as_slice() {
            ["OWNER"] => match self.bootstrap.create_owner() {
                Ok(owner) => {
                    let id = self.issue_id();
                    self.owners.insert(id, owner);
                    writeln!(out, "OK OWNER {id}")
                }
                Err(e) => writeln!(out, "ERR {}", e.code()),
            },
            ["OPEN", owner] => {
                let id = parse_id(owner)?;
                let Some(&owner) = self.owners.get(&id) else {return writeln!(out, "ERR NO_OWNER");};
                match self.bootstrap.open_pipe(owner) {
                    Ok(pipe) => {
                        let pipe_id = self.issue_id();
                        self.pipes.insert(pipe_id, (id, pipe));
                        writeln!(out, "OK PIPE {pipe_id}")
                    }
                    Err(e) => writeln!(out, "ERR {}", e.code()),
                }
            }
            ["FEED", pipe, bytes] => {
                let id = parse_id(pipe)?;
                let Some(&(_, pipe)) = self.pipes.get(&id) else {return writeln!(out, "ERR CLOSED NO_PIPE");};
                let bytes = unhex(bytes)?;
                match self.bootstrap.feed(pipe, &bytes) {
                    Ok(reply) => {
                        if reply.is_empty() {writeln!(out, "OK BYTES -")}
                        else {writeln!(out, "OK BYTES {}", hex(&reply))}
                    }
                    Err(e) => {
                        self.pipes.remove(&id);
                        writeln!(out, "ERR CLOSED {}", e.code())
                    }
                }
            }
            ["BOUND", pipe] => {
                let id = parse_id(pipe)?;
                let Some(&(_, pipe)) = self.pipes.get(&id) else {return writeln!(out, "ERR NO_PIPE");};
                match self.bootstrap.bound_puid(pipe) {
                    Some(puid) => writeln!(out, "OK BOUND {puid}"),
                    None => writeln!(out, "OK BOUND -"),
                }
            }
            ["CLOSE", pipe] => {
                let id = parse_id(pipe)?;
                let Some((_, pipe)) = self.pipes.remove(&id) else {return writeln!(out, "ERR NO_PIPE");};
                self.bootstrap.close_pipe(pipe);
                writeln!(out, "OK CLOSED")
            }
            ["REVOKE", owner] => {
                let id = parse_id(owner)?;
                let Some(owner) = self.owners.remove(&id) else {return writeln!(out, "ERR NO_OWNER");};
                self.bootstrap.close_owner(owner);
                self.pipes.retain(|_, (owner_id,_)| *owner_id!=id);
                writeln!(out, "OK REVOKED")
            }
            _ => Err(bad("invalid fixture command")),
        }
    }
}

fn bad(message: &'static str) -> io::Error {io::Error::new(io::ErrorKind::InvalidData, message)}
fn parse_id(text: &str) -> io::Result<u32> {
    if text.len()>10 || !text.bytes().all(|b|b.is_ascii_digit()) {return Err(bad("invalid fixture id"));}
    text.parse::<u32>().ok().filter(|&n|n!=0).ok_or_else(|| bad("invalid fixture id"))
}

fn unhex(text: &str) -> io::Result<Vec<u8>> {
    if text=="-" {return Ok(Vec::new());}
    if text.len()%2!=0 || text.len()>2*MAX_INPUT_CHUNK {
        return Err(bad("fixture body must be bounded even-length hexadecimal"));
    }
    fn digit(b:u8) -> io::Result<u8> {
        match b {
            b'0'..=b'9' => Ok(b-b'0'),
            b'a'..=b'f' => Ok(b-b'a'+10),
            b'A'..=b'F' => Ok(b-b'A'+10),
            _=>Err(bad("fixture body is not hexadecimal")),
        }
    }
    text.as_bytes().chunks_exact(2).map(|c|Ok((digit(c[0])?<<4)|digit(c[1])?)).collect()
}
fn hex(bytes: &[u8]) -> String {
    let mut s=String::with_capacity(bytes.len()*2);
    let symbols=b"0123456789abcdef";
    for &b in bytes {
        s.push(char::from(symbols[(b>>4) as usize]));
        s.push(char::from(symbols[(b&15) as usize]));
    }
    s
}
fn read_line(input:&mut impl BufRead, out:&mut Vec<u8>) -> io::Result<bool> {
    out.clear();
    loop {
        let chunk=input.fill_buf()?;
        if chunk.is_empty() {
            return if out.is_empty() {Ok(false)} else {Err(bad("fixture line must end with a newline"))};
        }
        let newline=chunk.iter().position(|&b|b==b'\n');
        let count=newline.map_or(chunk.len(),|p|p+1);
        if out.len()+count>LINE_MAX {return Err(bad("fixture line exceeds byte budget"));}
        out.extend_from_slice(&chunk[..count]);
        input.consume(count);
        if newline.is_some() {return Ok(true);}
    }
}
fn run(mut input:impl BufRead, mut out:impl Write, mode:BootstrapMode) -> io::Result<()> {
    let mut driver=Driver {bootstrap:Session::with_mode(mode),..Driver::default()};
    let mut bytes=Vec::new();
    let mut lines=0;
    while read_line(&mut input,&mut bytes)? {
        lines+=1;
        if lines>MAX_CONTROL_LINES {return Err(bad("fixture command budget exceeded"));}
        let row=std::str::from_utf8(&bytes).ok().filter(|s|s.is_ascii()).ok_or_else(||bad("fixture line must be ASCII"))?;
        driver.command(row,&mut out)?;
        out.flush()?;
    }
    Ok(())
}

fn main() -> ExitCode {
    let args:Vec<_>=std::env::args_os().skip(1).collect();
    let mode=match args.as_slice() {
        [flag] if flag=="--stdio-fixture" => BootstrapMode::RegistrationOnly,
        [flag,mode] if flag=="--stdio-fixture" && mode=="--control-diagnostics" => BootstrapMode::ControlDiagnostics,
        _=>{
            eprintln!("usage: android-agent-gfxstream-bootstrap-fixture --stdio-fixture [--control-diagnostics]");
            return ExitCode::FAILURE;
        }
    };
    match run(io::stdin().lock(),io::stdout().lock(),mode) {
        Ok(())=>ExitCode::SUCCESS,
        Err(e)=>{
            eprintln!("Gfxstream bootstrap fixture: {e}");
            ExitCode::FAILURE
        }
    }
}
