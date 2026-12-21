use std::{
    env,
    fs::{File, OpenOptions},
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc::{self, Sender},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub const SDK_GUIDE: &str = "https://developer.android.com/studio/intro/update#sdk-manager";
pub const CLI_GUIDE: &str = "https://developer.android.com/tools/sdkmanager";
pub const ACCEL_GUIDE: &str = "https://developer.android.com/studio/run/emulator-acceleration";

type Result<T> = std::result::Result<T, String>;
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub profile: &'static str,
    pub image: &'static str,
    pub api: String,
    pub package: String,
    pub name: String,
    pub downloads: usize,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Overview {
    pub names: Vec<String>,
    pub sdk: String,
    pub kvm: String,
    pub can_create: bool,
}
#[derive(Debug)]
pub enum Update {
    Overview(Overview),
    Plan(Plan),
    Created(String),
    Status(String),
    Error(String),
    EmulatorStarted(u32),
    EmulatorExited(String),
    StopRequested,
    StopFailed,
    HomeInstalled(String),
}
#[derive(Clone)]
pub struct Paths {
    provision: PathBuf,
    emulator_cli: PathBuf,
}
fn is_executable(path: &Path) -> bool {
    std::fs::metadata(path)
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}
impl Paths {
    fn pair(base: &Path, names: [&str; 2]) -> Option<Self> {
        let provision = base.join(names[0]);
        let emulator_cli = base.join(names[1]);
        (is_executable(&provision) && is_executable(&emulator_cli)).then_some(Self {
            provision,
            emulator_cli,
        })
    }
    pub fn resolve() -> Result<Self> {
        // Resolve relative to the native launcher, never an arbitrary working directory.
        let exe = env::current_exe().map_err(|e| e.to_string())?;
        let roots: Vec<_> = env::var_os("ANDROID_AGENT_RESOURCES_DIR")
            .map(PathBuf::from)
            .into_iter()
            .filter(|p| p.is_absolute())
            .chain(
                exe.parent()
                    .into_iter()
                    .flat_map(|p| p.ancestors().map(Path::to_owned).take(5)),
            )
            .collect();
        let native = ["android-agent-provision", "android-agent"];
        for dir in &roots {
            for candidate in [dir.clone(), dir.join("rust-cli/target/release")] {
                if let Some(paths) = Self::pair(&candidate, native) {
                    return Ok(paths);
                }
            }
        }
        if env::var_os("ANDROID_AGENT_DEV_SCRIPTS").is_some_and(|v| v == "1") {
            for dir in &roots {
                if let Some(paths) = Self::pair(dir, ["setup-avd.sh", "keryx-android"]) {
                    return Ok(paths);
                }
            }
        }
        Err("Backend Rust belum ditemukan. Pasang paket desktop lengkap, atau letakkan android-agent dan android-agent-provision di sebelah aplikasi ini.".into())
    }
    fn home_binary(&self) -> PathBuf {
        self.emulator_cli.with_file_name("android-agent-home")
    }
    pub fn has_home(&self) -> bool {
        is_executable(&self.home_binary())
    }
    fn setup(&self) -> Command {
        Command::new(&self.provision)
    }
    fn cli(&self) -> Command {
        Command::new(&self.emulator_cli)
    }
}
pub fn valid_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}
fn short(s: &str, limit: usize) -> String {
    s.chars()
        .filter(|c| matches!(*c, '\n' | '\t') || !c.is_control())
        .take(limit)
        .collect::<String>()
        .trim()
        .to_owned()
}
fn output(cmd: &mut Command) -> Result<String> {
    let o = cmd
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("Tidak dapat menjalankan backend: {e}"))?;
    if !o.status.success() {
        let err = short(&String::from_utf8_lossy(&o.stderr), 1300);
        return Err(if err.is_empty() {
            format!("Backend gagal ({})", o.status)
        } else {
            err
        });
    }
    Ok(String::from_utf8_lossy(&o.stdout).into_owned())
}
fn field<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines()
        .filter_map(|s| s.split_once('\t'))
        .find_map(|(k, v)| if k == key { Some(v) } else { None })
}
// Preserve exact stable SDK package spelling, including a dotted minor such as 37.2.
fn valid_sdk_api(value: &str) -> bool {
    let mut parts = value.split('.');
    let valid_part = |s: &str| {
        !s.is_empty()
            && s.len() <= 3
            && s.bytes().all(|b| b.is_ascii_digit())
            && (s.len() == 1 || !s.starts_with('0'))
    };
    let major = parts.next().unwrap_or_default();
    valid_part(major)
        && major != "0"
        && parts.next().map_or(true, valid_part)
        && parts.next().is_none()
}
fn parse_plan(text: &str, profile: &'static str, image: &'static str) -> Result<Plan> {
    let get = |key| field(text, key).ok_or("Respons perencana tidak lengkap.");
    let api = get("API")?;
    if !valid_sdk_api(api) {
        return Err("Versi API tidak valid.".into());
    }
    let api = api.to_owned();
    let package = get("PACKAGE")?.to_owned();
    let variant = match image {
        "play" => "google_apis_playstore",
        "aosp" => "default",
        _ => return Err("Varian tidak valid.".into()),
    };
    if package != format!("system-images;android-{api};{variant};x86_64") {
        return Err("Tipe image berbeda dari pilihan.".into());
    }
    let name = get("NAME")?.to_owned();
    if !valid_name(&name) {
        return Err("Nama AVD bawaan tidak valid.".into());
    }
    let downloads = text.lines().filter(|l| l.starts_with("DOWNLOAD\t")).count();
    Ok(Plan {
        profile,
        image,
        api,
        package,
        name,
        downloads,
    })
}
pub fn inspect(paths: Paths, sender: Sender<Update>) {
    thread::spawn(move || {
        let check = output(paths.setup().arg("--check"));
        let (sdk, kvm, can_create) = match check {
            Ok(ref out) => (
                field(out, "SDK")
                    .map(str::to_owned)
                    .unwrap_or_else(|| "Android SDK terdeteksi".into()),
                field(out, "KVM")
                    .map(str::to_owned)
                    .unwrap_or_else(|| "unknown".into()),
                true,
            ),
            Err(ref err) => (err.to_owned(), "unknown".into(), false),
        };
        let names = output(paths.cli().arg("list"))
            .unwrap_or_default()
            .lines()
            .filter(|n| valid_name(n))
            .map(str::to_owned)
            .collect();
        let _ = sender.send(Update::Overview(Overview {
            names,
            sdk,
            kvm,
            can_create,
        }));
    });
}
pub fn plan(paths: Paths, sender: Sender<Update>, profile: &'static str, image: &'static str) {
    thread::spawn(move || {
        let update =
            match output(
                paths
                    .setup()
                    .args(["--plan", "--profile", profile, "--image", image]),
            )
            .and_then(|out| parse_plan(&out, profile, image))
            {
                Ok(p) => Update::Plan(p),
                Err(err) => Update::Error(err),
            };
        let _ = sender.send(update);
    });
}
fn pump<R: Read + Send + 'static>(stream: R, sends: Sender<String>) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        for line in BufReader::new(stream)
            .lines()
            .map_while(std::result::Result::ok)
        {
            for part in line.split('\r') {
                if !part.trim().is_empty() {
                    let _ = sends.send(short(part, 1000));
                }
            }
        }
    })
}
pub fn create(paths: Paths, sender: Sender<Update>, p: Plan, name: String) {
    thread::spawn(move || {
        let res = (|| {
            if !valid_name(&name) {
                return Err("Nama harus dimulai huruf atau angka; gunakan 1–64 huruf, angka, titik, garis atau garis bawah.".into());
            }
            let mut child = paths
                .setup()
                .args([
                    "--create",
                    "--profile",
                    p.profile,
                    "--image",
                    p.image,
                    "--package",
                    &p.package,
                    "--name",
                    &name,
                    "--confirm",
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|e| format!("Gagal memulai pemasangan: {e}"))?;
            let (tx, rx) = mpsc::channel();
            let out = pump(child.stdout.take().expect("piped"), tx.clone());
            let err = pump(child.stderr.take().expect("piped"), tx);
            let mut result = None;
            let mut last = String::new();
            for line in rx {
                if let Some(created) = line
                    .strip_prefix("AVD\t")
                    .or_else(|| line.strip_prefix("AVD"))
                {
                    if created.trim() == name {
                        result = Some(name.clone());
                    }
                } else if line != last {
                    last = line.clone();
                    let _ = sender.send(Update::Status(line));
                }
            }
            let _ = out.join();
            let _ = err.join();
            let status = child.wait().map_err(|e| e.to_string())?;
            if status.success() && result.is_some() {
                Ok(Update::Created(name))
            } else {
                Err(if !last.is_empty() {
                    format!("AVD belum dibuat. {last}")
                } else {
                    "AVD belum dibuat. Periksa SDK dan persetujuan lisensi resmi.".into()
                })
            }
        })();
        let _ = sender.send(res.unwrap_or_else(Update::Error));
    });
}
fn tail(path: &Path) -> String {
    let Ok(mut file) = File::open(path) else {
        return String::new();
    };
    let size = file.metadata().map(|m| m.len()).unwrap_or(0);
    if file
        .seek(SeekFrom::Start(size.saturating_sub(1600)))
        .is_err()
    {
        return String::new();
    }
    let mut bytes = vec![];
    let _ = file.take(1600).read_to_end(&mut bytes);
    let all = String::from_utf8_lossy(&bytes);
    // Bounds the label and keeps the most useful final lines visible.
    let lines: Vec<_> = all.lines().rev().take(5).map(str::trim).collect();
    short(&lines.into_iter().rev().collect::<Vec<_>>().join("\n"), 390)
}
extern "C" {
    fn kill(pid: i32, signal: i32) -> i32;
}
pub fn launch(
    paths: Paths,
    sender: Sender<Update>,
    name: String,
    lite: bool,
    stop: mpsc::Receiver<()>,
) {
    thread::spawn(move || {
        let res = (|| {
            if !valid_name(&name) {
                return Err("Pilih AVD yang valid.".into());
            }
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|e| e.to_string())?
                .as_nanos();
            let path =
                env::temp_dir().join(format!("android-agent-{}-{nonce}.log", std::process::id()));
            let _cleanup = Cleanup(&path);
            let file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&path)
                .map_err(|e| format!("Log peluncuran: {e}"))?;
            let stderr = file.try_clone().map_err(|e| e.to_string())?;
            let mut cmd = paths.cli();
            cmd.args(["run", &name]);
            if lite {
                cmd.arg("--lite");
            }
            let mut child = cmd
                .stdin(Stdio::null())
                .stdout(file)
                .stderr(stderr)
                .spawn()
                .map_err(|e| format!("Gagal membuka emulator: {e}"))?;
            let _ = sender.send(Update::EmulatorStarted(child.id()));
            let mut stopped = false;
            loop {
                if let Some(code) = child.try_wait().map_err(|e| e.to_string())? {
                    if code.success() || stopped {
                        return Ok(Update::EmulatorExited("Emulator telah ditutup.".into()));
                    }
                    return Err(format!(
                        "Emulator tidak bisa dibuka ({code}).\n{}",
                        tail(&path)
                    ));
                }
                match stop.recv_timeout(Duration::from_millis(220)) {
                    Ok(()) if !stopped => {
                        // This is the exact unreaped child we spawned, never an external process.
                        if unsafe { kill(child.id() as i32, 15) } == 0 {
                            stopped = true;
                            let _ = sender.send(Update::StopRequested);
                        } else {
                            let _ = sender.send(Update::StopFailed);
                        }
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        thread::sleep(Duration::from_millis(220))
                    }
                    _ => {}
                }
            }
        })();
        let _ = sender.send(res.unwrap_or_else(Update::EmulatorExited));
    });
}
struct Cleanup<'a>(&'a Path);
impl Drop for Cleanup<'_> {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accepts_exact_stable_minor_and_rejects_api_injection() {
        let text = "API\t37.2\nPACKAGE\tsystem-images;android-37.2;google_apis_playstore;x86_64\nNAME\tAndroid_Latest_API37.2";
        let plan = parse_plan(text, "latest", "play").unwrap();
        assert_eq!(plan.api, "37.2");
        assert!(parse_plan(
            &text.replace("android-37.2", "android-37"),
            "latest",
            "play"
        )
        .is_err());
        for bad in [
            "37.",
            "37.2.0",
            "0",
            "037",
            "37.02",
            "37-preview",
            "../37",
            "x",
        ] {
            assert!(!valid_sdk_api(bad));
        }
        assert!(valid_sdk_api("37.0"));
    }
    #[test]
    fn verifies_aosp_exactly() {
        let base="API\t35\nPACKAGE\tsystem-images;android-35;default;x86_64\nNAME\tKeryx_Latest_API35\nDOWNLOAD\temulator";
        assert_eq!(parse_plan(base, "latest", "aosp").unwrap().downloads, 1);
        assert!(parse_plan(base, "latest", "play").is_err());
    }
    #[test]
    fn prevents_invalid_avd_name() {
        for bad in ["", "a b", "-wipe", "/tmp/x", "a;foo", ".", "é"] {
            assert!(!valid_name(bad));
        }
        assert!(valid_name("Dev_Pixel-35.1"));
    }
}

pub fn install_home(paths: Paths, sender: Sender<Update>, avd: String, apk: PathBuf) {
    thread::spawn(move || {
        let result = output(Command::new(paths.home_binary())
            .args(["install", "--avd", &avd, "--apk"])
            .arg(apk)
            .args(["--confirm", "--open-settings"]));
        let event = match result {
            Ok(out) if out.lines().any(|line| line == "SETTINGS" || line.starts_with("SETTINGS\t")) =>
                Update::HomeInstalled("APK terpasang. Di jendela Android, pilih Android Agent Home sebagai aplikasi layar utama.".into()),
            Ok(_) => Update::HomeInstalled("APK terpasang. Di Android, buka Setelan → Aplikasi → Aplikasi default → Aplikasi layar utama, lalu pilih Android Agent Home.".into()),
            Err(error) => Update::Error(error),
        };
        let _ = sender.send(event);
    });
}
