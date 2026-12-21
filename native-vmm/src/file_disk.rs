//! Read-only backing for a regular disk image, without eagerly loading it into RAM.
//! This does not validate, mount, or change the partition/image format.
use std::{
    fs::{File, OpenOptions},
    io,
    os::{fd::AsRawFd, unix::fs::{FileExt, MetadataExt, OpenOptionsExt}},
    path::Path,
};

const SECTOR: u64 = 512;
const MAX_DISK: u64 = 16 * 1024 * 1024 * 1024;
const O_NOFOLLOW: i32 = 0x20_000;
const O_PATH: i32 = 0x20_0000;

pub struct FileDisk {
    file: File,
    size: u64,
    identity: (u64, u64),
}

impl FileDisk {
    pub fn open(path: &Path) -> io::Result<Self> {
        // Establish type and identity before taking an ordinary open. O_PATH
        // does not invoke a device driver or block on a FIFO. Refuse symlinks.
        let handle = OpenOptions::new().read(true)
            .custom_flags(O_PATH | O_NOFOLLOW).open(path)?;
        let meta = handle.metadata()?;
        let size = meta.len();
        if !meta.is_file() || !(SECTOR..=MAX_DISK).contains(&size) || size % SECTOR != 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput,
                "disk must be a regular non-symlink file, in 512-byte units, at most 16 GiB"));
        }
        // This kernel-owned descriptor reference pins the already checked file
        // even if the supplied pathname is renamed or replaced during open.
        let file = File::open(format!("/proc/self/fd/{}", handle.as_raw_fd()))?;
        Ok(Self { file, size, identity: (meta.dev(), meta.ino()) })
    }

    pub fn size(&self) -> u64 { self.size }

    pub fn identity(&self) -> (u64, u64) { self.identity }

    pub fn read_exact_at(&self, offset: u64, output: &mut [u8]) -> io::Result<()> {
        let size = u64::try_from(output.len())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "request too large"))?;
        if !offset.checked_add(size).is_some_and(|end| end <= self.size) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "read outside disk capacity"));
        }
        self.file.read_exact_at(output, offset)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink, path::PathBuf, time::{SystemTime, UNIX_EPOCH}};

    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            let time = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
            let dir = std::env::temp_dir().join(format!("native-vmm-file-disk-{}-{time}", std::process::id()));
            fs::create_dir(&dir).unwrap();
            Self(dir)
        }
    }
    impl Drop for Temp { fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); } }

    #[test]
    fn reads_late_sectors_in_sparse_file_without_a_copy() {
        let temp = Temp::new();
        let path = temp.0.join("sparse.img");
        let host = File::create(&path).unwrap();
        let size = 3 * 1024 * 1024 * 1024;
        host.set_len(size).unwrap();
        host.write_all_at(b"disk!", size - 512).unwrap();
        let disk = FileDisk::open(&path).unwrap();
        assert_eq!(disk.size(), size);
        let mut tail = [0; 5];
        disk.read_exact_at(size - 512, &mut tail).unwrap();
        assert_eq!(&tail, b"disk!");
        assert!(disk.read_exact_at(size - 3, &mut tail).is_err());
        assert!(disk.read_exact_at(u64::MAX, &mut tail).is_err());
        host.set_len(512).unwrap();
        assert_eq!(disk.read_exact_at(size - 512, &mut tail).unwrap_err().kind(),
            io::ErrorKind::UnexpectedEof);
    }

    #[test]
    fn refuses_links_misaligned_and_non_regular_files() {
        let temp = Temp::new();
        let path = temp.0.join("disk.img");
        File::create(&path).unwrap().set_len(513).unwrap();
        assert!(FileDisk::open(&path).is_err());
        File::create(&path).unwrap().set_len(512).unwrap();
        let link = temp.0.join("link.img");
        symlink(&path, &link).unwrap();
        assert!(FileDisk::open(&link).is_err());
        assert!(FileDisk::open(&temp.0).is_err());
        assert!(FileDisk::open(Path::new("/dev/null")).is_err());
    }
}
