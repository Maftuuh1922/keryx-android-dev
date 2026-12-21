//! Per-user desktop integration. Never edits Android SDK, AVDs or system files.
use std::env;
use std::fs;
use std::io::{self, Read};
use std::os::unix::fs::{symlink, DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};

const ID: &str = "io.github.Maftuuh1922.AndroidAgentLinux";
const LEGACY_NAMES: [&str; 5] = ["android-agent-desktop", "android-agent", "android-agent-provision", "icon.svg", "launcher.desktop"];
const NAMES: [&str; 6] = ["android-agent-desktop", "android-agent", "android-agent-provision", "icon.svg", "android-agent-home", "launcher.desktop"];
const MANIFEST: &str = "native-install.manifest";

extern "C" { fn geteuid() -> u32; }

fn absent(path: &Path) -> bool {
    matches!(fs::symlink_metadata(path), Err(e) if e.kind() == io::ErrorKind::NotFound)
}

fn regular(path: &Path) -> bool {
    matches!(fs::symlink_metadata(path), Ok(m) if m.is_file())
}

fn owned_link(path: &Path, target: &Path) -> bool {
    fs::read_link(path).is_ok_and(|p| p == target)
}

fn digest(path: &Path) -> io::Result<(u64, u64)> {
    // Detect incidental user edits. This is not a security checksum.
    let mut reader = fs::File::open(path)?;
    let mut data = [0u8; 16384];
    let (mut size, mut hash) = (0u64, 0xcbf29ce484222325u64);
    loop {
        let n = reader.read(&mut data)?;
        if n == 0 { break; }
        size += n as u64;
        for &b in &data[..n] { hash = (hash ^ u64::from(b)).wrapping_mul(0x100000001b3); }
    }
    Ok((size, hash))
}

fn fingerprint(dir: &Path, names: &[&str], version: u8) -> io::Result<String> {
    let mut record = format!("Android Agent for Linux/native-{version}\n");
    for name in names {
        let path = dir.join(name);
        if !regular(&path) { return Err(io::Error::new(io::ErrorKind::InvalidData, "Berkas instalasi telah berubah.")); }
        let (count, hash) = digest(&path)?;
        record.push_str(&format!("{name} {count} {hash:016x}\n"));
    }
    Ok(record)
}

struct Paths { dir: PathBuf, desktop: PathBuf, icon: PathBuf }
impl Paths {
    fn from_base(base: &Path) -> Result<Self, String> {
        let valid = base.to_str().is_some_and(|s| !s.chars().any(|c| c.is_control() || ['"', '$', '\\', '%', '\x60'].contains(&c)));
        if !base.is_absolute() || !valid { return Err("XDG_DATA_HOME harus path absolut biasa.".into()); }
        Ok(Self {
            dir: base.join("android-agent-linux"),
            desktop: base.join("applications").join(format!("{ID}.desktop")),
            icon: base.join("icons/hicolor/scalable/apps").join(format!("{ID}.svg")),
        })
    }
    fn install(&self, source: &Path) -> Result<(), String> {
        if ![&self.dir,&self.desktop,&self.icon].into_iter().all(|p| absent(p)) {
            return Err("Lokasi tujuan telah dipakai. Tidak ada berkas yang ditimpa.".into());
        }
        let rels = [
            "desktop-app/target/release/android-agent-desktop",
            "rust-cli/target/release/android-agent",
            "rust-cli/target/release/android-agent-provision",
            "assets/android-agent-linux.svg",
            "rust-cli/target/release/android-agent-home",
        ];
        for (i, rel) in rels.iter().enumerate() {
            let path = source.join(rel);
            let ok = fs::metadata(path).is_ok_and(|m| m.is_file() && (i == 3 || m.permissions().mode() & 0o111 != 0));
            if !ok { return Err(format!("Siapkan artefak ini lebih dulu: {rel}")); }
        }
        fs::create_dir_all(self.desktop.parent().unwrap()).map_err(|e| e.to_string())?;
        fs::create_dir_all(self.icon.parent().unwrap()).map_err(|e| e.to_string())?;
        fs::DirBuilder::new().mode(0o700).create(&self.dir).map_err(|e| e.to_string())?;
        let mut links = Vec::new();
        let installed = (|| -> io::Result<()> {
            for (i, rel) in rels.iter().enumerate() {
                let target = self.dir.join(NAMES[i]);
                fs::copy(source.join(rel), &target)?;
                fs::set_permissions(target, fs::Permissions::from_mode(if i == 3 { 0o644 } else { 0o755 }))?;
            }
            let exec = self.dir.join(NAMES[0]);
            let text = format!("[Desktop Entry]\nType=Application\nName=Android Agent for Linux\nComment=Kelola perangkat Android virtual\nExec=\"{}\"\nIcon={ID}\nTerminal=false\nCategories=Development;\nStartupNotify=false\n", exec.display());
            fs::write(self.dir.join(NAMES[5]), text)?;
            fs::write(self.dir.join(MANIFEST), fingerprint(&self.dir, &NAMES, 2)?)?;
            for (target, entry) in [(NAMES[3], &self.icon),(NAMES[5], &self.desktop)] {
                symlink(self.dir.join(target), entry)?;
                links.push((target, entry));
            }
            Ok(())
        })();
        if let Err(error) = installed {
            for (name, entry) in links {
                if owned_link(entry, &self.dir.join(name)) { let _ = fs::remove_file(entry); }
            }
            for name in NAMES.into_iter().chain([MANIFEST]) { let _ = fs::remove_file(self.dir.join(name)); }
            let _ = fs::remove_dir(&self.dir);
            return Err(error.to_string());
        }
        Ok(())
    }

    fn uninstall(&self) -> Result<(), String> {
        let manifest = self.dir.join(MANIFEST);
        if !fs::symlink_metadata(&self.dir).is_ok_and(|m| m.is_dir()) || !regular(&manifest)
            || !owned_link(&self.desktop, &self.dir.join(NAMES[5])) || !owned_link(&self.icon, &self.dir.join(NAMES[3])) {
            return Err("Instalasi Rust tidak dikenali. Tidak ada berkas yang dihapus.".into());
        }
        let expected = fs::read_to_string(&manifest).map_err(|e| e.to_string())?;
        let (names, version) = if expected.starts_with("Android Agent for Linux/native-1\n") {
            (&LEGACY_NAMES[..], 1)
        } else {
            (&NAMES[..], 2)
        };
        let current = fingerprint(&self.dir, names, version).map_err(|e| e.to_string())?;
        if expected != current {
            return Err("Berkas instalasi telah diubah. Tidak ada berkas yang dihapus.".into());
        }
        for path in [&self.desktop,&self.icon] { fs::remove_file(path).map_err(|e| e.to_string())?; }
        for name in names.iter().copied().chain([MANIFEST]) { fs::remove_file(self.dir.join(name)).map_err(|e| e.to_string())?; }
        // Preserve files not created by the installer.
        let _ = fs::remove_dir(&self.dir);
        Ok(())
    }
}

fn main() {
    let mut args = env::args_os().skip(1);
    let op = args.next();
    let root = args.next();
    let result = (|| -> Result<(),String> {
        if op.as_deref().and_then(|a| a.to_str()) == Some("--help") {
            println!("android-agent-install install [direktori-repo] | uninstall");
            return Ok(());
        }
        if unsafe { geteuid() } == 0 { return Err("Jalankan tanpa sudo.".into()); }
        if args.next().is_some() { return Err("Gunakan --help.".into()); }
        let base = env::var_os("XDG_DATA_HOME").filter(|p| !p.is_empty()).map(PathBuf::from)
            .or_else(|| env::var_os("HOME").map(|p| PathBuf::from(p).join(".local/share")))
            .ok_or("XDG_DATA_HOME atau HOME belum diatur.")?;
        let paths = Paths::from_base(&base)?;
        match op.as_deref().and_then(|p| p.to_str()) {
            Some("install") => {
                let root = match root { Some(p) => PathBuf::from(p), None => env::current_dir().map_err(|e| e.to_string())? };
                paths.install(&root)?;
                println!("Terpasang. Buka Android Agent for Linux dari menu aplikasi.");
            },
            Some("uninstall") if root.is_none() => {
                paths.uninstall()?;
                println!("Aplikasi dicopot; SDK dan semua AVD tetap tersimpan.");
            },
            _ => return Err("Gunakan --help.".into()),
        }
        Ok(())
    })();
    if let Err(e) = result {
        eprintln!("Android Agent: {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quotes_ambiguous_paths_are_rejected() {
        assert!(Paths::from_base(Path::new("/tmp/home with spaces")).is_ok());
        assert!(Paths::from_base(Path::new("/tmp/%f")).is_err());
        assert!(Paths::from_base(Path::new("relative")).is_err());
    }

    #[test]
    fn uninstall_recognizes_both_manifest_versions() {
        use std::time::{SystemTime, UNIX_EPOCH};
        let id = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let base = env::temp_dir().join(format!("android-agent-manifest-{}-{id}", std::process::id()));
        fs::create_dir(&base).unwrap();
        let paths = Paths::from_base(&base).unwrap();
        fs::create_dir_all(paths.desktop.parent().unwrap()).unwrap();
        fs::create_dir_all(paths.icon.parent().unwrap()).unwrap();
        for (version, names) in [(1, &LEGACY_NAMES[..]), (2, &NAMES[..])] {
            fs::create_dir(&paths.dir).unwrap();
            for name in names {
                fs::write(paths.dir.join(name), name).unwrap();
            }
            fs::write(paths.dir.join(MANIFEST), fingerprint(&paths.dir, names, version).unwrap()).unwrap();
            symlink(paths.dir.join("launcher.desktop"), &paths.desktop).unwrap();
            symlink(paths.dir.join("icon.svg"), &paths.icon).unwrap();
            paths.uninstall().unwrap();
            assert!(!paths.dir.exists());
            assert!(absent(&paths.desktop) && absent(&paths.icon));
        }
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn digest_changes_after_edit() {
        let dir = env::temp_dir().join(format!("android-agent-install-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let data = dir.join("desktop");
        fs::write(&data,b"before").unwrap();
        let previous = digest(&data).unwrap();
        fs::write(&data,b"after!").unwrap();
        assert_ne!(previous,digest(&data).unwrap());
        fs::remove_file(data).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
