//! Lightweight UI/CLI launcher. Android itself runs in the official SDK emulator.
use std::{
    env, fs,
    io::Write,
    os::unix::{fs::PermissionsExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
type Result<T> = std::result::Result<T, String>;

const HELP: &str = "Android Agent for Linux • native launcher
  android-agent doctor                          Periksa SDK, KVM, AVD
  android-agent list                            Daftar AVD dari SDK
  android-agent run NAMA [--lite] [--headless] [--cold] [--software]
  android-agent choose                          Pilih AVD dari dialog Zenity
  android-agent devices                         Daftar perangkat ADB
  android-agent install emulator-PORT FILE.apk  Pasang/pembarui APK
  android-agent logs emulator-PORT [FILTER...]  Lihat Logcat
  android-agent help";

fn executable(p: &Path) -> bool {
    fs::metadata(p)
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}
fn on_path(name: &str) -> Option<PathBuf> {
    env::var_os("PATH").and_then(|v| {
        env::split_paths(&v)
            .map(|p| p.join(name))
            .find(|p| executable(p))
    })
}
fn sdk(part: &str, name: &str) -> Option<PathBuf> {
    let root = env::var_os("ANDROID_HOME")
        .filter(|v| !v.is_empty())
        .or_else(|| env::var_os("ANDROID_SDK_ROOT").filter(|v| !v.is_empty()))
        .map(PathBuf::from);
    let home = env::var_os("HOME").map(|h| PathBuf::from(h).join("Android/Sdk"));
    [root, home]
        .into_iter()
        .flatten()
        .map(|p| p.join(part).join(name))
        .find(|p| executable(p))
        .or_else(|| on_path(name))
}
fn exec(cmd: &mut Command) -> Result<()> {
    let _ = std::io::stdout().flush();
    let prog = cmd.get_program().to_string_lossy().into_owned();
    Err(format!("{}: {}", prog, cmd.exec()))
}
fn serial(s: &str) -> bool {
    s.strip_prefix("emulator-")
        .is_some_and(|p| !p.is_empty() && p.bytes().all(|x| x.is_ascii_digit()))
}
fn valid_avd(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('-')
        && s.bytes()
            .all(|x| x.is_ascii_alphanumeric() || b"._-".contains(&x))
}
fn names(emu: &Path) -> Result<Vec<String>> {
    let o = Command::new(emu)
        .arg("-list-avds")
        .stderr(Stdio::inherit())
        .output()
        .map_err(|e| e.to_string())?;
    if !o.status.success() {
        return Err("Gagal membaca daftar AVD.".into());
    }
    Ok(String::from_utf8(o.stdout)
        .map_err(|_| "Nama AVD bukan UTF-8")?
        .lines()
        .filter(|l| !l.is_empty())
        .map(String::from)
        .collect())
}
fn flags(opts: &[String]) -> Result<Vec<&'static str>> {
    let mut args = Vec::new();
    let mut gpu = "auto";
    let mut lite = false;
    for v in opts {
        match v.as_str() {
            "--lite" => lite = true,
            "--cold" => args.push("-no-snapshot-load"),
            "--headless" => args.push("-no-window"),
            "--software" => gpu = "software",
            _ => return Err(format!("Opsi tidak dikenal: {v}")),
        }
    }
    let mut out = vec!["-gpu", gpu];
    out.extend(args);
    if lite {
        out.extend(["-cores", "2", "-memory", "2048"]);
    }
    Ok(out)
}
fn run_avd(emu: &Path, name: &str, opts: &[String]) -> Result<()> {
    if !valid_avd(name) {
        return Err("Nama AVD tidak valid.".into());
    }
    let f = flags(opts)?;
    if !names(emu)?.iter().any(|n| n == name) {
        return Err(format!("AVD '{name}' tidak ditemukan."));
    }
    exec(Command::new(emu).args(["-avd", name]).args(f))
}
fn pick(zen: &Path, column: &str, text: &str, items: &[String]) -> Result<Option<String>> {
    let o = Command::new(zen)
        .args(["--list", "--title=Android Agent for Linux"])
        .arg(format!("--text={text}"))
        .arg(format!("--column={column}"))
        .arg("--")
        .args(items)
        .stderr(Stdio::inherit())
        .output()
        .map_err(|e| e.to_string())?;
    if o.status.code() == Some(1) {
        return Ok(None);
    }
    if !o.status.success() {
        return Err("Dialog Zenity tidak dapat dibuka.".into());
    }
    let s = String::from_utf8(o.stdout)
        .map_err(|_| "Respons Zenity tidak valid")?
        .trim_end()
        .to_owned();
    if s.is_empty() {
        Ok(None)
    } else if items.contains(&s) {
        Ok(Some(s))
    } else {
        Err("Pilihan dialog tidak valid.".into())
    }
}
fn doctor(emu: Option<&Path>, adb: Option<&Path>) -> Result<()> {
    println!("Arsitektur Linux: {}", env::consts::ARCH);
    let mut ok = true;
    if let Some(e) = emu {
        println!("Emulator SDK: {}", e.display());
        if !Command::new(e)
            .arg("-accel-check")
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
        {
            ok = false;
        }
        match names(e) {
            Ok(v) if !v.is_empty() => println!("AVD:\n{}", v.join("\n")),
            _ => {
                println!("AVD tidak ditemukan; buat melalui Device Manager atau avdmanager.");
                ok = false;
            }
        }
    } else {
        println!("Android Emulator belum ditemukan. Atur ANDROID_HOME atau pasang SDK.");
        ok = false;
    }
    if let Some(a) = adb {
        println!("ADB SDK: {}", a.display());
    } else {
        println!("ADB belum ditemukan. Pasang SDK Platform-Tools.");
        ok = false;
    }
    if ok {
        Ok(())
    } else {
        Err("Pemeriksaan belum lulus.".into())
    }
}
fn main_cli(args: &[String]) -> Result<()> {
    let emulator = sdk("emulator", "emulator");
    let adb_bin = sdk("platform-tools", "adb");
    let emu = || {
        emulator
            .as_deref()
            .ok_or("Android Emulator belum ditemukan. Jalankan 'doctor'.")
    };
    let adb = || {
        adb_bin
            .as_deref()
            .ok_or("Pasang Android SDK Platform-Tools.")
    };
    match args.first().map(String::as_str).unwrap_or("help") {
        "help" | "-h" | "--help" => {
            println!("{HELP}");
            Ok(())
        }
        "doctor" if args.len() == 1 => doctor(emulator.as_deref(), adb_bin.as_deref()),
        "list" if args.len() == 1 => exec(Command::new(emu()?).arg("-list-avds")),
        "run" if args.len() >= 2 => run_avd(emu()?, &args[1], &args[2..]),
        "choose" if args.len() == 1 => {
            let z = on_path("zenity").ok_or("Pasang Zenity atau pilih lewat 'list' dan 'run'.")?;
            let result = (|| {
                let e = emu()?;
                let ns = names(e)?;
                if ns.is_empty() {
                    return Err("Belum ada AVD. Buat satu di Device Manager.".to_string());
                }
                if let Some(n) = pick(&z, "AVD", "Pilih Android Virtual Device", &ns)? {
                    if let Some(p) = pick(
                        &z,
                        "Profil",
                        "Pilih profil",
                        &["Standar".into(), "Lite".into()],
                    )? {
                        let opts = if p == "Lite" {
                            vec!["--lite".into()]
                        } else {
                            vec![]
                        };
                        return run_avd(e, &n, &opts);
                    }
                }
                Ok(())
            })();
            if let Err(ref msg) = result {
                let _ = Command::new(&z)
                    .args(["--error", "--title=Android Agent for Linux"])
                    .arg(format!("--text={msg}"))
                    .status();
            }
            result
        }
        "devices" if args.len() == 1 => exec(Command::new(adb()?).args(["devices", "-l"])),
        "install" if args.len() == 3 => {
            if !serial(&args[1]) {
                return Err("Pilih serial emulator-NNNN dari 'devices'.".into());
            }
            let file = Path::new(&args[2]);
            if file.extension().and_then(|s| s.to_str()) != Some("apk")
                || !file.is_file()
                || fs::File::open(file).is_err()
            {
                return Err("Pilih berkas .apk yang bisa dibaca.".into());
            }
            let full = if file.is_absolute() {
                file.to_owned()
            } else {
                env::current_dir().map_err(|e| e.to_string())?.join(file)
            };
            exec(
                Command::new(adb()?)
                    .args(["-s", &args[1], "install", "-r"])
                    .arg(full),
            )
        }
        "logs" if args.len() >= 2 => {
            if !serial(&args[1]) {
                return Err("Pilih serial emulator-NNNN dari 'devices'.".into());
            }
            exec(
                Command::new(adb()?)
                    .args(["-s", &args[1], "logcat"])
                    .args(&args[2..]),
            )
        }
        _ => Err("Argumen salah. Gunakan 'android-agent help'.".into()),
    }
}
fn main() {
    let args = env::args_os()
        .skip(1)
        .map(|v| {
            v.into_string()
                .map_err(|_| "Argumen bukan UTF-8.".to_owned())
        })
        .collect::<Result<Vec<_>>>();
    if let Err(e) = args.and_then(|v| main_cli(&v)) {
        eprintln!("Android Agent: {e}");
        std::process::exit(1);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validates_target() {
        assert!(serial("emulator-5554"));
        for s in [
            "usb-phone",
            "emulator-",
            "emulator-42:abc",
            "127.0.0.1:5555",
        ] {
            assert!(!serial(s));
        }
    }
    #[test]
    fn validates_avd() {
        assert!(valid_avd("Pixel_API-35"));
        for s in ["", "-name", "evil;rm", "a b"] {
            assert!(!valid_avd(s));
        }
    }
    #[test]
    fn profiles() {
        let fs = flags(&["--lite".into(), "--software".into(), "--cold".into()]).unwrap();
        assert_eq!(
            fs,
            [
                "-gpu",
                "software",
                "-no-snapshot-load",
                "-cores",
                "2",
                "-memory",
                "2048"
            ]
        );
        assert!(flags(&["--wipe".into()]).is_err());
    }
}
