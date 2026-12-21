//! Optional host command for installing the project Home app into a local SDK AVD.
//! Does not change Android's Home role or remove any app/data.
use std::{
    env, fs,
    io::{Read, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const PACKAGE: &str = "io.github.maftuuh1922.agenthome";
const ACTION_HOME: &str = "android.settings.HOME_SETTINGS";
const MAX_APK: u64 = 128 * 1024 * 1024;
const MAX_RESPONSE: u64 = 64 * 1024;
const HELP: &str = "Android Agent Home (optional)
  android-agent-home check [SERIAL] --avd NAMA
  android-agent-home install [SERIAL] --avd NAMA --apk PATH --confirm [--open-settings]
  android-agent-home settings [SERIAL] --avd NAMA --confirm

Only a booted local official SDK emulator, Android primary user (0).
This command never assigns Home automatically. Select or revert the Home app in Android Settings.
Install only a trusted APK built from this repository.";
type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Check,
    Install,
    Settings,
}

struct Request {
    action: Action,
    serial: Option<String>,
    avd: String,
    apk: Option<PathBuf>,
    open_settings: bool,
}

fn valid_serial(serial: &str) -> bool {
    serial.strip_prefix("emulator-").is_some_and(|port| {
        !port.starts_with('0')
            && port.bytes().all(|b| b.is_ascii_digit())
            && port.parse::<u16>().is_ok_and(|p| p >= 5554 && p % 2 == 0)
    })
}

fn valid_avd(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

fn request(args: Vec<std::ffi::OsString>) -> Result<Request> {
    let mut args = args.into_iter().peekable();
    let first = args.next().ok_or("Pilih check, install, atau settings.")?;
    let action = match first.to_str() {
        Some("check") => Action::Check,
        Some("install") => Action::Install,
        Some("settings") => Action::Settings,
        _ => return Err("Perintah tidak dikenal. Gunakan --help.".into()),
    };
    let mut serial = None;
    if args
        .peek()
        .is_some_and(|arg| !arg.to_string_lossy().starts_with("--"))
    {
        let value = args
            .next()
            .and_then(|x| x.into_string().ok())
            .ok_or("Serial emulator tidak valid.")?;
        if !valid_serial(&value) {
            return Err("Serial harus emulator Android lokal, misalnya emulator-5554.".into());
        }
        serial = Some(value);
    }
    let mut avd = None;
    let mut apk = None;
    let mut confirmed = false;
    let mut open_settings = false;
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--avd") if avd.is_none() => {
                avd = Some(
                    args.next()
                        .and_then(|x| x.into_string().ok())
                        .ok_or("Nama AVD wajib diisi.")?,
                )
            }
            Some("--apk") if apk.is_none() && action == Action::Install => {
                apk = Some(PathBuf::from(args.next().ok_or("Lokasi APK wajib diisi.")?))
            }
            Some("--confirm") if !confirmed && action != Action::Check => confirmed = true,
            Some("--open-settings") if !open_settings && action == Action::Install => {
                open_settings = true
            }
            _ => return Err("Opsi berulang atau tidak diizinkan. Gunakan --help.".into()),
        }
    }
    let avd = avd.ok_or("Sebutkan AVD yang tepat dengan --avd.")?;
    if !valid_avd(&avd) {
        return Err("Nama AVD tidak valid.".into());
    }
    if action != Action::Check && !confirmed {
        return Err("Tindakan belum disetujui. Gunakan --confirm setelah memeriksa target.".into());
    }
    if action == Action::Install && apk.is_none() {
        return Err("Pilih berkas APK dengan --apk.".into());
    }
    Ok(Request {
        action,
        serial,
        avd,
        apk,
        open_settings,
    })
}

fn is_exe(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

struct Sdk {
    root: PathBuf,
    adb: PathBuf,
}
impl Sdk {
    fn find() -> Result<Self> {
        let roots = ["ANDROID_HOME", "ANDROID_SDK_ROOT"]
            .into_iter()
            .filter_map(env::var_os)
            .map(PathBuf::from)
            .chain(env::var_os("HOME").map(|p| PathBuf::from(p).join("Android/Sdk")));
        roots
            .filter(|p| p.is_absolute())
            .find_map(|root| {
                let adb = root.join("platform-tools/adb");
                is_exe(&adb).then_some(Self { root, adb })
            })
            .ok_or("Pasang Platform-Tools resmi Android SDK dan atur ANDROID_HOME.".into())
    }
    fn adb(&self) -> Command {
        let mut c = Command::new(&self.adb);
        for key in [
            "ADB_SERVER_SOCKET",
            "ANDROID_ADB_SERVER_PORT",
            "ANDROID_ADB_SERVER_ADDRESS",
            "ANDROID_SERIAL",
        ] {
            c.env_remove(key);
        }
        c.args(["-H", "127.0.0.1", "-P", "5037"]);
        c
    }
    fn apkanalyzer(&self) -> Result<PathBuf> {
        let cmdline = self.root.join("cmdline-tools");
        let latest = cmdline.join("latest/bin/apkanalyzer");
        if is_exe(&latest) {
            return Ok(latest);
        }
        let mut versions: Vec<_> = fs::read_dir(&cmdline)
            .into_iter()
            .flatten()
            .filter_map(std::result::Result::ok)
            .filter_map(|e| {
                let name = e.file_name().into_string().ok()?;
                let parts: Option<Vec<u32>> = name.split('.').map(|p| p.parse().ok()).collect();
                let path = e.path().join("bin/apkanalyzer");
                is_exe(&path).then(|| parts.map(|v| (v, path))).flatten()
            })
            .collect();
        versions.sort_unstable_by(|a, b| b.0.cmp(&a.0));
        versions.into_iter().next().map(|(_, p)| p).ok_or(
            "Pasang Android SDK Command-line Tools (apkanalyzer) untuk verifikasi APK.".into(),
        )
    }
}

struct Scratch {
    dir: PathBuf,
    count: u32,
}
impl Scratch {
    fn new() -> Result<Self> {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_nanos();
        let dir =
            env::temp_dir().join(format!("android-agent-home-{}-{stamp}", std::process::id()));
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&dir)
            .map_err(|e| format!("Direktori sementara: {e}"))?;
        Ok(Self { dir, count: 0 })
    }
    fn fresh(path: &Path) -> Result<fs::File> {
        fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(path)
            .map_err(|e| e.to_string())
    }
    fn put_apk(&self, source: &Path) -> Result<PathBuf> {
        let original = fs::canonicalize(source).map_err(|e| format!("APK tidak ditemukan: {e}"))?;
        if original.extension().map_or(true, |s| s != "apk") {
            return Err("Pilih berkas .apk yang tepercaya.".into());
        }
        let mut input =
            fs::File::open(original).map_err(|e| format!("Tidak bisa membaca APK: {e}"))?;
        let meta = input
            .metadata()
            .map_err(|e| format!("Tidak bisa membaca APK: {e}"))?;
        if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_APK {
            return Err("APK harus berkas biasa dengan ukuran 1–128 MiB.".into());
        }
        let staged = self.dir.join("agent-home.apk");
        let mut out = Self::fresh(&staged)?;
        let n = std::io::copy(&mut Read::by_ref(&mut input).take(MAX_APK + 1), &mut out)
            .map_err(|e| format!("Tidak bisa menyiapkan APK: {e}"))?;
        if n == 0 || n > MAX_APK {
            return Err("Ukuran APK berubah saat dibaca.".into());
        }
        Ok(staged)
    }
    fn run(&mut self, cmd: &mut Command, seconds: u64) -> Result<Output> {
        self.count += 1;
        let stdout = self.dir.join(format!("{}.out", self.count));
        let stderr = self.dir.join(format!("{}.err", self.count));
        let mut child = cmd
            .stdin(Stdio::null())
            .stdout(Self::fresh(&stdout)?)
            .stderr(Self::fresh(&stderr)?)
            .spawn()
            .map_err(|e| format!("Tidak dapat menjalankan Android SDK: {e}"))?;
        let until = Instant::now() + Duration::from_secs(seconds);
        let status = loop {
            if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
                break status;
            }
            if Instant::now() >= until {
                let _ = child.kill();
                let _ = child.wait();
                return Err("SDK tidak merespons sebelum batas waktu.".into());
            }
            thread::sleep(Duration::from_millis(45));
        };
        Ok(Output {
            status,
            stdout: read_small(&stdout)?,
            stderr: read_small(&stderr)?,
        })
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn read_small(path: &Path) -> Result<String> {
    let file = fs::File::open(path).map_err(|e| e.to_string())?;
    let mut data = Vec::new();
    file.take(MAX_RESPONSE + 1)
        .read_to_end(&mut data)
        .map_err(|e| e.to_string())?;
    if data.len() as u64 > MAX_RESPONSE {
        return Err("Respons SDK terlalu besar.".into());
    }
    String::from_utf8(data).map_err(|_| "Respons SDK bukan UTF-8.".into())
}

struct Output {
    status: ExitStatus,
    stdout: String,
    stderr: String,
}
impl Output {
    fn good(self, label: &str) -> Result<String> {
        if self.status.success() {
            Ok(self.stdout)
        } else {
            let raw = if self.stderr.trim().is_empty() {
                &self.stdout
            } else {
                &self.stderr
            };
            let line: String = raw
                .lines()
                .last()
                .unwrap_or_default()
                .chars()
                .filter(|c| !c.is_control())
                .take(300)
                .collect();
            Err(if line.trim().is_empty() {
                format!("{label}: {}", self.status)
            } else {
                format!("{label}: {line}")
            })
        }
    }
}

fn find_transport(devices: &str, serial: &str) -> Result<u32> {
    let mut matches = devices
        .lines()
        .map(str::split_ascii_whitespace)
        .filter_map(|mut words| (words.next()? == serial).then_some(words));
    let mut parts = matches
        .next()
        .ok_or("Emulator tidak terlihat di ADB lokal.")?;
    if matches.next().is_some() {
        return Err("Lebih dari satu transport cocok; target tidak aman.".into());
    }
    if parts.next() != Some("device") {
        return Err("Emulator belum online atau belum diotorisasi.".into());
    }
    let ids: Vec<_> = parts
        .filter_map(|v| v.strip_prefix("transport_id:"))
        .collect();
    if ids.len() != 1 {
        return Err("ADB tidak memberi ID transport tunggal.".into());
    }
    ids[0]
        .parse::<u32>()
        .ok()
        .filter(|v| *v > 0)
        .ok_or("ID transport ADB tidak valid.".into())
}

fn emulator_console_name(response: &str) -> Result<&str> {
    let lines: Vec<_> = response
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    match lines.as_slice() {
        [name, "OK"] if valid_avd(name) => Ok(name),
        [name] if *name != "OK" && *name != "KO" && valid_avd(name) => Ok(name),
        _ => Err("Tidak dapat memverifikasi nama AVD dari console resmi emulator.".into()),
    }
}

struct Device<'a> {
    sdk: &'a Sdk,
    id: String,
    serial: String,
}
impl Device<'_> {
    fn command(&self) -> Command {
        let mut c = self.sdk.adb();
        c.args(["-t", &self.id]);
        c
    }
    fn probe(&self, scratch: &mut Scratch, args: &[&str], label: &str) -> Result<String> {
        scratch.run(self.command().args(args), 10)?.good(label)
    }
    fn present(&self, scratch: &mut Scratch) -> Result<bool> {
        let info = scratch.run(
            self.command()
                .args(["shell", "pm", "path", "--user", "0", PACKAGE]),
            10,
        )?;
        Ok(info.status.success()
            && info
                .stdout
                .lines()
                .any(|l| l.trim().starts_with("package:/")))
    }
    fn settings(&self, scratch: &mut Scratch) -> Result<()> {
        if !self.present(scratch)? {
            return Err("Pasang Android Agent Home terlebih dahulu.".into());
        }
        let out = scratch
            .run(
                self.command().args([
                    "shell",
                    "am",
                    "start",
                    "-W",
                    "--user",
                    "0",
                    "-a",
                    ACTION_HOME,
                ]),
                25,
            )?
            .good("Gagal membuka setelan Home Android")?;
        if !out.lines().any(|l| l.trim() == "Status: ok") {
            return Err("Android tidak mengonfirmasi bahwa setelan Home berhasil dibuka.".into());
        }
        Ok(())
    }
}

fn exact_console_name(sdk: &Sdk, scratch: &mut Scratch, serial: &str) -> Result<String> {
    let output = scratch
        .run(sdk.adb().args(["-s", serial, "emu", "avd", "name"]), 6)?
        .good("Console emulator tidak dapat diperiksa")?;
    Ok(emulator_console_name(&output)?.to_owned())
}

fn select_exact(sdk: &Sdk, scratch: &mut Scratch, devices: &str, avd: &str) -> Result<String> {
    let online: Vec<_> = devices
        .lines()
        .map(str::split_ascii_whitespace)
        .filter_map(|mut line| {
            let serial = line.next()?;
            (line.next() == Some("device") && valid_serial(serial)).then_some(serial)
        })
        .collect();
    if online.len() > 16 {
        return Err(
            "Terlalu banyak emulator untuk diperiksa. Sebutkan serial secara eksplisit.".into(),
        );
    }
    let mut result = None;
    for serial in online {
        // Unknown console identity cannot establish unambiguous automatic selection.
        let _ = find_transport(devices, serial)?;
        if exact_console_name(sdk, scratch, serial)? != avd {
            continue;
        }
        if result.is_some() {
            return Err(
                "Lebih dari satu emulator memakai nama AVD itu. Sebutkan serial secara eksplisit."
                    .into(),
            );
        }
        result = Some(serial.to_owned());
    }
    result.ok_or("Tidak ditemukan emulator online dengan nama AVD tersebut.".into())
}

fn verified_device<'a>(
    sdk: &'a Sdk,
    scratch: &mut Scratch,
    req: &Request,
    previous: Option<&Device<'_>>,
) -> Result<Device<'a>> {
    let list = scratch
        .run(sdk.adb().args(["devices", "-l"]), 10)?
        .good("Gagal membaca daftar ADB lokal")?;
    let serial = match previous.map(|d| &d.serial).or(req.serial.as_ref()) {
        Some(explicit) => explicit.clone(),
        None => select_exact(sdk, scratch, &list, &req.avd)?,
    };
    let id = find_transport(&list, &serial)?.to_string();
    if previous.is_some_and(|d| d.id != id) {
        return Err(
            "Transport berubah setelah pemasangan. Buka setelan lewat tindakan terpisah.".into(),
        );
    }
    let device = Device { sdk, id, serial };
    if device
        .probe(scratch, &["get-serialno"], "Gagal memeriksa serial")?
        .trim()
        != device.serial
    {
        return Err("ID transport menunjuk ke perangkat lain.".into());
    }
    let flags = device.probe(
        scratch,
        &["shell", "getprop", "ro.kernel.qemu"],
        "Gagal memeriksa jenis perangkat",
    )?;
    if flags.trim() != "1" {
        let boot = device.probe(
            scratch,
            &["shell", "getprop", "ro.boot.qemu"],
            "Gagal memeriksa jenis perangkat",
        )?;
        if boot.trim() != "1" {
            return Err("Transport bukan perangkat Android SDK virtual.".into());
        }
    }
    if exact_console_name(sdk, scratch, &device.serial)? != req.avd {
        return Err("Nama AVD berbeda dari target yang disetujui.".into());
    }
    if device
        .probe(
            scratch,
            &["shell", "getprop", "sys.boot_completed"],
            "Gagal memeriksa boot",
        )?
        .trim()
        != "1"
    {
        return Err("Tunggu hingga Android selesai boot.".into());
    }
    if device
        .probe(
            scratch,
            &["shell", "am", "get-current-user"],
            "Gagal memeriksa pengguna Android",
        )?
        .trim()
        != "0"
    {
        return Err("Tidak memasang aplikasi ke profil Android selain pengguna utama (0).".into());
    }
    Ok(device)
}

fn execute(req: Request) -> Result<()> {
    let sdk = Sdk::find()?;
    let mut scratch = Scratch::new()?;
    let staged = if let Some(ref source) = req.apk {
        let stage = scratch.put_apk(source)?;
        let analyzer = sdk.apkanalyzer()?;
        let package = scratch
            .run(
                Command::new(analyzer)
                    .args(["manifest", "application-id"])
                    .arg(&stage),
                25,
            )?
            .good("Tidak dapat memverifikasi identitas APK")?;
        if package.trim() != PACKAGE {
            return Err(format!("APK bukan Android Agent Home ({PACKAGE})."));
        }
        Some(stage)
    } else {
        None
    };
    let device = verified_device(&sdk, &mut scratch, &req, None)?;
    match req.action {
        Action::Check => {
            println!("READY\t{}\t{}", device.serial, req.avd);
            Ok(())
        }
        Action::Settings => {
            device.settings(&mut scratch)?;
            println!("SETTINGS\t{PACKAGE}");
            Ok(())
        }
        Action::Install => {
            let stage = staged.ok_or("APK tidak tersedia.")?;
            let out = scratch
                .run(
                    device
                        .command()
                        .args(["install", "-r", "--user", "0"])
                        .arg(stage),
                    100,
                )?
                .good("Pemasangan APK gagal")?;
            if !out.lines().any(|l| l.trim() == "Success") || !device.present(&mut scratch)? {
                return Err("Android belum mengonfirmasi bahwa APK Home sudah terpasang.".into());
            }
            println!("INSTALLED\t{PACKAGE}");
            let _ = std::io::stdout().flush();
            if req.open_settings {
                let device = verified_device(&sdk, &mut scratch, &req, Some(&device))?;
                device.settings(&mut scratch)?;
                println!("SETTINGS\t{PACKAGE}");
            }
            Ok(())
        }
    }
}

fn main() {
    let args: Vec<_> = env::args_os().skip(1).collect();
    if args.is_empty()
        || (args.len() == 1 && matches!(args[0].to_str(), Some("-h" | "--help" | "help")))
    {
        println!("{HELP}");
        return;
    }
    if let Err(err) = request(args).and_then(execute) {
        eprintln!("Android Agent Home: {err}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn serial_only_local_even_console_port() {
        assert!(valid_serial("emulator-5554"));
        for bad in [
            "192.168.1.1:5555",
            "emulator-5555",
            "emulator-05554",
            "usb",
            "emulator-65536",
            "-s",
        ] {
            assert!(!valid_serial(bad));
        }
    }
    #[test]
    fn target_transport_must_be_unique_online_and_numbered() {
        assert_eq!(
            find_transport(
                "List of devices attached\nemulator-5554 device product:emu transport_id:3\n",
                "emulator-5554"
            )
            .unwrap(),
            3
        );
        for bad in [
            "emulator-5554 offline transport_id:3",
            "emulator-5554 device",
            "emulator-5554 device transport_id:3 transport_id:4",
            "emulator-5554 device transport_id:3\nemulator-5554 device transport_id:4",
            "physical device transport_id:3",
        ] {
            assert!(find_transport(bad, "emulator-5554").is_err());
        }
    }
    #[test]
    fn console_name_is_exact() {
        assert_eq!(
            emulator_console_name("Keryx_Latest_API37.2\nOK\r\n").unwrap(),
            "Keryx_Latest_API37.2"
        );
        assert!(emulator_console_name("KO: authentication required\n").is_err());
        assert!(emulator_console_name("OK\nExtra\n").is_err());
        assert!(emulator_console_name("OK\n").is_err());
    }
}
