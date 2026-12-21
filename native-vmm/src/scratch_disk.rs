//! A writable backing only for a dedicated regular scratch image.
use std::{
    fs::{File, OpenOptions},
    io,
    os::{fd::AsRawFd, unix::fs::{FileExt, MetadataExt, OpenOptionsExt}},
    path::Path,
};

const SECTOR: u64 = 512;
const MIN_SCRATCH: u64 = 16 * 1024 * 1024;
const MAX_SCRATCH: u64 = 512 * 1024 * 1024;
const MAX_USERDATA: u64 = 8 * 1024 * 1024 * 1024;
const O_NOFOLLOW: i32 = 0x20_000;
const O_PATH: i32 = 0x20_0000;

pub struct ScratchDisk {
    file: File,
    size: u64,
    identity: (u64, u64),
}

fn bad(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

impl ScratchDisk {
    pub fn open(path: &Path, stock_identity: (u64, u64)) -> io::Result<Self> {
        Self::open_bounded(path, stock_identity, MAX_SCRATCH)
    }

    pub fn open_userdata(path: &Path, stock_identity: (u64, u64)) -> io::Result<Self> {
        Self::open_bounded(path, stock_identity, MAX_USERDATA)
    }

    fn open_bounded(path: &Path, stock_identity: (u64, u64), max_size: u64) -> io::Result<Self> {
        // O_PATH pins the candidate without opening any driver's data interface.
        // A final symlink or nonregular object is refused before opening writable.
        let handle = OpenOptions::new()
            .read(true).custom_flags(O_PATH | O_NOFOLLOW).open(path)?;
        let meta = handle.metadata()?;
        let size = meta.len();
        if !meta.is_file() || size % SECTOR != 0 || !(MIN_SCRATCH..=max_size).contains(&size) {
            return Err(bad("scratch must be a sector-aligned regular file within its role's capacity"));
        }
        if (meta.dev(), meta.ino()) == stock_identity {
            return Err(bad("scratch and stock disk must be different files"));
        }
        if meta.nlink() != 1 || meta.mode() & 0o777 != 0o600 {
            return Err(bad("scratch must be a dedicated single-link 0600 regular file"));
        }
        let file = OpenOptions::new().read(true).write(true)
            .open(format!("/proc/self/fd/{}", handle.as_raw_fd()))?;
        let reopened = file.metadata()?;
        let identity = (meta.dev(), meta.ino());
        if reopened.len() != size || (reopened.dev(), reopened.ino()) != identity
            || reopened.nlink() != 1 || reopened.mode() & 0o777 != 0o600 {
            return Err(bad("scratch backing changed while opening"));
        }
        Ok(Self { file, size, identity })
    }

    pub fn size(&self) -> u64 { self.size }

    pub fn identity(&self) -> (u64, u64) { self.identity }

    fn check(&self, offset: u64, length: usize) -> io::Result<()> {
        let length = u64::try_from(length).map_err(|_| bad("scratch request length overflow"))?;
        if !offset.checked_add(length).is_some_and(|end| end <= self.size)
            || self.file.metadata()?.len() != self.size {
            return Err(bad("scratch request outside the declared image capacity or image resized"));
        }
        Ok(())
    }

    pub fn read_exact_at(&self, offset: u64, output: &mut [u8]) -> io::Result<()> {
        self.check(offset, output.len())?;
        self.file.read_exact_at(output, offset)
    }

    pub fn write_all_at(&self, offset: u64, bytes: &[u8]) -> io::Result<()> {
        self.check(offset, bytes.len())?;
        self.file.write_all_at(bytes, offset)
    }

    pub fn sync_data(&self) -> io::Result<()> {
        self.check(0, 0)?;
        self.file.sync_data()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs, os::unix::fs::{symlink, PermissionsExt}, path::PathBuf,
        time::{SystemTime, UNIX_EPOCH},
    };

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
            let dir = std::env::temp_dir().join(format!("native-scratch-{}-{nonce}", std::process::id()));
            fs::create_dir(&dir).unwrap();
            Self(dir)
        }
    }
    impl Drop for Fixture { fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); } }
    fn image(path: &Path) -> File {
        let file = OpenOptions::new().mode(0o600).create_new(true).read(true).write(true).open(path).unwrap();
        file.set_len(MIN_SCRATCH).unwrap();
        file
    }
    fn id(file: &File) -> (u64, u64) {
        let meta = file.metadata().unwrap();
        (meta.dev(), meta.ino())
    }

    #[test]
    fn writes_exact_scratch_offset_flushes_and_keeps_stock_unchanged() {
        let tmp = Fixture::new();
        let stock = image(&tmp.0.join("stock.raw"));
        let path = tmp.0.join("metadata.raw");
        let raw = image(&path);
        let scratch = ScratchDisk::open(&path, id(&stock)).unwrap();
        scratch.write_all_at(512, b"meta").unwrap();
        scratch.sync_data().unwrap();
        let mut check = [0; 4];
        scratch.read_exact_at(512, &mut check).unwrap();
        assert_eq!(&check, b"meta");
        raw.read_exact_at(&mut check, 512).unwrap();
        assert_eq!(&check, b"meta");
        stock.read_exact_at(&mut check, 512).unwrap();
        assert_eq!(check, [0; 4]);
        assert!(scratch.write_all_at(MIN_SCRATCH - 2, b"none").is_err());
        assert!(scratch.write_all_at(u64::MAX, b"none").is_err());
        assert_eq!(raw.metadata().unwrap().len(), MIN_SCRATCH);
        raw.set_len(512).unwrap();
        assert!(scratch.write_all_at(512, b"none").is_err());
    }

    #[test]
    fn refuses_same_inode_and_nonregular_target() {
        let tmp = Fixture::new();
        let path = tmp.0.join("stock.raw");
        let stock = image(&path);
        assert!(ScratchDisk::open(&path, id(&stock)).is_err());
        let link = tmp.0.join("alias.raw");
        fs::hard_link(&path, &link).unwrap();
        assert!(ScratchDisk::open(&link, id(&stock)).is_err());
        let symlink_path = tmp.0.join("symlink.raw");
        symlink(&path, &symlink_path).unwrap();
        assert!(ScratchDisk::open(&symlink_path, id(&stock)).is_err());
        assert!(ScratchDisk::open(Path::new("/dev/null"), id(&stock)).is_err());
        let shared = tmp.0.join("shared.raw");
        let _readable = image(&shared);
        fs::set_permissions(&shared, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(ScratchDisk::open(&shared, id(&stock)).is_err());
        assert!(ScratchDisk::open_userdata(&shared, id(&stock)).is_err());
    }

    #[test]
    fn userdata_larger_sparse_capacity_is_explicit_and_bounded() {
        let tmp = Fixture::new();
        let stock = image(&tmp.0.join("stock.raw"));
        let path = tmp.0.join("userdata.raw");
        let backing = image(&path);
        backing.set_len(MAX_USERDATA).unwrap();
        assert!(ScratchDisk::open(&path, id(&stock)).is_err());
        let userdata = ScratchDisk::open_userdata(&path, id(&stock)).unwrap();
        assert_eq!(userdata.identity(), id(&backing));
        assert_eq!(userdata.size(), MAX_USERDATA);
        userdata.write_all_at(MAX_USERDATA - SECTOR, b"userdata").unwrap();
        let mut check = [0; 8];
        userdata.read_exact_at(MAX_USERDATA - SECTOR, &mut check).unwrap();
        assert_eq!(&check, b"userdata");
        backing.set_len(MAX_USERDATA + SECTOR).unwrap();
        assert!(ScratchDisk::open_userdata(&path, id(&stock)).is_err());
    }
}
