//! Rust provisioning for the user's official Android SDK; no bundled SDK or licences.
use std::collections::BTreeSet;
use std::env;
use std::ffi::{CString, OsString};
use std::fmt::{self, Display};
use std::fs;
use std::io::{self, Write};
use std::os::raw::{c_char, c_int, c_uint};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::FileTypeExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Output, Stdio};

const DOCS: &str = "https://developer.android.com/tools/sdkmanager";
const LICENCE_HELP: &str = "Jika SDK meminta persetujuan lisensi, jalankan android-agent-provision di terminal dan baca lisensi dari SDK, atau gunakan Android Studio > SDK Manager: https://developer.android.com/tools/sdkmanager";
const USAGE: &str = "\
Penggunaan:
  android-agent-provision
  android-agent-provision --check
  android-agent-provision --plan --profile lite|latest --image play|aosp
  android-agent-provision --create --profile lite|latest --image play|aosp \\
    --package ID --name NAMA --confirm
Perlu Linux x86-64, Android SDK Command-line Tools resmi, dan JDK yang sesuai.";

type AppResult<T> = Result<T, String>;

extern "C" {
    fn geteuid() -> c_uint;
    fn access(path: *const c_char, mode: c_int) -> c_int;
}

const X_OK: c_int = 1;
const W_OK: c_int = 2;
const R_OK: c_int = 4;

fn check_access(path: &Path, mode: c_int) -> bool {
    let Ok(path) = CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // Safety: path is NUL-terminated and lives for the duration of the POSIX call.
    unsafe { access(path.as_ptr(), mode) == 0 }
}

fn executable(path: &Path) -> bool {
    path.is_file() && check_access(path, X_OK)
}

fn nonempty_env(key: &str) -> Option<OsString> {
    env::var_os(key).filter(|value| !value.is_empty())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Profile {
    Lite,
    Latest,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Image {
    Play,
    Aosp,
}

impl Image {
    fn tag(self) -> &'static str {
        match self {
            Self::Play => "google_apis_playstore",
            Self::Aosp => "default",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Play => "play",
            Self::Aosp => "aosp",
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Action {
    Help,
    Check,
    Interactive,
    Plan(Profile, Image),
    Create {
        profile: Profile,
        image: Image,
        package: String,
        name: String,
    },
}

fn parse_args(args: &[String]) -> AppResult<Action> {
    match args.first().map(String::as_str) {
        None => return Ok(Action::Interactive),
        Some("--help" | "-h") if args.len() == 1 => return Ok(Action::Help),
        Some("--check") if args.len() == 1 => return Ok(Action::Check),
        Some("--plan" | "--create") => {}
        _ => return Err("Opsi tidak dikenal. Gunakan --help.".into()),
    }

    let creating = args[0] == "--create";
    let mut profile = None;
    let mut image = None;
    let mut package = None;
    let mut name = None;
    let mut confirmed = false;
    let mut rest = args[1..].iter();
    while let Some(flag) = rest.next() {
        if flag == "--confirm" {
            if !creating || confirmed {
                return Err("Konfirmasi tidak valid.".into());
            }
            confirmed = true;
            continue;
        }
        let slot = match flag.as_str() {
            "--profile" => &mut profile,
            "--image" => &mut image,
            "--package" if creating => &mut package,
            "--name" if creating => &mut name,
            _ => return Err("Opsi tidak dikenal. Gunakan --help.".into()),
        };
        let value = rest
            .next()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| format!("Pilih satu {flag}."))?;
        if slot.replace(value.as_str()).is_some() {
            return Err(format!("Pilih satu {flag}."));
        }
    }

    let profile = match profile {
        Some("lite") => Profile::Lite,
        Some("latest") => Profile::Latest,
        _ => return Err("Gunakan --profile lite atau latest.".into()),
    };
    let image = match image {
        Some("play") => Image::Play,
        Some("aosp") => Image::Aosp,
        _ => return Err("Gunakan --image play atau aosp.".into()),
    };
    if !creating {
        return Ok(Action::Plan(profile, image));
    }
    if !confirmed {
        return Err("Pembuatan AVD memerlukan konfirmasi eksplisit (--confirm).".into());
    }
    let name = name.unwrap_or_default();
    validate_name(name)?;
    let package = package.unwrap_or_default();
    if package_api(package, ';', Image::Play).is_none()
        && package_api(package, ';', Image::Aosp).is_none()
    {
        return Err("Gunakan ID --package persis dari hasil --plan.".into());
    }
    Ok(Action::Create {
        profile,
        image,
        package: package.to_owned(),
        name: name.to_owned(),
    })
}

fn validate_name(name: &str) -> AppResult<()> {
    let chars = name.as_bytes();
    if chars.len() <= 64
        && chars.first().is_some_and(u8::is_ascii_alphanumeric)
        && chars
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        Ok(())
    } else {
        Err("Nama tidak valid. Gunakan 1–64 huruf ASCII, angka, titik, garis bawah atau strip; mulai dengan huruf/angka.".into())
    }
}

/// The SDK may spell the base level as either a major only or `major.0`.
/// Keep that distinction for the exact package ID, but order it after the
/// major-only form and before any positive minor release.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct ApiLevel {
    major: u16,
    minor: Option<u16>,
}

impl ApiLevel {
    fn parse(spelling: &str) -> Option<Self> {
        fn component(digits: &str) -> Option<u16> {
            if digits.is_empty()
                || digits.len() > 3
                || (digits.len() > 1 && digits.starts_with('0'))
                || !digits.bytes().all(|byte| byte.is_ascii_digit())
            {
                return None;
            }
            digits.parse().ok()
        }
        let (major, minor) = spelling
            .split_once('.')
            .map_or((spelling, None), |(major, minor)| (major, Some(minor)));
        let major = component(major)?;
        if major == 0 {
            return None;
        }
        let minor = match minor {
            Some(value) => Some(component(value)?),
            None => None,
        };
        Some(Self { major, minor })
    }
}

impl Display for ApiLevel {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.minor {
            Some(minor) => write!(formatter, "{}.{minor}", self.major),
            None => write!(formatter, "{}", self.major),
        }
    }
}

fn package_api(id: &str, delimiter: char, image: Image) -> Option<ApiLevel> {
    let mut fields = id.split(delimiter);
    if fields.next()? != "system-images" {
        return None;
    }
    let api = ApiLevel::parse(fields.next()?.strip_prefix("android-")?)?;
    if fields.next()? != image.tag()
        || fields.next()? != "x86_64"
        || fields.next().is_some()
    {
        return None;
    }
    Some(api)
}

fn catalogue_apis(catalogue: &str, image: Image) -> BTreeSet<ApiLevel> {
    let mut available = false;
    let mut apis = BTreeSet::new();
    for line in catalogue.lines() {
        let line = line.trim_start();
        let lower = line.to_ascii_lowercase();
        if lower.starts_with("available packages:") {
            available = true;
            continue;
        }
        if lower.starts_with("installed packages:") || lower.starts_with("available updates:") {
            available = false;
            continue;
        }
        if !available {
            continue;
        }

        // cmdline-tools through v23 emit pipe-delimited columns and legacy ids;
        // the newer Android CLI wrapper uses slash ids and whitespace columns.
        let api = if let Some((field, _)) = line.split_once('|') {
            package_api(field.trim_end(), ';', image)
        } else if let Some((field, _)) = line.split_once(char::is_whitespace) {
            package_api(field, '/', image)
        } else {
            None
        };
        if let Some(api) = api.filter(|api| api.major >= 28) {
            apis.insert(api);
        }
    }
    apis
}

fn select_api(catalogue: &str, profile: Profile, image: Image) -> AppResult<ApiLevel> {
    let apis = catalogue_apis(catalogue, image);
    let selected = match profile {
        Profile::Lite => apis.iter().find(|api| api.major == 30).or_else(|| apis.first()),
        Profile::Latest => apis.last(),
    };
    selected.copied().ok_or_else(|| {
        format!(
            "Tidak ada image {} x86_64 yang cocok di katalog stabil SDK (minimal API 28).",
            image.label()
        )
    })
}

struct Sdk {
    home: PathBuf,
    root: PathBuf,
    tools: PathBuf,
}

impl Sdk {
    fn discover() -> AppResult<Self> {
        let home = nonempty_env("HOME").map(PathBuf::from).unwrap_or_default();
        let root = nonempty_env("ANDROID_HOME")
            .or_else(|| nonempty_env("ANDROID_SDK_ROOT"))
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join("Android/Sdk"));
        if !root.is_absolute() || !safe_tsv_path(&root) {
            return Err("ANDROID_HOME harus berupa path absolut tanpa karakter kontrol.".into());
        }
        if !root.is_dir() {
            return Err(format!(
                "Direktori SDK belum ada. Pasang Android SDK Command-line Tools resmi atau atur ANDROID_HOME: {DOCS}"
            ));
        }
        let cli = root.join("cmdline-tools");
        let mut candidates = vec![cli.join("latest/bin")];
        let mut alternatives: Vec<_> = fs::read_dir(cli)
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .map(|entry| entry.path().join("bin"))
            .collect();
        alternatives.sort();
        candidates.extend(alternatives);
        let tools = candidates
            .into_iter()
            .find(|dir| {
                safe_tsv_path(dir)
                    && executable(&dir.join("sdkmanager"))
                    && executable(&dir.join("avdmanager"))
            })
            .ok_or_else(|| format!(
                "sdkmanager dan avdmanager tidak ditemukan. Pasang Android SDK Command-line Tools resmi: {DOCS}"
            ))?;
        Ok(Self { home, root, tools })
    }

    fn command(&self, tool: &str) -> Command {
        let mut command = Command::new(self.tools.join(tool));
        command
            .env("ANDROID_HOME", &self.root)
            .env("ANDROID_SDK_ROOT", &self.root)
            .env("LC_ALL", "C")
            .env_remove("REPO_OS_OVERRIDE");
        command
    }

    fn sdkmanager(&self) -> Command {
        let mut command = self.command("sdkmanager");
        let mut root = OsString::from("--sdk_root=");
        root.push(&self.root);
        command.arg(root);
        command
    }

    fn catalogue(&self) -> AppResult<String> {
        let mut command = self.sdkmanager();
        command
            .args(["--list", "--channel=0"])
            .env("NO_COLOR", "1")
            .env("TERM", "dumb");
        capture(
            &mut command,
            &format!("Gagal membaca katalog SDK. Pastikan Java dan koneksi ke Google tersedia; Command-line Tools baru bisa memerlukan unduhan Android CLI. Lihat {DOCS}"),
        )
    }

    fn avds(&self) -> AppResult<String> {
        capture(
            self.command("avdmanager").args(["list", "avd", "-c"]),
            "Gagal memeriksa daftar AVD; tidak akan menimpa perangkat.",
        )
    }

    fn ensure_unused(&self, name: &str) -> AppResult<()> {
        if has_avd(&self.avds()?, name) {
            return Err(format!("AVD '{name}' sudah ada. Pilih nama lain."));
        }
        let default = self.home.join(".android");
        let dirs = [
            nonempty_env("ANDROID_AVD_HOME").map(PathBuf::from),
            Some(
                nonempty_env("ANDROID_USER_HOME")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| default.clone())
                    .join("avd"),
            ),
            Some(
                nonempty_env("ANDROID_EMULATOR_HOME")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| default.clone())
                    .join("avd"),
            ),
            Some(default.join("avd")),
        ];
        for dir in dirs.into_iter().flatten() {
            for ext in ["ini", "avd"] {
                // Do not follow symlinks; even dangling entries block creation.
                let entry = dir.join(format!("{name}.{ext}"));
                match fs::symlink_metadata(&entry) {
                    Ok(_) => {
                        return Err(format!("Berkas AVD '{name}' sudah ada. Pilih nama lain."));
                    }
                    Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                    Err(_) => return Err("Lokasi AVD tidak dapat diperiksa dengan aman.".into()),
                }
            }
        }
        Ok(())
    }

    fn install(&self, plan: &Plan, machine: bool) -> AppResult<()> {
        if plan.downloads.is_empty() {
            return Ok(());
        }
        if machine
            && !fs::metadata(self.root.join("licenses/android-sdk-license"))
                .is_ok_and(|m| m.is_file() && m.len() != 0)
        {
            return Err(format!(
                "Persetujuan lisensi Android SDK belum ditemukan; tidak mengunduh paket. {LICENCE_HELP}"
            ));
        }

        let mut command = self.sdkmanager();
        command.arg("--install").args(&plan.downloads);
        let error_message =
            format!("SDK tidak berhasil memasang paket. Tidak membuat AVD. {LICENCE_HELP}");
        if machine {
            // Never feed the SDK confirmation text; stdin is closed for GUI use.
            command.stdin(Stdio::null());
            run_tool(&mut command, true, None, &error_message)?;
        } else {
            run_tool(&mut command, false, None, &error_message)?;
        }

        if !plan.image_present() || !self.runtime_present() {
            return Err(format!(
                "Paket belum lengkap (misalnya lisensi belum disetujui atau unduhan gagal); AVD tidak dibuat. {LICENCE_HELP}"
            ));
        }
        Ok(())
    }

    fn runtime_present(&self) -> bool {
        executable(&self.root.join("emulator/emulator"))
            && executable(&self.root.join("platform-tools/adb"))
    }

    fn create(&self, name: &str, package: &str) -> AppResult<()> {
        self.ensure_unused(name)?;
        let mut command = self.command("avdmanager");
        command.args(["create", "avd", "--name", name, "--package", package]);
        // Answer only avdmanager's optional hardware-profile prompt. Never --force.
        run_tool(&mut command, true, Some(b"no\n"), "AVD gagal dibuat.")?;
        if !has_avd(&self.avds()?, name) {
            return Err(
                "AVD tidak muncul setelah proses pembuatan; lihat keluaran avdmanager.".into(),
            );
        }
        Ok(())
    }
}

fn has_avd(list: &str, name: &str) -> bool {
    list.lines().any(|line| line == name)
}

fn safe_tsv_path(path: &Path) -> bool {
    path.to_str()
        .is_some_and(|value| !value.chars().any(char::is_control))
}

fn capture(command: &mut Command, message: &str) -> AppResult<String> {
    let Output {
        status,
        stdout,
        stderr,
    } = command
        .stdin(Stdio::null())
        .output()
        .map_err(|err| format!("{message} ({err})"))?;
    if !stderr.is_empty() {
        let _ = io::stderr().write_all(&stderr);
    }
    if status.success() {
        Ok(String::from_utf8_lossy(&stdout).into_owned())
    } else {
        Err(message.to_owned())
    }
}

fn run_tool(
    command: &mut Command,
    redirect_out: bool,
    answer: Option<&[u8]>,
    message: &str,
) -> AppResult<()> {
    if redirect_out {
        command.stdout(Stdio::piped());
    }
    if answer.is_some() {
        command.stdin(Stdio::piped());
    }
    let mut child = command
        .spawn()
        .map_err(|err| format!("{message} ({err})"))?;
    if let Some((mut stdin, data)) = child.stdin.take().zip(answer) {
        // If the child doesn't ask a question it may close stdin before our write.
        let _ = stdin.write_all(data);
    }
    if let Some(mut stdout) = child.stdout.take() {
        let _ = io::copy(&mut stdout, &mut io::stderr());
    }
    if child
        .wait()
        .map_err(|err| format!("{message} ({err})"))?
        .success()
    {
        Ok(())
    } else {
        Err(message.to_owned())
    }
}

struct Plan {
    api: ApiLevel,
    package: String,
    image_dir: PathBuf,
    default_name: String,
    downloads: Vec<String>,
}

impl Plan {
    fn discover(sdk: &Sdk, profile: Profile, image: Image) -> AppResult<Self> {
        let api = select_api(&sdk.catalogue()?, profile, image)?;
        let tag = image.tag();
        let mode = match profile {
            Profile::Lite => "Lite",
            Profile::Latest => "Latest",
        };
        let suffix = if image == Image::Aosp { "_AOSP" } else { "" };
        let mut plan = Self {
            api,
            package: format!("system-images;android-{api};{tag};x86_64"),
            image_dir: sdk
                .root
                .join(format!("system-images/android-{api}/{tag}/x86_64")),
            default_name: format!("Keryx_{mode}_API{api}{suffix}"),
            downloads: Vec::new(),
        };
        if !executable(&sdk.root.join("emulator/emulator")) {
            plan.downloads.push("emulator".into());
        }
        if !executable(&sdk.root.join("platform-tools/adb")) {
            plan.downloads.push("platform-tools".into());
        }
        if !plan.image_present() {
            plan.downloads.push(plan.package.clone());
        }
        Ok(plan)
    }

    fn image_present(&self) -> bool {
        self.image_dir.join("source.properties").is_file()
            && self.image_dir.join("system.img").is_file()
    }

    fn print(&self) {
        println!(
            "API\t{}\nPACKAGE\t{}\nNAME\t{}",
            self.api, self.package, self.default_name
        );
        for package in &self.downloads {
            println!("DOWNLOAD\t{package}");
        }
    }
}

fn kvm() -> &'static str {
    let path = Path::new("/dev/kvm");
    if !fs::metadata(path).is_ok_and(|m| m.file_type().is_char_device()) {
        "missing"
    } else if !check_access(path, R_OK | W_OK) {
        "denied"
    } else {
        "ready"
    }
}

fn prompt(msg: &str) -> AppResult<Option<String>> {
    print!("{msg}");
    io::stdout().flush().map_err(|err| err.to_string())?;
    let mut line = String::new();
    let n = io::stdin()
        .read_line(&mut line)
        .map_err(|err| err.to_string())?;
    Ok((n != 0).then(|| line.trim().to_owned()))
}

fn cancel() {
    println!("Dibatalkan. Tidak memasang paket atau membuat AVD.");
}

fn interactive(sdk: &Sdk) -> AppResult<()> {
    println!(
        "Android Agent for Linux · Setup AVD\n  1) Lite                 Android yang lebih lama, mengutamakan API 30\n  2) Terbaru              API stabil tertinggi untuk image pilihan\n  0) Batal"
    );
    let profile = match prompt("Pilih [1/2/0]: ")?.as_deref() {
        Some("1") => Profile::Lite,
        Some("2") => Profile::Latest,
        None | Some("0" | "") => return Ok(cancel()),
        _ => return Err("Pilihan tidak dikenal. Pilih 1, 2, atau 0.".into()),
    };
    let image = match prompt("Image [1: Google Play, 2: AOSP, 0: Batal; default 1]: ")?.as_deref() {
        Some("1" | "") => Image::Play,
        Some("2") => Image::Aosp,
        None | Some("0") => return Ok(cancel()),
        _ => return Err("Pilihan tidak dikenal. Pilih 1, 2, atau 0.".into()),
    };
    println!("Membaca katalog SDK jalur stabil Google ...");
    let plan = Plan::discover(sdk, profile, image)?;
    println!(
        "API terpilih : {}\nImage SDK    : {}",
        plan.api, plan.package
    );
    let Some(name) = prompt(&format!("Nama perangkat virtual [{}]: ", plan.default_name))? else {
        return Ok(cancel());
    };
    let name = if name.is_empty() {
        &plan.default_name
    } else {
        &name
    };
    validate_name(name)?;
    sdk.ensure_unused(name)?;
    if plan.downloads.is_empty() {
        println!("Paket yang diperlukan sudah ada.");
    } else {
        println!("Paket yang akan dipasang:");
        for package in &plan.downloads {
            println!("  {package}");
        }
    }
    let approve = prompt(&format!("Buat AVD {name}? [y/ya/tidak]: "))?
        .unwrap_or_default()
        .to_ascii_lowercase();
    if !matches!(approve.as_str(), "y" | "ya") {
        return Ok(cancel());
    }
    sdk.install(&plan, false)?;
    sdk.create(name, &plan.package)?;
    let lite = if profile == Profile::Lite {
        " --lite"
    } else {
        ""
    };
    println!("\nAVD siap. Jalankan:\n  android-agent run {name}{lite}");
    Ok(())
}

fn run() -> AppResult<()> {
    let args = env::args_os()
        .skip(1)
        .map(|arg| {
            arg.into_string()
                .map_err(|_| "Opsi harus berupa teks UTF-8.".to_owned())
        })
        .collect::<AppResult<Vec<_>>>()?;
    let action = parse_args(&args)?;
    if action == Action::Help {
        println!("{USAGE}");
        return Ok(());
    }
    if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        return Err("Setup ini hanya mendukung host Linux x86-64.".into());
    }
    // Safety: geteuid takes no arguments and has no preconditions.
    if unsafe { geteuid() } == 0 {
        return Err("Jalankan sebagai pengguna biasa, tanpa sudo.".into());
    }
    if action == Action::Check {
        println!("KVM\t{}", kvm());
    }
    let sdk = Sdk::discover()?;
    match action {
        Action::Help => unreachable!(),
        Action::Check => println!(
            "SDK\t{}\nTOOLS\t{}",
            sdk.root.display(),
            sdk.tools.display()
        ),
        Action::Interactive => interactive(&sdk)?,
        Action::Plan(profile, image) => Plan::discover(&sdk, profile, image)?.print(),
        Action::Create {
            profile,
            image,
            package,
            name,
        } => {
            let plan = Plan::discover(&sdk, profile, image)?;
            if plan.package != package {
                return Err(
                    "Katalog SDK berubah sejak konfirmasi. Periksa dan konfirmasi rencana terbaru."
                        .into(),
                );
            }
            sdk.ensure_unused(&name)?;
            sdk.install(&plan, true)?;
            sdk.create(&name, &package)?;
            println!("AVD\t{name}");
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Android Agent Setup: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    const LIST: &str = "\
Installed packages:
  system-images;android-999;google_apis_playstore;x86_64 | 1 | Preview
Available packages:
  system-images;android-28;google_apis_playstore;x86_64 | 1 | Google Play
  system-images;android-30;google_apis_playstore;x86_64 | 1 | Google Play
  system-images/android-36/google_apis_playstore/x86_64  1  Google Play
  system-images/android-35/default/x86_64  1  AOSP
  system-images/android-900/google_apis_playstore/arm64-v8a  1  ARM
  system-images/android-Codename/google_apis_playstore/x86_64  1  Preview
  system-images/android-901-ext1/google_apis_playstore/x86_64  1  Extension
Available Updates:
  system-images;android-998;google_apis_playstore;x86_64 | 1 | Preview";

    #[test]
    fn catalogue_only_reads_numeric_stable_rows_with_matching_tag_and_abi() {
        assert_eq!(
            catalogue_apis(LIST, Image::Play)
                .into_iter()
                .map(|api| api.to_string())
                .collect::<Vec<_>>(),
            ["28", "30", "36"]
        );
        assert_eq!(
            catalogue_apis(LIST, Image::Aosp)
                .into_iter()
                .map(|api| api.to_string())
                .collect::<Vec<_>>(),
            ["35"]
        );
    }

    #[test]
    fn lite_prefers_30_and_falls_back_to_lowest() {
        assert_eq!(select_api(LIST, Profile::Lite, Image::Play).unwrap().to_string(), "30");
        let without_30 = LIST.replace("android-30;", "android-27;");
        assert_eq!(select_api(&without_30, Profile::Lite, Image::Play).unwrap().to_string(), "28");
        assert_eq!(select_api(LIST, Profile::Latest, Image::Play).unwrap().to_string(), "36");
        assert!(select_api("no rows", Profile::Latest, Image::Play).is_err());
    }

    #[test]
    fn parses_and_ranks_stable_minor_releases_numerically() {
        let catalogue = "\
Available Packages:
 system-images;android-37;default;x86_64 | 1 | AOSP
 system-images;android-37.0;default;x86_64 | 1 | AOSP
 system-images/android-37.2/default/x86_64  1  AOSP
 system-images/android-37.10/default/x86_64  1  AOSP
 system-images/android-38.1-preview/default/x86_64  1  Preview
 system-images/android-38.0-ext2/default/x86_64  1  Ext";
        let got: Vec<_> = catalogue_apis(catalogue, Image::Aosp)
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(got, ["37", "37.0", "37.2", "37.10"]);
        assert_eq!(
            select_api(catalogue, Profile::Latest, Image::Aosp).unwrap().to_string(),
            "37.10",
        );
        for bad in ["0.1", "037.2", "37.02", "37.", "37.2.0", "37.2-beta", ".2", "38.0-ext2"] {
            assert_eq!(ApiLevel::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn strict_create_requires_confirmation_and_name_and_exact_id() {
        let valid = [
            "--create",
            "--profile",
            "lite",
            "--image",
            "play",
            "--package",
            "system-images;android-30;google_apis_playstore;x86_64",
            "--name",
            "Test_Avd",
            "--confirm",
        ];
        assert!(matches!(
            parse_args(&args(&valid)),
            Ok(Action::Create { .. })
        ));
        assert!(parse_args(&args(&valid[..valid.len() - 1])).is_err());
        assert!(parse_args(&args(&[&valid[..], &["--confirm"]].concat())).is_err());
        let mut invalid = valid;
        invalid[8] = "../test";
        assert!(parse_args(&args(&invalid)).is_err());
        invalid[8] = "Test";
        invalid[6] = "system-images;android-030;google_apis_playstore;x86_64";
        assert!(parse_args(&args(&invalid)).is_err());
    }

    #[test]
    fn duplicate_check_requires_exact_name_and_paths_are_tsv_safe() {
        assert!(has_avd("Dev_Test1\nTest\nOther", "Test"));
        assert!(!has_avd("Dev_Test1\nTest3\nOther", "Test"));
        assert!(!safe_tsv_path(Path::new("/sdk/bad\tpath")));
        assert!(safe_tsv_path(Path::new("/sdk/path with spaces")));
    }
}
