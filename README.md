<div align="center">
  <img src="assets/keryx-android-dev.svg" width="92" height="92" alt="Ikon Android Agent for Linux">
  <h1>Android Agent for Linux</h1>
  <p><strong>Buat dan jalankan HP virtual dari aplikasi desktop Linux.</strong></p>
  <p>Rust • Linux x86-64 • Google Play opsional • MCP lokal • MIT</p>
  <p><a href="https://github.com/Maftuuh1922/keryx-android-dev/releases">Unduhan</a> · <a href="#instalasi">Instalasi</a> · <a href="#pakai-untuk-development">Development</a> · <a href="#jika-ada-masalah">Bantuan</a></p>
</div>

Android Agent adalah **aplikasi desktop Rust** untuk mengelola HP virtual di Linux. Buka dari menu aplikasi, buat perangkat Lite atau Android versi stabil terbaru, kemudian jalankan. Android tampil di **jendela emulator tersendiri** yang bisa diklik dan dikendalikan seperti ponsel; jendela pengelola bukan tiruan tampilan Android. Mesin emulator dan image Android tetap dari SDK Google, dan Android Studio tidak perlu dibuka setelah SDK siap.

**Kode native Rust:** [desktop GTK](desktop-app/src/main.rs) · [launcher](rust-cli/src/main.rs) · [provisioning AVD](rust-cli/src/bin/android-agent-provision.rs) · [server MCP](mcp-rust/src/main.rs). Aplikasi desktop, peluncur, pengelola perangkat, pemasang desktop, dan server MCP menggunakan Rust. Skrip Bash dan MCP Python lama dipertahankan sebagai kompatibilitas, bukan syarat jalur native.

## Eksperimen: mesin mandiri

Branch ini mengembangkan mesin virtual Rust tanpa Android Emulator/AVD. Sistem guest yang ditargetkan adalah **AOSP (Android Open Source Project)**. Branch ini telah menguji eksekusi guest, boot Linux ke PID 1, dan tahap awal Android 17 AOSP asli: init tahap kedua, mount /data terenkripsi, kontrol GPU, serta balasan awal protokol Goldfish Rust yang benar-benar dibaca guest. Dengan Debian Mesa 26.3.2-2, [CI Android 17 stock](https://github.com/Maftuuh1922/keryx-android-dev/actions/runs/50968912230/job/157349200630) juga membuktikan pemilihan EGLConfig, pembuatan context dan pbuffer serta make-current melalui driver sistem. GLES lengkap, SurfaceFlinger, Android Home, APK, dan MCP native belum terverifikasi. Aplikasi dan rilis desktop lama tetap menggunakan backend SDK. Adapter driver sistem EGL/GLES yang baru bersifat opt-in: kode VMM/transport tetap Rust, tanpa menjalankan emulator eksternal; backend CPU Rust sebelumnya tetap tersedia. Lihat [kontrak grafis dan bukti CI](docs/stock-android-graphics-contract.md). Lihat [status eksperimen](native-vmm/README.md) dan [riset keterbatasan emulator](docs/emulator-research.md).

## Tampilan desktop

[![Pengelola perangkat Android Agent for Linux, tampilan desktop native](docs/screenshots/linux-device-manager-v2.png)](docs/screenshots/linux-device-manager-v2.png)

**Mulai dari satu jendela:** jalankan AVD yang sudah ada atau tinjau versi Android dan image sebelum membuat perangkat baru. Informasi SDK/KVM tersedia ketika dibutuhkan. Screenshot di atas adalah kondisi awal sebelum SDK dipasang; pada jendela sempit panel [tersusun satu kolom](docs/screenshots/linux-device-manager-narrow.png).

## Tampilan Android 17

### Android Agent Home

Launcher opsional **di dalam emulator**. Mengganti tampilan layar utama, dock, dan daftar aplikasi yang bisa dicari. Aplikasi bawaan yang didukung mendapat ikon baru; aplikasi lain memakai ikon aslinya dalam bingkai yang seragam. Tampilan di dalam Settings dan aplikasi lain tidak diubah.

1. Bangun `android-agent-home.apk` dari [kode sumber launcher opsional](guest-home/README.md). Paket rilis Linux tidak menyertakan APK.
2. Buka aplikasi desktop, pilih AVD, lalu klik **Mulai Android**. Setelah Android menyala, buka **Tampilan Android opsional → Pilih dan pasang APK…**.
3. Di jendela Android, pilih **Android Agent Home** sebagai aplikasi layar utama. Untuk kembali, buka **Setelan → Aplikasi → Aplikasi default → Aplikasi layar utama** dan pilih launcher bawaan.

Untuk build sendiri, jalankan `bash guest-home/build.sh` dengan Android SDK Build Tools, SDK Platform dan JDK terpasang. Instal lewat tombol di atas atau gunakan `android-agent-home install --avd NAMA_AVD --apk /path/ke/android-agent-home.apk --confirm --open-settings` dari direktori binari Rust. Pemasangan menargetkan AVD yang cocok, bukan HP fisik, dan tidak mengganti launcher tanpa pilihanmu di Android.

### Android standar (AOSP)

<div align="center">
  <a href="docs/screenshots/android-17-home.jpg"><img src="docs/screenshots/android-17-home.jpg" width="255" alt="Layar utama Android 17 AOSP di emulator resmi"></a>
  <a href="docs/screenshots/android-17-app-drawer.jpg"><img src="docs/screenshots/android-17-app-drawer.jpg" width="255" alt="Daftar aplikasi dari Android 17 AOSP yang berjalan di emulator"></a>
</div>

**Kiri: Home. Kanan: daftar aplikasi.** Ditangkap dari Android 17 AOSP resmi (image SDK API 37.2) pada [uji GitHub Actions dengan KVM](https://github.com/Maftuuh1922/keryx-android-dev/actions/runs/50748361177). AOSP tidak menyertakan Play Store. Gunakan image **Google Play** bila butuh GApps; perangkat virtual ini menggunakan Android standar, bukan MIUI atau HyperOS.

<details>
<summary>Bukti pengujian terdahulu</summary>

[Android 11 AOSP: Home](docs/screenshots/android-home.png) · [Daftar aplikasi](docs/screenshots/android-app-drawer.png) · [Uji Android 11 dengan KVM](https://github.com/Maftuuh1922/keryx-android-dev/actions/runs/50745731339). Uji Google Play API 28 pada mesin tanpa KVM tidak sampai Home: [log uji](docs/cloud-kvm-test.txt).

</details>

## Instalasi

### 1. Pasang aplikasi desktop

Unduh `Android-Agent-for-Linux-Desktop-x86_64.tar.gz` dari [GitHub Releases](https://github.com/Maftuuh1922/keryx-android-dev/releases). Paket prebuilt Linux x86-64 memerlukan GTK 3 dan glibc 2.39 atau lebih baru. Ekstrak paket, masuk ke direktorinya, lalu jalankan sekali:

```bash
./desktop-app/target/release/android-agent-install install
```

Kalau versi sebelumnya masih terpasang, jalankan perintah yang sama dengan `uninstall` sebelum memasang versi baru. SDK dan data AVD tetap tersimpan.

<details>
<summary>Build dari kode sumber</summary>

Gunakan **Linux x86-64** dengan sesi desktop, Rust/Cargo untuk build, dan runtime GTK 3 serta linker sistem. Contoh paket GTK 3: Debian/Ubuntu **libgtk-3-0** atau **libgtk-3-0t64**, Fedora **gtk3**, Arch **gtk3**.

```bash
git clone https://github.com/Maftuuh1922/keryx-android-dev.git
cd keryx-android-dev
cargo build --release --locked --manifest-path rust-cli/Cargo.toml --target-dir rust-cli/target
cargo build --release --locked --manifest-path desktop-app/Cargo.toml --target-dir desktop-app/target
./desktop-app/target/release/android-agent-install install
```

Setelah instalasi satu kali, cari **Android Agent for Linux** di menu aplikasi. Program terbuka sebagai jendela biasa, bukan terminal. Pemasangan ini untuk akun pengguna saat ini dan tidak memakai sudo. Untuk mencopot aplikasi, jalankan `./desktop-app/target/release/android-agent-install uninstall`; SDK dan semua HP virtual tetap tersimpan.

</details>

### 2. Siapkan SDK, lalu buat HP virtual

| Yang diperlukan | Keterangan |
| --- | --- |
| **Linux x86-64** | Target awal. Tidak harus Keryx Linux atau Arch. Gunakan Bash dan jalankan sebagai pengguna biasa, bukan root. |
| **KVM** | Aktifkan virtualisasi CPU di firmware (Intel VT-x atau AMD-V) dan pastikan pengguna bisa mengakses KVM. [Panduan Google untuk Linux](https://developer.android.com/studio/run/emulator-acceleration). |
| **Android SDK** | Pasang Android Emulator dan SDK Platform-Tools; sediakan ruang untuk image Android. Internet diperlukan saat mengunduh SDK dan image. |
| **GTK 3** | Untuk aplikasi desktop Rust. Zenity tidak diperlukan untuk aplikasi desktop; hanya dipakai jika memilih dialog CLI lama. |

Buka **Android Agent for Linux** dan lihat status SDK. Untuk membuat AVD langsung dari jendela ini, pasang [Command-line Tools resmi Google](https://developer.android.com/studio#command-tools) dan JDK yang kompatibel. Letakkan tools di `$HOME/Android/Sdk/cmdline-tools/latest/bin/` atau atur `ANDROID_HOME` untuk sesi desktopmu jika SDK disimpan di tempat lain.

Pilih **Lite** atau **Terbaru**, lalu pilih image **Google Play** atau **AOSP**. Aplikasi memperlihatkan image dan nama perangkat sebelum memasang apa pun. Jika lisensi SDK belum tersedia, tinjau dan terima lisensi melalui SDK Manager Google; aplikasi tidak menerimanya otomatis. Jika kamu sudah punya AVD dari Android Studio, pilih perangkat itu langsung dari daftar dan jalankan. Android Studio tidak perlu dibuka selama memakai emulator.

<details>
<summary><strong>Alternatif: siapkan SDK dan AVD tanpa Android Studio</strong></summary>

Unduh [Command-line Tools resmi untuk Linux](https://developer.android.com/studio#command-tools). Ekstrak isi folder `cmdline-tools` sehingga `bin/sdkmanager` ada di `$HOME/Android/Sdk/cmdline-tools/latest/bin/`. Siapkan JDK yang kompatibel dengan versi Command-line Tools; jika `sdkmanager` tidak menemukan Java, atur `JAVA_HOME`. Command-line Tools baru bisa mengunduh Android CLI resmi saat pertama dipakai.

```bash
export ANDROID_HOME="$HOME/Android/Sdk"
TOOLS="$ANDROID_HOME/cmdline-tools/latest/bin"
"$TOOLS/sdkmanager" --list | grep -E 'system-images[;/]android-[0-9]+[;/]google_apis_playstore[;/]x86_64'
```

Pilih satu ID paket dari hasil di atas. Contoh di bawah menggunakan API 35: ganti nilainya jika API tersebut tidak tersedia atau aplikasi memerlukan API lain.

```bash
IMAGE='system-images;android-35;google_apis_playstore;x86_64'
"$TOOLS/sdkmanager" --install 'platform-tools' 'emulator' "$IMAGE"
"$TOOLS/avdmanager" create avd --name Dev_Play --package "$IMAGE"
```

Baca dan pilih sendiri lisensi yang diminta. Saat ditanya apakah ingin membuat profil perangkat keras khusus, masukkan `no` untuk memakai profil bawaan.

[Panduan sdkmanager](https://developer.android.com/tools/sdkmanager) · [Panduan avdmanager](https://developer.android.com/tools/avdmanager)

</details>

### 3. Alternatif terminal

Kalau lebih nyaman lewat terminal, gunakan launcher native Rust atau fallback Bash.

**Launcher native Rust.** Dengan Rust dan Cargo terpasang, build sekali:

```bash
cargo build --release --locked --manifest-path rust-cli/Cargo.toml
./rust-cli/target/release/android-agent doctor
./rust-cli/target/release/android-agent list
./rust-cli/target/release/android-agent run Dev_Play --lite
```

Gunakan nama AVD yang muncul dari perintah `list`. Launcher Rust mendukung perintah yang sama seperti skrip Bash. Skrip Bash di atas tetap tersedia bila kamu tidak ingin memasang toolchain Rust. Ukuran launcher rilis x86-64 pada build uji sekitar 347 KiB; itu bukan ukuran emulator atau RAM Android.

**Belum punya AVD?** Jika SDK Command-line Tools dan JDK sudah siap, jalankan:

```bash
./rust-cli/target/release/android-agent-provision
```

- **Lite:** mengutamakan Android 11/API 30. Jika tidak tersedia, pilih image Google Play x86_64 dengan API paling rendah yang tersedia mulai API 28. Jalankan perintah `--lite` yang ditampilkan setelah setup.
- **Terbaru:** memilih API stabil tertinggi yang punya image Google Play x86_64 di katalog SDK. Gunakan ini untuk menguji API baru atau aplikasi dengan versi minimum Android lebih tinggi.

Setup menampilkan API, paket, dan nama AVD sebelum meminta konfirmasi. Lisensi tetap ditangani langsung oleh SDK Google. AVD yang sudah ada tidak ditimpa. Mode Lite mengubah alokasi saat diluncurkan dengan `--lite`, bukan membuat jaminan bahwa semua aplikasi lebih cepat.

**Lokasi SDK berbeda?** Jalankan `export ANDROID_HOME="/lokasi/sdk"` sebelum setup atau `doctor`. Lokasi standar adalah `$HOME/Android/Sdk`; launcher bisa menemukan `emulator` dan `adb` melalui `PATH`.

## Pakai untuk development

| Opsi | Kapan dipakai |
| --- | --- |
| `run NAMA` | Standar: mengikuti konfigurasi AVD dengan pilihan GPU otomatis. |
| `--lite` | Meminta 2 vCPU dan RAM guest 2 GiB. Cocok sebagai titik awal ketika ingin membatasi alokasi, bukan batas total RAM host. |
| `--headless` | Tanpa jendela desktop; cocok untuk tes yang dikendalikan lewat ADB. |
| `--cold` | Tidak memuat snapshot lama. Bisa menyimpan snapshot baru saat keluar; tidak menghapus data AVD. |
| `--software` | Coba renderer perangkat lunak jika ada masalah GPU. Tidak menggantikan KVM. |

Gabungkan opsi bila perlu, misalnya `./keryx-android run Dev_Play --lite --headless`. Gunakan mode standar bila image atau beban pengujian memerlukan lebih banyak RAM.

**Build → pasang APK → baca log.** Dari proyek Android, buat APK debug dengan `./gradlew assembleDebug`. Setelah AVD selesai boot, buka terminal lain di direktori repo:

```bash
./keryx-android devices
./keryx-android install emulator-5554 "/lokasi/proyek/app/build/outputs/apk/debug/app-debug.apk"
./keryx-android logs emulator-5554 'ActivityManager:I' '*:S'
```

Gunakan serial emulator dengan status `device`. Perintah `install` dan `logs` meminta serial emulator secara eksplisit agar tidak salah arah ke ponsel fisik. Android Studio juga bisa memilih AVD yang sudah berjalan sebagai target **Run**. Untuk tes Gradle, jalankan `./gradlew connectedDebugAndroidTest` ketika hanya perangkat uji yang dimaksud tersambung. Hentikan mode headless dengan `adb -s emulator-5554 emu kill` memakai serial yang benar.

## Uji aplikasi dengan agen (opsional)

[MCP lokal berbasis Rust](mcp-rust/README.md) memberi agen alat untuk mencoba UI aplikasi debug pada satu AVD lokal. Alur singkat: buat APK → jalankan AVD dan pasang APK → ambil screenshot → tap atau swipe untuk mencoba skenario → ambil screenshot lagi dan cek Logcat. Pakai AVD tes tanpa akun pribadi dan aktifkan screenshot hanya jika dibutuhkan. Launcher tetap berfungsi tanpa MCP. Biner MCP berbicara lewat stdio, tidak membuka server web, dan tidak membutuhkan Python.

## Jika ada masalah

- **SDK atau AVD tidak ditemukan:** jalankan `./keryx-android doctor`, periksa `ANDROID_HOME`, dan pastikan AVD muncul di `./keryx-android list`.
- **KVM tidak bisa dipakai:** cek firmware dan izin `/dev/kvm` sesuai distro. Jika Linux dijalankan di VM, host perlu mendukung nested virtualization. Perangkat Android fisik bisa jadi alternatif untuk pengujian tanpa KVM.
- **Jendela kosong atau snapshot gagal:** tutup AVD, coba `--cold`. Jika masalah terkait driver grafis, coba `--software`; mode ini bisa lebih lambat.
- **Play Store tidak ada:** buat AVD baru dengan image **Google Play**; Android Agent tidak menambahkan GApps ke AVD lama. Image Play resmi tidak mendukung `adb root`, dan aplikasi tertentu dapat menolak emulator.
- **Apakah semua laptop bisa?** Belum. ARM Linux, distro 32-bit, musl/Alpine, dan semua kombinasi GPU belum didukung atau diuji. Tidak ada klaim benchmark RAM/FPS. SDK dan image Google Play tidak dibundel; proyek ini tidak berafiliasi dengan Google.

## Status pengujian

Tes otomatis menggunakan SDK, ADB dan Zenity tiruan untuk menguji peluncur asli, termasuk pilihan profil, filter log, penargetan emulator, dan APK dengan spasi pada nama berkas. Uji KVM dengan Android 17 AOSP mencapai Home dan daftar aplikasi. Screenshot di atas memakai image SDK API 37.2. Login Play Store belum diuji. Screenshot pengelola perangkat menunjukkan aplikasi GTK yang berbeda dari jendela Android.

```bash
bash -n keryx-android && bash -n setup-avd.sh && bash -n setup-desktop.sh
python3 -m unittest discover -s tests -v
cargo test --locked --manifest-path rust-cli/Cargo.toml
cargo test --locked --manifest-path desktop-app/Cargo.toml
cargo test --locked --manifest-path mcp-rust/Cargo.toml
python3 rust-cli/test_contract.py
```

[AVD dan Play Store](https://developer.android.com/studio/run/managing-avds) · [Opsi emulator resmi](https://developer.android.com/studio/run/emulator-commandline) · [ADB](https://developer.android.com/tools/adb)


## Lisensi

Source code dan dokumentasi asli proyek ini memakai [MIT](LICENSE). Lisensi ini tidak meliputi Android SDK, Android Emulator, image Google Play, atau merek dan visual pihak ketiga yang tampil dalam screenshot pengujian.
