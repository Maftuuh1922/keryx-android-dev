//! Bounded verification of the one diagnostic subscribed through stock ranchu goldfish-logcat.
//! Android liblog default "threadtime": MM-DD hh:mm:ss.mmm PID TID level tag : message.
//! Do not print unselected output, or use it to issue any guest or host actions.

const MAX_LINE: usize = 384;
pub const PROPERTY_LINE: &[u8] = b"androidboot.logcat = \"*:S,vold:I\"\n";

fn nonzero_id(s: &str) -> bool {
    s.len()<=10 && s.bytes().all(|b|b.is_ascii_digit()) && s.parse::<u32>().is_ok_and(|n|n!=0)
}
fn valid_date(s:&str)->bool {
    let b=s.as_bytes();
    if b.len()!=5 || b[2]!=b'-' {return false;}
    let part=|i| {
        let (a,c):(u8,u8)=(b[i],b[i+1]);
        if a.is_ascii_digit() && c.is_ascii_digit(){(a-b'0')*10+(c-b'0')}else{255}
    };
    (1..=12).contains(&part(0)) && (1..=31).contains(&part(3))
}
fn valid_time(s:&str)->bool {
    let b=s.as_bytes();
    if b.len()!=12 || b[2]!=b':' || b[5]!=b':' || b[8]!=b'.' {return false;}
    let part=|i| {
        let (a,c):(u8,u8)=(b[i],b[i+1]);
        if a.is_ascii_digit() && c.is_ascii_digit(){(a-b'0')*10+(c-b'0')}else{255}
    };
    part(0)<24 && part(3)<60 && part(6)<=60 && b[9..].iter().all(u8::is_ascii_digit)
}

fn mount_evidence(line:&[u8])->Option<&str> {
    let line=line.strip_suffix(b"\r").unwrap_or(line);
    if line.is_empty() || !line.iter().all(|b|(b' '..=b'~').contains(b)){return None;}
    let line=std::str::from_utf8(line).ok()?;
    let mut words=line.split_ascii_whitespace();
    if !valid_date(words.next()?) || !valid_time(words.next()?) ||
        !nonzero_id(words.next()?) || !nonzero_id(words.next()?) ||
        words.next()?!="I" || words.next()?!="vold" || words.next()?!=":"
    {return None;}
    // Match the whole payload: no stale suffixes, alternate target or raw vdc probe.
    let metadata_prefix = ": [libfs_mgr]";
    let (_,payload)=line.split_once(metadata_prefix)?;
    let payload=payload.trim_start().strip_prefix("__mount(source=")?;
    let (fields,status)=payload.split_once(")=")?;
    if status!="0" && status!="0: Success" {return None;}
    let source=fields.strip_suffix(",target=/data,type=ext4")?;
    // This exact stock r8 path is the named Device Mapper endpoint for userdata.
    // No arbitrary /dev/block/mapper aliases or raw disks are accepted.
    let mapped=source=="/dev/block/mapper/userdata" || source
        .strip_prefix("/dev/block/dm-").or_else(||source.strip_prefix("/dev/dm-"))
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b|b.is_ascii_digit())
            && n.parse::<u32>().is_ok_and(|n|n<(1<<20)));
    if !mapped {return None;}
    // Forbid extra tokens between the validated separator and the expected message.
    if words.next()?!="[libfs_mgr]" {return None;}
    Some(line)
}

#[derive(Default)]
pub struct MountLog {
    line: Vec<u8>,
    over: bool,
    evidence: Option<String>,
    bytes: u64,
    receipt_candidates: u8,
}
impl MountLog {
    pub fn receive(&mut self, bytes:&[u8]) {
        self.bytes=self.bytes.saturating_add(bytes.len() as u64);
        for &b in bytes {
            if b==b'\n' {
                // Only the mounted target receipt may be surfaced for troubleshooting;
                // other logcat bytes remain internal and never get printed.
                if !self.over && self.receipt_candidates < 12 &&
                    self.line.windows(b"__mount(source=".len()).any(|w|w==b"__mount(source=") &&
                    self.line.windows(b"target=/data,type=ext4".len()).any(|w|w==b"target=/data,type=ext4") {
                    if let Ok(line) = std::str::from_utf8(&self.line) {
                        let line = line.trim_end_matches('\r');
                        if line.bytes().all(|b|(b' '..=b'~').contains(&b)) {
                            eprintln!("AOSP HVC1 candidate (diagnostic, not proof): {line}");
                            self.receipt_candidates += 1;
                        }
                    }
                }
                if !self.over && self.evidence.is_none() {
                    self.evidence=mount_evidence(&self.line).map(str::to_owned);
                }
                self.line.clear();
                self.over=false;
            } else if self.line.len()<MAX_LINE {
                self.line.push(b);
            } else {
                self.over=true;
            }
        }
    }
    pub fn exact_line(&self)->Option<&str>{self.evidence.as_deref()}
    pub fn captured_bytes(&self)->u64 {self.bytes}
}

#[cfg(test)]
mod tests {
    use super::*;
    const VALID:&str="01-01 00:00:17.313   412   428 I vold    : [libfs_mgr] __mount(source=/dev/block/dm-14,target=/data,type=ext4)=0: Success";

    #[test]
    fn accepts_only_stock_vold_threadtime_and_exact_mount_success() {
        assert_eq!(mount_evidence(VALID.as_bytes()),Some(VALID));
        assert!(mount_evidence(VALID.replace("0: Success","0").as_bytes()).is_some());
        assert!(mount_evidence(VALID.replace("/dev/block/dm-","/dev/dm-").as_bytes()).is_some());
        assert!(mount_evidence(VALID.replace("/dev/block/dm-14","/dev/block/mapper/userdata").as_bytes()).is_some());
        assert!(mount_evidence(VALID.replace("/dev/block/dm-14","/dev/block/mapper/other").as_bytes()).is_none());
        for bad in [
            VALID.replace("vold","other"),
            VALID.replace(" I "," E "),
            VALID.replace("/data","/data_mirror"),
            VALID.replace("/block/dm-14","/block/vdc"),
            VALID.replace("=0:", "=-1:"),
            VALID.replace("=0:", "=000:"),
            VALID.replace("=0:", "=0x0:"),
            VALID.replace("01-01","99-05"),
            VALID.replace("00:00:17","00:88:17"),
            VALID.replace("428","0"),
            VALID.replace("[libfs_mgr]","[libfs_mgr spoof]"),
            VALID.replace(": [libfs_mgr]",": prefix : [libfs_mgr]"),
            format!("{VALID} unsafe-tail"),
            format!("\x1b[1m{VALID}"),
        ] {
            assert_eq!(mount_evidence(bad.as_bytes()),None,"accepted {bad:?}");
        }
    }

    #[test]
    fn fragmented_input_and_long_unrelated_line_never_emit_extra_rows() {
        let mut c=MountLog::default();
        c.receive(&[b'x';MAX_LINE+100]);
        c.receive(VALID.as_bytes());
        c.receive(b"\n");
        assert!(c.exact_line().is_none());
        let record=format!("{VALID}\r\n");
        for parts in record.as_bytes().chunks(7){c.receive(parts);}
        assert_eq!(c.exact_line(),Some(VALID));
        assert!(c.captured_bytes()>MAX_LINE as u64);
    }
}
